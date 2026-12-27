//! 훅과 웹훅을 실제 서버로 확인하는 시험을 한 바이너리로 묶는다. 파일 하나가 모듈 하나다.
//! 데몬이 헤드리스여도 되고(`DaemonKind::HeadlessOk`) 번들 플러그인은 싣지 않는다(docs/dev-guide/e2e-tests.md).
//! `hooks_detection_e2e`는 `common`의 공유 인스턴스를, 나머지는 `webhook_common`의 전용 인스턴스를 쓴다.

#[path = "../common/mod.rs"]
mod common;
#[path = "../marker_wait/mod.rs"]
mod marker_wait;
#[path = "../webhook_common/mod.rs"]
mod webhook_common;

mod hook_env_integration;
mod hooks_detection_e2e;
mod webhook_integration;
