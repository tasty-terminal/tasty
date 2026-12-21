//! 방문 기록에서 불러온 로컬 문서에 현재 허용 상태를 다시 적용한다.

use objc2::MainThreadMarker;
use objc2_foundation::NSString;

use super::{Designation, PlatformWebView, http};
use objc2::DefinedClass;

impl PlatformWebView {
    pub fn reload(&self) {
        self.webview.ivars().click.cancel();
        self._nav_delegate.ivars().cancel_pending_decision();
        self.remote.designate(Designation::Reload);
        // SAFETY: main thread WKWebView API.
        if unsafe { self.webview.reload() }.is_none() {
            self.remote.reset();
            tracing::debug!("WKWebView reload started no navigation");
        }
    }

    pub fn go_back(&self) {
        self.webview.ivars().click.cancel();
        self._nav_delegate.ivars().cancel_pending_decision();
        self.remote.designate(Designation::History);
        // SAFETY: main thread WKWebView API.
        if unsafe { self.webview.goBack() }.is_none() {
            self.remote.reset();
            tracing::debug!("WKWebView goBack started no navigation");
        }
    }

    pub fn go_forward(&self) {
        self.webview.ivars().click.cancel();
        self._nav_delegate.ivars().cancel_pending_decision();
        self.remote.designate(Designation::History);
        // SAFETY: main thread WKWebView API.
        if unsafe { self.webview.goForward() }.is_none() {
            self.remote.reset();
            tracing::debug!("WKWebView goForward started no navigation");
        }
    }

    /// 주소 표시용 탐색 정보. 주소 선택 규칙은 `committed_document_url`이 정한다.
    pub fn nav_info(&self) -> tasty_model::WebViewNavInfo {
        // SAFETY: main thread WKWebView 속성 읽기. URL()은 Retained 값을 반환한다.
        // 이유: 같은 객체의 읽기 전용 속성 세 개를 한 번에 읽는다.
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        let (live, can_go_back, can_go_forward) = unsafe {
            (
                self.webview
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|u| u.to_string()),
                self.webview.canGoBack(),
                self.webview.canGoForward(),
            )
        };
        let live = match (&self.http, live) {
            (Some(_), Some(url)) => Some(http::logical(&url)),
            (_, live) => live,
        };
        tasty_model::WebViewNavInfo {
            url: tasty_model::committed_document_url(
                self.nav_state.get(),
                live,
                self._nav_delegate.ivars().committed_url.borrow().clone(),
            ),
            can_go_back,
            can_go_forward,
        }
    }

    /// WebKit can restore a previously allowed page without requesting its resources again.
    /// Hide the document before caching it, then reload the same history entry through the
    /// current gate. A fresh navigation and a same-document fragment change do neither.
    pub(super) fn reload_restored_html(&self) {
        use objc2_web_kit::{WKContentWorld, WKUserScript, WKUserScriptInjectionTime};
        let mtm = MainThreadMarker::new().expect("WebKit runs on the main thread");
        let source = NSString::from_str(
            r#"
            window.addEventListener("pagehide", event => {
                if (event.isTrusted && event.persisted && document.documentElement) {
                    document.documentElement.style.setProperty("display", "none", "important");
                }
            }, true);
            window.addEventListener("pageshow", event => {
                if (event.isTrusted && event.persisted) window.location.reload();
            }, true);
        "#,
        );
        // SAFETY: WebKit retains the script on the main thread in the isolated client world.
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        unsafe {
            let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                mtm.alloc(),
                &source,
                WKUserScriptInjectionTime::AtDocumentStart,
                true,
                &WKContentWorld::defaultClientWorld(mtm),
            );
            self.webview
                .configuration()
                .userContentController()
                .addUserScript(&script);
        }
    }
}
