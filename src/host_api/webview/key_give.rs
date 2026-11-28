//! 키 쥘 곳 WebView 에 OS 키 포커스를 주는 요청의 결과와 창 소유 관측. backend 가 만들고 프레임 동기화의 주기
//! 판정(`webview_sync::key_give`)이 기록한다. 계약: `docs/design/systems/webview.md`.

/// OS 키 포커스를 주는 요청 한 번의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiveOutcome {
    /// 요청이 성공했고 직후 관측에서 OS 키 대상이 그 WebView 계층 안이다.
    Given,
    /// 요청은 성공했지만 직후 관측이 아직 그 WebView 계층 밖이다(WebView2 의 GotFocus 가 늦는 경우).
    #[cfg(any(windows, test))]
    Requested,
    /// 주지 않았다.
    Refused(GiveRefusal),
}

/// 주지 않은 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiveRefusal {
    /// 호출 직전 관측에서 Tasty 창이 OS 활성 창이 아니다.
    NotActive,
    /// 호출 직전 관측에서 그 WebView 가 native 로 보이지 않는다.
    NotViewable,
    /// 요청 뒤 관측에서 OS 키 대상이 다른 곳이다. Windows 는 이 경우를 `Requested` 로 둔다.
    #[cfg(not(windows))]
    Raced,
    /// native API 가 실패했다.
    Failed,
}

/// 동기화마다 backend 가 native 로 관측한 창 소유. winit 이 저장한 창 포커스 값은 쓰지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSample {
    /// Tasty 창(또는 그 자손)이 OS 키 대상이다.
    Owned,
    /// 다른 창이 OS 키 대상이다.
    NotOwned,
    /// 관측으로 정할 수 없다(X focus 가 None·PointerRoot, 조회 실패, foreground 전환 중).
    Unknown,
}
