//! 이 머신에서 돌리지 않는 workflow 제출을 마스터에 넘기는 자리.
//!
//! `local`이 아닌 workflow는 마스터가 실행을 만든다. 마스터가 아닌 머신은 실행을 만들지 않고 제출을 "위로 올릴
//! 목록"에 담는다. 마스터가 그것을 당겨 가 실행을 만든다. 네트워크 밖의 머신에서는 목록에 남아 있다가 네트워크에
//! 들어간 뒤에 올라간다.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::handed::LocalRun;
use crate::intake::Accepting;

/// 넘긴 제출을 싣는 항목의 종류. 내용은 [`Submission`]이고, 마스터가 처리한 뒤에는 [`Taken`]이다.
pub const SUBMISSION_KIND: &str = "submission";

/// 아래에서 올라온 제출을 마스터가 자기 프로그램에 낼 때 그 요청 키를 싣는 인자. 받은 쪽은 이 머신이 아직
/// 마스터일 때만 실행을 만들고 다시 넘기지 않는다. 같은 제출의 실행이 이미 있으면 그 실행으로 답한다.
pub const FROM_BELOW: &str = "from_below";

/// 이 머신의 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stand {
    Master,
    /// 네트워크에 속한 허브나 leaf다.
    Member,
    /// 마스터가 아니고 어느 네트워크에도 속하지 않는다.
    Alone,
}

/// 넘길 제출.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Submission {
    /// 요청 키. 같은 키의 제출은 실행 하나가 된다.
    pub key: String,
    /// 이 머신에만 저장된 task id가 들어 있지 않은 정의.
    pub workflow: Value,
    #[serde(default)]
    pub inputs: Value,
}

/// 마스터가 넘어온 제출을 처리한 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// 이 실행이 됐다.
    RunId(String),
    /// 실행을 만들지 않았다. 다시 해도 같은 까닭이다.
    Refused(String),
}

/// 처리한 제출의 내용. 정의와 입력은 실행이 갖고 있으므로 이름만 남긴다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Taken {
    pub key: String,
    pub workflow: Named,
    #[serde(flatten)]
    pub verdict: Verdict,
}

/// 이름만 남긴 정의.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub name: Option<String>,
}

impl Submission {
    /// 마스터가 이 제출을 자기 프로그램에 낼 때의 `agent.workflow_submit` 인자. 멱등 키 없이 낸다. 멱등 키로 내면
    /// 저장소가 잠깐 실패한 답도 보관돼, 다시 내도 실행되지 않고 그 답만 돌아온다. 실행이 하나인 것은
    /// [`FROM_BELOW`]의 키로 실행을 먼저 찾는 쪽이 지킨다.
    pub fn as_request(&self) -> Value {
        json!({"workflow": self.workflow, "inputs": self.inputs, FROM_BELOW: self.key})
    }

    /// 처리한 뒤에 남길 내용.
    pub fn taken(self, verdict: Verdict) -> Taken {
        let name = self.workflow["name"].as_str().map(str::to_string);
        Taken {
            key: self.key,
            workflow: Named { name },
            verdict,
        }
    }
}

/// 목록에 담긴 제출의 항목 ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handed {
    /// 담은 노드의 기기 ID.
    pub origin: String,
    pub seq: u64,
}

/// 담지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandError {
    /// 한 번에 보낼 수 있는 크기를 넘는다. 다시 해도 같다.
    TooLarge { bytes: usize },
    /// 이 머신이 같은 요청 키로 담은 다른 제출이 아직 목록에 있다.
    KeyTaken,
    /// 지금 담지 못한다. 담긴 것은 없다.
    Unavailable(String),
}

/// 제출을 어디서 돌릴지 가르고 넘기는 자리.
pub trait Submissions: Send + Sync {
    /// 메모리의 사본만 보므로 기다리지 않는다. 아직 읽지 못했으면 오류다.
    fn stand(&self) -> Result<Stand, String>;

    /// 네트워크가 이 머신에 맡긴 제출의 키인가. 그런 제출은 넘기지 않고 이 머신에서 돌린다.
    fn entrusted(&self, key: &str) -> Result<bool, String>;

    /// 네트워크가 맡긴 새 작업 하나를 접수하기 시작한다. 임시 거부가 켜져 있으면 없고, 그때는 접수하지 않는다.
    /// 돌려받은 것은 접수가 정해질 때까지 쥔다.
    fn accept(&self) -> Option<Accepting>;

    /// 그 키로 넘긴 제출을 손으로 로컬 실행으로 바꿨으면 그 등록이다. 같은 키로 다시 낸 제출은 그 실행의 것이다.
    fn local_run(&self, key: &str) -> Result<Option<LocalRun>, String>;

    /// 제출을 목록에 담는다. 디스크에 저장한 뒤 돌아온다. 이 머신이 담은 같은 제출이 이미 있으면 새로 담지 않고 그
    /// 항목으로 답한다. 화면을 그리거나 명령을 처리하는 스레드에서 부르지 않는다.
    fn hand_over(&self, one: Submission) -> Result<Handed, HandError>;
}

/// 넘긴 제출의 답. 이 머신에는 실행이 없으므로 `run_id`가 없다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandedOver {
    pub handed_over: Handed,
    /// 이 머신이 네트워크에 속했는가. 아니면 네트워크에 들어갈 때까지 돌지 않는다.
    pub in_network: bool,
    pub request_key: String,
    pub name: Option<String>,
    pub warnings: Vec<String>,
    /// job과 그 자리 id. 실행을 만든 제출의 답과 같다.
    pub jobs: Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_a_submission_handed_over_names_its_item_and_no_run() {
        let answer = HandedOver {
            handed_over: Handed {
                origin: "id-a".into(),
                seq: 7,
            },
            in_network: false,
            request_key: "k".into(),
            name: None,
            warnings: vec![],
            jobs: json!([{"id": "main", "slots": ["build"]}]),
        };
        assert_eq!(
            json!(answer),
            json!({"handed_over": {"origin": "id-a", "seq": 7}, "in_network": false,
                "request_key": "k", "name": null, "warnings": [],
                "jobs": [{"id": "main", "slots": ["build"]}]})
        );
    }
}
