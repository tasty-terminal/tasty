//! 즉시 접수 결과 — 응답은 지금 보내고, 실어 둔 Intent는 회신을 큐에 넣은 뒤에만 실행한다.
//!
//! 플러그인 초기화 중 `settings.initialize_input_rule`이 이 결과를 만든다. 핸들러는 Intent를 요청
//! outbox에 넣지 않고 이 결과에 실어 둔다. outbox에 넣으면 공유 Intent 큐에 섞여 회신 큐 접수에
//! 실패했을 때 그 Intent만 골라 버릴 수 없다. 플러그인 진입은 회신 큐 접수에 성공했을 때만 실어 둔
//! Intent를 선택된 문맥의 큐에 넣는다. 계약은 docs/architecture/data-flows.md의 "에이전트·plugin
//! 설정 변경 요청의 완료 의미" 절에 있다.

use tasty_ipc::protocol::JsonRpcResponse;

/// 접수 응답과, 회신을 보낸 뒤 실행할 Intent. Intent는 기존 IPC 출처로 만든다.
pub(crate) struct Accepted {
    pub(crate) response: JsonRpcResponse,
    held: Vec<crate::app::command::DomainIntent>,
}

impl Accepted {
    pub(crate) fn new(
        response: JsonRpcResponse,
        held: Vec<crate::app::command::DomainIntent>,
    ) -> Self {
        Self { response, held }
    }

    /// 회신을 큐에 넣은 뒤 실행할 Intent. 요청 outbox와 같은 IPC 출처를 붙인다.
    pub(crate) fn into_intents(self) -> Vec<crate::intent::DispatchedIntent> {
        let mut out = crate::ipc::window_port::IntentOutbox::default();
        for intent in self.held {
            out.push(intent);
        }
        out.into_intents().collect()
    }

    /// 회신을 큐에 넣지 못해 실어 둔 Intent를 실행하지 않는다. 실패는 회신 쪽이 경고 한 줄로 남겼으므로
    /// 설정 변경의 결과 추적을 여기서 끝내 "적용되지 않고 버려짐" 경고를 다시 남기지 않는다.
    pub(crate) fn withdraw(self) {
        for intent in self.held {
            if let crate::app::command::DomainIntent::ChangeSettings { done, .. } = intent {
                done.withdraw();
            }
        }
    }

    /// 플러그인 호출자가 아닌 경로에 접수 결과가 왔다. 핸들러는 플러그인 호출자에게만 이 결과를
    /// 만들므로 도달하지 않는다. 실어 둔 Intent를 실행하지 않았으므로 성공으로 답하지 않는다.
    pub(crate) fn outside_plugin_call(self) -> JsonRpcResponse {
        tracing::error!(
            id = %self.response.id,
            "an accepted reply reached a path without a plugin caller; its intents were dropped"
        );
        JsonRpcResponse::internal_error(self.response.id, "accepted request was not applied")
    }
}
