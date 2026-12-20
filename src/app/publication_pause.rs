//! Records one observation pause, so a pause that lost input or ran long leaves a single log line.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// A pause this long is reported even when the queue kept every input.
const LONG_PAUSE: Duration = Duration::from_millis(250);

type Counts = BTreeMap<&'static str, usize>;

#[derive(Default)]
pub(crate) struct PauseLog {
    current: Option<Pause>,
}

struct Pause {
    started: Instant,
    seen: Instant,
    stage: &'static str,
    stages: BTreeMap<&'static str, Duration>,
    longest_gap: Duration,
    rejected: Counts,
    /// What filled the queue when it first rejected an event.
    held: Counts,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PauseReport {
    total: Duration,
    /// The longest time the event loop did not look at the pause. Close to `total` means the main
    /// thread was busy; much shorter means it was waiting for the journal.
    longest_gap: Duration,
    stages: BTreeMap<&'static str, Duration>,
    rejected: Counts,
    held: Counts,
}

impl PauseLog {
    /// Charges the time since the last look to the stage seen then. `None` ends the pause.
    pub(crate) fn observe(
        &mut self,
        stage: Option<&'static str>,
        now: Instant,
    ) -> Option<PauseReport> {
        if let Some(pause) = &mut self.current {
            let gap = now.saturating_duration_since(pause.seen);
            *pause.stages.entry(pause.stage).or_default() += gap;
            pause.longest_gap = pause.longest_gap.max(gap);
            pause.seen = now;
        }
        let Some(stage) = stage else {
            return self.current.take().and_then(|pause| pause.report(now));
        };
        self.current
            .get_or_insert_with(|| Pause {
                started: now,
                seen: now,
                stage,
                stages: BTreeMap::new(),
                longest_gap: Duration::ZERO,
                rejected: Counts::new(),
                held: Counts::new(),
            })
            .stage = stage;
        None
    }

    pub(crate) fn reject(&mut self, kind: &'static str, held: impl Iterator<Item = &'static str>) {
        let Some(pause) = &mut self.current else {
            return;
        };
        if pause.rejected.is_empty() {
            for kind in held {
                *pause.held.entry(kind).or_default() += 1;
            }
        }
        *pause.rejected.entry(kind).or_default() += 1;
    }
}

impl Pause {
    fn report(self, now: Instant) -> Option<PauseReport> {
        let total = now.saturating_duration_since(self.started);
        (!self.rejected.is_empty() || total >= LONG_PAUSE).then_some(PauseReport {
            total,
            longest_gap: self.longest_gap,
            stages: self.stages,
            rejected: self.rejected,
            held: self.held,
        })
    }
}

impl PauseReport {
    pub(crate) fn log(&self) {
        tracing::warn!(
            total_ms = self.total.as_millis(),
            longest_gap_ms = self.longest_gap.as_millis(),
            stages = ?self.stages,
            rejected = ?self.rejected,
            held = ?self.held,
            "input waited for the structure journal"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{LONG_PAUSE, PauseLog};
    use std::time::{Duration, Instant};

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_short_pause_that_kept_every_input_is_not_reported() {
        let mut log = PauseLog::default();
        let start = Instant::now();
        assert_eq!(log.observe(None, start), None);
        assert_eq!(log.observe(Some("closing"), start), None);
        assert_eq!(log.observe(None, start + LONG_PAUSE - MS), None);
    }

    #[test]
    fn a_long_pause_is_reported_once_with_the_time_of_each_stage() {
        let mut log = PauseLog::default();
        let start = Instant::now();
        log.observe(Some("closing"), start);
        log.observe(Some("retirement claim"), start + LONG_PAUSE);
        let end = start + LONG_PAUSE + MS;
        let report = log.observe(None, end).expect("long pause");
        assert_eq!(report.total, LONG_PAUSE + MS);
        assert_eq!(report.longest_gap, LONG_PAUSE);
        assert_eq!(report.stages["closing"], LONG_PAUSE);
        assert_eq!(report.stages["retirement claim"], MS);
        assert_eq!(log.observe(None, end + LONG_PAUSE), None);
    }

    #[test]
    fn rejections_share_one_report_with_the_queue_that_caused_them() {
        let mut log = PauseLog::default();
        let start = Instant::now();
        log.observe(Some("closing"), start);
        log.reject("key", ["key", "key", "wheel"].into_iter());
        log.reject("key", ["wheel"].into_iter());
        let report = log.observe(None, start + MS).expect("lost input");
        assert_eq!(report.rejected["key"], 2);
        assert_eq!(report.held["key"], 2);
        assert_eq!(report.held["wheel"], 1);
    }
}
