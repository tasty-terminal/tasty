//! Asks the file system a short question from a main loop thread without waiting out a stalled mount.
//!
//! A healthy disk answers within microseconds, so the caller waits briefly and normally gets the
//! answer in the same frame. A mount that stopped answering costs one short wait; the question stays
//! on its worker and the caller goes on without an answer. Other threads ask directly.
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::time::Duration;

const WAIT: Duration = Duration::from_millis(30);
/// The wait while an earlier question is still unanswered.
const WAIT_WHILE_STALLED: Duration = Duration::from_millis(5);
/// Questions that may stay unanswered at once. Further ones get no answer until one returns.
const WORKERS: usize = 4;

type Job = Box<dyn FnOnce() + Send>;

struct Worker {
    jobs: SyncSender<Job>,
    /// Receives once when the job ends, and disconnects if it panicked.
    done: Receiver<()>,
    stalled_on: Option<PathBuf>,
}

thread_local! {
    static WORKERS_OF_THIS_LOOP: RefCell<Vec<Worker>> = const { RefCell::new(Vec::new()) };
}

/// `work(path)`, or `None` if it did not answer in time. Decide what an unknown answer means at the
/// call: usually go on as if the path were usable and let the worker that opens it report the error.
pub fn ask<T: Send + 'static>(
    path: &Path,
    work: impl FnOnce(&Path) -> T + Send + 'static,
) -> Option<T> {
    if !crate::loop_thread::is_marked() {
        return Some(work(path));
    }
    WORKERS_OF_THIS_LOOP.with_borrow_mut(|workers| ask_with(workers, path, work))
}

/// Whether `path` is a folder. `None` as in [`ask`].
pub fn is_dir(path: &Path) -> Option<bool> {
    ask(path, Path::is_dir)
}

/// Whether something exists at `path`, following links. `None` as in [`ask`].
pub fn exists(path: &Path) -> Option<bool> {
    ask(path, Path::exists)
}

fn ask_with<T: Send + 'static>(
    workers: &mut Vec<Worker>,
    path: &Path,
    work: impl FnOnce(&Path) -> T + Send + 'static,
) -> Option<T> {
    workers.retain_mut(|worker| {
        if worker.stalled_on.is_none() {
            return true;
        }
        match worker.done.try_recv() {
            Ok(()) => {
                worker.stalled_on = None;
                true
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        }
    });
    // Asking the same path again would only stall another worker.
    if workers
        .iter()
        .any(|worker| worker.stalled_on.as_deref() == Some(path))
    {
        return None;
    }
    let wait = if workers.iter().any(|worker| worker.stalled_on.is_some()) {
        WAIT_WHILE_STALLED
    } else {
        WAIT
    };
    let idle = match workers.iter().position(|it| it.stalled_on.is_none()) {
        Some(idle) => idle,
        None if workers.len() < WORKERS => {
            workers.push(start()?);
            workers.len() - 1
        }
        None => return None,
    };
    let (sender, answer) = sync_channel(1);
    let asked = path.to_owned();
    let job: Job = Box::new(move || {
        // The caller may have stopped waiting.
        sender.send(work(&asked)).ok();
    });
    let worker = &mut workers[idle];
    if worker.jobs.send(job).is_err() {
        workers.remove(idle);
        return None;
    }
    let answer = answer.recv_timeout(wait).ok();
    if answer.is_none() || worker.done.recv_timeout(wait).is_err() {
        worker.stalled_on = Some(path.to_owned());
    }
    answer
}

fn start() -> Option<Worker> {
    let (jobs, queue) = sync_channel::<Job>(1);
    let (finished, done) = sync_channel(1);
    std::thread::Builder::new()
        .name("path-probe".into())
        .spawn(move || {
            while let Ok(job) = queue.recv() {
                job();
                if finished.send(()).is_err() {
                    break;
                }
            }
        })
        .inspect_err(|error| tracing::warn!(%error, "path probe worker could not start"))
        .ok()?;
    Some(Worker {
        jobs,
        done,
        stalled_on: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Instant;

    fn until<T>(mut ready: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(value) = ready() {
                return value;
            }
            assert!(Instant::now() < deadline, "no answer");
        }
    }

    #[test]
    fn a_thread_that_may_wait_gets_every_answer() {
        assert_eq!(
            ask(Path::new("slow"), |_| {
                crate::time::sleep(WAIT * 2);
                1
            }),
            Some(1)
        );
    }

    #[test]
    fn a_stalled_path_is_not_asked_again_and_others_still_answer() {
        let mut workers = Vec::new();
        let (release, held) = channel::<()>();
        let stalled = Path::new("stalled");
        assert_eq!(
            ask_with(&mut workers, stalled, move |_| held.recv().is_ok()),
            None
        );
        assert_eq!(
            ask_with(&mut workers, stalled, |_| panic!("asked again")),
            None::<bool>
        );
        let other = until(|| ask_with(&mut workers, Path::new("other"), |_| 7));
        assert_eq!(other, 7);

        release.send(()).unwrap();
        assert!(until(|| ask_with(&mut workers, stalled, |_| true)));
    }

    #[test]
    fn no_question_waits_once_every_worker_is_stalled() {
        let mut workers = Vec::new();
        let mut held = Vec::new();
        for i in 0..WORKERS {
            let (release, wait) = channel::<()>();
            held.push(release);
            let path = PathBuf::from(format!("stalled-{i}"));
            assert_eq!(
                ask_with(&mut workers, &path, move |_| wait.recv().is_ok()),
                None
            );
        }
        assert_eq!(workers.len(), WORKERS);
        assert_eq!(
            ask_with(&mut workers, Path::new("other"), |_| panic!("no worker")),
            None::<bool>
        );
        drop(held);
        assert!(until(|| ask_with(&mut workers, Path::new("other"), |_| {
            true
        })));
    }

    #[test]
    fn a_panicking_question_gives_no_answer_and_loses_only_its_worker() {
        let mut workers = Vec::new();
        let path = Path::new("panics");
        assert_eq!(
            ask_with(&mut workers, path, |_| -> bool { panic!("expected") }),
            None
        );
        assert!(until(|| ask_with(&mut workers, path, |_| true)));
    }
}
