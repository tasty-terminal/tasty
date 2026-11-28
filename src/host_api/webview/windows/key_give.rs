//! Windows 에서 키 쥘 곳 WebView2 에 OS 키 포커스를 준다. 계약: `docs/design/systems/webview.md`.

use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetForegroundWindow, IsWindowVisible,
};

use crate::webview::{GiveOutcome, GiveRefusal, WindowSample};

impl super::PlatformWebView {
    /// foreground 창이 이 WebView 를 가진 Tasty 창이고 HWND 와 controller 가 보일 때만 controller 에 포커스 이동을
    /// 요청한다. 요청 직후 포커스가 이 WebView 계층 안이면 `Given`, 아직 밖이면 `Requested` 다(GotFocus 가 늦을 수
    /// 있다).
    pub fn give_keyboard_focus(&self) -> GiveOutcome {
        if self.window_sample() != WindowSample::Owned {
            return GiveOutcome::Refused(GiveRefusal::NotActive);
        }
        // SAFETY: self.hwnd 는 self 수명 동안 유효하다. 호출은 main thread 다.
        let hwnd_visible = unsafe { IsWindowVisible(self.hwnd) }.as_bool();
        let mut controller_visible = windows_core::BOOL(0);
        // SAFETY: controller 는 self 수명 동안 유효하고 out 인자는 살아 있는 스택 변수다.
        let queried = unsafe { self.controller.IsVisible(&mut controller_visible) };
        if !hwnd_visible || queried.is_err() || !controller_visible.as_bool() {
            return GiveOutcome::Refused(GiveRefusal::NotViewable);
        }
        // SAFETY: controller 는 self 수명 동안 유효하다. 호출은 main thread 다.
        let moved = unsafe {
            self.controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        };
        if let Err(e) = moved {
            tracing::debug!("WebView2 MoveFocus failed: {e}");
            return GiveOutcome::Refused(GiveRefusal::Failed);
        }
        if self.focus_is_inside() {
            GiveOutcome::Given
        } else {
            GiveOutcome::Requested
        }
    }

    /// foreground 창의 root 가 이 WebView 를 가진 창의 root 인지. foreground 가 없으면(전환 중) `Unknown` 이다.
    pub fn window_sample(&self) -> WindowSample {
        // SAFETY: 인자 없는 조회다. 전환 중이면 널을 돌려준다.
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.is_invalid() {
            return WindowSample::Unknown;
        }
        // SAFETY: foreground 는 널이 아니고, 사라진 창이면 GetAncestor 가 널을 돌려준다.
        let root = unsafe { GetAncestor(foreground, GA_ROOT) };
        // SAFETY: parent_hwnd 는 이 WebView 를 만든 winit 창이고 self 수명 동안 유효하다.
        let own_root = unsafe { GetAncestor(self.parent_hwnd, GA_ROOT) };
        if !root.is_invalid() && root == own_root {
            WindowSample::Owned
        } else {
            WindowSample::NotOwned
        }
    }
}
