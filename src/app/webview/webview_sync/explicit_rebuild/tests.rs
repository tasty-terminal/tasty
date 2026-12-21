//! 요청 순서마다 동기화가 view 를 다시 만드는지. 판정은 제품 함수(`pick_rebuild_targets`,
//! `discard_rebuild_request`)를 부르고, 그 뒤의 로드(`create_missing_webviews` 의 첫 문서 또는
//! `resync_webview_urls`)는 지금 요청을 loaded 기록에 옮기는 것으로 따라 한다.
use super::{discard_rebuild_request, pick_rebuild_targets};
use crate::model::Surface;
use crate::plugin_bridge::remote_surface::RemoteSurface;
use std::collections::HashMap;

const A: &str = "<!doctype html><p>a</p>";
const B: &str = "<!doctype html><p>b</p>";
const SID: u32 = 1;

fn markdown(sid: u32) -> RemoteSurface {
    RemoteSurface::new(sid, "markdown", "com.tasty.markdown".into(), "md".into())
}

fn plain(surface: &RemoteSurface, url: &str) {
    surface.set_webview_request(Some(url.into()), None, true, false);
}

fn explicit(surface: &RemoteSurface, url: &str) {
    surface.set_webview_request(Some(url.into()), None, true, true);
}

/// view 하나가 있는 markdown surface.
struct Page {
    surface: RemoteSurface,
    loaded: Option<String>,
}

impl Page {
    /// 본문을 실은 view.
    fn loaded_with(body: &str) -> Self {
        let mut page = Self {
            surface: markdown(SID),
            loaded: None,
        };
        plain(&page.surface, body);
        assert!(!page.sync());
        page
    }

    fn plain(&mut self, url: &str) {
        plain(&self.surface, url);
    }

    fn explicit(&mut self, url: &str) {
        explicit(&self.surface, url);
    }

    /// 다시 만들었으면 true. 어느 쪽이든 끝에는 지금 요청이 실려 있다.
    fn sync(&mut self) -> bool {
        let loaded: HashMap<u32, String> = (self.loaded.clone().map(|url| (SID, url)))
            .into_iter()
            .collect();
        let surface = &self.surface;
        let targets =
            pick_rebuild_targets([SID], &loaded, |_| surface.take_explicit_reload_request());
        self.loaded = self.surface.webview_url();
        match targets.as_slice() {
            [] => false,
            [SID] => true,
            other => panic!("unexpected targets {other:?}"),
        }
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

/// view 가 있는 surface 마다 자기 요청을 한 번 꺼내고, 그 view 의 loaded 기록과 견준다. 다시 만들지 않는 view 의
/// 표지도 쓰고, view 가 없는 surface 의 표지는 건드리지 않는다. 고른 sid 는 정렬해 돌려준다.
#[test]
fn each_live_view_spends_its_own_request_against_its_own_loaded_body() {
    let surfaces: HashMap<u32, RemoteSurface> = (1..=4).map(|sid| (sid, markdown(sid))).collect();
    let loaded: HashMap<u32, String> = [(1, A), (3, A), (4, B)]
        .into_iter()
        .map(|(sid, url)| (sid, url.to_owned()))
        .collect();
    for surface in surfaces.values() {
        explicit(surface, A);
    }
    let mut asked = Vec::new();
    let targets = pick_rebuild_targets([4, 1, 3], &loaded, |sid| {
        asked.push(sid);
        surfaces[&sid].take_explicit_reload_request()
    });
    assert_eq!(targets, vec![1, 3], "surface 4 loaded another body");
    asked.sort_unstable();
    assert_eq!(asked, vec![1, 3, 4], "each live view is asked once");
    for sid in [1, 3, 4] {
        assert_eq!(surfaces[&sid].take_explicit_reload_request(), None, "{sid}");
    }
    assert_eq!(
        surfaces[&2].take_explicit_reload_request().as_deref(),
        Some(A),
        "a surface without a view keeps its request for its creation"
    );
}

/// view 가 생기기 전에 받은 명시적 요청은 생성이 쓴다. 생성이 첫 문서로 그 본문을 싣고 다음 판정은 다시 만들지
/// 않는다. 생성이 쓰지 않은 surface(대조)는 다음 판정이 같은 본문으로 보고 한 번 더 만든다.
#[test]
fn a_request_received_before_the_view_exists_is_spent_by_its_creation() {
    let created = markdown(1);
    let unspent = markdown(2);
    explicit(&created, A);
    explicit(&unspent, A);
    discard_rebuild_request(Some(&created));
    discard_rebuild_request(None);
    let loaded: HashMap<u32, String> = [(1, &created), (2, &unspent)]
        .into_iter()
        .map(|(sid, surface)| (sid, surface.webview_url().expect("first document")))
        .collect();
    let surfaces = [(1, &created), (2, &unspent)];
    let targets = pick_rebuild_targets([1, 2], &loaded, |sid| {
        surfaces[(sid - 1) as usize]
            .1
            .take_explicit_reload_request()
    });
    assert_eq!(
        targets,
        vec![2],
        "only the request no creation spent rebuilds"
    );
}

/// attach html viewer mirror 문서는 요청 슬롯이 아니라 원문 entry 를 싣는다. 표지는 꺼내 지운다.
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
