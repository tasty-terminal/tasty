//! 다운로드의 디스크 일을 전담 스레드 하나에서 접수 순서대로 실행한다. 메인 루프는 결과만 거둔다.
//!
//! 파일 핸들과 실행별 폴더는 이 스레드가 가진다. 폴더 지우기도 같은 줄로 들어가므로 앞서 접수한 쓰기가
//! 끝난 뒤에 지운다.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::SystemTime;

use tasty_utils::local_path::LocalPathExt as _;

use super::RUN_KEEP;

/// 결과가 나올 때마다 메인 루프를 깨우는 함수.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub(super) enum Work {
    /// 실행별 폴더를 만들고 원래 이름의 파일을 새로 만든다.
    Create { id: u64, file_name: String },
    /// 이어 쓴다. `last`면 디스크에 내린 뒤 파일을 닫는다.
    Write { id: u64, bytes: Vec<u8>, last: bool },
    /// 끝내지 못한 다운로드의 파일을 닫고 폴더를 지운다. 다 쓴 뒤라도 [`Work::Keep`] 전이면 지운다.
    Discard { id: u64 },
    /// 다 받은 파일을 넘겼다. 더 지우지 않는다.
    Keep { id: u64 },
    /// 다른 다운로드가 쓰는 폴더는 남기고 [`RUN_KEEP`]보다 오래된 실행별 폴더를 지운다.
    Sweep { now: SystemTime },
    #[cfg(any(test, feature = "test-support"))]
    Hold {
        started: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    },
    #[cfg(any(test, feature = "test-support"))]
    Settle(mpsc::Sender<()>),
}

/// 끝난 `Create`·`Write`의 결과. 마지막 쓰기면 다 받은 파일의 경로를 싣는다.
pub(super) struct Done {
    pub(super) id: u64,
    pub(super) result: std::io::Result<Option<PathBuf>>,
}

/// 깨우는 함수는 단순 값이라 다른 스레드가 패닉해도 그대로 쓴다. 처음 한 번만 보고한다.
static POISON_REPORTED: AtomicBool = AtomicBool::new(false);

fn lock_wake(wake: &Mutex<Wake>) -> MutexGuard<'_, Wake> {
    tasty_utils::poison::recover_mutex(wake.lock(), "download writer wake", &POISON_REPORTED)
}

pub(super) struct Disk {
    root: PathBuf,
    /// 도는 스레드도 바뀐 함수를 쓰도록 함께 가진다.
    wake: Arc<Mutex<Wake>>,
    queue: Option<mpsc::Sender<Work>>,
    results_tx: mpsc::Sender<Done>,
    results_rx: mpsc::Receiver<Done>,
}

impl Disk {
    pub(super) fn new(root: PathBuf, wake: Wake) -> Self {
        let (results_tx, results_rx) = mpsc::channel();
        Self {
            root,
            wake: Arc::new(Mutex::new(wake)),
            queue: None,
            results_tx,
            results_rx,
        }
    }

    pub(super) fn set_wake(&mut self, wake: Wake) {
        *lock_wake(&self.wake) = wake;
    }

    /// 접수했으면 true다. 스레드를 띄우지 못했으면 false다.
    pub(super) fn submit(&mut self, work: Work) -> bool {
        if self.queue.is_none() {
            let (queue, jobs) = mpsc::channel();
            let mut worker = Worker {
                root: self.root.clone(),
                runs: HashMap::new(),
            };
            let (results, wake) = (self.results_tx.clone(), self.wake.clone());
            let spawned = std::thread::Builder::new()
                .name("download-write".into())
                .spawn(move || {
                    for work in jobs {
                        if let Some(done) = worker.run(work) {
                            if results.send(done).is_err() {
                                return;
                            }
                            let wake = lock_wake(&wake).clone();
                            wake();
                        }
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "download writer did not start");
                return false;
            }
            self.queue = Some(queue);
        }
        let sent = self
            .queue
            .as_ref()
            .is_some_and(|queue| queue.send(work).is_ok());
        if !sent {
            self.queue = None;
        }
        sent
    }

    pub(super) fn take_results(&mut self) -> Vec<Done> {
        self.results_rx.try_iter().collect()
    }
}

struct Run {
    dir: PathBuf,
    file: Option<(std::fs::File, PathBuf)>,
}

struct Worker {
    root: PathBuf,
    runs: HashMap<u64, Run>,
}

impl Worker {
    fn run(&mut self, work: Work) -> Option<Done> {
        match work {
            Work::Create { id, file_name } => Some(Done {
                id,
                result: self.create(id, &file_name).map(|()| None),
            }),
            Work::Write { id, bytes, last } => Some(Done {
                id,
                result: self.write(id, &bytes, last),
            }),
            Work::Discard { id } => {
                self.discard(id);
                None
            }
            Work::Keep { id } => {
                self.runs.remove(&id);
                None
            }
            Work::Sweep { now } => {
                self.sweep(now);
                None
            }
            #[cfg(any(test, feature = "test-support"))]
            Work::Hold { started, release } => {
                started.send(()).expect("the test waits for the hold");
                assert!(release.recv().is_err(), "a hold ends by dropping it");
                None
            }
            #[cfg(any(test, feature = "test-support"))]
            Work::Settle(done) => {
                done.send(()).expect("the test waits for the writer");
                None
            }
        }
    }

    fn create(&mut self, id: u64, file_name: &str) -> std::io::Result<()> {
        let stamp = tasty_utils::time::duration_since(
            tasty_utils::time::now_system(),
            std::time::UNIX_EPOCH,
        )
        .map_or(0, |t| t.as_millis());
        let dir = self
            .root
            .join_local(format!("{stamp}-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let run = self.runs.entry(id).or_insert(Run {
            dir: dir.clone(),
            file: None,
        });
        let path = dir.join_local(file_name);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        run.file = Some((file, path));
        Ok(())
    }

    fn write(&mut self, id: u64, bytes: &[u8], last: bool) -> std::io::Result<Option<PathBuf>> {
        let gone = || std::io::Error::other("the download has no open file");
        let run = self.runs.get_mut(&id).ok_or_else(gone)?;
        let (file, _) = run.file.as_mut().ok_or_else(gone)?;
        file.write_all(bytes)?;
        if !last {
            return Ok(None);
        }
        file.sync_all()?;
        // 파일은 닫고 폴더는 기억한다. 메인 루프가 완료를 거두기 전에 취소되면 지워야 한다.
        let done = run.file.take().map(|(_, path)| path);
        Ok(done)
    }

    fn discard(&mut self, id: u64) {
        let Some(run) = self.runs.remove(&id) else {
            return;
        };
        drop(run.file);
        remove_run(&run.dir, "failed");
    }

    fn sweep(&self, now: SystemTime) {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| {
                tasty_utils::time::duration_since(now, at).is_ok_and(|age| age > RUN_KEEP)
            });
            if old && !self.runs.values().any(|run| run.dir == path) {
                remove_run(&path, "old");
            }
        }
    }
}

fn remove_run(dir: &Path, what: &'static str) {
    if let Err(error) = std::fs::remove_dir_all(dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(dir = %dir.display(), what, "could not remove a download folder: {error}");
    }
}

#[cfg(test)]
#[test]
fn a_sweep_removes_run_folders_older_than_a_day() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join_local("old-run");
    let fresh = root.path().join_local("fresh-run");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&fresh).unwrap();
    let worker = Worker {
        root: root.path().to_path_buf(),
        runs: HashMap::new(),
    };
    worker.sweep(tasty_utils::time::now_system() + RUN_KEEP + std::time::Duration::from_secs(60));
    assert!(!old.exists());
    assert!(!fresh.exists(), "both are older than a day at that time");
    std::fs::create_dir_all(&fresh).unwrap();
    worker.sweep(tasty_utils::time::now_system());
    assert!(fresh.exists());
}
