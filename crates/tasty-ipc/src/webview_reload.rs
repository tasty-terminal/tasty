//! `webview.set_url` 의 명시적 새로고침 인자 이름과 기능 버전.
//! 구 서버는 이 인자를 버리고 성공으로 답해 같은 본문이면 아무것도 바꾸지 않으므로, plugin 은 이 이름으로 지원
//! 호스트를 가린다. 서버 파서·capability 선언이 이 모듈의 상수를 공유한다.
//! 재생성 규칙은 docs/reference/api.md 의 `webview.set_url` 과 docs/design/systems/webview.md 를 따른다.

/// 협상 목록에 오르는 이름.
pub const CAPABILITY: &str = "ipc.webview-explicit-reload";

/// 명시적 새로고침 기능 버전.
pub const VERSION: u32 = 1;

/// 이 계약을 쓰는 메서드.
pub const METHOD: &str = "webview.set_url";

/// 명시적 새로고침의 요청이면 true 인 선택 인자.
pub const PARAM_EXPLICIT_RELOAD: &str = "explicit_reload";
