//! 디스플레이 윈도우 레이아웃 장부. 메인 슬롯 장부(`known_slots`)와 같은 모양으로 디스플레이 stream마다
//! 은퇴·손상 여부와 보관 목록 요약을 든다. 은퇴하거나 손상된 번호도 장부에 남아 다시 발급되지 않는다.

use crate::runtime::journaling::layout_stream::DisplayId;
use std::collections::{BTreeMap, BTreeSet};

/// 보관 목록 한 줄의 글. 디스플레이 윈도우가 담은 워크스페이스의 이름과 부제다.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct DisplaySummary {
    pub(crate) name: String,
    pub(crate) subtitle: String,
}

impl DisplaySummary {
    /// 확정 구조에서 첫 워크스페이스(로컬, 없으면 저장된 원격 행)의 이름과 부제를 읽는다.
    pub(crate) fn of(model: &tasty_core::JournalModel) -> Option<Self> {
        if let Some(workspace) = model
            .workspace_order
            .iter()
            .find_map(|id| model.workspaces.get(id))
        {
            return Some(Self {
                name: workspace.name.clone(),
                subtitle: workspace.subtitle.clone(),
            });
        }
        model.remote_rows.values().next().map(|row| Self {
            name: row.name.clone(),
            subtitle: row.subtitle.clone(),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DisplayLedgerEntry {
    pub(crate) retired: bool,
    /// 마지막으로 본 engine incarnation. engine 없이 은퇴할 때 그 incarnation인지 확인한다.
    pub(crate) incarnation: u64,
    /// 기록이나 요약을 읽지 못했다. 목록에서 빠지지만 번호와 원본은 남는다.
    pub(crate) damaged: bool,
    pub(crate) summary: Option<DisplaySummary>,
    /// 요약을 쓸 때마다 오른다. 늦게 도착한 읽기 결과가 더 새 요약을 덮지 않게 한다.
    pub(crate) summary_rev: u64,
}

#[derive(Debug, Default)]
pub(crate) struct DisplayLedger {
    entries: BTreeMap<DisplayId, DisplayLedgerEntry>,
    /// 발급했지만 아직 stream이 장부에 오지 않은 번호.
    reserved: BTreeSet<DisplayId>,
}

impl DisplayLedger {
    /// journal이 알려 준 디스플레이 stream의 은퇴 상태와 incarnation을 적는다.
    pub(crate) fn note_stream(&mut self, id: DisplayId, retired: bool, incarnation: u64) {
        self.reserved.remove(&id);
        let entry = self.entries.entry(id).or_default();
        entry.retired = retired;
        entry.incarnation = incarnation;
    }

    /// 기록을 읽지 못한 stream. 시작 손상 명부와 요약 읽기 실패 두 입구가 같은 표시를 쓴다.
    pub(crate) fn mark_damaged(&mut self, id: DisplayId) {
        self.reserved.remove(&id);
        self.entries.entry(id).or_default().damaged = true;
    }

    /// 새 디스플레이 레이아웃 번호. 장부의 모든 번호(은퇴·손상 포함)와 예약 중인 번호보다 크다.
    /// u32 끝에 닿으면 발급하지 않는다.
    #[cfg(any(feature = "gui", test))]
    pub(crate) fn reserve(&mut self) -> Option<DisplayId> {
        let highest = self
            .entries
            .keys()
            .chain(&self.reserved)
            .map(|id| id.0)
            .max()
            .unwrap_or(0);
        let Some(next) = highest.checked_add(1) else {
            tracing::warn!(highest, "display layout numbers are exhausted");
            return None;
        };
        let id = DisplayId(next);
        self.reserved.insert(id);
        Some(id)
    }

    /// 열기에 실패해 stream이 생기지 않은 예약을 푼다. 이미 장부에 온 번호는 그대로 남는다.
    #[cfg(any(feature = "gui", test))]
    pub(crate) fn release(&mut self, id: DisplayId) {
        self.reserved.remove(&id);
    }

    pub(crate) fn entry(&self, id: DisplayId) -> Option<&DisplayLedgerEntry> {
        self.entries.get(&id)
    }

    /// 다시 열 수 있는 디스플레이 레이아웃(은퇴·손상 아님), 번호 순(만든 순).
    #[cfg(any(feature = "gui", test))]
    pub(crate) fn kept(&self) -> impl Iterator<Item = (DisplayId, &DisplayLedgerEntry)> + '_ {
        self.entries
            .iter()
            .filter(|(_, entry)| !entry.retired && !entry.damaged)
            .map(|(id, entry)| (*id, entry))
    }

    /// 은퇴하지 않은 모든 디스플레이 번호(손상 포함). 원본을 지우지 않을 범위다.
    #[cfg(any(feature = "gui", test))]
    pub(crate) fn live(&self) -> impl Iterator<Item = DisplayId> + '_ {
        self.entries
            .iter()
            .filter(|(_, entry)| !entry.retired)
            .map(|(id, _)| *id)
    }

    /// 부팅 때 engine 없이 읽은 요약. 읽을 워크스페이스가 없으면 그 항목만 손상으로 두고 목록에서 뺀다.
    /// 이미 더 새 요약이 있거나 은퇴한 항목은 바꾸지 않는다.
    pub(crate) fn accept_boot_summary(&mut self, id: DisplayId, summary: Option<DisplaySummary>) {
        let entry = self.entries.entry(id).or_default();
        if entry.retired || entry.summary_rev > 0 {
            return;
        }
        match summary {
            Some(summary) => entry.summary = Some(summary),
            // workflow workspace 의 레이아웃은 workspace 가 없어도 손상이 아니다. 여는 쪽이 비우고 새로
            // 만든다.
            None if id.is_workflow() => {}
            None => {
                tracing::warn!(
                    display = id.0,
                    "kept display layout has no readable workspace"
                );
                entry.damaged = true;
            }
        }
    }

    /// 열린 engine이나 닫히던 engine의 확정 상태에서 읽은 요약을 쓴다.
    pub(crate) fn set_summary(&mut self, id: DisplayId, summary: Option<DisplaySummary>) {
        let entry = self.entries.entry(id).or_default();
        entry.summary_rev += 1;
        if summary.is_some() {
            entry.summary = summary;
        }
    }
}

#[cfg(feature = "gui")]
impl super::JournalApplication {
    /// 새 디스플레이 레이아웃 번호를 예약한다. 고갈되면 `None`이다.
    pub(crate) fn reserve_display_id(&mut self) -> Option<DisplayId> {
        self.known_displays.reserve()
    }

    /// stream이 생기지 않은 예약을 푼다.
    pub(crate) fn release_display_id(&mut self, id: DisplayId) {
        self.known_displays.release(id);
    }

    pub(crate) fn display_ledger(&self) -> &DisplayLedger {
        &self.known_displays
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_id_never_reused_after_retire_or_damage() {
        let mut ledger = DisplayLedger::default();
        ledger.note_stream(DisplayId(1), false, 1);
        ledger.note_stream(DisplayId(2), true, 1);
        ledger.mark_damaged(DisplayId(3));
        assert_eq!(ledger.reserve(), Some(DisplayId(4)));
        // 예약 중인 번호도 건너뛴다.
        assert_eq!(ledger.reserve(), Some(DisplayId(5)));
        ledger.release(DisplayId(5));
        ledger.release(DisplayId(4));
        assert_eq!(ledger.reserve(), Some(DisplayId(4)));
        let kept: Vec<_> = ledger.kept().map(|(id, _)| id).collect();
        assert_eq!(kept, vec![DisplayId(1)]);
    }

    fn summary(name: &str) -> Option<DisplaySummary> {
        Some(DisplaySummary {
            name: name.into(),
            subtitle: String::new(),
        })
    }

    #[test]
    fn damaged_display_stream_is_left_out_and_kept() {
        let mut ledger = DisplayLedger::default();
        ledger.note_stream(DisplayId(1), false, 1);
        ledger.mark_damaged(DisplayId(3));
        assert_eq!(
            ledger.kept().map(|(id, _)| id).collect::<Vec<_>>(),
            vec![DisplayId(1)]
        );
        // 손상 항목의 관계와 원본은 남긴다.
        assert_eq!(
            ledger.live().collect::<Vec<_>>(),
            vec![DisplayId(1), DisplayId(3)]
        );
        assert_eq!(ledger.reserve(), Some(DisplayId(4)));
    }

    #[test]
    fn summary_read_failure_hides_only_that_entry() {
        let mut ledger = DisplayLedger::default();
        for id in [1, 2] {
            ledger.note_stream(DisplayId(id), false, 1);
        }
        ledger.accept_boot_summary(DisplayId(1), None);
        ledger.accept_boot_summary(DisplayId(2), summary("logs"));
        let kept: Vec<_> = ledger
            .kept()
            .map(|(id, e)| (id, e.summary.clone()))
            .collect();
        assert_eq!(kept, vec![(DisplayId(2), summary("logs"))]);
        assert!(ledger.entry(DisplayId(1)).unwrap().damaged);
    }

    /// workflow workspace 의 레이아웃은 workspace 가 없어도 손상으로 두지 않는다. 손상이면 다시 열 길이
    /// 없어 재시작마다 열리지 않는다.
    #[test]
    fn the_workflow_layout_without_a_workspace_is_not_marked_damaged() {
        let mut ledger = DisplayLedger::default();
        ledger.note_stream(DisplayId::WORKFLOW, false, 1);
        ledger.accept_boot_summary(DisplayId::WORKFLOW, None);
        let entry = ledger.entry(DisplayId::WORKFLOW).unwrap();
        assert!(!entry.damaged && entry.summary.is_none());
    }

    #[test]
    fn late_boot_summary_never_overwrites_newer_or_retired() {
        let mut ledger = DisplayLedger::default();
        ledger.note_stream(DisplayId(1), false, 1);
        ledger.set_summary(DisplayId(1), summary("newer"));
        ledger.accept_boot_summary(DisplayId(1), summary("older"));
        assert_eq!(
            ledger.entry(DisplayId(1)).unwrap().summary,
            summary("newer")
        );

        ledger.note_stream(DisplayId(2), true, 1);
        ledger.accept_boot_summary(DisplayId(2), None);
        let retired = ledger.entry(DisplayId(2)).unwrap();
        assert!(!retired.damaged && retired.summary.is_none());
    }

    #[test]
    fn exhausted_display_numbers_are_refused() {
        let mut ledger = DisplayLedger::default();
        ledger.note_stream(DisplayId(u32::MAX), true, 1);
        assert_eq!(ledger.reserve(), None);
    }
}

#[cfg(all(test, feature = "gui"))]
#[path = "tests/display_ledger_tests.rs"]
mod journal_tests;
