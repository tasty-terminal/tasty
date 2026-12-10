//! 연속 캡처 대기열과 히스토리. 앱 전체에 하나이고 프로세스가 끝나면 사라진다(메모리 보관).
//! 항목마다 캡처 원본 파일 하나를 소유한다. 히스토리에서 지워질 때(상한을 넘어 밀려남 포함)와
//! 저장소가 끝날 때 그 파일을 지운다. 히스토리에서 대기열로 되돌리면 항목만 옮기고 파일은 그대로다.

pub(crate) mod run;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use winit::window::WindowId;

/// 히스토리 보관 개수의 기본값.
pub(crate) const DEFAULT_HISTORY_LIMIT: usize = 10;
/// 읽는 쪽이 늦어도 다시 읽을 수 있게 남기는 최근 이벤트 수. 넘으면 오래된 것부터 버린다.
const EVENT_RETENTION: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ItemId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SessionId(u64);

/// 항목이 있는 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Queued,
    /// 대기열 제자리에 있으면서 붙여넣는 중이다. 번호표가 끝날 때까지 지우거나 옮길 수 없다.
    InFlight(run::Ticket),
    History,
}

/// 화면이 읽는 항목 값.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ItemView {
    pub(crate) id: ItemId,
    pub(crate) original: PathBuf,
    pub(crate) place: Place,
    /// 보낸 뒤 받았는지 모르는 항목. 위치와 따로 유지되고 다시 보낸 시도가 받아졌을 때만 지운다.
    pub(crate) result_unknown: bool,
}

/// 저장소가 바뀐 내용. 화면은 `Added`만 보고 최신 항목으로 스크롤한다(`Reordered`로는 하지 않는다).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum QueueEvent {
    Added(ItemId),
    Reordered,
    MovedToHistory(ItemId),
    Restored(ItemId),
    Removed(ItemId),
    Pruned(Vec<ItemId>),
    CaptureFailed(String),
    SessionStarted(SessionId),
    SessionEnded(SessionId),
    /// 붙여넣기가 거절됐다. 항목은 대기열 제자리에 있다.
    PasteFailed {
        id: ItemId,
        reason: run::PasteRejection,
    },
    /// 보낸 뒤 받았는지 모르게 끝났다. 항목은 대기열 제자리에 결과 불명으로 남는다.
    PasteUnknown(ItemId),
    /// 전체 붙여넣기가 결과 불명 항목을 만나 보내지 않고 멈췄다.
    PasteStopped(ItemId),
}

/// 항목 연산을 하지 않은 이유.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ItemOpError {
    Missing,
    /// 붙여넣는 중인 항목이다.
    Busy,
}

/// 진행 중인 연속 캡처. 영역 선택 중이면 `selecting`이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CaptureSession {
    pub(crate) id: SessionId,
    pub(crate) origin_window: WindowId,
    pub(crate) selecting: bool,
}

/// 이미 진행 중인 캡처가 있다.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CaptureBusy;

/// 캡처 결과를 받지 않은 이유. 받지 않은 파일은 그 자리에서 지워졌다.
#[derive(Debug)]
pub(crate) enum CaptureRejected {
    /// 결과의 세션이 끝났거나 지금 세션과 다르다.
    SessionEnded,
    /// 대기열 폴더로 옮기지 못했다.
    Store(
        #[cfg_attr(not(test), expect(dead_code, reason = "logged by the capture results"))]
        std::io::Error,
    ),
}

/// 캡처 worker가 만든 파일. 저장소가 넘겨받기 전에 버려지면(채널 전송 실패, 수신 전 종료, 세션
/// 불일치) 파일을 지운다.
#[derive(Debug)]
pub(crate) struct OwnedCaptureFile {
    path: Option<PathBuf>,
}

impl OwnedCaptureFile {
    #[cfg_attr(not(test), expect(dead_code, reason = "made by the capture worker"))]
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub(crate) fn path(&self) -> &Path {
        self.path.as_deref().expect("taken only when consumed")
    }

    /// 소유를 넘긴다. 돌려받은 경로의 파일은 더 이상 지우지 않는다.
    fn into_path(mut self) -> PathBuf {
        self.path.take().expect("taken only when consumed")
    }
}

impl Drop for OwnedCaptureFile {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            remove_owned_file(&path);
        }
    }
}

struct Item {
    original: PathBuf,
    place: Place,
    result_unknown: bool,
}

pub(crate) struct ScreenshotQueue {
    /// 항목 파일을 두는 폴더(`tasty_home()/screenshots/queue`). 홈을 모르면 없다.
    root: Option<PathBuf>,
    items: HashMap<ItemId, Item>,
    /// 표시 순서 = 붙여넣기 순서.
    queue: Vec<ItemId>,
    /// 오래된 것이 앞이고 새로 붙여넣은 항목이 끝(오른쪽)에 붙는다.
    history: Vec<ItemId>,
    history_limit: usize,
    /// 이 저장소가 만드는 파일 이름의 접두. 같은 폴더를 쓰는 다른 프로세스의 파일과 겹치지 않는다.
    prefix: String,
    next_item: u64,
    next_session: u64,
    session: Option<CaptureSession>,
    /// 진행 중인 붙여넣기. 앱 전체에 하나다.
    run: Option<run::PasteRun>,
    next_ticket: u64,
    events: VecDeque<(u64, QueueEvent)>,
    seq: u64,
    woken_seq: u64,
}

impl ScreenshotQueue {
    /// `sweep`이면 이전 프로세스가 비정상 종료로 남긴 파일을 지운다. 이 폴더는 홈 쓰기 잠금을
    /// 가진 GUI 호스트 하나만 쓰므로 잠금을 얻은 프로세스만 `sweep`을 준다. 파일 이름에는
    /// 프로세스마다 다른 접두를 붙인다. 앞 프로세스가 잠금을 놓은 뒤 자기 파일을 지우는 동안
    /// 다음 프로세스가 같은 폴더를 써도 서로의 파일을 덮거나 지우지 않는다.
    pub(crate) fn open(root: Option<PathBuf>, sweep: bool) -> Self {
        let prefix = owner_prefix();
        if sweep && let Some(root) = &root {
            sweep_leftovers(root, &prefix);
        }
        Self {
            root,
            items: HashMap::new(),
            queue: Vec::new(),
            history: Vec::new(),
            history_limit: DEFAULT_HISTORY_LIMIT,
            prefix,
            next_item: 0,
            next_session: 0,
            session: None,
            run: None,
            next_ticket: 0,
            events: VecDeque::new(),
            seq: 0,
            woken_seq: 0,
        }
    }

    /// 단건 캡처와 같은 루트 해석(`tasty_home()/screenshots`) 아래의 대기열 폴더.
    pub(crate) fn default_root() -> Option<PathBuf> {
        tasty_utils::path::tasty_home().map(|home| home.join("screenshots").join("queue"))
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "read by the queue popup"))]
    pub(crate) fn queue(&self) -> &[ItemId] {
        &self.queue
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "read by the queue popup"))]
    pub(crate) fn history(&self) -> &[ItemId] {
        &self.history
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "read by the queue popup"))]
    pub(crate) fn item(&self, id: ItemId) -> Option<ItemView> {
        self.items.get(&id).map(|item| ItemView {
            id,
            original: item.original.clone(),
            place: item.place,
            result_unknown: item.result_unknown,
        })
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "read by the capture popup"))]
    pub(crate) fn capture_session(&self) -> Option<CaptureSession> {
        self.session
    }

    /// `seq` 뒤에 생긴 이벤트와 지금 번호. 남겨 둔 수보다 늦은 읽기는 남은 것만 받는다.
    #[cfg_attr(not(test), expect(dead_code, reason = "read by the queue popup"))]
    pub(crate) fn events_since(&self, seq: u64) -> (Vec<QueueEvent>, u64) {
        let events = self
            .events
            .iter()
            .filter(|(at, _)| *at > seq)
            .map(|(_, event)| event.clone())
            .collect();
        (events, self.seq)
    }

    /// 지난 호출 뒤 이벤트가 생겼으면 참. App은 이때 저장소를 보는 창을 다시 그린다.
    pub(crate) fn take_wake(&mut self) -> bool {
        let changed = self.woken_seq != self.seq;
        self.woken_seq = self.seq;
        changed
    }

    fn emit(&mut self, event: QueueEvent) {
        self.seq += 1;
        self.events.push_back((self.seq, event));
        while self.events.len() > EVENT_RETENTION {
            self.events.pop_front();
        }
    }

    /// 대기열 안에서 항목을 옮긴다. `to`는 옮긴 뒤의 자리이고 끝을 넘으면 끝이다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called by the queue popup"))]
    pub(crate) fn move_in_queue(&mut self, id: ItemId, to: usize) -> bool {
        let Some(from) = self.queue.iter().position(|queued| *queued == id) else {
            return false;
        };
        self.queue.remove(from);
        let to = to.min(self.queue.len());
        self.queue.insert(to, id);
        if from != to {
            self.emit(QueueEvent::Reordered);
        }
        true
    }

    /// 히스토리 항목을 대기열 `to` 자리로 되돌린다. 파일은 복제하지 않는다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called by the queue popup"))]
    pub(crate) fn restore_from_history(&mut self, id: ItemId, to: usize) -> bool {
        let Some(at) = self.history.iter().position(|kept| *kept == id) else {
            return false;
        };
        self.history.remove(at);
        let to = to.min(self.queue.len());
        self.queue.insert(to, id);
        if let Some(item) = self.items.get_mut(&id) {
            item.place = Place::Queued;
        }
        self.emit(QueueEvent::Restored(id));
        true
    }

    /// 대기열이나 히스토리의 항목과 그 파일을 지운다. 붙여넣는 중인 항목은 거절한다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called by the queue popup"))]
    pub(crate) fn remove(&mut self, id: ItemId) -> Result<(), ItemOpError> {
        match self.items.get(&id).map(|item| item.place) {
            None => return Err(ItemOpError::Missing),
            Some(Place::InFlight(_)) => return Err(ItemOpError::Busy),
            Some(_) => {}
        }
        let Some(item) = self.items.remove(&id) else {
            return Err(ItemOpError::Missing);
        };
        self.queue.retain(|queued| *queued != id);
        self.history.retain(|kept| *kept != id);
        remove_owned_file(&item.original);
        self.emit(QueueEvent::Removed(id));
        Ok(())
    }

    /// 대기열 항목을 히스토리 끝으로 옮긴다. 상한을 넘으면 오래된 히스토리부터 정리한다.
    /// 붙여넣는 중인 항목은 거절한다. 결과 불명 표지는 그대로 따라간다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called by the queue popup"))]
    pub(crate) fn move_to_history(&mut self, id: ItemId) -> Result<(), ItemOpError> {
        let Some(at) = self.queue.iter().position(|queued| *queued == id) else {
            return Err(ItemOpError::Missing);
        };
        if matches!(
            self.items.get(&id).map(|item| item.place),
            Some(Place::InFlight(_))
        ) {
            return Err(ItemOpError::Busy);
        }
        self.queue.remove(at);
        self.push_history(id);
        Ok(())
    }

    fn push_history(&mut self, id: ItemId) {
        if let Some(item) = self.items.get_mut(&id) {
            item.place = Place::History;
        }
        self.history.push(id);
        self.emit(QueueEvent::MovedToHistory(id));
        self.prune_history();
    }

    /// 보관 개수를 바꾼다. 줄이면 오래된 히스토리부터 정리한다. 0이면 히스토리를 두지 않는다.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "called by the history limit setting")
    )]
    pub(crate) fn set_history_limit(&mut self, limit: usize) {
        self.history_limit = limit;
        self.prune_history();
    }

    /// 히스토리 밖(대기열) 항목의 파일은 정리하지 않는다.
    fn prune_history(&mut self) {
        let over = self.history.len().saturating_sub(self.history_limit);
        if over == 0 {
            return;
        }
        let pruned: Vec<ItemId> = self.history.drain(..over).collect();
        for id in &pruned {
            if let Some(item) = self.items.remove(id) {
                remove_owned_file(&item.original);
            }
        }
        self.emit(QueueEvent::Pruned(pruned));
    }

    /// 원본 보기용 사본을 요청마다 새 임시 폴더에 만든다. 뷰어의 편집·저장이 원본을 덮지 않고,
    /// 히스토리 정리가 열린 뷰어를 깨지 않는다. 사본 폴더는 이미지 붙여넣기 임시 폴더처럼
    /// 운영체제의 임시 폴더 정리 때까지 남는다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called by the capture popup"))]
    pub(crate) fn open_original_copy(&self, id: ItemId) -> std::io::Result<PathBuf> {
        let item = self
            .items
            .get(&id)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        let directory = tempfile::Builder::new()
            .prefix("tasty-capture-view-")
            .tempdir()?;
        let name = item
            .original
            .file_name()
            .map_or_else(|| "capture.png".into(), std::ffi::OsStr::to_os_string);
        let copy = directory.path().join(name);
        std::fs::copy(&item.original, &copy)?;
        // 이유: 뷰어가 언제 파일을 닫을지 알 수 없다.
        drop(directory.keep());
        Ok(copy)
    }

    /// 연속 캡처 세션 번호를 예약한다. 이미 세션이 있으면 거절한다.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "called by the capture start action")
    )]
    pub(crate) fn begin_capture_session(
        &mut self,
        origin_window: WindowId,
    ) -> Result<SessionId, CaptureBusy> {
        if self.session.is_some() {
            return Err(CaptureBusy);
        }
        self.next_session += 1;
        let id = SessionId(self.next_session);
        self.session = Some(CaptureSession {
            id,
            origin_window,
            selecting: false,
        });
        self.emit(QueueEvent::SessionStarted(id));
        Ok(id)
    }

    /// 세션을 끝낸다. 그 뒤 도착한 그 세션의 결과는 받지 않고 회수한다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called by the capture popup"))]
    pub(crate) fn end_capture_session(&mut self, id: SessionId) -> bool {
        if self.session.is_none_or(|session| session.id != id) {
            return false;
        }
        self.session = None;
        self.emit(QueueEvent::SessionEnded(id));
        true
    }

    /// 영역 선택이 시작되거나(`true`) 끝·취소됐다(`false`). 선택 취소는 세션을 끝내지 않는다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called by the capture backend"))]
    pub(crate) fn set_selecting(&mut self, id: SessionId, selecting: bool) -> bool {
        match &mut self.session {
            Some(session) if session.id == id => {
                session.selecting = selecting;
                true
            }
            _ => false,
        }
    }

    /// 캡처 결과를 대기열 끝에 넣는다. 결과는 worker가 PNG를 디코드해 확인한 파일이다. 대기열
    /// 폴더로 옮긴 뒤에만 `Added`를 낸다. 받지 않으면 파일을 지운다.
    #[cfg_attr(not(test), expect(dead_code, reason = "called for queue captures"))]
    pub(crate) fn admit_capture(
        &mut self,
        session: SessionId,
        file: OwnedCaptureFile,
    ) -> Result<ItemId, CaptureRejected> {
        if self.session.is_none_or(|current| current.id != session) {
            return Err(CaptureRejected::SessionEnded);
        }
        let Some(root) = self.root.clone() else {
            let error = std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no Tasty home for the capture queue",
            );
            self.emit(QueueEvent::CaptureFailed(error.to_string()));
            return Err(CaptureRejected::Store(error));
        };
        self.next_item += 1;
        let id = ItemId(self.next_item);
        let destination = root.join(format!("{}{}.png", self.prefix, id.0));
        let moved = std::fs::create_dir_all(&root)
            .and_then(|()| std::fs::rename(file.path(), &destination));
        if let Err(error) = moved {
            self.emit(QueueEvent::CaptureFailed(error.to_string()));
            return Err(CaptureRejected::Store(error));
        }
        // 이유: 옮긴 파일은 이제 저장소 항목이 소유한다. 히스토리에서 지울 때와 저장소가 끝날 때 지운다.
        drop(file.into_path());
        self.items.insert(
            id,
            Item {
                original: destination,
                place: Place::Queued,
                result_unknown: false,
            },
        );
        self.queue.push(id);
        self.emit(QueueEvent::Added(id));
        Ok(id)
    }
}

/// 대기열과 히스토리는 프로세스와 함께 사라지므로 남은 항목의 파일을 모두 지운다.
impl Drop for ScreenshotQueue {
    fn drop(&mut self) {
        for item in self.items.values() {
            remove_owned_file(&item.original);
        }
    }
}

/// 지우지 못하면 경로를 남긴다. 다음 시작의 회수가 다시 지운다.
fn remove_owned_file(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(
            path = %path.display(),
            %error,
            "capture queue file not removed"
        ),
    }
}

/// 프로세스 번호, 여는 시각, 프로세스 안에서 연 순서로 저장소마다 다른 파일 이름 접두를 만든다.
fn owner_prefix() -> String {
    static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let opened = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("capture-{}-{started}-{opened}-", std::process::id())
}

/// 대기열 폴더의 일반 파일 가운데 이 저장소의 접두가 아닌 것만 지운다. 폴더·링크는 건드리지
/// 않는다. 대기열 폴더 자체가 링크면 그 대상을 지우지 않도록 청소하지 않는다.
fn sweep_leftovers(root: &Path, own_prefix: &str) {
    match std::fs::symlink_metadata(root) {
        Ok(meta) if meta.file_type().is_dir() => {}
        Ok(_) => {
            tracing::warn!(root = %root.display(), "capture queue folder is not a plain folder; not swept");
            return;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(root = %root.display(), %error, "capture queue folder not inspected");
            return;
        }
    }
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(root = %root.display(), %error, "capture queue folder not listed");
            return;
        }
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && !entry.file_name().to_string_lossy().starts_with(own_prefix)
        {
            remove_owned_file(&entry.path());
        }
    }
}
