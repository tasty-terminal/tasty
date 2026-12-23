//! Retired observer workers stay owned until an actual nonblocking join or router destruction.
use super::*;
use std::sync::{Mutex, MutexGuard};

/// Retired-worker observations, not a promise that every accepted record reached durable storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShutdownProgress {
    pub pending: usize,
    pub joined: usize,
    pub panicked: usize,
    pub failed: usize,
    pub dropped: u64,
    pub submit_rejected: u64,
    pub store_failed: u64,
}

impl ShutdownProgress {
    pub fn merge(&mut self, other: Self) {
        self.pending += other.pending;
        self.joined += other.joined;
        self.panicked += other.panicked;
        self.failed += other.failed;
        self.dropped += other.dropped;
        self.submit_rejected += other.submit_rejected;
        self.store_failed += other.store_failed;
    }

    /// Records worker completion independently of the process exit code.
    pub fn record_outcome(self, elapsed: std::time::Duration) {
        let ms = elapsed.as_secs_f64() * 1000.0;
        if self.clean() {
            tracing::info!(target: "tasty::shutdown", ms, progress = ?self,
                clean = true, "S3b observer_sink_shutdown");
        } else {
            tracing::warn!(target: "tasty::shutdown", ms, progress = ?self,
                clean = false, "S3b observer_sink_shutdown");
        }
    }

    pub fn clean(&self) -> bool {
        self.pending == 0
            && self.panicked == 0
            && self.failed == 0
            && self.dropped == 0
            && self.submit_rejected == 0
            && self.store_failed == 0
    }
}

struct RetiredSink {
    id: ObserverId,
    join: JoinHandle<()>,
    tally: Arc<SinkTally>,
    dropped: u64,
}

/// 해제한 observer의 worker와 회수 결과의 누계.
#[derive(Default)]
pub(super) struct RetiredSinks {
    pending: Vec<RetiredSink>,
    progress: ShutdownProgress,
}

impl RetiredSinks {
    pub(super) fn add(
        &mut self,
        id: ObserverId,
        join: JoinHandle<()>,
        tally: Arc<SinkTally>,
        dropped: u64,
    ) {
        self.pending.push(RetiredSink {
            id,
            join,
            tally,
            dropped,
        });
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.pending.len()
    }

    /// 끝난 worker만 회수한다. 기다리지 않는다.
    pub(super) fn reap(&mut self) -> ShutdownProgress {
        let progress = &mut self.progress;
        for retired in std::mem::take(&mut self.pending) {
            if !retired.join.is_finished() {
                self.pending.push(retired);
                continue;
            }
            if let Err(error) = retired.join.join() {
                progress.panicked += 1;
                tracing::warn!(
                    observer = retired.id,
                    ?error,
                    "observer sink worker panicked"
                );
            }
            progress.joined += 1;
            progress.failed += usize::from(retired.tally.worker_failed.load(Ordering::Acquire));
            progress.dropped += retired.dropped;
            progress.submit_rejected += retired.tally.submit_rejected.load(Ordering::Relaxed);
            progress.store_failed += retired.tally.store_failed.load(Ordering::Relaxed);
        }
        ShutdownProgress {
            pending: self.pending.len(),
            ..self.progress
        }
    }

    fn fence_submissions(&self) {
        for retired in &self.pending {
            retired.tally.close_submissions();
        }
    }
}

/// 앱이 계속 도는 동안 engine과 함께 router가 사라졌을 때 아직 끝나지 않은 worker를 맡는 곳. 앱이 하나를
/// 들고 종료 때 router의 worker와 함께 거둔다.
#[derive(Clone, Default)]
pub struct ClosedSinks(Arc<Mutex<RetiredSinks>>);

impl ClosedSinks {
    fn sinks(&self) -> MutexGuard<'_, RetiredSinks> {
        // 이 잠금 안에서는 목록만 옮기고 끝난 worker만 회수한다.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn poll_shutdown(&self) -> ShutdownProgress {
        self.sinks().reap()
    }

    pub fn fence_submissions(&self) {
        self.sinks().fence_submissions();
    }
}

impl ObserverRouter {
    /// Disconnect every producer, including wildcard observers. Never waits for a sink.
    pub fn begin_shutdown(&mut self) {
        self.shutdown_requested = true;
        for (id, entry) in std::mem::take(&mut self.observers) {
            self.retire(id, entry);
        }
        self.line_buffers.clear();
    }

    /// Join only handles that are already finished; pending handles remain in this router.
    pub fn poll_shutdown(&mut self) -> ShutdownProgress {
        self.begin_shutdown();
        self.retired.reap()
    }

    /// Stop new memory-writer submissions before an unjoined sink's owner proceeds to drain.
    /// Accepted writer requests remain owned by that writer; pending sink handles stay here.
    pub fn fence_submissions(&self) {
        self.retired.fence_submissions();
    }

    pub(super) fn retire(&mut self, id: ObserverId, entry: ObserverEntry) {
        // 줄 채널이 끊기면 worker가 남은 줄을 처리하고 끝난다.
        drop(entry.lines);
        self.closed = Some(entry.closed);
        self.retired.add(id, entry.join, entry.tally, entry.dropped);
    }

    /// 시험이 해제한 worker가 모두 끝날 때까지 기다린다.
    #[cfg(test)]
    pub(super) fn join_retired(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || self.retired.reap().pending == 0),
            "observer workers did not finish"
        );
    }
}

impl Drop for ObserverRouter {
    fn drop(&mut self) {
        let closed_with_app = self.shutdown_requested;
        let progress = self.poll_shutdown();
        if !closed_with_app {
            // The app keeps running. Hand unfinished workers over so that accepted output is still
            // stored and app shutdown still collects them; the main loop never waits here.
            if let Some(closed) = &self.closed {
                let mut sinks = closed.sinks();
                sinks.reap();
                sinks.pending.append(&mut self.retired.pending);
            }
            return;
        }
        self.fence_submissions();
        if !progress.clean() {
            tracing::warn!(
                ?progress,
                "observer router dropped without clean sink completion; pending handles were not joined and process exit may discard accepted output"
            );
        }
        // Dropping an unfinished JoinHandle detaches it. Do not turn an expired shutdown
        // deadline into an unbounded wait here or report those workers as joined.
    }
}
