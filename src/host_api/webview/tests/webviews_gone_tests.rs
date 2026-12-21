//! T26: 창의 마지막 WebView 를 철거하는 두 자리(binding 이 맞지 않은 view 를 버리는 `key_release::drop_stale_views`,
//! 닫힌 surface 의 view 를 지우는 `key_release::retire_rejected_webviews`)는 그 순간 누름 장부의 열린 누름을 닫는다
//! (`WebViewKeyBridge::webviews_gone`). 폴링이 빈 창을 보기 전에 같은 surface 를 다시 만들어도 새 view 가 옛 버린
//! 누름을 이어받지 않는다. 장면은 좌우 두 surface A(11, 키 쥘 곳)·B(12)의 실제 엔진이고, B 가 받은 엇나간 키의 첫
//! 송신이 실패해 버린 누름이 열려 있다.

use super::tests::two_surfaces;
use crate::app::webview::webview_sync::key_release::{
    Bindings, drop_stale_views, publish_key_holder, retire_rejected_webviews,
};
use crate::host_api::webview::keys::{WebViewKeyBridge, WebViewKeySink};
use crate::webview::StrayRoute;
use crate::webview::press_book::{WindowKey, WindowOrigin};

const A: u32 = 11;
const B: u32 = 12;
const X: u16 = 38;

/// B 의 엇나간 누름 X 를 버린 다리. 버린 누름은 표본을 기다려 폴링을 이어 간다.
fn dropped_press(
    state: &mut crate::state::MainViewState,
    core: &crate::core::CoreState,
) -> WebViewKeyBridge {
    let bridge = WebViewKeyBridge::new();
    publish_key_holder(state, core, &bridge, &|_| true);
    let first = bridge.stray_decision(B, X, true);
    assert_eq!(first.route, StrayRoute::Window, "키 쥘 곳이 아닌 B");
    bridge.note_stray_dropped(first.press.expect("새 누름"));
    assert!(bridge.stray_wakes(), "버린 누름이 표본을 기다린다");
    bridge
}

/// 철거 뒤 부모 창에 온 X 반복과 다시 만든 B 가 받은 X 누름. 버린 누름이 닫혔으면 둘 다 창 경로다.
fn after_teardown(bridge: &WebViewKeyBridge) -> (WindowKey, StrayRoute) {
    let parent = bridge.window_key(X, true, WindowOrigin::Real).0;
    (parent, bridge.stray_route(B, X, true))
}

/// 명시적 다시 읽기는 마지막 view B 를 binding 이 맞지 않은 view 로 버리고 같은 동기화에서 B 를 다시 만든다. 버리는
/// 순간 열린 누름을 닫아, 새 B 의 X 누름은 새 누름이고 부모의 X 반복은 터미널로 간다. 대조: A 가 남으면 B 를 버려도
/// 창에 WebView 가 있어 버린 누름은 그대로다.
#[test]
fn a_rebuilt_last_view_does_not_inherit_the_dropped_press() {
    for (views, last) in [(&[B][..], true), (&[A, B][..], false)] {
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        let bridge = dropped_press(&mut state, engine.core);
        let mut webviews: std::collections::HashMap<u32, ()> =
            views.iter().map(|&sid| (sid, ())).collect();
        drop_stale_views(
            &mut state,
            engine.core,
            &bridge,
            &Bindings::new(),
            &mut webviews,
            &[B],
        );
        webviews.insert(B, ());
        assert_eq!(bridge.stray_wakes(), !last, "폴링 {views:?}");
        let want = if last {
            (WindowKey::Pass, StrayRoute::Window)
        } else {
            (WindowKey::Swallow, StrayRoute::Drop)
        };
        assert_eq!(after_teardown(&bridge), want, "남은 view {views:?}");
    }
}

/// 닫힌 surface 의 view 를 지워 창의 WebView 가 0 이 되면 열린 누름을 닫는다. 대조: 남는 view 가 있으면 그대로다.
#[test]
fn removing_the_last_closed_view_closes_the_open_presses() {
    for (keep, last) in [(None, true), (Some(A), false)] {
        let (mut state, mut session) = two_surfaces();
        let engine = session.borrow_mut();
        let bridge = dropped_press(&mut state, engine.core);
        let mut webviews: std::collections::HashMap<u32, ()> =
            [(A, ()), (B, ())].into_iter().collect();
        retire_rejected_webviews(
            &mut webviews,
            &bridge,
            &mut state.webview_key_give,
            &|sid| Some(sid) == keep,
        );
        assert_eq!(bridge.stray_wakes(), !last, "폴링 keep={keep:?}");
        let want = if last {
            (WindowKey::Pass, StrayRoute::Window)
        } else {
            (WindowKey::Swallow, StrayRoute::Drop)
        };
        assert_eq!(after_teardown(&bridge), want, "keep={keep:?}");
    }
}
