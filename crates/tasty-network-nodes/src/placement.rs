//! workflow를 돌리는 쪽이 네트워크의 머신에 workflow를 맡기는 자리.
//!
//! 맡기는 것은 workflow 하나이고, 맡긴 쪽이 정한 요청 키로만 가리킨다. 맡은 머신은 그 workflow를 자기 것과
//! 똑같이 돌리며, 맡긴 쪽의 workflow나 task를 모른다. 그래서 이 trait에는 task나 실행을 가리키는 값이 없다.
//! 제출의 내용과 읽은 상태는 맡은 머신의 workflow 요청이 받고 답하는 JSON이고, 여기서는 해석하지 않는다.
//!
//! 요청은 모두 다른 머신의 답을 기다린다. 화면을 그리거나 명령을 처리하는 스레드에서 부르지 않는다.

use serde_json::Value;

use crate::offer::Needs;
use crate::results::Report;

/// 맡겨 볼 머신 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// 기기 ID. 이 trait의 요청이 머신을 가리키는 값이다.
    pub device_id: String,
    /// 사람에게 보이는 이름.
    pub name: String,
}

/// 머신을 고른 결과. 자원을 잡아 둔 것이 아니라서 맡은 머신이 제출을 거절할 수 있다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    /// 지금 받을 수 있다고 답한 머신을 맡겨 볼 순서로 둔다. 앞 머신이 거절하면 다음 머신에 맡긴다.
    pub ready: Vec<Candidate>,
    /// 지금 받을 수 없는 머신과 그 까닭.
    pub notes: Vec<String>,
}

/// 요청 하나의 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// 그 머신에 닿지 않았다. 아무것도 실행되지 않았고 그대로 다시 보내도 된다.
    NotSent(String),
    /// 보냈지만 답을 받지 못했다. 실행됐는지 알 수 없다.
    NoAnswer(String),
    /// 그 머신이 오류로 답했다. 뜻은 코드와 `data`가 정한다.
    Answered {
        code: i64,
        message: String,
        data: Option<Value>,
    },
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSent(why) => write!(f, "not reached: {why}"),
            Self::NoAnswer(why) => write!(f, "no answer: {why}"),
            Self::Answered { code, message, .. } => write!(f, "refused (code {code}): {message}"),
        }
    }
}

/// 맡은 머신의 실행을 멈추는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// 재배치나 시스템 회수를 위해 실행만 멈춘다.
    Run,
    /// 맡긴 쪽에서 task를 취소했다.
    Cancelled,
}

/// 제출의 답.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitted {
    Accepted,
    /// 지금 자리가 없어 받지 않았다. 남은 것이 없다.
    Busy,
}

/// 요청 키로 찾은 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Here,
    Absent,
    /// 나온 것은 없지만 그 머신이 읽지 못한 기록이 있다. 그 기록이 이 키의 것일 수 있다.
    Unreadable(String),
}

/// 네트워크의 머신에 workflow를 맡기는 길. `node`는 기기 ID, `key`는 요청 키다.
pub trait WorkflowNodes: Send + Sync {
    /// 이 Tasty가 네트워크의 머신을 고르는 마스터인가. 기다리지 않는다.
    fn is_master(&self) -> bool;

    /// 이 호스트가 맡은 실행에만 이 호스트의 세션 번호를 쓸 수 있다.
    fn is_here(&self, _node: &str) -> bool {
        false
    }

    /// `needs`의 모든 task를 만족하는 머신을 고른다. `only_here`면 이 머신만 본다. 기다려도 받을 머신이
    /// 생기지 않으면 `Err`다.
    fn choose(&self, needs: &Needs, only_here: bool) -> Result<Choice, String>;

    /// `needs`를 갖출 수 있는 머신이 있는가. 이미 아는 라벨로만 보고 기다리지 않는다. 머신을 아직 모르면 있을 수
    /// 있는 것으로 본다. `Err`는 없는 까닭이다.
    fn possible(&self, needs: &Needs) -> Result<(), String>;

    /// workflow 하나를 제출한다. 같은 키로 같은 내용을 다시 보내면 그 머신은 한 번만 실행한다.
    fn submit(&self, node: &str, key: &str, workflow: &Value) -> Result<Submitted, Failure>;

    /// 그 키로 접수한 workflow가 있는가.
    fn find(&self, node: &str, key: &str) -> Result<Found, Failure>;

    /// 상태와, 끝났으면 결과. 그 키의 workflow가 없으면 `None`이다.
    fn read(&self, node: &str, key: &str) -> Result<Option<Value>, Failure>;

    /// 그 키의 workflow를, 그 머신이 위로 올릴 때와 같은 모양으로 읽는다. 없으면 `None`이다.
    fn read_report(&self, node: &str, key: &str) -> Result<Option<Report>, Failure>;

    /// 그 키의 workflow 전부의 취소를 시작한다. 이미 끝났어도 된다. 정리됐는지는 [`Self::settled`]로 본다.
    /// 전체 취소를 모르는 판이 그 형식을 거절하면 [`Stop::Cancelled`]일 때만 자리마다 취소한다.
    /// 그 밖의 실패는 그대로 돌려준다.
    /// 그 키의 것일 수 있는 기록을 읽지 못했으면 나머지를 취소하고 오류다.
    fn cancel(&self, node: &str, key: &str, why: Stop) -> Result<(), Failure>;

    /// 그 workflow의 실행 입력에 아직 없던 값을 더 채운다. 같은 값을 다시 채워도 된다.
    fn fill(&self, node: &str, key: &str, inputs: &Value) -> Result<(), Failure>;

    /// 맡은 머신의 자리 하나에 답한다. 대기와 응답자의 판정은 그 머신에서 한다.
    fn answer_slot(
        &self,
        node: &str,
        key: &str,
        slot: &str,
        answer: &Value,
    ) -> Result<Value, Failure>;

    /// 자리 하나의 취소를 시작한다. 끝났는지는 [`Self::read`]로 본다.
    fn cancel_slot(&self, node: &str, key: &str, slot: &str) -> Result<(), Failure>;

    /// 그 키의 workflow가 모두 끝나고 그 프로세스까지 정리했는가. 아직 열린 것이 있으면 거짓이고, 하나도 없으면 참이다.
    /// 열린 것이 없어도 그 키의 것일 수 있는 기록을 읽지 못했으면 오류다.
    fn settled(&self, node: &str, key: &str) -> Result<bool, Failure>;

    /// 아직 닿지 않은 제출이 뒤늦게 실행되지 않도록 키를 먼저 차지한다. 그 머신이 이 키의 제출을 이미 알면
    /// 거짓이다.
    fn hold_key(&self, node: &str, key: &str) -> Result<bool, Failure>;

    /// 그 머신에서 지금 답하는 Tasty의 id. 그 Tasty가 다시 시작하면 바뀐다.
    fn instance(&self, node: &str) -> Result<Option<String>, Failure>;

    /// 그 머신이 받은 workflow를 돌리게 한다. 이미 돌리고 있으면 바뀌는 것이 없다.
    fn start_runner(&self, node: &str) -> Result<(), Failure>;
}
