//! 플러그인 초기화(`on_start`)가 끝났음을 호스트에 알리는 끝 이벤트.
//!
//! - 플러그인은 [`PluginEvent::Hello`](crate::PluginEvent::Hello)의 `capabilities`에
//!   [`CAPABILITY_START_FINISHED`]를 넣어 끝 이벤트를 보낸다고 약속한다.
//! - `on_start`가 돌아오면 첫 요청을 처리하기 전에 같은 연결로
//!   [`PluginEvent::StartFinished`](crate::PluginEvent::StartFinished)를 한 번 보낸다.
//! - 호스트는 같은 연결에서 끝 이벤트보다 먼저 받은 호출을 초기화 중 호출로 본다. 계약과
//!   한계는 `docs/dev-guide/plugin-development.md`의 "초기화 단계" 절에 있다.

/// 초기화 끝 이벤트를 보낸다는 `Hello.capabilities` 값.
pub const CAPABILITY_START_FINISHED: &str = "start_finished";
