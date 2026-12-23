//! PTY 출력을 줄 단위로 나눠 observer별 worker에 보낸다. 파싱과 저장은 worker가 한다.
//! 밀린 줄이 상한을 넘으면 새 줄을 버린다. 등록 정보는 저장하지 않는다.

mod line_feed;
mod memory_sink;
mod shutdown;
#[cfg(test)]
#[path = "output_observer/tests/shutdown_tests.rs"]
mod shutdown_tests;
#[cfg(test)]
#[path = "output_observer/tests/waiting_tests.rs"]
mod waiting_tests;

use tasty_utils::local_path::LocalPathExt as _;

pub use shutdown::ClosedSinks;
use shutdown::RetiredSinks;
#[cfg(any(feature = "gui", test))]
pub use shutdown::ShutdownProgress;

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tasty_output::{DEFAULT_PARSER_IDS, lookup};

use line_feed::{ItemSource, LineSender, OutputLine, Refused, line_feed};
use memory_sink::SinkTally;

pub type ObserverId = u64;

/// surface_id가 None이면 모든 surface를 구독한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserverSpec {
    pub surface_id: Option<u32>,
    /// 비어 있으면 기본 파서 목록을 사용한다.
    pub parsers: Vec<String>,
    /// None이면 종류로 거르지 않는다.
    pub kinds: Option<Vec<String>>,
    pub sink: SinkSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SinkSpec {
    /// Global scope에 JSON을 저장한다. max_records가 0이면 이 worker의 개수 제한은 없다.
    /// 양수면 오래된 키부터 삭제를 시도하지만 삭제 실패를 재시도하지 않아 저장소에 더 남을 수 있다.
    Memory { max_records: usize },
    /// path가 없으면 Tasty 홈의 observers 디렉터리에 ID별 JSONL을 덧붙인다.
    File { path: Option<PathBuf> },
}

#[derive(Debug, Clone, Serialize)]
pub struct ObserverInfo {
    pub id: ObserverId,
    #[serde(flatten)]
    pub spec_view: SpecView,
    /// 파싱·종류 필터 뒤 나온 항목 수.
    pub total_in: u64,
    /// sink의 저장 단계에 넘긴 항목 수이며 저장소에 기록된 수는 아니다.
    pub total_out: u64,
    /// worker가 밀려 파싱하지 않고 버린 줄 수. 저장 오류로 잃은 항목은 세지 않는다.
    pub dropped: u64,
    /// memory sink에서 저장 실행기가 접수하지 않아(큐 포화·종료 중) 버린 수. 파일 sink는 0이다.
    pub submit_rejected: u64,
    /// memory sink에서 저장 실행기가 거절했거나 확정하지 못했거나 확정 여부를 모르는 수.
    pub store_failed: u64,
    /// 마지막 항목을 sink의 저장 단계에 넘긴 시각(Unix ms).
    pub last_event_ms: Option<i64>,
}

/// 응답에는 기본 파일 경로도 실제 선택한 경로로 보여 준다.
#[derive(Debug, Clone, Serialize)]
pub struct SpecView {
    pub surface_id: Option<u32>,
    pub parsers: Vec<String>,
    pub kinds: Option<Vec<String>>,
    pub sink: SinkView,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SinkView {
    Memory { max_records: usize },
    File { path: PathBuf },
}

fn unix_ms_now() -> i64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system())
        .map(|value| value as i64)
        .unwrap_or(0)
}

pub struct ObserverRouter {
    /// engine이 같은 발급기를 사용해 창 사이 observer ID가 중복되지 않게 한다.
    next_id: std::sync::Arc<std::sync::atomic::AtomicU64>,
    observers: HashMap<ObserverId, ObserverEntry>,
    /// 줄바꿈 전의 불완전한 줄. 길이 제한은 없다.
    line_buffers: HashMap<u32, LineBuffer>,
    /// 해제한 observer의 worker. 메인 루프는 끝난 것만 회수한다.
    retired: RetiredSinks,
    /// 마지막으로 해제한 observer가 등록 때 받은 곳. 앱 하나의 router는 모두 같은 곳을 받는다.
    closed: Option<ClosedSinks>,
    shutdown_requested: bool,
}

struct ObserverEntry {
    spec: ObserverSpec,
    resolved_sink: SinkView,
    lines: LineSender,
    join: JoinHandle<()>,
    /// worker가 세는 값. 저장 실패는 memory sink만 센다.
    tally: Arc<SinkTally>,
    dropped: u64,
    /// router가 먼저 사라지면 worker를 넘길 곳.
    closed: ClosedSinks,
}

/// 등록한 observer의 worker가 쓰는 호스트 자원.
#[derive(Clone)]
pub struct SinkHost {
    pub memory: tasty_memory::writer::MemoryAccess,
    /// 시작이나 종료의 결과가 나왔을 때 메인 루프를 깨운다.
    pub wake: Arc<dyn Fn() + Send + Sync>,
    pub closed: ClosedSinks,
}

#[cfg(test)]
impl From<tasty_memory::writer::MemoryAccess> for SinkHost {
    fn from(memory: tasty_memory::writer::MemoryAccess) -> Self {
        Self {
            memory,
            wake: Arc::new(|| {}),
            closed: ClosedSinks::default(),
        }
    }
}

/// worker가 sink를 열었는지의 결과. 한 번만 나온다.
pub struct SinkStart(mpsc::Receiver<Result<(), ObserverError>>);

impl SinkStart {
    pub fn poll(&self) -> Option<Result<(), ObserverError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(ObserverError::ThreadSpawn(
                "sink worker ended before it started".to_string(),
            ))),
        }
    }
}

/// 해제한 observer의 worker가 받은 줄을 모두 처리하고 sink를 닫았는지 본다.
pub struct SinkEnd(Arc<SinkTally>);

impl SinkEnd {
    pub fn is_finished(&self) -> bool {
        self.0.finished.load(Ordering::Acquire)
    }
}

/// worker가 panic해도 끝을 알린다.
struct FinishSignal {
    tally: Arc<SinkTally>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Drop for FinishSignal {
    fn drop(&mut self) {
        self.tally.finished.store(true, Ordering::Release);
        (self.wake)();
    }
}

#[derive(Default)]
struct LineBuffer {
    next_idx: u32,
    partial: String,
}

#[derive(Debug)]
pub enum ObserverError {
    UnknownParser(String),
    InvalidPath(String),
    FileOpen(String),
    NotFound(ObserverId),
    /// worker 생성 실패도 파일 열기 실패처럼 오류로 반환한다.
    ThreadSpawn(String),
}

impl std::fmt::Display for ObserverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ObserverError::UnknownParser(id) => write!(f, "unknown parser: {id}"),
            ObserverError::InvalidPath(p) => write!(f, "invalid sink path: {p}"),
            ObserverError::FileOpen(e) => write!(f, "failed to open sink file: {e}"),
            ObserverError::NotFound(id) => write!(f, "observer not found: {id}"),
            ObserverError::ThreadSpawn(e) => write!(f, "failed to spawn sink thread: {e}"),
        }
    }
}

impl std::error::Error for ObserverError {}

impl ObserverRouter {
    pub fn new() -> Self {
        Self::with_counter(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)))
    }

    /// 여러 engine이 공유하는 ID 발급기로 router를 만든다.
    pub fn with_counter(next_id: std::sync::Arc<std::sync::atomic::AtomicU64>) -> Self {
        Self {
            next_id,
            observers: HashMap::new(),
            line_buffers: HashMap::new(),
            retired: RetiredSinks::default(),
            closed: None,
            shutdown_requested: false,
        }
    }

    /// 등록하고 worker를 띄운다. 파일은 worker가 연다. 열지 못하면 [`SinkStart`]가 오류를 돌려주고 등록은
    /// 없던 것이 된다. 그사이 나온 줄은 worker가 연 뒤에 처리한다.
    pub fn register(
        &mut self,
        spec: ObserverSpec,
        host: impl Into<SinkHost>,
    ) -> Result<(ObserverId, SinkStart), ObserverError> {
        let host = host.into();
        self.forget_unstarted();
        let parser_ids: Vec<String> = if spec.parsers.is_empty() {
            DEFAULT_PARSER_IDS.iter().map(|s| s.to_string()).collect()
        } else {
            spec.parsers.clone()
        };
        let mut parsers = Vec::with_capacity(parser_ids.len());
        for id in &parser_ids {
            match lookup(id) {
                Some(p) => parsers.push(p),
                None => return Err(ObserverError::UnknownParser(id.clone())),
            }
        }

        let id: ObserverId = self.next_id.fetch_add(1, Ordering::Relaxed);
        let resolved_sink = match &spec.sink {
            SinkSpec::Memory { max_records } => SinkView::Memory {
                max_records: *max_records,
            },
            SinkSpec::File { path } => SinkView::File {
                path: match path {
                    Some(p) => p.clone(),
                    None => default_file_path(id)?,
                },
            },
        };
        let make_folder = matches!(spec.sink, SinkSpec::File { path: None });

        let tally = Arc::new(SinkTally::default());
        let (lines, feed) = line_feed(parsers, spec.kinds.clone(), tally.clone());
        let (started, start) = mpsc::channel();
        let report = move |result| {
            if started.send(result).is_err() {
                tracing::debug!("observer {id}: nobody waits for the sink to start");
            }
        };
        let signal = FinishSignal {
            tally: tally.clone(),
            wake: host.wake.clone(),
        };
        let wake = host.wake;
        let worker_tally = tally.clone();
        let (name, run): (_, Box<dyn FnOnce() + Send>) = match resolved_sink.clone() {
            SinkView::Memory { max_records } => {
                let memory = host.memory;
                // memory sink는 열 것이 없다. 요청이 바로 응답을 받게 먼저 알린다.
                report(Ok(()));
                (
                    format!("tasty-observer-mem-{id}"),
                    Box::new(move || {
                        let _signal = signal;
                        memory_sink::run(id, max_records, feed, memory, worker_tally);
                    }),
                )
            }
            SinkView::File { path } => (
                format!("tasty-observer-file-{id}"),
                Box::new(move || {
                    let _signal = signal;
                    let file = match open_sink_file(&path, make_folder) {
                        Ok(file) => file,
                        Err(error) => {
                            worker_tally.not_started.store(true, Ordering::Release);
                            report(Err(error));
                            return;
                        }
                    };
                    report(Ok(()));
                    wake();
                    run_file_sink(id, file, feed, worker_tally);
                }),
            ),
        };
        let join = thread::Builder::new()
            .name(name)
            .spawn(run)
            .map_err(|e| ObserverError::ThreadSpawn(e.to_string()))?;

        let mut normalized = spec;
        normalized.parsers = parser_ids;
        self.observers.insert(
            id,
            ObserverEntry {
                spec: normalized,
                resolved_sink,
                lines,
                join,
                tally,
                dropped: 0,
                closed: host.closed,
            },
        );
        Ok((id, SinkStart(start)))
    }

    /// 파일을 열지 못한 observer를 지운다. worker는 이미 끝났거나 곧 끝난다.
    fn forget_unstarted(&mut self) {
        let failed: Vec<ObserverId> = self
            .observers
            .iter()
            .filter(|(_, e)| !e.is_live())
            .map(|(id, _)| *id)
            .collect();
        for id in failed {
            if let Some(entry) = self.observers.remove(&id) {
                self.retire(id, entry);
            }
        }
        self.retired.reap();
    }

    /// 등록을 바로 지우고 worker가 끝났는지 볼 손잡이를 돌려준다. worker는 이미 받은 줄을 모두 처리한 뒤
    /// 끝난다. 저장 오류는 worker가 로그로 남기므로 끝났다는 것이 모든 항목의 저장 성공을 뜻하지는 않는다.
    pub fn unregister(&mut self, id: ObserverId) -> Result<SinkEnd, ObserverError> {
        self.forget_unstarted();
        let entry = self
            .observers
            .remove(&id)
            .ok_or(ObserverError::NotFound(id))?;
        let end = SinkEnd(entry.tally.clone());
        self.retire(id, entry);
        Ok(end)
    }

    #[cfg(test)]
    pub(crate) fn retired_len(&self) -> usize {
        self.retired.len()
    }

    pub fn list(&self) -> Vec<ObserverInfo> {
        self.observers
            .iter()
            .filter(|(_, e)| e.is_live())
            .map(|(id, e)| entry_to_info(*id, e))
            .collect()
    }

    pub fn info(&self, id: ObserverId) -> Option<ObserverInfo> {
        self.observers
            .get(&id)
            .filter(|e| e.is_live())
            .map(|e| entry_to_info(id, e))
    }

    /// 출력 이벤트를 켤지 판단한다. dispatch_text와 같은 surface·전체 구독 규칙을 써야 한다.
    pub fn wants(&self, surface_id: u32) -> bool {
        self.observers.values().any(|e| e.watches(surface_id))
    }

    /// 완성된 줄을 observer에 보내고 반환한다. observer가 없어도 OutputMatch hook이 이 줄을 사용할 수 있다.
    /// 메인 루프에서 부르므로 줄을 나눠 넘기기만 하고 파싱하지 않는다.
    pub fn dispatch_text(&mut self, surface_id: u32, text: &str) -> Vec<String> {
        let buf = self.line_buffers.entry(surface_id).or_default();
        let Some(last) = text.rfind('\n') else {
            buf.partial.push_str(text);
            return Vec::new();
        };
        let (complete, rest) = text.split_at(last + 1);
        let mut watching: Vec<(ObserverId, &mut ObserverEntry)> = self
            .observers
            .iter_mut()
            .filter(|(_, e)| e.watches(surface_id))
            .map(|(id, e)| (*id, e))
            .collect();
        let mut lines = Vec::new();
        for piece in complete.split_terminator('\n') {
            // 앞에서 끊긴 부분 줄은 첫 줄에만 붙는다.
            let mut line = std::mem::take(&mut buf.partial);
            line.push_str(piece);
            if line.ends_with('\r') {
                line.pop();
            }
            let index = buf.next_idx;
            buf.next_idx = buf.next_idx.wrapping_add(1);
            if !watching.is_empty() {
                let text: Arc<str> = line.as_str().into();
                for (id, entry) in &mut watching {
                    let text = text.clone();
                    entry.send(*id, OutputLine { index, text });
                }
            }
            lines.push(line);
        }
        buf.partial.push_str(rest);
        lines
    }

    /// 해당 surface에만 연결된 observer와 부분 줄을 지운다. 전체 구독은 유지한다.
    /// 여러 surface를 닫는 동안 각 worker를 기다리지 않도록 retire한다.
    pub fn drop_surface(&mut self, surface_id: u32) {
        self.line_buffers.remove(&surface_id);
        let tied: Vec<ObserverId> = self
            .observers
            .iter()
            .filter(|(_, e)| e.spec.surface_id == Some(surface_id))
            .map(|(id, _)| *id)
            .collect();
        for id in tied {
            let Some(entry) = self.observers.remove(&id) else {
                continue;
            };
            self.retire(id, entry);
        }
        self.retired.reap();
    }
}

impl Default for ObserverRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl ObserverEntry {
    fn is_live(&self) -> bool {
        !self.tally.not_started.load(Ordering::Acquire)
    }

    fn watches(&self, surface_id: u32) -> bool {
        self.is_live() && self.spec.surface_id.is_none_or(|sid| sid == surface_id)
    }

    fn send(&mut self, id: ObserverId, line: OutputLine) {
        match self.lines.send(line) {
            Ok(()) => {}
            Err(Refused::Full) => {
                self.dropped += 1;
                if self.dropped.is_multiple_of(1000) {
                    tracing::warn!(
                        "observer {id}: dropped {} lines (sink backpressure)",
                        self.dropped
                    );
                }
            }
            Err(Refused::Closed) => {
                tracing::debug!("observer {id}: sink worker disconnected");
            }
        }
    }
}

fn entry_to_info(id: ObserverId, entry: &ObserverEntry) -> ObserverInfo {
    ObserverInfo {
        id,
        spec_view: SpecView {
            surface_id: entry.spec.surface_id,
            parsers: entry.spec.parsers.clone(),
            kinds: entry.spec.kinds.clone(),
            sink: entry.resolved_sink.clone(),
        },
        total_in: entry.tally.total_in.load(Ordering::Relaxed),
        total_out: entry.tally.total_out.load(Ordering::Relaxed),
        dropped: entry.dropped,
        submit_rejected: entry.tally.submit_rejected.load(Ordering::Relaxed),
        store_failed: entry.tally.store_failed.load(Ordering::Relaxed),
        last_event_ms: entry.tally.last_event_ms(),
    }
}

fn default_file_path(id: ObserverId) -> Result<PathBuf, ObserverError> {
    let home = tasty_utils::path::tasty_home()
        .ok_or_else(|| ObserverError::InvalidPath("no $HOME / tasty home".to_string()))?;
    Ok(home
        .join_local("observers")
        .join_local(format!("{id}.jsonl")))
}

/// 응답하지 않는 마운트에서는 끝나지 않을 수 있어 worker에서 부른다.
fn open_sink_file(path: &std::path::Path, make_folder: bool) -> Result<File, ObserverError> {
    tasty_utils::loop_thread::assert_may_wait("opening an observer sink file");
    if make_folder && let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| ObserverError::InvalidPath(format!("create_dir {dir:?}: {e}")))?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| ObserverError::FileOpen(e.to_string()))
}

fn run_file_sink(
    observer_id: ObserverId,
    mut file: File,
    mut items: impl ItemSource,
    tally: Arc<SinkTally>,
) {
    while let Ok(item) = items.recv() {
        let now = unix_ms_now();
        let record = json!({
            "kind": item.kind,
            "line": item.line,
            "byte_start": item.byte_start,
            "byte_end": item.byte_end,
            "data": item.data,
            "at_ms": now,
        });
        let line = match serde_json::to_string(&record) {
            Ok(s) => s,
            Err(e) => {
                tally.worker_failed.store(true, Ordering::Release);
                tracing::warn!("observer {observer_id} file sink serialize: {e}");
                continue;
            }
        };
        if let Err(e) = writeln!(file, "{line}") {
            tally.worker_failed.store(true, Ordering::Release);
            tracing::warn!("observer {observer_id} file sink write: {e}");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;
    use tasty_output::ParsedItem;

    #[test]
    fn line_split_basic() {
        let mut r = ObserverRouter::new();
        r.dispatch_text(1, "hello\nworld\n");
        r.dispatch_text(1, "partial");
        r.dispatch_text(1, " line\n");
        // 이 검사는 부분 줄 처리에서 panic하지 않는지만 확인한다.
    }

    #[test]
    fn dispatch_text_returns_completed_lines_split_across_chunks() {
        let mut r = ObserverRouter::new();
        assert_eq!(r.dispatch_text(1, "partial ERR"), Vec::<String>::new());
        assert_eq!(
            r.dispatch_text(1, "OR\n"),
            vec!["partial ERROR".to_string()]
        );
    }

    #[test]
    fn dispatch_text_returns_multiple_completed_lines_in_order() {
        let mut r = ObserverRouter::new();
        assert_eq!(
            r.dispatch_text(1, "one\ntwo\nthree"),
            vec!["one".to_string(), "two".to_string()]
        );
        assert_eq!(r.dispatch_text(1, "\n"), vec!["three".to_string()]);
    }

    #[test]
    fn dispatch_text_line_buffers_are_isolated_per_surface() {
        let mut r = ObserverRouter::new();
        assert_eq!(
            r.dispatch_text(1, "surface-one partial"),
            Vec::<String>::new()
        );
        assert_eq!(
            r.dispatch_text(2, "surface-two\n"),
            vec!["surface-two".to_string()]
        );
        assert_eq!(
            r.dispatch_text(1, " completed\n"),
            vec!["surface-one partial completed".to_string()]
        );
    }

    #[test]
    fn wants_matches_observer_registrations() {
        let mut r = ObserverRouter::new();
        assert!(!r.wants(1), "no observers — gate off everywhere");

        let memory: std::sync::Arc<std::sync::Mutex<dyn tasty_memory::MemoryStorage>> =
            std::sync::Arc::new(std::sync::Mutex::new(
                tasty_memory::MemoryStore::open_in_memory().unwrap(),
            ));
        let tied = r
            .register(
                ObserverSpec {
                    surface_id: Some(1),
                    parsers: vec![],
                    kinds: None,
                    sink: SinkSpec::Memory { max_records: 10 },
                },
                tasty_memory::writer::MemoryAccess::inline(memory.clone()),
            )
            .unwrap()
            .0;
        assert!(r.wants(1), "surface-tied observer enables its surface");
        assert!(!r.wants(2), "other surfaces stay off");

        let wildcard = r
            .register(
                ObserverSpec {
                    surface_id: None,
                    parsers: vec![],
                    kinds: None,
                    sink: SinkSpec::Memory { max_records: 10 },
                },
                tasty_memory::writer::MemoryAccess::inline(memory),
            )
            .unwrap()
            .0;
        assert!(r.wants(2), "wildcard observer enables every surface");

        r.unregister(wildcard).unwrap();
        assert!(!r.wants(2), "wildcard removed — surface 2 off again");
        r.unregister(tied).unwrap();
        assert!(!r.wants(1), "all observers removed — gate off");
    }

    fn mem_store() -> std::sync::Arc<std::sync::Mutex<dyn tasty_memory::MemoryStorage>> {
        std::sync::Arc::new(std::sync::Mutex::new(
            tasty_memory::MemoryStore::open_in_memory().unwrap(),
        ))
    }

    fn register_file_observer(
        r: &mut ObserverRouter,
        surface_id: u32,
        path: &std::path::Path,
    ) -> ObserverId {
        r.register(
            ObserverSpec {
                surface_id: Some(surface_id),
                parsers: vec!["path".into()],
                kinds: None,
                sink: SinkSpec::File {
                    path: Some(path.to_path_buf()),
                },
            },
            tasty_memory::writer::MemoryAccess::inline(mem_store()),
        )
        .unwrap()
        .0
    }

    #[test]
    fn drop_surface_retires_worker_without_joining() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = ObserverRouter::new();
        register_file_observer(&mut r, 1, &dir.path().join_local("a.jsonl"));
        assert_eq!(r.retired_len(), 0);

        r.drop_surface(1);

        assert!(!r.wants(1), "옵저버는 즉시 등록 해제된다");
        assert!(r.retired_len() <= 1);
        r.join_retired();
        assert_eq!(r.retired_len(), 0, "join_retired 가 전부 회수한다");
    }

    #[test]
    fn retired_workers_flush_everything_accepted_into_the_channel() {
        let dir = tempfile::tempdir().unwrap();
        let sink = dir.path().join_local("flush.jsonl");
        let mut r = ObserverRouter::new();
        register_file_observer(&mut r, 7, &sink);

        // 채널이 가득 차서 버리는 경우와 구별하도록 용량보다 적게 보낸다.
        let mut expected = 0usize;
        for i in 0..64 {
            r.dispatch_text(7, &format!("/tmp/retire-probe-{i}\n"));
            expected += 1;
        }

        r.drop_surface(7);
        r.join_retired();

        let written = std::fs::read_to_string(&sink).unwrap();
        let lines: Vec<&str> = written.lines().collect();
        assert_eq!(
            lines.len(),
            expected,
            "이 파일 저장 시나리오에서 채널에 넣은 항목이 모두 기록돼야 한다"
        );
        assert!(
            lines.last().unwrap().contains("/tmp/retire-probe-63"),
            "마지막 항목까지 기록된다: {:?}",
            lines.last()
        );
    }

    #[test]
    fn many_surfaces_retire_and_join_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = ObserverRouter::new();
        let sids: Vec<u32> = (1..=8).collect();
        for sid in &sids {
            register_file_observer(
                &mut r,
                *sid,
                &dir.path().join_local(format!("s{sid}.jsonl")),
            );
        }
        for sid in &sids {
            for i in 0..16 {
                r.dispatch_text(*sid, &format!("/tmp/multi-{sid}-{i}\n"));
            }
        }
        for sid in &sids {
            r.drop_surface(*sid);
        }
        r.join_retired();

        for sid in &sids {
            let body =
                std::fs::read_to_string(dir.path().join_local(format!("s{sid}.jsonl"))).unwrap();
            let lines: Vec<&str> = body.lines().collect();
            assert_eq!(lines.len(), 16, "surface {sid}");
            assert!(
                lines
                    .last()
                    .unwrap()
                    .contains(&format!("/tmp/multi-{sid}-15")),
                "surface {sid} 마지막 항목 유실"
            );
        }
    }

    #[test]
    fn drop_surface_leaves_wildcard_observers_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = ObserverRouter::new();
        let wildcard = r
            .register(
                ObserverSpec {
                    surface_id: None,
                    parsers: vec!["path".into()],
                    kinds: None,
                    sink: SinkSpec::File {
                        path: Some(dir.path().join_local("wild.jsonl")),
                    },
                },
                tasty_memory::writer::MemoryAccess::inline(mem_store()),
            )
            .unwrap()
            .0;
        r.drop_surface(5);
        assert!(r.wants(9), "wildcard 는 surface close 로 해제되지 않는다");
        assert_eq!(r.retired_len(), 0);
        r.unregister(wildcard).unwrap();
    }

    #[test]
    fn register_unknown_parser_rejects() {
        let mut r = ObserverRouter::new();
        let memory: std::sync::Arc<std::sync::Mutex<dyn tasty_memory::MemoryStorage>> =
            std::sync::Arc::new(std::sync::Mutex::new(
                tasty_memory::MemoryStore::open_in_memory().unwrap(),
            ));
        let err = r
            .register(
                ObserverSpec {
                    surface_id: None,
                    parsers: vec!["bogus".to_string()],
                    kinds: None,
                    sink: SinkSpec::Memory { max_records: 10 },
                },
                tasty_memory::writer::MemoryAccess::inline(memory),
            )
            .err()
            .expect("an unknown parser is refused");
        assert!(matches!(err, ObserverError::UnknownParser(_)));
    }

    fn item(data: serde_json::Value) -> ParsedItem {
        ParsedItem {
            kind: "path",
            line: 0,
            byte_start: 0,
            byte_end: 1,
            data,
        }
    }

    /// 해당 observer의 data를 저장 키 순으로 읽는다. 시계 변화나 순번 자릿수 경계를 검사하는 것은 아니다.
    fn observer_records(
        memory: &std::sync::Arc<std::sync::Mutex<dyn tasty_memory::MemoryStorage>>,
        id: ObserverId,
    ) -> Vec<serde_json::Value> {
        let prefix = format!("tasty.observer.{id}.");
        memory
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list(
                &tasty_memory::Scope::Global,
                &tasty_memory::ListOpts {
                    prefix: Some(prefix),
                    ..Default::default()
                },
            )
            .unwrap()
            .into_iter()
            .map(|e| match e.value {
                tasty_memory::MemoryValue::Json(v) => v["data"].clone(),
                other => panic!("observer 레코드는 JSON 이다: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn the_memory_sink_shares_one_poison_coordinate_with_the_core() {
        assert!(std::ptr::eq(
            &tasty_memory::STORE_LOCK_POISONED,
            &crate::core::MEMORY_POISONED
        ));
        assert_eq!(tasty_memory::STORE_LOCK_WHAT, crate::core::MEMORY_WHAT);
    }

    /// put 실패는 로그만 남기고 다음 항목을 처리한다. 구독자에게 별도 gap 통지를 보내지 않는다.
    #[test]
    fn a_failed_put_drops_that_record_and_the_sink_keeps_going() {
        let config = tasty_memory::MemoryConfig {
            entry_max_bytes: 512,
            ..Default::default()
        };
        let memory: std::sync::Arc<std::sync::Mutex<dyn tasty_memory::MemoryStorage>> =
            std::sync::Arc::new(std::sync::Mutex::new(
                tasty_memory::MemoryStore::open_in_memory_with_config(config).unwrap(),
            ));
        let (tx, rx) = sync_channel::<ParsedItem>(4);
        tx.send(item(json!({ "big": "x".repeat(4096) }))).unwrap();
        tx.send(item(json!({ "small": 1 }))).unwrap();
        drop(tx);

        memory_sink::run(
            41,
            10,
            rx,
            tasty_memory::writer::MemoryAccess::inline(memory.clone()),
            Default::default(),
        );

        let records = observer_records(&memory, 41);
        assert_eq!(
            records,
            vec![json!({ "small": 1 })],
            "실패한 레코드가 쓰였거나 그 뒤 레코드가 안 쓰였다"
        );
    }

    /// 삭제가 성공하는 저장소에서 최근 N건을 남기는지 본다.
    #[test]
    fn the_sink_keeps_the_latest_records_even_within_one_millisecond() {
        let memory = mem_store();
        let (tx, rx) = sync_channel::<ParsedItem>(6);
        for n in 0..6 {
            tx.send(item(json!({ "n": n }))).unwrap();
        }
        drop(tx);
        memory_sink::run(
            43,
            2,
            rx,
            tasty_memory::writer::MemoryAccess::inline(memory.clone()),
            Default::default(),
        );
        assert_eq!(
            observer_records(&memory, 43),
            vec![json!({ "n": 4 }), json!({ "n": 5 })],
        );

        let (tx, rx) = sync_channel::<ParsedItem>(6);
        for n in 0..6 {
            tx.send(item(json!({ "n": n }))).unwrap();
        }
        drop(tx);
        memory_sink::run(
            44,
            0,
            rx,
            tasty_memory::writer::MemoryAccess::inline(memory.clone()),
            Default::default(),
        );
        assert_eq!(
            observer_records(&memory, 44),
            (0..6).map(|n| json!({ "n": n })).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn a_poisoned_store_lock_is_recovered_by_the_sink() {
        let memory = mem_store();
        let holder = memory.clone();
        let poisoned = std::thread::spawn(move || {
            let _guard = holder.lock().unwrap();
            panic!("poison the store lock on purpose");
        })
        .join();
        assert!(poisoned.is_err());
        assert!(memory.is_poisoned());

        let (tx, rx) = sync_channel::<ParsedItem>(1);
        tx.send(item(json!({ "n": 1 }))).unwrap();
        drop(tx);
        memory_sink::run(
            42,
            10,
            rx,
            tasty_memory::writer::MemoryAccess::inline(memory.clone()),
            Default::default(),
        );

        assert_eq!(observer_records(&memory, 42), vec![json!({ "n": 1 })]);
        assert!(
            tasty_memory::STORE_LOCK_POISONED.load(std::sync::atomic::Ordering::Relaxed),
            "복구가 공용 store poison 플래그에 기록되지 않았다"
        );
    }
}
