//! 이 crate 가 밖에 바라는 것: task 쪽, 저장소, 시계와 난수.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_contract::types::{TypeDefs, TypeSchema};

use crate::error::Failure;
use crate::record::{RUN_KEY_PREFIX, RunState};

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
    /// 확정된 출력. unit 출력은 `Some(null)` 이다. int64 는 JSON 숫자다.
    pub output: Option<Value>,
    /// 실행이 쓴 세션 값. 실패한 실행도 세션에 닿았으면 싣는다.
    pub session: Option<Value>,
    pub error: Option<Failure>,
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
    /// 그 task 를 네트워크의 머신에 맡길 수 있는가. 자리의 연결이 아니라 task 의 내용만 본다.
    fn placeable(&self, task: &PinnedTask) -> Result<Result<(), Refused>, Unavailable>;
    /// 실행을 요청하고 실행 id 를 받는다. 같은 키로 이미 만든 실행이 있으면 그것을 돌려준다. 실행하지
    /// 못할 까닭이 있으면 실행이 실패로 끝나고, 이 호출의 오류는 답하지 못했다는 뜻뿐이다.
    fn request(&self, request: &RunRequest) -> Result<String, Unavailable>;
    /// 그 키로 만든 실행. 만든 적이 없으면 `Ok(None)` 이고, 확인하지 못했으면 오류다.
    fn find(&self, key: &str) -> Result<Option<String>, Unavailable>;
    fn status(&self, task_run: &str) -> Result<TaskRunReport, Unavailable>;
    /// 그 실행의 기록이 남아 있는가. 끝난 지 오래된 기록은 task 쪽이 지운다.
    fn exists(&self, task_run: &str) -> Result<bool, Unavailable>;
    /// 이미 끝난 실행이면 아무 일도 하지 않는다.
    fn cancel(&self, task_run: &str) -> Result<(), Unavailable>;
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
