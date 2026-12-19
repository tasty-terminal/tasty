//! 실행 회차 안에서 실제로 실행 상태였던 구간. 대기 이유가 바뀌어도 중복해서 세지 않는다.
use super::{Task, TaskCommand, TaskState};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    queued_at: u64,
    active_since: Option<u64>,
    intervals: Vec<(u64, u64)>,
    // 오래된 구간은 합만 남겨 task 레코드 크기를 제한한다.
    folded_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Timing {
    pub elapsed_ms: u64,
    pub waiting_ms: u64,
    pub executing_ms: u64,
    pub unmeasured_ms: u64,
}

#[derive(Clone, Debug)]
pub struct Activity {
    pub phase: &'static str,
    start: u64,
    end: Option<u64>,
    running: Option<u64>,
    executed: u64,
    unknown_from: Option<u64>,
}

impl Activity {
    pub fn is_executing(&self) -> bool {
        matches!(self.phase, "executing" | "postprocessing")
    }

    pub fn timing(&self, now: u64) -> Timing {
        let end = self.end.unwrap_or(now);
        let elapsed_ms = end.saturating_sub(self.start);
        let executing_ms = self
            .executed
            .saturating_add(self.running.map_or(0, |at| end.saturating_sub(at)))
            .min(elapsed_ms);
        let unmeasured_ms = self
            .unknown_from
            .map_or(0, |at| end.saturating_sub(at))
            .min(elapsed_ms - executing_ms);
        Timing {
            elapsed_ms,
            executing_ms,
            unmeasured_ms,
            waiting_ms: elapsed_ms - executing_ms - unmeasured_ms,
        }
    }
}

impl Clock {
    pub(super) fn new(queued_at: u64) -> Self {
        Self {
            queued_at,
            ..Self::default()
        }
    }
    pub(super) fn queued_at(&self) -> u64 {
        self.queued_at
    }
    fn change(&mut self, active: bool, now: u64) {
        match (self.active_since, active) {
            (None, true) => self.active_since = Some(now),
            (Some(start), false) => {
                self.active_since = None;
                if now > start {
                    if self.intervals.len() >= 64 {
                        let (a, b) = self.intervals.remove(0);
                        self.folded_ms = self.folded_ms.saturating_add(b.saturating_sub(a));
                    }
                    self.intervals.push((start, now));
                }
            }
            _ => {}
        }
    }
}

/// 실행기 내부 결과 봉투의 시각. 사용자 출력·후처리 입력으로 투영하기 전에 꺼낸다.
pub const RUN_SPAN: &str = "__tasty_run_span";

impl Task {
    pub(super) fn record_process(&mut self, completion: &mut super::Completion, now: u64) {
        let Some(a) = self.attempt.as_mut() else {
            return;
        };
        let Some(clock) = a.clock.as_mut() else {
            return;
        };
        if let Some(report) = completion.postprocess.as_ref() {
            let current = a.postprocess.as_ref().map(|p| &p.phase);
            if let Some(end) = report.finished_at
                && matches!(current,Some(super::postprocess::PostprocessPhase::Started{run,..}) if *run==report.run)
            {
                clock.change(false, end.min(now));
            }
            return;
        }
        if !matches!(self.command, TaskCommand::Run { .. }) {
            return;
        }
        if let Some(v) = completion
            .result
            .output
            .as_mut()
            .and_then(|v| v.as_object_mut())
            .and_then(|m| m.remove(RUN_SPAN))
            && let Ok((start, end)) = serde_json::from_value::<(u64, u64)>(v)
            && a.postprocess.is_none()
        {
            clock.change(false, end.min(now));
            for (l, r) in &mut clock.intervals {
                *l = (*l).max(start);
                *r = (*r).min(end);
            }
            clock.intervals.retain(|(l, r)| r > l);
        }
    }

    pub fn activity_phase(&self) -> &'static str {
        if self.state != TaskState::Running {
            return self.state.name();
        }
        if self
            .attempt
            .as_ref()
            .and_then(|a| a.postprocess.as_ref())
            .is_some_and(|p| {
                matches!(
                    p.phase,
                    super::postprocess::PostprocessPhase::Pending { run: 1, .. }
                )
            })
        {
            return "postprocess_wait";
        }
        if let Some(p) = self.phase().filter(|p| *p != "executing") {
            return p;
        }
        match &self.command {
            TaskCommand::WaitBarrier { .. } => "barrier_wait",
            TaskCommand::HumanInput { .. } => "awaiting_input",
            TaskCommand::Custom { ipc_method, .. }
                if ipc_method == super::workflow::call::METHOD =>
            {
                "child_wait"
            }
            _ => "executing",
        }
    }

    pub(super) fn checkpoint(&mut self, now: u64) {
        let active = matches!(self.activity_phase(), "executing" | "postprocessing");
        if let Some(clock) = self.attempt.as_mut().and_then(|a| a.clock.as_mut()) {
            clock.change(active, now);
        }
    }

    pub fn activity(&self) -> Activity {
        let phase = self.activity_phase();
        let mut a = Activity {
            phase,
            start: self.created_at,
            end: self.finished_at,
            running: None,
            executed: 0,
            unknown_from: None,
        };
        if let Some(c) = self.attempt.as_ref().and_then(|a| a.clock.as_ref()) {
            a.start = c.queued_at;
            a.running = c.active_since;
            a.executed = c.intervals.iter().fold(c.folded_ms, |sum, (l, r)| {
                sum.saturating_add(r.saturating_sub(*l))
            });
        } else if self.is_typed() {
            a.unknown_from = self.started_at;
        } else if !matches!(self.command, TaskCommand::WaitBarrier { .. }) {
            if matches!(self.state, TaskState::Unknown { .. }) {
                a.unknown_from = self.started_at;
            } else {
                a.running = self.started_at;
            }
        }
        a
    }
}

/// 겹친 실행은 한 번만 센다. 실행 중인 task 가 하나라도 있으면 그 구간은 실행이다.
pub(crate) fn wall<'a>(tasks: impl Iterator<Item = &'a Task>, start: u64, end: u64) -> Timing {
    let mut active = Vec::new();
    let mut unknown = Vec::new();
    for task in tasks {
        let a = task.activity();
        let until = a.end.unwrap_or(end).min(end);
        if let Some(at) = a.running {
            active.push((at, until))
        }
        if let Some(at) = a.unknown_from {
            unknown.push((at, until))
        }
        if let Some(clock) = task.attempt.as_ref().and_then(|a| a.clock.as_ref()) {
            active.extend_from_slice(&clock.intervals);
            if clock.folded_ms > 0 {
                unknown.push((a.start, clock.intervals.first().map_or(until, |x| x.0)));
            }
            if clock.queued_at > task.created_at {
                unknown.push((task.created_at, clock.queued_at));
            }
        }
    }
    let elapsed_ms = end.saturating_sub(start);
    let executing_ms = union(&mut active, start, end);
    active.extend(unknown);
    let measured_or_unknown = union(&mut active, start, end);
    Timing {
        elapsed_ms,
        executing_ms,
        waiting_ms: elapsed_ms - measured_or_unknown,
        unmeasured_ms: measured_or_unknown - executing_ms,
    }
}

fn union(spans: &mut [(u64, u64)], start: u64, end: u64) -> u64 {
    spans.sort_unstable();
    let mut cursor = start;
    let mut total = 0;
    for &(left, right) in spans.iter() {
        total += right.min(end).saturating_sub(cursor.max(left));
        cursor = cursor.max(right);
    }
    total
}
#[cfg(test)]
mod tests {
    #[test]
    fn parallel_activity_counts_once() {
        assert_eq!(
            super::union(&mut [(20, 40), (5, 25), (30, 33), (45, 80)], 10, 50),
            35
        );
    }
}
