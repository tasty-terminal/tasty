use serde::{Deserialize, Serialize};

/// 서버 → client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AgentServerMsg {
    /// 이 연결에 묶은 출처. 받은 토큰을 재연결 때 다시 보낸다. 토큰은 서버 프로세스 단위이며 같은 client 의
    /// 여러 연결이 함께 쓴다. `resumed` 가 false 인데 토큰을 보냈다면 서버가 그 토큰을 모른다(서버 재시작).
    /// 그때 client 는 이전 출처의 자식을 결과불명으로 표시하고 이전 `call_id` 를 다시 보내지 않는다.
    AgentHelloAck {
        origin_token: String,
        origin: u64,
        resumed: bool,
    },
    /// [`AgentClientMsg::AgentCallRequest`] 의 결과. 성공이면 plugin 응답 그대로다.
    AgentCallResult {
        call_id: u64,
        outcome: CallOutcome,
        /// 이 call 동안 이 출처의 자식으로 새로 생긴 원격 surface. 서버 child registry 의 차분이며
        /// plugin 응답 본문에서 읽지 않는다. 실패한 call 도 자식을 남겼을 수 있다.
        #[serde(default)]
        spawned: Vec<u32>,
    },
    /// 원격 자식의 상태·이벤트·결과. 같은 `key` 는 같은 통지의 재전송이다. 서버는 자식마다 확인받은 순서대로
    /// 하나씩 보낸다. `seq` 는 서버 프로세스 안의 순서이며 client 는 [`Notice::State`] 에만 써서 오래된 상태가
    /// 새 상태를 덮지 않게 한다. 이벤트·결과는 key 중복 제거와 자식별 순서로만 처리하고 버리지 않는다.
    ChildNotice {
        key: String,
        seq: u64,
        remote_surface_id: u32,
        notice: Notice,
    },
}

/// call 의 결과. 성공이면 plugin 응답 그대로다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CallOutcome {
    Ok { result: serde_json::Value },
    Error(CallError),
}

/// 서버 plugin 이나 holder 검사가 낸 오류.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallError {
    pub code: i32,
    pub message: String,
}

/// 원격 자식에게 일어난 일. client 는 자기 mirror surface 에 같은 효과를 적용한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    /// child registry 상태(`idle`·`active`·`needs_input`).
    State { state: String },
    /// surface hook 이벤트 이름. 자식을 만든 plugin 이 매니페스트 `hook_events` 에 선언한 이름이거나 host 가 만든
    /// [`PROCESS_EXIT`] 다. 양쪽 host 가 선언으로 검사하며 의미는 해석하지 않는다.
    Event { name: String },
    /// 자식을 만든 plugin 이 `remote_attach.relay_meta` 에 선언한 surface 메타데이터. `None` 은 삭제다.
    Meta {
        key: String,
        #[serde(default)]
        value: Option<String>,
    },
    /// plugin 고유 결과. client 는 `namespace` plugin 이 선언한 수신 메서드에 `payload` 를 넘긴다.
    Plugin {
        namespace: String,
        payload: serde_json::Value,
    },
}

/// client 의 통지 처리 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AckOutcome {
    /// 부모 종점에 기록했다.
    Recorded,
    /// 이미 기록한 통지다. 다시 기록하지 않았다.
    Duplicate,
    /// 지금은 처리할 수 없다(매핑 대기·종점 일시 실패). 서버가 나중에 다시 보낸다.
    RetryLater,
    /// 이 client 가 처리할 수 없는 통지다. 다시 보내지 않는다.
    Rejected { reason: String },
}

impl AckOutcome {
    /// 서버가 통지를 지워도 되는지.
    pub fn settles(&self) -> bool {
        !matches!(self, Self::RetryLater)
    }
}
