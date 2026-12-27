//! 이 crate 가 밖에 바라는 것: task 쪽, 저장소, 시계와 난수.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_contract::types::{TypeDefs, TypeSchema};

use crate::error::Failure;
use crate::record::{RUN_KEY_PREFIX, RunState, SlotReport};

/// 판까지 고정한 task. 판은 고쳐 쓰이지 않으므로 이 값이 가리키는 내용은 바뀌지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedTask {
    pub task_id: String,
    pub version: String,
}

/// 판 하나의 입력·출력 타입. 자리를 잇는 데 필요한 것만 담는다.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskContract {
    /// `input`·`output` 이 참조하는 이름 있는 타입.
    pub types: TypeDefs,
    /// 입력이 없는 task 는 unit 이다.
    pub input: TypeSchema,
    pub output: TypeSchema,
    /// 끝난 뒤에도 읽을 수 있는 세션 값의 타입. 세션을 쓰지 않거나 끝나면 닫는 task 는 없다.
    pub session: Option<TypeSchema>,
}

/// 요소 타입 입력 필드에 이을 풀 요소의 출처.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ElementFrom {
    /// 풀에서 새로 받는다.
    Take {
        pool: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<Value>,
    },
    /// 이미 받아 둔 요소.
    Held { pool: String, id: String },
    /// 끝난 task 실행이 쥐고 있는 요소를 넘겨받는다. `field` 는 그 실행의 입력 필드다. 그 실행에 요소가
    /// 없으면 받는 실행은 실패한다.
    Handover { task_run: String, field: String },
}

/// task 실행 요청. 요청한 쪽이 누구인지는 담지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunRequest {
    /// 뜻 없는 난수. 같은 키의 요청은 실행 하나다.
    pub key: String,
    pub task: PinnedTask,
    /// 타입 검사를 마치고 기본값을 채운 입력. 요소 타입 필드는 빠져 있다. int64 는 JSON 숫자다.
    pub input: Value,
    /// 요소 타입 입력 필드와 그 출처.
    pub elements: BTreeMap<String, ElementFrom>,
    /// 실행이 성공해도 풀에 돌려주지 않을 요소 필드.
    pub keep: Vec<String>,
    /// 이 머신에서 돌린다. 아니면 task 쪽이 머신을 골라 맡길 수 있다.
    pub here: bool,
}

/// 한 머신에서 함께 돌릴 자리들의 요청. 맡은 쪽은 이 정의를 실행 하나로 돌린다([`crate::Prepared::entrusted`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BundleRequest {
    /// 뜻 없는 난수. 같은 키의 요청은 실행 하나다.
    pub key: String,
    /// 맡길 정의. 도는 자리의 `task` 는 task id 이고, 판은 [`Self::tasks`] 에 있다.
    pub definition: Value,
    /// 도는 자리마다의 task 와 그 연결.
    pub tasks: BTreeMap<String, BundleTask>,
    /// 정의의 실행 입력과, 이미 끝난 자리의 끝난 모양.
    pub inputs: Value,
    /// 이 머신이 쥔 풀 요소와, 그 내용을 값으로 받을 실행 입력의 이름. 실행이 끝날 때까지 쥔다.
    pub elements: BTreeMap<String, ElementFrom>,
    /// 앞 회차의 요소는 풀로 돌아갔으므로 [`Self::elements`] 를 다시 받지 못한다.
    pub again: bool,
}

/// 맡길 묶음에서 도는 자리 하나.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BundleTask {
    pub task: PinnedTask,
    /// 요소가 아니라 그 내용을 값으로 받는 입력 필드. 정의의 그 입력은 `json` 이다.
    pub values: BTreeSet<String>,
    /// 새로 요소를 받을 풀.
    pub pools: BTreeSet<String>,
    /// 세션을 이어받을 수 있는 앞 자리.
    pub sessions: BTreeSet<String>,
    /// 맡기자마자 열린다.
    pub opens: bool,
    /// 맡기기 전에 끝났다. 정의에는 있지만 돌지 않는다.
    pub ended: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskRunState {
    Ready,
    Running,
    /// 결과를 알 수 없다. 종결이 아니다.
    Unknown,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskRunState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskRunState::Succeeded | TaskRunState::Failed | TaskRunState::Cancelled
        )
    }
}

/// task 실행의 지금 상태와 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskRunReport {
    pub state: TaskRunState,
    /// 지금 회차.
    pub attempt_id: Option<String>,
    /// 명령이 낸 종료 코드. 명령을 돌리지 않는 task 에는 없다.
    pub exit_code: Option<i32>,
    /// 확정된 출력. unit 출력은 `Some(null)` 이다. int64 는 JSON 숫자다.
    pub output: Option<Value>,
    /// 실행이 쓴 세션 값. 실패한 실행도 세션에 닿았으면 싣는다.
    pub session: Option<Value>,
    pub error: Option<Failure>,
    /// 묶음을 맡긴 실행이면 그 안의 자리마다의 지금 상태. [`Self::attempt_id`] 회차의 것이다.
    pub slots: BTreeMap<String, SlotReport>,
}

/// task 쪽이 지금 답하지 못한다. 같은 물음을 다시 해도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable(pub String);

/// task 내용을 저장하지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// 내용이 틀렸다. `location` 은 내용 안의 JSON Pointer 다.
    Invalid {
        message: String,
        location: String,
    },
    Unavailable(Unavailable),
}

/// 이 머신에 매이지 않은 workflow 의 task 가 도는 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// 실행을 만든 머신이 직접 돌린다.
    Here,
    /// 머신을 골라 맡긴다.
    Away {
        /// 이어받을 세션이 있는 입력의 위치. 새 세션을 열거나 세션을 쓰지 않으면 없다.
        session: Option<String>,
    },
}

/// 네트워크의 머신에 맡길 수 없는 task 와 그 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub message: String,
    /// task 내용 안의 JSON Pointer.
    pub location: String,
}

/// task 정의와 task 실행. task 쪽이 구현한다. 실행 id 와 요청 키는 저장 키에 쓸 수 있는 글자
/// (`[a-z0-9._-]`)여야 한다.
pub trait TaskRuns {
    /// 내용을 저장하고 그 task id 를 돌려준다. 같은 내용이면 같은 id 다.
    fn save(&self, content: &Value) -> Result<String, SaveError>;
    /// task 의 지금 판. 그런 task 가 없으면 없다.
    fn pin(&self, task_id: &str) -> Result<Option<PinnedTask>, Unavailable>;
    fn contract(&self, task: &PinnedTask) -> Result<TaskContract, Unavailable>;
    /// 이 머신에 매이지 않은 workflow 에서 그 task 가 도는 곳. 둘 수 없는 task 면 까닭이다. 자리의 연결이 아니라
    /// task 의 내용만 본다.
    fn placeable(&self, task: &PinnedTask) -> Result<Result<Place, Refused>, Unavailable>;
    /// 실행을 요청하고 실행 id 를 받는다. 같은 키로 이미 만든 실행이 있으면 그것을 돌려준다. 실행하지
    /// 못할 까닭이 있으면 실행이 실패로 끝나고, 이 호출의 오류는 답하지 못했다는 뜻뿐이다.
    fn request(&self, request: &RunRequest) -> Result<String, Unavailable>;
    /// 자리의 묶음을 한 머신에 맡기는 실행을 요청하고 실행 id 를 받는다. [`Self::request`] 와 같은 규칙이다.
    ///
    /// 맡긴 실행이 끝나고 그 결과가 왔으면 이 실행은 성공이다. 자리의 성공과 실패는 [`TaskRunReport::slots`] 에
    /// 있다. 맡긴 실행을 확인할 수 없어 스스로 새 회차를 열면 [`TaskRunReport::attempt_id`] 가 바뀌고 모든 자리가
    /// 다시 돈다.
    fn entrust(&self, request: &BundleRequest) -> Result<String, Unavailable>;
    /// 그 키로 만든 실행. 만든 적이 없으면 `Ok(None)` 이고, 확인하지 못했으면 오류다.
    fn find(&self, key: &str) -> Result<Option<String>, Unavailable>;
    fn status(&self, task_run: &str) -> Result<TaskRunReport, Unavailable>;
    /// 그 실행의 기록이 남아 있는가. 끝난 지 오래된 기록은 task 쪽이 지운다.
    fn exists(&self, task_run: &str) -> Result<bool, Unavailable>;
    /// 그 실행이 띄운 프로세스의 종료가 확인됐는가. 취소한 실행은 프로세스보다 먼저 끝난 것으로 적힌다. 쥐고 있는
    /// 요소는 보지 않는다. 없는 실행이면 참이다.
    fn processes_ended(&self, task_run: &str) -> Result<bool, Unavailable>;
    /// 이미 끝난 실행이면 아무 일도 하지 않는다.
    fn cancel(&self, task_run: &str) -> Result<(), Unavailable>;
    /// 묶음을 맡긴 실행의 밖의 자리에 끝난 모양을 채운다. `inputs` 는 자리 id 마다의 [`crate::Outcome`] 이다. 이미
    /// 채운 자리에 같은 값을 다시 채워도 된다. 맡은 머신을 기다리지 않는다. 아직 전하지 못했으면 오류이고, 전한 뒤에
    /// 다시 부르면 성공이다.
    fn fill(&self, task_run: &str, inputs: &Value) -> Result<(), Unavailable>;
    /// 묶음을 맡긴 실행을 아직 어느 머신도 맡지 않았으면 거둔다. 참이면 그 실행은 취소로 끝났고 앞으로도 맡기지
    /// 않는다. 머신에 보냈거나 끝난 실행이면 그대로 두고 거짓이다.
    fn withdraw(&self, task_run: &str) -> Result<bool, Unavailable>;
    /// 묶음을 맡긴 실행의 자리 하나를 맡은 머신에서 취소한다. 이미 끝난 자리면 아무 일도 하지 않는다. 끝났는지는
    /// [`TaskRunReport::slots`] 로 본다. 맡은 머신의 답을 기다리므로 엔진은 부르지 않고, [`crate::Cancel::There`] 를
    /// 받은 쪽이 따로 띄운 스레드에서 부른다.
    fn cancel_slot(&self, task_run: &str, slot: &str) -> Result<(), Unavailable>;
    /// 끝났거나 결과를 알 수 없는 실행에 새 회차를 연다. 입력과 요소의 출처는 처음 요청한 그대로다.
    ///
    /// 성공하지 못하고 끝난 실행의 요소는 받은 길과 상관없이 이미 풀로 돌아갔다. 그래서 새 회차는 요소를
    /// 출처에서 다시 받는다. `Take` 는 풀에서 새로 받고, `Held` 와 `Handover` 는 받을 요소가 남아 있지 않아
    /// 실패한다. 실행이 끝나지 않은 채 스스로 다시 시도하는 회차는 쥐고 있는 요소를 그대로 쓴다.
    fn retry(&self, task_run: &str) -> Result<(), Unavailable>;
    /// 성공한 실행이 쥐고 있는 요소를 풀에 돌려준다. 이미 돌려줬거나 다른 실행이 넘겨받은 요소면 아무 일도
    /// 하지 않는다. 성공하지 못하고 끝난 실행의 요소는 task 쪽이 스스로 돌려주므로 역시 아무 일도 하지 않는다.
    /// 성공은 돌려준 것이 저장된 뒤의 답이다. 오류면 다시 부른다. 없는 실행이면 오류다. 요소를 쥔 실행의 기록은
    /// 지워지지 않으므로, 그 실행이 없으면([`Self::exists`]) 돌려줄 것도 없다.
    ///
    /// 넘겨받기로 요청한 실행은 요소를 받기 전에 끝날 수도 있으므로, 엔진은 그 실행이 끝나면 결과와 상관없이
    /// 앞 실행에 이것을 부른다.
    fn release(&self, task_run: &str, field: &str) -> Result<(), Unavailable>;
}

/// 저장소 쓰기 하나.
#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    Put { key: String, value: Value },
    Delete { key: String },
}

impl Write {
    pub fn key(&self) -> &str {
        match self {
            Write::Put { key, .. } | Write::Delete { key } => key,
        }
    }

    /// 실행 기록을 쓰거나 지우는 것이면 그 실행의 id 와, 쓴 뒤에 열려 있는지.
    pub fn leaves_run_open(&self) -> Option<(&str, bool)> {
        let run_id = self.key().strip_prefix(RUN_KEY_PREFIX)?;
        let open = match self {
            Write::Put { value, .. } => value["state"] == serde_json::json!(RunState::Open),
            Write::Delete { .. } => false,
        };
        Some((run_id, open))
    }
}

/// workflow 실행 기록의 저장소. 키는 `[a-z0-9._-]` 로 된 256바이트 이하 문자열이다.
pub trait RunStore {
    fn get(&self, key: &str) -> Result<Option<Value>, String>;
    /// 여러 키를 한 번에 읽는다. 답은 준 순서대로다.
    fn get_many(&self, keys: &[String]) -> Result<Vec<Option<Value>>, String> {
        keys.iter().map(|key| self.get(key)).collect()
    }
    /// 접두사로 시작하는 기록 전체. 키 순서로 준다. 저장소의 기록이 많으면 오래 걸린다.
    fn list(&self, prefix: &str) -> Result<Vec<(String, Value)>, String>;
    /// 쓰기 전부를 한 묶음으로 확정한다. 오류면 하나도 남지 않는다.
    fn commit(&mut self, writes: Vec<Write>) -> Result<(), String>;
    /// 기록 하나의 크기 상한(바이트).
    fn entry_max_bytes(&self) -> usize;
}

/// 시계와 난수.
pub trait Host {
    fn now_ms(&self) -> u64;
    /// 겹치지 않는 난수 키.
    fn new_key(&self) -> String;
}
