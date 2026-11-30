//! 요청 순서마다 동기화가 view 를 다시 만드는지. 동기화 한 번은 `take_rebuild_targets` 의 판정과 그 뒤의 로드
//! (`create_missing_webviews` 의 첫 문서 또는 `resync_webview_urls`)를 따라 한다.
use super::rebuild_wanted;
use crate::model::Surface;
use crate::plugin_bridge::remote_surface::RemoteSurface;

const A: &str = "<!doctype html><p>a</p>";
const B: &str = "<!doctype html><p>b</p>";

struct Page {
    surface: RemoteSurface,
    loaded: Option<String>,
}

impl Page {
    /// 본문 A 를 실은 markdown surface.
    fn loaded_with(body: &str) -> Self {
        let mut page = Self {
            surface: RemoteSurface::new(1, "markdown", "com.tasty.markdown".into(), "md".into()),
            loaded: None,
        };
        page.plain(body);
        assert!(!page.sync());
        page
    }

    fn plain(&mut self, url: &str) {
        self.surface
            .set_webview_request(Some(url.into()), None, true, false);
    }

    fn explicit(&mut self, url: &str) {
        self.surface
            .set_webview_request(Some(url.into()), None, true, true);
    }

    /// 다시 만들었으면 true. 어느 쪽이든 끝에는 지금 요청이 실려 있다.
    fn sync(&mut self) -> bool {
        let request = self.surface.take_explicit_reload_request();
        let rebuilt = rebuild_wanted(request.as_deref(), self.loaded.as_deref());
        self.loaded = self.surface.webview_url();
        rebuilt
    }
}

#[test]
fn an_explicit_request_for_the_loaded_body_rebuilds_even_after_a_plain_request_in_between() {
    let mut page = Page::loaded_with(A);
    page.plain(B);
    page.explicit(A);
    assert!(page.sync());
    assert_eq!(page.loaded.as_deref(), Some(A));
}

#[test]
fn explicit_requests_for_another_body_load_it_into_the_same_view() {
    let mut page = Page::loaded_with(A);
    page.explicit(B);
    page.explicit(B);
    assert!(!page.sync());
    assert_eq!(page.loaded.as_deref(), Some(B));
    assert!(
        !page.sync(),
        "the second explicit request was spent by the first sync"
    );
}

#[test]
fn a_later_plain_request_cancels_an_earlier_explicit_one() {
    let mut page = Page::loaded_with(A);
    page.explicit(A);
    page.plain(B);
    page.plain(A);
    assert!(!page.sync());
}

#[test]
fn the_sync_that_rebuilt_spends_the_request() {
    let mut page = Page::loaded_with(A);
    page.explicit(A);
    assert!(page.sync());
    assert!(!page.sync());
}

#[test]
fn an_explicit_request_without_a_loaded_document_does_not_rebuild() {
    let mut page = Page::loaded_with(A);
    page.loaded = None;
    page.explicit(A);
    assert!(!page.sync());
}

/// 주소로 연 문서(로컬 파일·HTTP 세션이 싣는 http(s) 주소)는 사용자가 이동한 위치를 덮지 않도록 제외한다.
#[test]
fn an_address_request_is_not_rebuilt() {
    for url in [
        "file:///docs/a.html",
        "http://localhost/a",
        "https://localhost/a",
    ] {
        let mut page = Page::loaded_with(url);
        page.explicit(url);
        assert!(!page.sync(), "{url}");
    }
}

/// Windows 는 UTF-16 2 MiB 를 넘는 본문을 호스트 전용 주소로 다시 싣지만 요청과 기록은 본문 그대로다.
#[test]
fn a_body_over_the_webview2_string_limit_is_still_rebuilt() {
    let body = format!("<!doctype html><p>{}</p>", "x".repeat(1_100_000));
    let mut page = Page::loaded_with(&body);
    page.explicit(&body);
    assert!(page.sync());
}

/// attach mirror 문서는 요청 슬롯이 아니라 원문 entry 를 싣는다. 표지는 꺼내 지운다.
#[test]
fn a_mirror_document_is_not_rebuilt_and_its_request_is_spent() {
    let mut page = Page::loaded_with(A);
    let (sender, _frames) = tasty_remote::connection::channel();
    page.surface.html_mirror = Some(std::sync::Arc::new(std::sync::Mutex::new(
        tasty_remote::html_mirror::HtmlMirror::new(7, 9, sender.epoch()),
    )));
    page.explicit(A);
    assert_eq!(page.surface.take_explicit_reload_request(), None);
    page.surface.html_mirror = None;
    assert_eq!(page.surface.take_explicit_reload_request(), None);
}
