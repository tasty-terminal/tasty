//! 시험과 같은 빌드 조합의 데몬(`DaemonKind::SameCombo`)이 필요한 연결 시험을 한 바이너리로 묶는다. 파일 하나가 모듈 하나다.
//! 같은 단정이 GUI와 헤드리스에서 서로 다른 서버 경로를 검사하므로 `TASTY_E2E_BIN` override를 받지 않는다.
//! 공유 인스턴스 하나를 함께 쓰며 번들 플러그인은 싣지 않는다(docs/dev-guide/e2e-tests.md).

#[path = "../attach_common/mod.rs"]
mod attach_common;
#[path = "../common/mod.rs"]
mod common;

mod attach_request_channel_loopback;
mod attach_structure_sync_loopback;
mod attach_workflow_loopback;
mod remote_attach_token_caller;
