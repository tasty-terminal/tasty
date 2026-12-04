//! 저장 전 설정 검사. 호출자(설정 창 Save·첫 실행 확인)가 넘긴 대상 플러그인마다
//! `<namespace>.settings_check`를 보내고, batch 하나의 절대 기한 안에 플러그인별 결과를 모아
//! 그 batch 의 티켓으로 한 번 돌려준다. 계약은 docs/dev-guide/plugin-development.md 의 설정 검사 절.
//!
//! 기한까지 답이 없으면 연결된 플러그인은 `TimedOut`, 연결되지 않은 플러그인은 `NotStarted`다.
//! 연결 판정은 매니저가 연결 결과를 거둔 시각이 아니라 실제 연결 시각으로 한다.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::mpsc;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use tasty_plugin_protocol::settings_check::{
    SettingsCheckItem, SettingsCheckParams, SettingsCheckSource, SettingsCheckVerdict,
};
use tasty_settings::PluginSettingValue;

use super::{PendingRequest, PendingRequestKind, PluginManager, StartState};
use crate::process::connect::ConnectSlot;
use crate::protocol::PluginResponse;

/// Save 한 번(또는 첫 실행 확인 한 번)이 플러그인 응답을 기다리는 절대 기한.
pub const SETTINGS_CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// 한 플러그인의 설정(`plugin_settings.<plugin_id>`).
pub type PluginSettingsMap = BTreeMap<String, PluginSettingValue>;

/// 검사 대상 한 플러그인.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsCheckTarget {
    pub plugin_id: String,
    /// 검사할 설정 전체. 후보 검사는 병합한 후보, 저장값 검사는 저장값이다.
    pub values: PluginSettingsMap,
    /// 검사를 시작할 때 host 가 적용 중인 그 플러그인 설정. 저장값 검사는 `values`와 같다.
    pub current: PluginSettingsMap,
    pub source: SettingsCheckSource,
}

impl SettingsCheckTarget {
    fn params(&self, locale: &str) -> SettingsCheckParams {
        SettingsCheckParams {
            values: to_wire(&self.values),
            current: to_wire(&self.current),
            changed: changed_keys(&self.values, &self.current),
            source: self.source,
            locale: locale.to_string(),
        }
    }
}

fn to_wire(map: &PluginSettingsMap) -> BTreeMap<String, serde_json::Value> {
    map.iter()
        .map(|(k, v)| {
            let value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
            (k.clone(), value)
        })
        .collect()
}

/// 두 설정에서 값이 다르거나 한쪽에만 있는 키.
fn changed_keys(values: &PluginSettingsMap, current: &PluginSettingsMap) -> Vec<String> {
    let keys: BTreeSet<&String> = values.keys().chain(current.keys()).collect();
    keys.into_iter()
        .filter(|k| values.get(*k) != current.get(*k))
        .cloned()
        .collect()
}

/// 플러그인 하나의 검사 결과. 통과는 `Passed` 하나뿐이고 나머지는 그 플러그인 몫을 저장하지 않는다.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsCheckOutcome {
    Passed {
        items: Vec<SettingsCheckItem>,
    },
    Rejected {
        reason: String,
        items: Vec<SettingsCheckItem>,
    },
    /// 연결된 플러그인이 기한까지 답하지 않았다.
    TimedOut,
    /// 플러그인을 띄우지 못했거나 기한까지 연결되지 않았다.
    NotStarted {
        detail: String,
    },
    /// 형식 오류·메서드 없음·소유자 불일치·보내기 실패·연결 뒤 프로세스가 사라짐.
    Failed {
        detail: String,
    },
}

impl SettingsCheckOutcome {
    pub fn is_passed(&self) -> bool {
        matches!(self, Self::Passed { .. })
    }
}

/// 플러그인별 결과. 검사한 `values`·`current`를 함께 돌려준다. `Passed`는 이 쌍에만 유효하다.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsCheckResult {
    pub plugin_id: String,
    pub values: PluginSettingsMap,
    pub current: PluginSettingsMap,
    pub outcome: SettingsCheckOutcome,
}

/// batch 하나의 결과. 대상 순서대로 담는다.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsCheckReport {
    pub batch: u64,
    pub results: Vec<SettingsCheckResult>,
}

/// 검사 batch 의 결과를 받는 단발 수신단. 버리면 결과도 버려진다.
#[derive(Debug)]
pub struct SettingsCheckTicket {
    batch: u64,
    rx: mpsc::Receiver<SettingsCheckReport>,
}

impl SettingsCheckTicket {
    pub fn batch(&self) -> u64 {
        self.batch
    }

    /// 결과가 정해졌으면 꺼낸다. 아직이면 `None`.
    pub fn try_recv(&self) -> Option<SettingsCheckReport> {
        self.rx.try_recv().ok()
    }
}

/// 진행 중인 검사 batch 들.
#[derive(Default)]
pub(super) struct SettingsChecks {
    next_batch: u64,
    batches: HashMap<u64, Batch>,
    /// 사용자가 끈 플러그인 중 검사 때문에 띄운 것. 그 플러그인의 검사가 모두 끝나면 다시 내린다.
    pub(super) temporary: BTreeSet<String>,
}

struct Batch {
    deadline: Instant,
    locale: String,
    tx: mpsc::Sender<SettingsCheckReport>,
    slots: Vec<Slot>,
}

struct Slot {
    target: SettingsCheckTarget,
    state: SlotState,
}

enum SlotState {
    /// 이전 프로세스 회수가 끝나면 띄울 기동 세대를 기다린다.
    AwaitingStart {
        generation: u64,
    },
    Sent {
        req_id: u64,
        link: ConnectLink,
    },
    Done(SettingsCheckOutcome),
}

/// 보낸 프로세스의 실제 연결 시각을 읽는 고리.
struct ConnectLink {
    /// 보낼 때 이미 연결돼 있었으면 그 시각.
    known: Option<Instant>,
    slot: Arc<ConnectSlot>,
}

impl ConnectLink {
    fn connected_at(&self) -> Option<Instant> {
        self.known.or_else(|| self.slot.connected_at())
    }

    /// 기한에 닿은 검사의 결과. 기한 전에 연결됐으면 `TimedOut`, 아니면 `NotStarted`.
    fn deadline_outcome(&self, plugin_id: &str, deadline: Instant) -> SettingsCheckOutcome {
        if self.connected_at().is_some_and(|at| at < deadline) {
            SettingsCheckOutcome::TimedOut
        } else {
            SettingsCheckOutcome::NotStarted {
                detail: format!("plugin '{plugin_id}' did not connect before the deadline"),
            }
        }
    }
}

fn not_started(detail: String) -> SlotState {
    SlotState::Done(SettingsCheckOutcome::NotStarted { detail })
}

fn failed(detail: String) -> SlotState {
    SlotState::Done(SettingsCheckOutcome::Failed { detail })
}

impl PluginManager {
    /// 대상마다 검사를 보내고 batch 결과를 받을 티켓을 돌려준다. 기한은 `now`부터 30초다.
    /// 멈춘 플러그인은 띄워서 검사하고, 띄울 수 없으면 그 플러그인만 `NotStarted`로 끝난다.
    /// 사용자가 끈 플러그인은 끄기 설정을 그대로 둔 채 검사 동안만 띄우고, 검사가 끝나면 다시 내린다.
    pub fn begin_settings_check(
        &mut self,
        targets: Vec<SettingsCheckTarget>,
        locale: &str,
        now: Instant,
    ) -> SettingsCheckTicket {
        self.settings_checks.next_batch += 1;
        let batch = self.settings_checks.next_batch;
        let deadline = now + SETTINGS_CHECK_TIMEOUT;
        let slots = targets
            .into_iter()
            .map(|target| Slot {
                state: self.open_settings_check(batch, locale, &target),
                target,
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        self.settings_checks.batches.insert(
            batch,
            Batch {
                deadline,
                locale: locale.to_string(),
                tx,
                slots,
            },
        );
        self.finish_settings_check_if_done(batch);
        SettingsCheckTicket { batch, rx }
    }

    /// 대상 하나를 보낼 수 있으면 보낸다. 자동 비활성(연속 기동 실패)은 켜지 않는다.
    fn open_settings_check(
        &mut self,
        batch: u64,
        locale: &str,
        target: &SettingsCheckTarget,
    ) -> SlotState {
        let id = target.plugin_id.as_str();
        if !self.packages.iter().any(|p| p.manifest.id == id) {
            return not_started(format!("plugin '{id}' is not installed"));
        }
        if self.settings_check_method(id).is_none() {
            return failed(format!("plugin '{id}' does not declare a settings check"));
        }
        if self.is_auto_disabled(id) {
            return not_started(format!(
                "plugin '{id}' was disabled after repeated start failures"
            ));
        }
        if self.config.is_disabled(id) {
            self.start_disabled_for_check(id);
        } else {
            self.start_one_enabled(id);
        }
        if self.processes.contains_key(id) {
            return self.send_settings_check(batch, locale, target);
        }
        // 이전 프로세스를 회수하는 중이면 기동이 예약된 채 돌아온다(manager::retire).
        match self.start_status(id) {
            Some(s) if s.state == StartState::Starting => SlotState::AwaitingStart {
                generation: s.generation,
            },
            _ => not_started(self.start_failure_detail(id)),
        }
    }

    /// 사용자가 끈 플러그인을 설정을 바꾸지 않고 프로세스만 띄운다. 정적 기능은 등록하지 않는다.
    fn start_disabled_for_check(&mut self, plugin_id: &str) {
        if self.processes.contains_key(plugin_id) {
            return;
        }
        let Some(pkg) = self
            .packages
            .iter()
            .find(|p| p.manifest.id == plugin_id)
            .cloned()
        else {
            return;
        };
        self.settings_checks.temporary.insert(plugin_id.to_string());
        self.ensure_listener();
        self.start_plugin_internal(&pkg);
    }

    /// 검사 때문에 띄운 끈 플러그인 중 남은 검사가 없는 것을 다시 내린다. 그사이 사용자가 켰으면 둔다.
    fn release_temporary_check_starts(&mut self) {
        let active: BTreeSet<&str> = self
            .settings_checks
            .batches
            .values()
            .flat_map(|b| b.slots.iter())
            .filter(|s| !matches!(s.state, SlotState::Done(_)))
            .map(|s| s.target.plugin_id.as_str())
            .collect();
        let finished: Vec<String> = self
            .settings_checks
            .temporary
            .iter()
            .filter(|id| !active.contains(id.as_str()))
            .cloned()
            .collect();
        for id in finished {
            self.settings_checks.temporary.remove(&id);
            if self.config.is_disabled(&id) {
                self.stop_temporary_check_start(&id);
            }
        }
    }

    /// 끄기(`disable_committed`)와 같은 방식으로 프로세스를 내리되 설정과 정적 기능은 건드리지 않는다.
    fn stop_temporary_check_start(&mut self, plugin_id: &str) {
        self.start_tracker.cancelled(plugin_id);
        self.end_respawn_streak(plugin_id);
        if let Some(proc) = self.processes.remove(plugin_id) {
            self.retire_process(plugin_id, proc, false);
        } else {
            self.cancel_respawn_after_retire(plugin_id);
        }
        self.forget_plugin_runtime(plugin_id, "plugin was started only for a settings check");
    }

    fn start_failure_detail(&self, plugin_id: &str) -> String {
        match self.last_failure(plugin_id) {
            Some(f) => format!("plugin '{plugin_id}' could not start: {}", f.message),
            None => format!("plugin '{plugin_id}' could not start"),
        }
    }

    /// 실행 중인 대상 프로세스에 검사를 보낸다. 연결 전이면 송신 큐가 연결 뒤에 전달한다.
    fn send_settings_check(
        &mut self,
        batch: u64,
        locale: &str,
        target: &SettingsCheckTarget,
    ) -> SlotState {
        let id = target.plugin_id.as_str();
        let Some(method) = self.settings_check_method(id) else {
            return failed(format!("plugin '{id}' does not declare a settings check"));
        };
        let owner = self.namespace_owner(&method);
        if owner.as_deref() != Some(id) {
            return failed(format!(
                "method '{method}' belongs to {owner:?}, not to plugin '{id}'"
            ));
        }
        let Some(proc) = self.processes.get(id) else {
            return not_started(format!("plugin '{id}' is not running"));
        };
        let binding = proc.reply_binding();
        let link = ConnectLink {
            known: proc.connected_at(),
            slot: proc.connect_slot(),
        };
        let params = serde_json::to_value(target.params(locale)).unwrap_or_default();
        match self.send_namespace_invoke(id, &method, &params, None) {
            Ok(req_id) => {
                self.insert_pending(
                    req_id,
                    PendingRequest::now(
                        id,
                        PendingRequestKind::SettingsCheck {
                            batch,
                            plugin_id: id.to_string(),
                            binding,
                        },
                    ),
                );
                SlotState::Sent { req_id, link }
            }
            Err(e) => failed(e),
        }
    }

    /// 검사 대기 항목에 온 응답이 그 요청을 받은 프로세스에서 왔는가. 검사 대기가 아니면 true.
    /// 다르면 대기 항목을 꺼내지 않아 원래 프로세스의 응답·기한·정리가 그 항목을 끝낸다.
    pub(super) fn settings_check_answer_matches(
        &self,
        plugin_id: &str,
        binding: &Weak<()>,
        req_id: u64,
    ) -> bool {
        match self.pending_requests.get(&req_id) {
            Some(PendingRequest {
                kind:
                    PendingRequestKind::SettingsCheck {
                        plugin_id: to,
                        binding: sent,
                        ..
                    },
                ..
            }) => to == plugin_id && sent.ptr_eq(binding),
            _ => true,
        }
    }

    /// 꺼낸 검사 대기 항목의 응답으로 결과를 정한다. 기한 뒤에 처리한 응답은 기한 결과가 된다.
    pub(super) fn settle_settings_check_answer(
        &mut self,
        batch: u64,
        req_id: u64,
        resp: PluginResponse,
        now: Instant,
    ) {
        let Some(b) = self.settings_checks.batches.get_mut(&batch) else {
            return;
        };
        let deadline = b.deadline;
        let Some(slot) = b
            .slots
            .iter_mut()
            .find(|s| matches!(s.state, SlotState::Sent { req_id: r, .. } if r == req_id))
        else {
            return;
        };
        let outcome = match &slot.state {
            SlotState::Sent { link, .. } if now >= deadline => {
                link.deadline_outcome(&slot.target.plugin_id, deadline)
            }
            _ => answer_outcome(resp),
        };
        slot.state = SlotState::Done(outcome);
        self.finish_settings_check_if_done(batch);
    }

    /// 플러그인이 치워질 때 그 검사 대기 항목을 끝낸다. 연결 전이면 `NotStarted`, 연결 뒤면 `Failed`.
    pub(super) fn cancel_settings_check(
        &mut self,
        batch: u64,
        req_id: u64,
        plugin_id: &str,
        reason: &str,
    ) {
        let Some(b) = self.settings_checks.batches.get_mut(&batch) else {
            return;
        };
        let Some(slot) = b
            .slots
            .iter_mut()
            .find(|s| matches!(s.state, SlotState::Sent { req_id: r, .. } if r == req_id))
        else {
            return;
        };
        let connected =
            matches!(&slot.state, SlotState::Sent { link, .. } if link.connected_at().is_some());
        slot.state = if connected {
            failed(format!(
                "plugin '{plugin_id}' went away before answering: {reason}"
            ))
        } else {
            not_started(format!("plugin '{plugin_id}' did not start: {reason}"))
        };
        self.finish_settings_check_if_done(batch);
    }

    /// pump 가 부른다. 기동을 기다리던 대상을 보내거나 끝내고, 기한이 지난 batch 를 끝낸다.
    pub(super) fn advance_settings_checks(&mut self, now: Instant) {
        self.poll_settings_check_starts();
        self.expire_settings_checks(now);
    }

    /// 기동 대기 대상의 기동 세대를 본다. 세대가 바뀌었거나 실패·취소로 끝났으면 `NotStarted`,
    /// 그 세대의 프로세스가 생겼으면 보낸다.
    fn poll_settings_check_starts(&mut self) {
        let waiting: Vec<(u64, usize, u64)> = self
            .settings_checks
            .batches
            .iter()
            .flat_map(|(batch, b)| {
                b.slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| match s.state {
                        SlotState::AwaitingStart { generation } => Some((*batch, i, generation)),
                        _ => None,
                    })
            })
            .collect();
        let mut touched = BTreeSet::new();
        for (batch, index, generation) in waiting {
            let Some(b) = self.settings_checks.batches.get(&batch) else {
                continue;
            };
            let locale = b.locale.clone();
            let target = b.slots[index].target.clone();
            let id = target.plugin_id.as_str();
            let running = self.processes.contains_key(id);
            let state = match self.start_status(id).map(|s| (s.generation, s.state)) {
                Some((g, _)) if g != generation => not_started(format!(
                    "plugin '{id}' was started again before the awaited start finished"
                )),
                Some((_, StartState::Failed | StartState::Cancelled)) | None => {
                    not_started(self.start_failure_detail(id))
                }
                Some((_, StartState::Starting | StartState::Connected)) if running => {
                    self.send_settings_check(batch, &locale, &target)
                }
                Some((_, StartState::Connected)) => failed(format!(
                    "plugin '{id}' went away before the settings check was sent"
                )),
                Some((_, StartState::Starting)) => continue,
            };
            if let Some(b) = self.settings_checks.batches.get_mut(&batch) {
                b.slots[index].state = state;
                touched.insert(batch);
            }
        }
        for batch in touched {
            self.finish_settings_check_if_done(batch);
        }
    }

    /// 기한이 지난 검사만 끝낸다. 응답 읽기·연결 처리·다른 대기 항목·플러그인 타이머는 건드리지 않아
    /// 저널이 관찰을 멈췄거나 halt 인 동안에도 호스트가 부를 수 있다.
    pub fn expire_settings_checks(&mut self, now: Instant) {
        let due: Vec<u64> = self
            .settings_checks
            .batches
            .iter()
            .filter(|(_, b)| now >= b.deadline)
            .map(|(batch, _)| *batch)
            .collect();
        for batch in due {
            let Some(b) = self.settings_checks.batches.get_mut(&batch) else {
                continue;
            };
            let deadline = b.deadline;
            let mut expired = Vec::new();
            for slot in &mut b.slots {
                let outcome = match &slot.state {
                    SlotState::Sent { req_id, link } => {
                        expired.push(*req_id);
                        link.deadline_outcome(&slot.target.plugin_id, deadline)
                    }
                    SlotState::AwaitingStart { .. } => SettingsCheckOutcome::NotStarted {
                        detail: format!(
                            "plugin '{}' did not start before the deadline",
                            slot.target.plugin_id
                        ),
                    },
                    SlotState::Done(_) => continue,
                };
                slot.state = SlotState::Done(outcome);
            }
            for req_id in expired {
                // 늦게 온 응답은 대기 항목이 없어 settle_late_response 가 버린다.
                self.pending_requests.remove(&req_id);
            }
            self.finish_settings_check_if_done(batch);
        }
    }

    /// 가장 이른 미결 검사 기한.
    pub fn settings_check_deadline(&self) -> Option<Instant> {
        self.settings_checks
            .batches
            .values()
            .map(|b| b.deadline)
            .min()
    }

    /// 모든 대상의 결과가 정해졌으면 결과를 티켓으로 보내고 batch 를 지운다.
    fn finish_settings_check_if_done(&mut self, batch: u64) {
        let done = self.settings_checks.batches.get(&batch).is_some_and(|b| {
            b.slots
                .iter()
                .all(|s| matches!(s.state, SlotState::Done(_)))
        });
        if !done {
            return;
        }
        let Some(b) = self.settings_checks.batches.remove(&batch) else {
            return;
        };
        self.release_temporary_check_starts();
        let results = b
            .slots
            .into_iter()
            .filter_map(|s| match s.state {
                SlotState::Done(outcome) => Some(SettingsCheckResult {
                    plugin_id: s.target.plugin_id,
                    values: s.target.values,
                    current: s.target.current,
                    outcome,
                }),
                _ => None,
            })
            .collect();
        // 받을 쪽이 티켓을 버렸으면 결과도 여기서 버린다.
        let _ = b.tx.send(SettingsCheckReport { batch, results });
    }

    /// 시험이 기동 대기 대상만 든 batch 를 만든다(회수 대기를 흉내 낸다).
    #[cfg(test)]
    pub(super) fn begin_awaiting_settings_check_for_test(
        &mut self,
        target: SettingsCheckTarget,
        generation: u64,
        now: Instant,
    ) -> SettingsCheckTicket {
        self.settings_checks.next_batch += 1;
        let batch = self.settings_checks.next_batch;
        let (tx, rx) = mpsc::channel();
        self.settings_checks.batches.insert(
            batch,
            Batch {
                deadline: now + SETTINGS_CHECK_TIMEOUT,
                locale: "en".to_string(),
                tx,
                slots: vec![Slot {
                    target,
                    state: SlotState::AwaitingStart { generation },
                }],
            },
        );
        SettingsCheckTicket { batch, rx }
    }
}

/// 응답을 결과로 읽는다. 두 `source`가 같은 해석을 쓴다.
fn answer_outcome(resp: PluginResponse) -> SettingsCheckOutcome {
    if let Some(error) = resp.error {
        return SettingsCheckOutcome::Failed { detail: error };
    }
    let result = resp.result.unwrap_or(serde_json::Value::Null);
    match SettingsCheckVerdict::from_result(&result) {
        Ok(SettingsCheckVerdict::Passed { items }) => SettingsCheckOutcome::Passed { items },
        Ok(SettingsCheckVerdict::Rejected { reason, items }) => {
            SettingsCheckOutcome::Rejected { reason, items }
        }
        Err(detail) => SettingsCheckOutcome::Failed { detail },
    }
}
