//! 계획한 종료: 기록을 남기고, 이어서 한다는 표지가 없으면 네트워크로 맡은 workflow를 멈춘 뒤 지금의 종료로
//! 넘긴다. GUI와 headless가 함께 쓴다.
//!
//! 기록과 멈춤은 따로 띄운 스레드가 한다. 그동안 메인 루프는 평소처럼 돌고, 회차마다
//! [`PlannedShutdown::due`]를 봐 참이면 종료를 시작한다. 종료에 들어가면 요청을 모두 거절하므로, 멈추는 동안
//! 종료에 들어가 있으면 함께 돌던 다른 task가 그 거절을 실패로 읽을 수 있다.
//!
//! 멈춤은 [`STOP_WITHIN`]까지만 기다린다. 쓴 시간은 뒤따르는 종료의 시한에서 뺀다([`PlannedShutdown::left_of`]).

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tasty_network_runtime::{NetworkNodes, Refusal};
use tasty_workflow::Error;

use super::AppServices;
use super::workflows::entrusted::{End, Entrusted};

/// 맡은 workflow가 멈추기를 기다리는 상한. 종료 시한(5초)에서 러너와 엔진이 끝날 시간을 남긴다.
const STOP_WITHIN: Duration = Duration::from_secs(4);
const LOOK_EVERY: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Default)]
enum Stage {
    #[default]
    None,
    Recording,
    /// 기록을 남겼다. 이제 끄는 것은 정해졌다.
    Stopping {
        since: Instant,
    },
    Due {
        spent: Duration,
    },
}

/// 계획한 종료의 진행. 복제본은 같은 진행을 본다.
#[derive(Clone, Default)]
pub(crate) struct PlannedShutdown(Arc<Mutex<Stage>>);

impl PlannedShutdown {
    fn with<T>(&self, body: impl FnOnce(&mut Stage) -> T) -> T {
        body(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// 이미 시작했으면 거짓이다.
    fn begin(&self) -> bool {
        self.with(|stage| {
            let first = matches!(stage, Stage::None);
            if first {
                *stage = Stage::Recording;
            }
            first
        })
    }

    fn set(&self, next: Stage) {
        self.with(|stage| *stage = next);
    }

    /// 계획한 종료를 시작했고 아직 끝나지 않았다.
    #[cfg(feature = "gui")]
    pub(crate) fn under_way(&self) -> bool {
        self.with(|stage| !matches!(stage, Stage::None))
    }

    /// 지금의 종료를 시작할 때가 됐다. 종료 명령의 답은 그 전에 나와 있다.
    pub(crate) fn due(&self) -> bool {
        self.with(|stage| matches!(stage, Stage::Due { .. }))
    }

    /// 종료 시한 `limit`에서 멈추는 데 쓴 시간을 뺀 것. 계획한 종료가 아니면 그대로다.
    pub(crate) fn left_of(&self, limit: Duration) -> Duration {
        let spent = self.with(|stage| match stage {
            Stage::None | Stage::Recording => Duration::ZERO,
            Stage::Stopping { since } => since.elapsed(),
            Stage::Due { spent } => *spent,
        });
        limit.saturating_sub(spent)
    }
}

/// 스레드가 어떻게 끝나든 진행을 마무리한다. 기록을 남겼으면 끄고, 남기지 못했으면 다시 시작할 수 있게 한다.
struct Progress {
    planned: PlannedShutdown,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Drop for Progress {
    fn drop(&mut self) {
        self.planned.with(|stage| {
            *stage = match *stage {
                Stage::Stopping { since } => Stage::Due {
                    spent: since.elapsed(),
                },
                Stage::Recording => Stage::None,
                other => other,
            };
        });
        (self.wake)();
    }
}

/// 기록을 남긴 종료.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Recorded {
    /// 기록에 저장된 표지. 앞 종료의 표지 없는 기록이 남아 있으면 명령에 준 것과 다르다.
    pub(crate) resume: bool,
    /// 끄기 전에 멈출 workflow의 수.
    pub(crate) stopping: usize,
}

type Outcome = Result<Recorded, Refusal>;

impl AppServices {
    /// 계획한 종료를 시작한다. 기다리지 않는다. 받는 쪽에는 기록한 결과가 오고, 오류면 끄지 않는다. 이미 끄는
    /// 중이면 거절한다. `resume`은 다시 켜진 뒤 맡은 일을 이어서 한다는 표지다.
    pub(crate) fn plan_shutdown(&self, resume: bool) -> Result<Receiver<Outcome>, Refusal> {
        if !self.planned_shutdown.begin() {
            return Err(Refusal {
                reason: "shutting_down",
                message: "this Tasty is already shutting down".into(),
            });
        }
        let progress = Progress {
            planned: self.planned_shutdown.clone(),
            wake: self.reply_wake(),
        };
        let network = self.network.clone();
        let runs = Entrusted::new(self.workflows.clone());
        let (done, recorded) = channel();
        std::thread::Builder::new()
            .name("planned-shutdown".into())
            .spawn(move || {
                run(&network, runs, resume, &progress, |outcome| {
                    if done.send(outcome).is_err() {
                        tracing::debug!("the caller of the shutdown left before the reply");
                    }
                });
            })
            // 띄우지 못하면 `progress`가 버려지며 진행을 되돌린다.
            .map_err(|error| Refusal {
                reason: "shutdown_unsaved",
                message: format!("the thread that shuts this Tasty down did not start: {error}"),
            })?;
        Ok(recorded)
    }
}

fn run(
    network: &NetworkNodes,
    runs: Entrusted,
    resume: bool,
    progress: &Progress,
    answer: impl FnOnce(Outcome),
) {
    let record = match network.record_shutdown(resume) {
        Ok(record) => record,
        Err(refusal) => {
            // 답을 받은 쪽이 바로 다시 명령할 수 있게 먼저 되돌린다.
            progress.planned.set(Stage::None);
            answer(Err(refusal));
            return;
        }
    };
    progress.planned.set(Stage::Stopping {
        since: Instant::now(),
    });
    let keys = record.to_stop();
    answer(Ok(Recorded {
        resume: record.resume,
        stopping: keys.len(),
    }));
    (progress.wake)();
    if !keys.is_empty() {
        stop_within(runs, keys, STOP_WITHIN);
    }
}

/// 맡은 workflow를 멈추고 `limit`까지 기다린다. 다 멈췄으면 참이다. 엔진이나 저장소가 답하지 않아도 `limit`에는
/// 돌아온다. 남은 것은 기록에 있으므로 다시 켜졌을 때 마저 멈춘다.
fn stop_within(runs: Entrusted, keys: Vec<String>, limit: Duration) -> bool {
    let (count, deadline) = (keys.len(), Instant::now() + limit);
    let (done, ended) = channel();
    let spawned = std::thread::Builder::new()
        .name("planned-shutdown-stop".into())
        .spawn(move || {
            let all = stop(&runs, keys, deadline);
            // 기다리는 쪽이 기한에 먼저 떠났으면 받을 곳이 없다.
            let _left = done.send(all).is_err();
        });
    let stopped = match spawned {
        Ok(_) => ended.recv_timeout(limit).unwrap_or(false),
        Err(error) => {
            tracing::warn!(%error, "the thread that stops the network workflows did not start");
            false
        }
    };
    if stopped {
        tracing::info!(count, "the network workflows of this machine stopped");
    } else {
        tracing::warn!(
            count,
            "the network workflows of this machine did not all stop before the shutdown"
        );
    }
    stopped
}

/// 그 키들의 실행을 취소하고 정리가 끝나기를 `deadline`까지 기다린다. 다 멈췄으면 참이다.
fn stop(runs: &Entrusted, mut keys: Vec<String>, deadline: Instant) -> bool {
    loop {
        keys.retain(
            |key| match runs.cancel(key).and_then(|()| runs.end_of(key)) {
                Ok(End::Open) => true,
                Ok(End::Settled) => false,
                // 읽지 못하는 기록과 결과를 모르는 실행은 다시 봐도 같다. 기다리지 않는다.
                Ok(End::Unknown) => {
                    tracing::warn!(%key, "whether a network workflow ended is not known");
                    false
                }
                Err(Error::Unreadable(why)) => {
                    tracing::warn!(%key, %why, "a network workflow is unreadable");
                    false
                }
                Err(error) => {
                    tracing::debug!(%key, %error, "the workflow is not stopped yet");
                    true
                }
            },
        );
        if keys.is_empty() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tasty_utils::time::sleep(LOOK_EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_spent_on_stopping_comes_out_of_the_shutdown_limit() {
        let planned = PlannedShutdown::default();
        let limit = Duration::from_secs(5);
        assert_eq!(planned.left_of(limit), limit);
        assert!(planned.begin() && !planned.begin());
        assert_eq!(planned.left_of(limit), limit);
        assert!(!planned.due());
        for (spent, left) in [(4, 1), (9, 0)] {
            planned.set(Stage::Due {
                spent: Duration::from_secs(spent),
            });
            assert!(planned.due());
            assert_eq!(planned.left_of(limit), Duration::from_secs(left));
        }
    }

    /// 스레드가 도중에 끝나도 기록을 남겼으면 끄고, 남기지 못했으면 다시 명령할 수 있다.
    #[test]
    fn an_interrupted_shutdown_goes_on_only_when_it_was_recorded() {
        let planned = PlannedShutdown::default();
        let leave = |planned: &PlannedShutdown| {
            drop(Progress {
                planned: planned.clone(),
                wake: Arc::new(|| {}),
            });
        };
        assert!(planned.begin());
        leave(&planned);
        assert!(!planned.due());
        assert!(planned.begin());
        planned.set(Stage::Stopping {
            since: Instant::now(),
        });
        leave(&planned);
        assert!(planned.due());
        assert!(!planned.begin());
    }
}
