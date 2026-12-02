//! host 가 가져간 키와 누름 장부(`PressBook`)의 다리 단위 장면. 결과(`forward_settled`), 유지한 HTTP 세션의 문서
//! 교체(`retire_page`, T18d), view 철거(`retire_view`, T19)가 그 키의 누름을 일련번호로 찾는다.

use super::tests::{ch, strings, unknown_physical};
use crate::host_api::webview::keys::{
    HostShortcutPolicy, ShortcutSources, WebViewKeyBridge, WebViewKeySink,
};
use crate::webview::StrayRoute;
use crate::webview::press_book::Decision;
use winit::keyboard::ModifiersState;

const B: u32 = 11;
const C: u32 = 12;
const X: u16 = 53;
const K: u64 = 0x2e;

/// host 조합 Ctrl+B 를 가져가고 키 쥘 곳이 B 인 다리.
fn bridge() -> WebViewKeyBridge {
    let bridge = WebViewKeyBridge::new();
    bridge.set_policy(HostShortcutPolicy::new(ShortcutSources {
        host: strings(&["ctrl+b"]),
        ..Default::default()
    }));
    bridge.set_key_holder(Some(B));
    bridge
}

fn forward(bridge: &WebViewKeyBridge, surface: u32) -> u64 {
    (bridge.forward_key(
        surface,
        ch("b"),
        unknown_physical(),
        ModifiersState::CONTROL,
    ))
    .expect("host 조합")
}

/// Windows·macOS 갈래: 유지한 HTTP 세션의 문서 교체는 지운 번호마다 처리된 결과를 장부에 먼저 적는다. 결과를 기다리던
/// 누름은 처리된 누름(`Acted`)이 되어 뒤 반복을 받지 않고, 그 자리에서 넘긴 누름은 그대로다. 그 뒤 온 늦은 결과는
/// 결정을 바꾸지 않는다.
#[test]
fn book_retained_http_replace_acts_like_develop() {
    let bridge = bridge();
    let id = forward(&bridge, B);
    let held = bridge.native_forwarded(id, B, K);
    bridge.native_decided(B, K + 1, true);
    assert_eq!(bridge.retire_page(B), vec![id]);
    bridge.forward_settled(id, true);
    let book = bridge.book();
    assert_eq!(book.decision(held), Some(Decision::Acted(B)));
    assert_eq!(book.forward_refs(), 0);
    drop(book);
    assert_eq!(
        bridge.native_released(B, K + 1).map(|(_, d)| d),
        Some(Decision::Page(B))
    );
}

/// Linux 갈래: 문서 교체는 그 번호의 참조만 지우고 결정을 바꾸지 않는다. 키 쥘 곳 B 의 다음 down 은 그 누름의 반복으로
/// 페이지에 가고(host 로 따로 전달), 처리된 누름으로 바뀌지 않는다.
#[test]
fn linux_retained_http_replace_keeps_forwarding_repeats() {
    let bridge = bridge();
    let down = bridge.stray_decision(B, X, true);
    assert_eq!((down.route, down.follows), (StrayRoute::Page, false));
    let press = down.press.expect("새 누름");
    let id = forward(&bridge, B);
    bridge.forward_bound(id, B, Some(press));
    assert_eq!(bridge.retire_page(B), vec![id]);
    assert_eq!(bridge.book().decision(press), Some(Decision::Page(B)));
    assert_eq!(bridge.book().forward_refs(), 0);
    let repeat = bridge.stray_decision(B, X, true);
    assert_eq!(
        (repeat.route, repeat.follows, repeat.press),
        (StrayRoute::Page, true, Some(press))
    );
}

/// view 철거는 결정을 바꾸지 않고 그 view 가 넘긴 번호의 참조만 지운다. Linux: B 페이지가 받은 누름의 반복이 C 에 오면
/// C 가 지금 규칙으로 새로 판정한다(키 쥘 곳이 아닌 C 는 창으로). Windows·macOS: 같은 surface 의 새 view 는 옛 누름을
/// 보지 못하고 늦은 결과는 아무것도 바꾸지 않는다.
#[test]
fn book_retired_view_keeps_the_decision() {
    let bridge = bridge();
    let press = bridge.stray_decision(B, X, true).press.expect("새 누름");
    let id = forward(&bridge, B);
    bridge.forward_bound(id, B, Some(press));
    let native = forward(&bridge, B);
    bridge.native_forwarded(native, B, K);
    bridge.retire_view(B);
    assert_eq!(bridge.book().forward_refs(), 0);
    assert_eq!(bridge.book().decision(press), Some(Decision::Page(B)));
    let on_c = bridge.stray_decision(C, X, true);
    assert_eq!(
        (on_c.route, on_c.follows, on_c.press),
        (StrayRoute::Window, false, Some(press))
    );
    bridge.forward_settled(native, true);
    assert_eq!(bridge.native_released(B, K), None, "새 view 의 빈 색인");
}

/// Linux 키 쥘 곳 B 의 down(번호 1), 반복 down(번호 2), 이미 합성된 사건(번호 3, 누름 없음)은 각 번호의 결과가 그
/// 사건만 끝낸다. 결과는 결정을 바꾸지 않고, 뗀 누름의 기록은 마지막 번호의 결과까지 남는다.
#[test]
fn linux_repeat_forward_results_end_only_their_event() {
    let bridge = bridge();
    let press = bridge.stray_decision(B, X, true).press.expect("새 누름");
    let first = forward(&bridge, B);
    bridge.forward_bound(first, B, Some(press));
    assert!(bridge.stray_decision(B, X, true).follows);
    let repeat = forward(&bridge, B);
    bridge.forward_bound(repeat, B, Some(press));
    let synthetic = forward(&bridge, B);
    bridge.forward_bound(synthetic, B, None);
    bridge.forward_settled(first, false);
    assert_eq!(bridge.book().decision(press), Some(Decision::Page(B)));
    assert_eq!(bridge.stray_decision(B, X, false).route, StrayRoute::Page);
    assert_eq!(bridge.stray_records(), 1, "반복 번호가 누름을 가리킨다");
    bridge.forward_settled(repeat, true);
    assert_eq!(bridge.stray_records(), 0);
    assert_eq!(bridge.book().forward_refs(), 1);
    bridge.forward_settled(synthetic, true);
    assert_eq!(bridge.book().forward_refs(), 0);
}

/// Windows·macOS: B 가 가져간 키의 반복 표시 down 이 C view 에 오면 C 에는 그 키의 열린 누름이 없어 C 의 기존 판정
/// (`Unknown`)이다. B 의 누름과 결과는 그대로이고, C 의 key-up 은 B 의 누름을 닫지 않는다.
#[test]
fn windows_repeat_on_another_view_stays_unknown() {
    let bridge = bridge();
    let id = forward(&bridge, B);
    let on_b = bridge.native_forwarded(id, B, K);
    assert_eq!(bridge.native_open(C, K), None);
    assert_eq!(bridge.native_released(C, K), None);
    assert_eq!(bridge.native_open(B, K), Some((on_b, Decision::Pending(B))));
    bridge.forward_settled(id, true);
    assert_eq!(bridge.native_open(B, K), Some((on_b, Decision::Page(B))));
}

/// Windows·macOS: Given 사본 상한 1인 view B 가 키 K 를 가져간 뒤 K 를 쥔 채 다른 키를 가져가 K 의 사본이 밀려났다,
/// When 밀려난 번호의 결과(처리 안 됨·처리됨)나 유지한 HTTP 세션의 문서 교체가 온다, Then 사본 없는 번호는 K 누름의
/// 결정을 정하지 않는다. 결정은 `Page`·`Acted` 가 되지 않고, K 의 반복은 그 결과를 따라 페이지로 넘어가지 않는다.
#[test]
fn a_copy_less_serial_never_decides_its_press() {
    for settle in ["pass", "acted", "retire"] {
        let bridge = bridge();
        let mut hold = crate::host_api::webview::key_hold::KeyHold::with_limit(1);
        let first = forward(&bridge, B);
        let press = bridge.native_forwarded(first, B, K);
        assert_eq!(hold.forwarded(first, press, "k down"), None);
        let second = forward(&bridge, B);
        let other = bridge.native_forwarded(second, B, K + 1);
        assert_eq!(hold.forwarded(second, other, "other down"), Some(first));
        bridge.copy_evicted(first);
        match settle {
            "retire" => assert_eq!(bridge.retire_page(B), vec![first, second]),
            _ => bridge.forward_settled(first, settle == "pass"),
        }
        let decision = bridge.book().decision(press);
        assert!(
            !matches!(decision, Some(Decision::Page(_) | Decision::Acted(_))),
            "{settle}: {decision:?}"
        );
        let repeat = hold.repeat(bridge.native_open(B, K), "k repeat");
        assert_ne!(
            repeat,
            crate::host_api::webview::key_hold::RepeatRoute::Pass("k repeat"),
            "{settle}"
        );
    }
}
