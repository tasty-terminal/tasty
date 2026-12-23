//! 자원 풀 관리자 — 빈 요소를 고르고, 배정의 주인을 기억하고, 반납을 받는다.
//!
//! 정의는 요청 때마다 데이터 홈의 `pools/<이름>.json` 에서 읽는다([`tasty_agent::pool`]). 요소 목록의
//! 정본은 읽기 스크립트의 출력(없으면 정의의 고정 목록)이고, 여기에는 배정만 둔다.
//!
//! 배정의 주인은 셋 가운데 하나다([`Owner`]). task 의 입력 필드, 터미널(Tasty 의 surface 나 바깥 셸
//! 프로세스), 그리고 다른 머신이 맡긴 실행을 접수하는 동안의 임시 주인이다. 요소는 언제나 주인 하나에만
//! 이어지고, 주인을 바꾸는 것은 [`PoolManager::transfer`] 뿐이다.
//!
//! 배정 표는 `pools/.assignments.json` 에도 쓴다. 호스트가 다시 뜨면 task 의 배정은 그대로 이어지고(러너가
//! task id 로 찾는다), 터미널의 배정은 프로세스를 적은 것만 그 프로세스가 살아 있고(생사를 판정하지 못할 때
//! 포함) 사용 시간이 남았을 때 남는다. 문제 표시는 메모리에만 있다.
//!
//! 스크립트를 실행하므로 배정·목록·반납 뒤 정리는 끝날 때까지 막힌다. 메인 루프에서 부르지 않는다.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_agent::platform::process_start::same_process_checked;
use tasty_agent::pool::{
    PoolDef, PoolDefError, PoolElement, PoolScript, parse_create_output, parse_read_output,
    script_input,
};

use crate::script_exec::{self, ScriptFailureKind, ScriptRequest, ScriptStop};

/// 빈 요소가 없어 기다리는 요청이 목록을 다시 읽는 간격. 그 사이 반납이나 문제 표시 해제가 있으면 바로
/// 다시 읽는다.
const RECHECK: Duration = crate::runner_thread::TICK_INTERVAL;
/// 터미널 주인의 생존과 사용 시간을 다시 보는 간격.
const REAP_INTERVAL: Duration = Duration::from_secs(1);
/// 배정 표 파일. 풀 이름으로 쓸 수 없는 이름이라 정의 파일과 겹치지 않는다.
const ASSIGNMENTS_FILE: &str = ".assignments.json";

static POISON_REPORTED: AtomicBool = AtomicBool::new(false);
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn recover_mutex<T>(result: std::sync::LockResult<MutexGuard<'_, T>>) -> MutexGuard<'_, T> {
    tasty_utils::poison::recover_mutex(result, "pool manager", &POISON_REPORTED)
}

/// 터미널 주인. surface 가 닫히거나, 프로세스가 끝나거나, 사용 시간이 다하면 배정이 풀린다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalOwner {
    /// 요청한 Tasty surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<u32>,
    /// Tasty 밖에서 요청한 셸 프로세스와 그 시작 시각.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// 사용 시간이 끝나는 시각. 배정이 끝난 때부터 센다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    /// 요청한 사용 시간. 배정이 끝나면 그때부터 센 [`Self::expires_at_ms`] 로 바뀌고 비워진다. 줄에서
    /// 기다리거나 풀 스크립트가 도는 시간은 사용 시간에 넣지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_ms: Option<u64>,
}

/// 배정의 주인.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Owner {
    /// task 의 요소 입력 필드 하나(`slot`).
    Task {
        workspace_id: u32,
        task_id: String,
        slot: String,
    },
    Terminal(TerminalOwner),
    /// 다른 머신이 맡긴 실행을 접수하는 동안의 임시 주인. 접수되면 task 로 옮기고, 저장하지 않는다.
    Admission {
        id: u64,
    },
}

impl Owner {
    pub fn task(workspace_id: u32, task_id: &str, slot: &str) -> Self {
        Owner::Task {
            workspace_id,
            task_id: task_id.to_string(),
            slot: slot.to_string(),
        }
    }

    /// 온 순서대로 받는 줄에 서는 바깥 요청인가.
    fn is_terminal(&self) -> bool {
        matches!(self, Owner::Terminal(_))
    }

    /// 목록과 응답에 싣는 모양.
    pub fn view(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// 배정을 받지 못한 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcquireError {
    /// 정의가 없거나 읽을 수 없다.
    Definition(PoolDefError),
    /// 빈 요소가 없고 더 만들 수도 없다. 기다리면 생길 수 있다.
    Unavailable,
    /// 기다리는 시한이 지났다.
    TimedOut,
    /// 스크립트가 실패했거나 약속한 출력을 내지 않았다.
    Script {
        action: &'static str,
        message: String,
    },
    /// 요청한 쪽이 끝났거나 요청이 중단됐다.
    Cancelled,
    /// 다른 요청이 그 풀의 목록을 읽거나 고르는 중이다. 차례를 기다리지 않는 요청만 받는다.
    Busy,
    /// 배정 표 파일을 읽거나 쓰지 못했다. 같은 요소를 두 번 내주지 않도록 배정하지 않는다.
    Store(String),
    /// 그 풀은 배정하는 동안 스크립트를 실행한다. 스크립트를 실행하지 않기로 한 요청만 받는다.
    Scripted,
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::Definition(e) => e.fmt(f),
            AcquireError::Unavailable => f.write_str("no free element in the pool"),
            AcquireError::TimedOut => {
                f.write_str("no element became free before the wait limit passed")
            }
            AcquireError::Script { action, message } => {
                write!(f, "pool '{action}' script failed: {message}")
            }
            AcquireError::Cancelled => f.write_str("the request was cancelled"),
            AcquireError::Busy => f.write_str("another request is reading the pool"),
            AcquireError::Store(message) => f.write_str(message),
            AcquireError::Scripted => f.write_str("the pool runs scripts while it assigns"),
        }
    }
}

impl std::error::Error for AcquireError {}

/// 목록에 보이는 요소의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementState {
    Free,
    /// 갱신 스크립트로 준비하는 중이다.
    Preparing,
    Assigned,
    /// 반납됐고 삭제 판정이 끝나지 않았다.
    Releasing,
    /// 갱신이나 삭제가 실패해 배정에서 뺐다.
    Fault,
}

/// 목록의 요소 하나.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ElementView {
    pub id: String,
    pub value: Value,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub same_machine: bool,
    pub state: ElementState,
    /// 배정받은 주인.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<Value>,
    /// 지금 주인이 받은 시각.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fault: Option<String>,
}

/// 목록의 풀 하나.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PoolView {
    pub name: String,
    /// 등록한 스크립트(`create`·`read`·`update`·`delete`).
    pub scripts: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<u32>,
    pub elements: Vec<ElementView>,
    /// 자리가 나기를 기다리는 터미널 요청 수.
    pub waiting: usize,
    /// 정의나 요소 목록을 읽지 못한 이유.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// task 가 쥔 요소 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub workspace_id: u32,
    pub task_id: String,
    pub slot: String,
    pub pool: String,
    pub element: PoolElement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Preparing,
    Held,
    /// 주인을 바꾸는 중이다. 새 주인이나 터미널이 요청한 반납을 파일에 쓰는 동안이고, 그동안 앞 주인의 것으로 보인다. 반납과 다른
    /// 주인 바꾸기는 받지 않는다.
    Moving,
    Settling,
}

impl Phase {
    /// 주인에게 이어져 있는가.
    fn is_held(self) -> bool {
        matches!(self, Phase::Held | Phase::Moving)
    }
}

struct Assignment {
    owner: Owner,
    value: Value,
    same_machine: bool,
    phase: Phase,
    since_ms: u64,
    /// workflow 제출을 접수하느라 임시 주인에게 옮기기 전에 쥐고 있던 터미널과 그 배정의 시각. 접수하지
    /// 못하면 그 배정이 아직 살아 있을 때 여기로 되돌린다. 임시 주인이 쥔 동안에만 있다.
    origin: Option<Origin>,
    /// 주인을 바꾸는 동안 관련된 surface 가 닫혔다. 바꾸기가 끝난 자리에서 처리한다.
    orphaned: bool,
    /// 받는 task 로 넘기는 것을 배정 표 파일에 쓰지 못해 앞 task 에 이어 둔 요소다. task 의 요소를 한꺼번에
    /// 돌려주는 정리([`PoolManager::release_task`])는 이 요소를 건드리지 않는다. 넘겼거나 이 요소를 짚어
    /// 반납하면 풀린다.
    owed: bool,
    /// 확정이 다시 센 사용 시간을 배정 표 파일에 쓰는 중이다. 그동안 메모리의 시각은 첫 쓰기의 것이라 다시 센
    /// 시각보다 이르다. 터미널을 살피는 스레드는 이 표시가 있는 배정을 그 이른 시각으로 반납하지 않는다.
    recounting: bool,
}

/// 접수하느라 요소를 내준 터미널과, 그 터미널이 받았던 배정의 시각.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    terminal: TerminalOwner,
    since_ms: u64,
    /// 임시 주인이 쥔 동안 그 터미널의 surface 가 닫혔다. 그 터미널의 배정은 끝난 것이라, 이 요소는 task 로
    /// 옮기지 않고 그 터미널로 되돌리지도 않는다. 원래 주인이 없던 요소(새로 받은 것)와 구분하려고 남긴다.
    closed: bool,
}

impl Origin {
    /// 그 터미널의 배정이 아직 살아 있는가(surface 가 열려 있고, 프로세스가 살아 있고, 사용 시간이 남았다).
    fn alive(&self, now_ms: u64) -> bool {
        !self.closed && terminal::terminal_alive(&self.terminal, now_ms)
    }
}

impl Assignment {
    fn element(&self, id: &str) -> PoolElement {
        PoolElement {
            id: id.to_string(),
            value: self.value.clone(),
            same_machine: self.same_machine,
        }
    }
}

#[derive(Default)]
struct PoolState {
    assigned: BTreeMap<String, Assignment>,
    /// 갱신·삭제가 실패한 요소와 그 이유. 지우는 요청이나 호스트 재시작으로만 없어진다.
    faults: BTreeMap<String, String>,
    /// 생성 스크립트로 만든 요소의 id. 만든 순서다. 줄일 때 뒤에서부터 지운다.
    created: Vec<String>,
    /// 자리가 나기를 기다리는 터미널 요청. 온 순서대로 준다.
    waiters: VecDeque<u64>,
    /// 요소 목록을 읽고 고르는 중이다. 한 풀에서 한 번에 하나만 한다.
    busy: bool,
    /// 배정이 풀리거나 문제 표시가 지워질 때마다 오른다.
    generation: u64,
}

/// 요청한 프로세스가 끝나면 그만둘 요청.
struct Watched {
    stop: Weak<ScriptStop>,
    pid: u32,
    started_at: Option<u64>,
}

#[derive(Default)]
struct State {
    pools: HashMap<String, PoolState>,
    /// 저장된 배정 표를 읽은 폴더.
    loaded: Option<PathBuf>,
    /// 저장된 배정 표를 읽지 못한 이유. 읽을 때까지 배정하지 않고 파일도 덮어쓰지 않는다.
    unreadable: Option<String>,
    /// surface 가 닫히면 그만둘 요청.
    closing: Vec<(u32, Weak<ScriptStop>)>,
    next_ticket: u64,
    /// 마지막으로 적은 배정 시각. 배정마다 다른 값을 주려고 늘 앞의 값보다 크게 준다.
    last_since: u64,
    /// 메모리의 표가 파일보다 앞서 있다(쓰지 못한 반납이나 되돌리기가 있다). 터미널을 살피는 스레드가 다시
    /// 쓴다.
    unsaved: bool,
    /// 반납 뒤 정리(삭제 판정)가 끝나지 않은 수.
    settling: usize,
    /// workspace 마다, 확보한 요소를 들고 계획을 저장하는 중인 접수의 수.
    admitting: HashMap<u32, usize>,
    /// (workspace, task id)마다, 끝난 그 task 의 요소를 정리하는 중인 호출의 수. 정리는 task 저장소에서 판정하고
    /// 그 뒤에 배정을 바꾸므로, 그 사이에 그 task 가 다시 시작되지 않게 러너가 본다.
    clearing: HashMap<(u32, String), usize>,
    watched: Vec<Watched>,
    reaper: bool,
}

struct Inner {
    /// 정의 폴더. 없으면 요청 때 데이터 홈에서 정한다.
    dir: Mutex<Option<PathBuf>>,
    state: Mutex<State>,
    changed: Condvar,
    /// 배정 표 파일을 쓰는 차례. 배정의 확정, 파일을 쓰는 주인 바꾸기, 터미널이 요청한 반납은 이 차례를 쥔 채 파일에
    /// 쓰고 메모리에 드러낸다.
    persist: Mutex<()>,
    /// 시험이 파일을 쓴 직후에 끼워 넣는 일. 쓰기와 공개 사이의 경합을 만든다.
    #[cfg(test)]
    after_write: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// 시험이 임시 파일을 쓴 뒤 이름을 바꾸기 직전에 끼워 넣는 일. 쓰는 동안 주인이 끝나는 경합을 만든다.
    #[cfg(test)]
    before_rename: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// 확정한 배정. 요소의 값과 주인, 배정 시각은 확정한 그 차례의 것이다.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub element: PoolElement,
    pub owner: Owner,
    /// 배정마다 다른 시각. 같은 주인이 같은 요소를 다시 받은 것과 가른다.
    pub since_ms: u64,
}

/// 풀 관리자. 복제본은 같은 배정 표를 가리킨다. 프로세스에 하나를 둔다.
#[derive(Clone)]
pub struct PoolManager {
    inner: Arc<Inner>,
}

impl Default for PoolManager {
    fn default() -> Self {
        Self {
            inner: Arc::new(Inner {
                dir: Mutex::new(None),
                state: Mutex::new(State::default()),
                changed: Condvar::new(),
                persist: Mutex::new(()),
                #[cfg(test)]
                after_write: Mutex::new(None),
                #[cfg(test)]
                before_rename: Mutex::new(None),
            }),
        }
    }
}

/// `busy` 를 쥔 동안의 표지. 버려지면 놓고 기다리는 쪽을 깨운다.
struct Busy<'a> {
    inner: &'a Inner,
    pool: &'a str,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut state = recover_mutex(self.inner.state.lock());
        if let Some(pool) = state.pools.get_mut(self.pool) {
            pool.busy = false;
        }
        drop(state);
        self.inner.changed.notify_all();
    }
}

/// 줄에 선 요청의 자리. 요청이 끝나면(확정했든 그만뒀든) 줄에서 빠진다.
struct InLine<'a> {
    pools: &'a PoolManager,
    pool: &'a str,
    ticket: u64,
}

impl Drop for InLine<'_> {
    fn drop(&mut self) {
        self.pools.leave(self.pool, self.ticket);
    }
}

/// 고르기의 결과. `created` 는 이번에 만든 요소다.
struct Selected {
    element: PoolElement,
    created: bool,
}

/// 요청이 기다리는 한계.
#[derive(Clone, Copy)]
struct Limits {
    /// 이 시각이 지나면 새 스크립트를 시작하지 않고 요소도 받지 않는다.
    deadline: Option<Instant>,
    /// 다른 요청이 풀을 읽는 중이면 차례를 기다리는가. 기다리지 않으면 [`AcquireError::Busy`] 다.
    waits_turn: bool,
    /// 풀 스크립트를 실행해도 되는가. 안 되는데 정의가 스크립트를 쓰면 [`AcquireError::Scripted`] 다.
    scripts: bool,
}

impl Limits {
    fn over(&self) -> bool {
        self.deadline.is_some_and(|at| Instant::now() >= at)
    }

    fn check(&self) -> Result<(), AcquireError> {
        if self.over() {
            Err(AcquireError::TimedOut)
        } else {
            Ok(())
        }
    }
}

impl PoolManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// 정의 폴더를 고정한다. 정하지 않으면 요청 때마다 데이터 홈의 `pools` 다.
    pub fn set_dir(&self, dir: PathBuf) {
        *recover_mutex(self.inner.dir.lock()) = Some(dir);
    }

    fn dir(&self) -> Result<PathBuf, PoolDefError> {
        if let Some(dir) = recover_mutex(self.inner.dir.lock()).clone() {
            return Ok(dir);
        }
        tasty_agent::pool::pools_dir().ok_or(PoolDefError::NoHome)
    }

    /// 배정 표를 읽은 뒤의 상태. 처음 쓸 때 저장된 배정을 되살린다. 읽지 못하면 그 이유를 적어 두고 다음에
    /// 다시 읽는다. 터미널의 배정을 되살렸으면 그 수명을 살피는 스레드도 띄운다.
    fn state(&self) -> MutexGuard<'_, State> {
        let dir = self.dir().ok();
        let mut state = recover_mutex(self.inner.state.lock());
        if let Some(dir) = dir
            && state.loaded.as_ref() != Some(&dir)
        {
            match Self::restore(&mut state, &dir) {
                Ok(terminals) => {
                    state.loaded = Some(dir);
                    state.unreadable = None;
                    if terminals {
                        Self::spawn_reaper(&self.inner, &mut state);
                    }
                }
                Err(message) => {
                    if state.unreadable.as_ref() != Some(&message) {
                        tracing::warn!("{message}");
                    }
                    state.unreadable = Some(message);
                }
            }
        }
        state
    }

    fn load(&self, pool: &str) -> Result<PoolDef, PoolDefError> {
        PoolDef::load(&self.dir()?, pool)
    }

    /// 온 순서대로 받는 줄에 선다. 요청이 도착한 자리에서 부르고, 받은 번호를 [`Self::acquire`] 에 넘긴다.
    pub fn enqueue(&self, pool: &str) -> u64 {
        let mut state = self.state();
        state.next_ticket += 1;
        let ticket = state.next_ticket;
        state
            .pools
            .entry(pool.to_string())
            .or_default()
            .waiters
            .push_back(ticket);
        ticket
    }

    /// 줄에서 빠진다. 줄에 선 요청을 시작하지 못했을 때 부른다. 이미 빠졌으면 효과가 없다.
    pub fn leave(&self, pool: &str, ticket: u64) {
        let mut state = self.state();
        if let Some(at) = state.pools.get_mut(pool) {
            at.waiters.retain(|t| *t != ticket);
        }
        drop(state);
        self.inner.changed.notify_all();
    }

    /// 요소 하나를 배정받는다. `ticket`([`Self::enqueue`])이 있으면 자리가 날 때까지 줄에서 기다리고,
    /// `deadline` 이 지나면 그만둔다(그 뒤로는 새 스크립트를 시작하지 않고 요소도 받지 않는다). 없으면 한
    /// 번만 본다. 기다리는 터미널 요청이 있으면 기다리지 않는 터미널 요청은 그 앞에서 가져가지 않는다.
    /// `stop` 이 켜지면 그만둔다. 줄에 선 요청은 배정이 확정될 때까지 줄의 자리를 지킨다. 그래서 뒤 요청은 앞
    /// 요청이 확정되거나 그만둔 뒤에야 풀을 본다.
    pub fn acquire(
        &self,
        pool: &str,
        owner: &Owner,
        input: Option<&Value>,
        ticket: Option<u64>,
        deadline: Option<Instant>,
        stop: &Arc<ScriptStop>,
    ) -> Result<PoolElement, AcquireError> {
        self.acquire_grant(pool, owner, input, ticket, deadline, stop)
            .map(|grant| grant.element)
    }

    /// [`Self::acquire`] 와 같되, 확정한 배정의 주인과 시각도 함께 돌려준다. 답을 만드는 쪽은 이 값만 쓴다.
    /// 확정 뒤에 표를 다시 읽으면 그 사이 같은 요소가 다시 배정된 것과 섞일 수 있다.
    pub fn acquire_grant(
        &self,
        pool: &str,
        owner: &Owner,
        input: Option<&Value>,
        ticket: Option<u64>,
        deadline: Option<Instant>,
        stop: &Arc<ScriptStop>,
    ) -> Result<Grant, AcquireError> {
        let limits = Limits {
            deadline: deadline.filter(|_| ticket.is_some()),
            waits_turn: true,
            scripts: true,
        };
        self.acquire_within(pool, owner, input, ticket, limits, stop)
    }

    /// 요소 하나를 한 번만 보고 배정받는다. 다른 요청이 그 풀을 읽거나 고르는 중이면 차례를 기다리지 않고
    /// [`AcquireError::Busy`] 로 답한다. 예산을 승인받은 채 요청하는 쪽(러너)이 쓴다. 풀이 스크립트를 실행하든
    /// 아니든 같다: 정의는 요청 때마다 다시 읽으므로, 차례가 곧 난다고 미리 볼 수 없다.
    ///
    /// `scripts` 가 거짓이면 풀 스크립트를 실행하지 않는다. 요청할 때 읽은 정의가 스크립트를 쓰면
    /// [`AcquireError::Scripted`] 로 답한다. 스크립트를 기다릴 수 없는 스레드(러너)가 쓴다: 스크립트를 쓰는지
    /// 미리 보고 스레드를 골랐더라도, 그 뒤에 정의가 바뀌었을 수 있다. 판정과 실행이 같은 정의를 본다.
    pub fn acquire_now(
        &self,
        pool: &str,
        owner: &Owner,
        input: Option<&Value>,
        scripts: bool,
        stop: &Arc<ScriptStop>,
    ) -> Result<PoolElement, AcquireError> {
        let limits = Limits {
            deadline: None,
            waits_turn: false,
            scripts,
        };
        self.acquire_within(pool, owner, input, None, limits, stop)
            .map(|grant| grant.element)
    }

    /// 다른 요청이 그 풀의 목록을 읽거나 고르는 중인가.
    pub fn turn_taken(&self, pool: &str) -> bool {
        self.state().pools.get(pool).is_some_and(|p| p.busy)
    }

    /// 요청 하나의 흐름: 줄의 맨 앞이 되기를 기다려 요소를 고르고 준비한 뒤([`Self::acquire_queued`])
    /// 확정한다([`Self::confirm`]). 줄의 자리는 확정하는 그 차례에 비우고, 그 전에 그만두면 여기서 비운다.
    fn acquire_within(
        &self,
        pool: &str,
        owner: &Owner,
        input: Option<&Value>,
        ticket: Option<u64>,
        limits: Limits,
        stop: &Arc<ScriptStop>,
    ) -> Result<Grant, AcquireError> {
        let _spot = ticket.map(|ticket| InLine {
            pools: self,
            pool,
            ticket,
        });
        {
            let state = self.state();
            if let Some(message) = state.unreadable.clone() {
                return Err(AcquireError::Store(message));
            }
            let queued = state.pools.get(pool).is_some_and(|p| !p.waiters.is_empty());
            if ticket.is_none() && queued && owner.is_terminal() {
                return Err(AcquireError::Unavailable);
            }
        }
        if owner.is_terminal() {
            self.start_reaper();
        }
        let prepared = self.acquire_queued(pool, owner, input, ticket, limits, stop)?;
        self.confirm(pool, prepared, ticket, limits, stop)
    }

    fn acquire_queued(
        &self,
        pool: &str,
        owner: &Owner,
        input: Option<&Value>,
        ticket: Option<u64>,
        limits: Limits,
        stop: &Arc<ScriptStop>,
    ) -> Result<PoolElement, AcquireError> {
        let over = || limits.over();
        loop {
            let seen = {
                let mut state = self.state();
                // 줄의 맨 앞이 될 때까지 기다린다.
                loop {
                    if stop.is_cancelled() {
                        return Err(AcquireError::Cancelled);
                    }
                    if over() {
                        return Err(AcquireError::TimedOut);
                    }
                    let at = state.pools.get(pool);
                    let front = at.and_then(|p| p.waiters.front().copied());
                    if ticket.is_none() || front == ticket {
                        break at.map(|p| p.generation).unwrap_or(0);
                    }
                    state = self.wait(state);
                }
            };
            match self.attempt(pool, owner, input, stop, limits) {
                Err(AcquireError::Unavailable) if ticket.is_some() => {
                    let recheck = Instant::now() + RECHECK;
                    let mut state = self.state();
                    loop {
                        if stop.is_cancelled() {
                            return Err(AcquireError::Cancelled);
                        }
                        if over() {
                            return Err(AcquireError::TimedOut);
                        }
                        let generation = state.pools.get(pool).map(|p| p.generation).unwrap_or(0);
                        if generation != seen || Instant::now() >= recheck {
                            break;
                        }
                        state = self.wait(state);
                    }
                }
                other => return other,
            }
        }
    }

    /// 바뀐 것이 있을 때까지 기다린다. 중단 신호는 깨우지 않으므로 [`RECHECK`] 마다 돌아온다.
    fn wait<'a>(&'a self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        match self.inner.changed.wait_timeout(state, RECHECK) {
            Ok((state, _)) => state,
            Err(poisoned) => {
                tasty_utils::poison::recover_poisoned(poisoned, "pool manager", &POISON_REPORTED).0
            }
        }
    }

    /// 한 번 시도한다. 갱신이 실패한 요소는 문제 표시를 하고 다른 빈 요소를 본다. 있는 빈 요소가 모두 갱신에
    /// 실패하면, 생성 스크립트가 있는 풀은 하나를 만들어 본다(요청마다 한 번). 그것도 갱신에 실패하거나 만들 수
    /// 없으면 빈 요소가 없다고 하지 않고 마지막 실패의 원인을 담아 실패한다. 기다려도 풀리지 않기 때문이다.
    fn attempt(
        &self,
        pool: &str,
        owner: &Owner,
        input: Option<&Value>,
        stop: &Arc<ScriptStop>,
        limits: Limits,
    ) -> Result<PoolElement, AcquireError> {
        let def = self.load(pool).map_err(AcquireError::Definition)?;
        if !limits.scripts && def.runs_scripts() {
            return Err(AcquireError::Scripted);
        }
        let mut failed: Option<(usize, String)> = None;
        loop {
            let selected = match self.select(&def, owner, input, stop, limits) {
                Ok(selected) => selected,
                Err(AcquireError::Unavailable) => {
                    let Some((count, message)) = failed else {
                        return Err(AcquireError::Unavailable);
                    };
                    return Err(AcquireError::Script {
                        action: "update",
                        message: format!(
                            "every free element ({count}) failed to prepare; the last one: {message}"
                        ),
                    });
                }
                Err(e) => return Err(e),
            };
            let element = selected.element;
            let Some(update) = &def.update else {
                return Ok(element);
            };
            if limits.over() {
                self.discard(pool, &element.id, selected.created);
                return Err(AcquireError::TimedOut);
            }
            let doc = script_input(&def.name, "update", Some(&element), input);
            match run_script(update, &doc, stop) {
                Ok(_) => return Ok(element),
                Err(failure) => {
                    if failure.kind == ScriptFailureKind::Cancelled {
                        self.discard(pool, &element.id, selected.created);
                        return Err(AcquireError::Cancelled);
                    }
                    let mut state = self.state();
                    let at = state.pools.entry(pool.to_string()).or_default();
                    at.assigned.remove(&element.id);
                    let message = failure.to_string();
                    tracing::warn!(
                        "pool '{pool}': update failed for element '{}', left out of assignment: {message}",
                        element.id
                    );
                    at.faults
                        .insert(element.id.clone(), format!("update: {message}"));
                    drop(state);
                    // 방금 만든 요소가 준비되지 않으면 또 만들지 않는다.
                    if selected.created {
                        return Err(AcquireError::Script {
                            action: "update",
                            message,
                        });
                    }
                    limits.check()?;
                    failed = Some((failed.map_or(1, |(count, _)| count + 1), message));
                }
            }
        }
    }

    /// 준비하려고 표시한 요소를 받지 않기로 했다. 있던 요소는 다시 빈 것으로 두고, 이번에 만든 요소는 반납된
    /// 것처럼 정리해 기준 개수를 넘으면 지운다.
    fn discard(&self, pool: &str, element_id: &str, created: bool) {
        let mut state = self.state();
        if created {
            let marked = Self::mark_settling(&mut state, pool, element_id);
            drop(state);
            if marked {
                self.settle(pool.to_string(), element_id.to_string());
            }
            return;
        }
        if let Some(at) = state.pools.get_mut(pool) {
            at.assigned.remove(element_id);
        }
        drop(state);
        self.inner.changed.notify_all();
    }

    /// 요소 목록을 읽고 빈 요소 하나를 이 주인의 것으로 표시한다. 없으면 만든다. 만들기를 거절당한 것은
    /// 기억하지 않는다: 다음 요청은 입력이 달라 받아들여질 수 있다.
    fn select(
        &self,
        def: &PoolDef,
        owner: &Owner,
        input: Option<&Value>,
        stop: &Arc<ScriptStop>,
        limits: Limits,
    ) -> Result<Selected, AcquireError> {
        let pool = def.name.as_str();
        let _busy = self.busy(pool, stop, limits)?;
        limits.check()?;
        let elements = self.elements(def, stop)?;
        let free = {
            let state = self.state();
            let at = state.pools.get(pool);
            elements.into_iter().find(|m| {
                at.is_none_or(|p| !p.assigned.contains_key(&m.id) && !p.faults.contains_key(&m.id))
            })
        };
        let (element, created) = match (free, &def.create) {
            (Some(element), _) => {
                limits.check()?;
                (element, false)
            }
            (None, Some(create)) => {
                limits.check()?;
                let doc = script_input(pool, "create", None, input);
                let out = run_script(create, &doc, stop).map_err(|f| script_error("create", f))?;
                let made = parse_create_output(&out).map_err(|message| AcquireError::Script {
                    action: "create",
                    message,
                })?;
                match made {
                    Some(element) => (element, true),
                    None => return Err(AcquireError::Unavailable),
                }
            }
            (None, None) => return Err(AcquireError::Unavailable),
        };
        let mut state = self.state();
        if let Some(message) = state.unreadable.clone() {
            return Err(AcquireError::Store(message));
        }
        let at = state.pools.entry(pool.to_string()).or_default();
        if at.assigned.contains_key(&element.id) || at.faults.contains_key(&element.id) {
            return Err(AcquireError::Script {
                action: "create",
                message: format!("printed element '{}', which is not free", element.id),
            });
        }
        if created {
            at.created.retain(|id| id != &element.id);
            at.created.push(element.id.clone());
        }
        at.assigned.insert(
            element.id.clone(),
            Assignment {
                owner: owner.clone(),
                value: element.value.clone(),
                same_machine: element.same_machine,
                phase: Phase::Preparing,
                since_ms: crate::runner_host::now_ms(),
                origin: None,
                orphaned: false,
                owed: false,
                recounting: false,
            },
        );
        Ok(Selected { element, created })
    }

    /// 그 풀의 목록 읽기·고르기 차례를 얻는다.
    fn busy<'a>(
        &'a self,
        pool: &'a str,
        stop: &ScriptStop,
        limits: Limits,
    ) -> Result<Busy<'a>, AcquireError> {
        let mut state = self.state();
        loop {
            if stop.is_cancelled() {
                return Err(AcquireError::Cancelled);
            }
            let at = state.pools.entry(pool.to_string()).or_default();
            if !at.busy {
                at.busy = true;
                return Ok(Busy {
                    inner: &self.inner,
                    pool,
                });
            }
            if !limits.waits_turn {
                return Err(AcquireError::Busy);
            }
            limits.check()?;
            state = self.wait(state);
        }
    }

    /// 지금 있는 요소 목록.
    fn elements(&self, def: &PoolDef, stop: &ScriptStop) -> Result<Vec<PoolElement>, AcquireError> {
        if let Some(elements) = &def.elements {
            return Ok(elements.clone());
        }
        let read = def
            .read
            .as_ref()
            .expect("a checked definition has an element source");
        let doc = script_input(&def.name, "read", None, None);
        let out = run_script(read, &doc, stop).map_err(|f| script_error("read", f))?;
        parse_read_output(&out).map_err(|message| AcquireError::Script {
            action: "read",
            message,
        })
    }

    /// 배정을 반납한다. 그 배정을 쥔 주인만 할 수 있다.
    pub fn release(&self, pool: &str, element_id: &str, owner: &Owner) -> Result<(), NotHeld> {
        self.release_if(pool, element_id, |held| held == owner)
    }

    /// 터미널이 쥔 배정을 반납한다. task 가 쥔 배정은 task 가 끝나야 풀린다.
    /// 배정 표 파일에서 그 배정을 지운 뒤에 반납한 것으로 한다. 지우지 못했으면 배정은 그 터미널의 것으로
    /// 남고 [`NotReleased::NotSaved`] 다. 쓰는 동안 배정은 주인을 바꾸는
    /// 중([`Phase::Moving`])이다. 목록에는 그 터미널의 것으로 보이고, 다른 반납과 주인 바꾸기를 받지 않는다.
    /// 쓰는 동안 그 surface 가 닫혔으면 그 배정은 끝난 것이라, 지우지 못했어도 풀로 돌려주고 반납한 것으로
    /// 답한다.
    pub fn release_terminal(&self, pool: &str, element_id: &str) -> Result<(), NotReleased> {
        self.release_written(pool, element_id, Owner::is_terminal)
    }

    /// [`Self::release`] 와 같되, 배정 표 파일에서 그 배정을 지운 뒤에만 반납한 것으로 답한다. 지우지 못했으면
    /// 배정은 `owner` 의 것으로 남는다. 그 배정을 다른 주인에게 옮기거나 반납하는 중이면 기다리지 않고
    /// [`NotReleased::NotSaved`] 로 답한다. 어느 쪽이든 다시 부르면 된다.
    pub fn release_saved(
        &self,
        pool: &str,
        element_id: &str,
        owner: &Owner,
    ) -> Result<(), NotReleased> {
        let moving = self
            .state()
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(element_id))
            .is_some_and(|a| a.phase == Phase::Moving && &a.owner == owner);
        if moving {
            return Err(NotReleased::NotSaved);
        }
        self.release_written(pool, element_id, |held| held == owner)
    }

    /// 배정 표 파일에서 지운 뒤에 반납하는 본체.
    fn release_written(
        &self,
        pool: &str,
        element_id: &str,
        allowed: impl Fn(&Owner) -> bool,
    ) -> Result<(), NotReleased> {
        let turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
            .filter(|a| a.phase == Phase::Held && allowed(&a.owner))
        else {
            return Err(NotReleased::NotHeld);
        };
        a.phase = Phase::Moving;
        let written = self.write_without(state, pool, element_id);
        let mut state = self.state();
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
        else {
            return Err(NotReleased::NotHeld);
        };
        a.phase = Phase::Held;
        // 쓰는 동안 그 surface 가 닫혔으면 그 배정은 끝났다. 지우지 못했어도 풀로 돌려준다.
        let orphaned = std::mem::take(&mut a.orphaned);
        if !written && !orphaned {
            return Err(NotReleased::NotSaved);
        }
        let _marked = Self::mark_settling(&mut state, pool, element_id);
        if written {
            drop(state);
        } else {
            self.sync(state);
        }
        drop(turn);
        self.settle(pool.to_string(), element_id.to_string());
        Ok(())
    }

    fn release_if(
        &self,
        pool: &str,
        element_id: &str,
        allowed: impl Fn(&Owner) -> bool,
    ) -> Result<(), NotHeld> {
        let mut state = self.state();
        let held = state
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(element_id))
            .is_some_and(|a| a.phase == Phase::Held && allowed(&a.owner));
        if !held {
            return Err(NotHeld);
        }
        let _marked = Self::mark_settling(&mut state, pool, element_id);
        drop(state);
        self.persist();
        self.settle(pool.to_string(), element_id.to_string());
        Ok(())
    }

    /// 조건에 맞는 배정을 모두 반납하고 반납한 (풀, 요소 id)를 돌려준다. 반납할 것을 고르는 그 차례에
    /// `first` 를 먼저 한다. 메모리에서 먼저 정리 중으로 바꾸고 파일을 쓰며, 쓰지 못한 것은 터미널을 살피는
    /// 스레드가 다시 쓴다.
    fn release_after(
        &self,
        first: impl FnOnce(&mut State),
        matches: impl Fn(&Assignment) -> bool,
    ) -> Vec<(String, String)> {
        let mut state = self.state();
        first(&mut state);
        let held: Vec<(String, String)> = state
            .pools
            .iter()
            .flat_map(|(name, pool)| {
                pool.assigned
                    .iter()
                    .filter(|(_, a)| a.phase == Phase::Held && matches(a))
                    .map(move |(id, _)| (name.clone(), id.clone()))
            })
            .collect();
        for (pool, id) in &held {
            let _marked = Self::mark_settling(&mut state, pool, id);
        }
        drop(state);
        if !held.is_empty() {
            self.persist();
        }
        for (pool, id) in &held {
            self.settle(pool.clone(), id.clone());
        }
        held
    }

    /// task 가 쥔 요소를 모두 반납한다. 반납한 (풀, 요소 id)를 돌려준다. 받는 task 로 넘기는 것을 쓰지 못해
    /// 이어 둔 요소([`Moved::NotSaved`])는 반납하지 않는다. 그 요소는 넘기거나 [`Self::release`] 로 짚어
    /// 반납한다.
    pub fn release_task(&self, workspace_id: u32, task_id: &str) -> Vec<(String, String)> {
        self.release_after(
            |_| {},
            |a| {
                !a.owed
                    && matches!(&a.owner, Owner::Task { workspace_id: w, task_id: t, .. }
                        if *w == workspace_id && t == task_id)
            },
        )
    }

    /// 문제 표시를 지운다. `element_id` 가 없으면 그 풀의 표시를 모두 지운다. 지운 수를 돌려준다.
    pub fn clear_fault(&self, pool: &str, element_id: Option<&str>) -> usize {
        let mut state = self.state();
        let Some(at) = state.pools.get_mut(pool) else {
            return 0;
        };
        let before = at.faults.len();
        match element_id {
            Some(id) => drop(at.faults.remove(id)),
            None => at.faults.clear(),
        }
        let cleared = before - at.faults.len();
        if cleared > 0 {
            at.generation += 1;
        }
        drop(state);
        self.inner.changed.notify_all();
        cleared
    }

    /// 배정이 풀리거나 문제 표시가 지워질 때마다 오르는 수. 받지 못한 요청이 다시 볼 때를 정하는 데 쓴다.
    pub fn generation(&self, pool: &str) -> u64 {
        self.state().pools.get(pool).map_or(0, |p| p.generation)
    }

    /// 배정하는 동안 스크립트를 실행하는 풀인가.
    pub fn runs_scripts(&self, pool: &str) -> Result<bool, PoolDefError> {
        self.load(pool).map(|def| def.runs_scripts())
    }

    /// 저장된 배정 표를 읽지 못해 배정을 미루는 이유. 읽었으면 없다.
    pub fn store_fault(&self) -> Option<String> {
        self.state().unreadable.clone()
    }

    /// 반납 뒤 정리가 모두 끝날 때까지 기다린다. `timeout` 안에 끝나지 않으면 `false` 다.
    pub fn wait_settled(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.state();
        while state.settling > 0 {
            if Instant::now() >= deadline {
                return false;
            }
            state = self.wait(state);
        }
        true
    }
}

/// 그 주인이 쥐지 않은 배정을 반납하려 했다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotHeld;

/// 파일에서 지운 뒤에 답하는 반납이 되지 않은 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReleased {
    /// 그 주인이 쥔 배정이 아니다.
    NotHeld,
    /// 배정 표 파일에서 지우지 못했다. 배정은 그 주인의 것으로 남아 있다.
    NotSaved,
}

pub use owner::{AdmissionGate, ClearingTask, Moved, MovedAll};

#[cfg(test)]
impl PoolManager {
    /// 배정 표 파일을 쓴 직후마다 `f` 를 부른다. 쓰는 차례를 쥔 채로 부른다.
    pub(crate) fn after_write(&self, f: impl Fn() + Send + Sync + 'static) {
        *recover_mutex(self.inner.after_write.lock()) = Some(Arc::new(f));
    }

    /// 배정 표의 임시 파일을 쓴 뒤 이름을 바꾸기 직전마다 `f` 를 부른다.
    pub(crate) fn before_rename(&self, f: impl Fn() + Send + Sync + 'static) {
        *recover_mutex(self.inner.before_rename.lock()) = Some(Arc::new(f));
    }
}

fn script_error(action: &'static str, failure: script_exec::ScriptFailure) -> AcquireError {
    if failure.kind == ScriptFailureKind::Cancelled {
        return AcquireError::Cancelled;
    }
    AcquireError::Script {
        action,
        message: failure.to_string(),
    }
}

fn run_script(
    script: &PoolScript,
    stdin: &Value,
    stop: &ScriptStop,
) -> Result<String, script_exec::ScriptFailure> {
    script_exec::run(
        ScriptRequest {
            command: script.command.clone(),
            cwd: script.cwd.as_ref().map(PathBuf::from),
            stdin: stdin.to_string().into_bytes(),
            timeout: Duration::from_millis(script.timeout_ms),
        },
        stop,
    )
}

mod owner;
mod persist;
mod settle;
mod terminal;
mod view;

#[cfg(test)]
pub(crate) mod fixture;

#[cfg(test)]
#[path = "tests/pool_tests.rs"]
mod tests;
