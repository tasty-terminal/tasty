//! 시작할 때 저장소를 읽지 못해 판정하지 못한 회차. 없는 것으로 보지 않고 handle 과 점유를 남긴다. 켜져 있는
//! 러너는 tick 마다 같은 판정을 다시 하고, 러너가 없으면 다음 시작이 한다.

use std::collections::HashSet;

use tasty_agent::TaskId;

/// 판정하지 못한 회차. 러너 하나의 시작과 그 뒤의 재판정이 함께 쓴다.
#[derive(Default)]
pub(crate) struct Unread {
    runs: HashSet<TaskId>,
    /// handle 이나 task 의 목록을 읽지 못했다. 어느 회차가 남았는지 모른다.
    unlisted: bool,
    /// 하류 반영을 마무리하지 못했다.
    unsettled: bool,
    /// 앞 판정에서 남은 것. 이번 판정의 대상이고, 같은 경고를 다시 남기지 않는다.
    before: Option<Before>,
}

#[derive(Default)]
struct Before {
    runs: HashSet<TaskId>,
    unlisted: bool,
    unsettled: bool,
}

impl Unread {
    /// 남은 것이 있는가.
    pub(super) fn is_left(&self) -> bool {
        self.unlisted || self.unsettled || !self.runs.is_empty()
    }

    /// 남은 것을 이번 판정의 대상으로 옮긴다.
    pub(super) fn judge_again(&mut self) {
        self.before = Some(Before {
            runs: std::mem::take(&mut self.runs),
            unlisted: std::mem::take(&mut self.unlisted),
            unsettled: std::mem::take(&mut self.unsettled),
        });
    }

    /// 이번에 판정할 회차인가. 첫 판정은 모두 보고, 그 뒤에는 남은 것만 본다. 목록을 읽지 못했으면 러너가
    /// 지켜보지 않는 모든 회차를 본다. 이번 판정에서 이미 읽지 못한 회차는 다음으로 미룬다.
    pub(super) fn judges(&self, id: &TaskId, watched: &dyn Fn(&TaskId) -> bool) -> bool {
        let wanted = self
            .before
            .as_ref()
            .is_none_or(|before| before.unlisted || before.runs.contains(id));
        wanted && !self.runs.contains(id) && !watched(id)
    }

    /// 하류 반영을 이번에 마무리하는가.
    pub(super) fn settles(&self) -> bool {
        self.before.as_ref().is_none_or(|before| before.unsettled)
    }

    /// 회차를 읽거나 기록하지 못했다.
    pub(super) fn run(&mut self, ws: u32, id: &TaskId, error: &dyn std::fmt::Display) {
        let told = self.before.as_ref().is_some_and(|b| b.runs.contains(id));
        if self.runs.insert(id.clone()) && !told {
            tracing::warn!(%error, "agent runner ws{ws}: {id} was not judged; its handle and holdings stay until it can be");
        } else {
            tracing::debug!(%error, "agent runner ws{ws}: {id} still not judged");
        }
    }

    /// 목록을 읽지 못했다.
    pub(super) fn list(&mut self, ws: u32, what: &str, error: &dyn std::fmt::Display) {
        let told = self.before.as_ref().is_some_and(|b| b.unlisted);
        if !std::mem::replace(&mut self.unlisted, true) && !told {
            tracing::warn!(%error, "agent runner ws{ws}: {what} not listed; the runs left by the last runner are judged again later");
        } else {
            tracing::debug!(%error, "agent runner ws{ws}: {what} still not listed");
        }
        // 다시 읽게 되면 어느 회차를 이미 경고했는지 알 수 있게 남긴다.
        if let Some(before) = &self.before {
            self.runs.extend(before.runs.iter().cloned());
        }
    }

    /// 하류 반영을 마무리하지 못했다.
    pub(super) fn settlement(&mut self, ws: u32, error: &dyn std::fmt::Display) {
        self.unsettled = true;
        if self.before.as_ref().is_some_and(|b| b.unsettled) {
            tracing::debug!(%error, "agent runner ws{ws}: readiness still not resettled");
        } else {
            tracing::warn!(%error, "agent runner ws{ws}: readiness resettle failed; tried again later");
        }
    }
}
