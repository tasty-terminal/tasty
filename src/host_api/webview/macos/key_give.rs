//! macOS 에서 키 쥘 곳 WebView 에 OS 키 포커스(first responder)를 준다. 계약: `docs/design/systems/webview.md`.

use objc2_app_kit::{NSResponder, NSView};

use crate::webview::{GiveOutcome, GiveRefusal, WindowSample};

impl super::PlatformWebView {
    /// 창이 key window 이고 이 WebView 가 보일 때만 first responder 로 만든다. 거절되면 `Failed`, 요청 뒤
    /// first responder 가 이 WebView 계층 밖이면 `Raced` 다.
    pub fn give_keyboard_focus(&self) -> GiveOutcome {
        let Some(window) = self.webview.window() else {
            return GiveOutcome::Refused(GiveRefusal::NotViewable);
        };
        if !window.isKeyWindow() {
            return GiveOutcome::Refused(GiveRefusal::NotActive);
        }
        let view: &NSView = &self.webview;
        if view.isHiddenOrHasHiddenAncestor() {
            return GiveOutcome::Refused(GiveRefusal::NotViewable);
        }
        let responder: &NSResponder = view;
        if !window.makeFirstResponder(Some(responder)) {
            return GiveOutcome::Refused(GiveRefusal::Failed);
        }
        if super::view_holds_first_responder(view) {
            GiveOutcome::Given
        } else {
            GiveOutcome::Refused(GiveRefusal::Raced)
        }
    }

    /// 이 WebView 를 가진 창이 key window 인지.
    pub fn window_sample(&self) -> WindowSample {
        match self.webview.window() {
            Some(window) if window.isKeyWindow() => WindowSample::Owned,
            Some(_) => WindowSample::NotOwned,
            None => WindowSample::Unknown,
        }
    }
}
