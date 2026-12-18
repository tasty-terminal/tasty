use super::*;

impl PlatformWebView {
    pub fn set_bounds(&self, bounds: WebViewBounds, scale_factor: f64) {
        let (x, y, w, h) = bounds.to_physical(scale_factor).pixels();
        self.size.set((w, h));

        // SAFETY: SetBounds/SetWindowPos는 self가 살아있는 동안 hwnd/controller가 valid
        // 함을 Drop 시점에 정리. 호출은 main thread에서 일어남.
        unsafe {
            if let Err(e) = self.controller.SetBounds(RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            }) {
                tracing::warn!("WebView2 SetBounds failed: {e}");
            }
            if let Err(e) = SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                w,
                h,
                SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER,
            ) {
                tracing::warn!("SetWindowPos failed: {e}");
            }
        }
    }

    /// Linux 전용 처리다. Windows의 region 변경은 OS 메시지 루프가 다시 그린다.
    pub fn sync_halted_shape(&self) {}

    /// Linux 전용 처리다. 이 백엔드는 halt 중 별도 이벤트 처리를 돌리지 않는다.
    pub fn hold_input_for_halt(&self) {}

    /// 위에 egui가 그리는 안내 카드(`clip`, 이 HWND 기준 물리 px `[x, y, 너비, 높이]`)를 창 region에서
    /// 뺀다. region 밖은 이 창과 자식(WebView2)이 그리지도 포인터를 받지도 않아 부모의 그림이 보인다.
    /// HWND 크기·표시·포커스와 controller는 바꾸지 않는다. 비면 region을 지워 원래 사각형으로 돌아간다.
    /// host 입력 영역(`_input`)을 빼는 방법은 아직 없어 `webview_edge_inset` 여백으로 피한다.
    /// 대상 팝업 영역(`apply_overlay`)이 있으면 그 구멍도 함께 유지한다.
    pub fn set_native_holes(&self, _input: &[[i32; 4]], clip: &[[i32; 4]], _scale_factor: f64) {
        self.region.borrow_mut().set_clip(clip);
        if !self.refresh_region() {
            tracing::warn!("WebView2 window region update failed; the page may cover the notice");
        }
    }

    pub fn set_visible(&self, visible: bool) {
        // SAFETY: self가 살아있으면 hwnd/controller 모두 valid (Drop이 정리).
        unsafe {
            // 반환값은 이전 표시 상태이며 현재 표시 요청의 성공 여부로 해석하지 않는다.
            let _was_visible = ShowWindow(self.hwnd, if visible { SW_SHOW } else { SW_HIDE });
            if let Err(e) = self.controller.SetIsVisible(visible) {
                tracing::warn!("WebView2 SetIsVisible failed: {e}");
            }
        }
    }

    pub fn set_zoom(&self, factor: f64) {
        // SAFETY: controller는 self가 살아있는 동안 valid, main thread 호출.
        unsafe {
            if let Err(e) = self.controller.SetZoomFactor(factor) {
                tracing::warn!("WebView2 SetZoomFactor failed: {e}");
            }
        }
    }

    /// 게이트가 붙은 webview에서는 전역 sandbox 설정으로 받고, 문서 단위 판단을 적용한다.
    pub fn set_javascript_enabled(&self, enabled: bool) {
        let js = match self.script_gate.borrow().as_ref() {
            Some(gate) => gate.set_sandbox(!enabled),
            None => enabled,
        };
        set_js(&self.webview, js || self.http.is_some());
    }

    /// 문서 단위 스크립트 허용을 붙인다. 첫 로드 전에 호출한다.
    pub fn attach_script_gate(&self, gate: ScriptGate) {
        set_js(&self.webview, gate.effective_js() || self.http.is_some());
        if let Some(document) = &self.http {
            document.session().attach_script_gate(gate.clone());
        }
        *self.script_gate.borrow_mut() = Some(gate);
    }

    /// 현재 Windows에서는 적용하지 않고 로그만 남긴다.
    pub fn set_color_scheme(&self, scheme: super::super::ColorScheme) {
        tracing::debug!("set_color_scheme({scheme:?}) is not implemented for Windows WebView2");
    }

    /// 다음 요청부터 WebResourceRequested가 읽을 허용 여부를 갱신한다.
    /// 문서 단위 허용은 요청마다 게이트에서 읽는다(remote_block).
    pub fn set_remote_content_allowed(&self, allowed: bool) {
        if let Some(gate) = self.script_gate.borrow().as_ref() {
            gate.set_remote_global(allowed);
        }
        self.allow_remote
            .set(self.entry_source.is_none() && allowed);
        tracing::debug!("Windows WebView2 set_remote_content_allowed({allowed})");
    }
}
