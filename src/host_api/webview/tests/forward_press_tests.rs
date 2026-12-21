//! host 가 가져간 키와 누름 장부(`PressBook`)의 다리 단위 장면. 결과(`forward_settled`), 유지한 HTTP 세션의 문서
//! 교체(`retire_page`), view 철거(`retire_view`)가 그 키의 누름을 일련번호로 찾는다.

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

/// Windows·macOS 갈래의 장면: Given 사본 상한 2인 view B 가 키 A·C·D 를 차례로 가져가 A 의 사본이 밀려났고, C 의
/// key-up 은 결과 전에 와 C 의 사본에 붙잡혔고, D 는 아직 쥐고 있다. When 유지한 HTTP 세션이 문서를 바꾼다(다리의 정산
/// 뒤 지운 번호마다 처리된 결과로 사본을 끝냄), Then 붙잡은 C 의 key-up 은 정확히 한 번 나가고, D 는 처리된 누름이 되어
/// 반복을 받지 않으며, 사본 없는 A 의 결정은 바뀌지 않는다. 그 뒤 온 늦은 결과는 아무것도 내보내지 않는다.
#[test]
fn windows_retained_http_replace_lets_a_held_release_out_once() {
    use crate::host_api::webview::key_hold::{KeyHold, RepeatRoute};
    let bridge = bridge();
    let mut hold = KeyHold::with_limit(2);
    let take = |hold: &mut KeyHold<&'static str>, key: u64, down: &'static str| {
        let id = forward(&bridge, B);
        let press = bridge.native_forwarded(id, B, key);
        if let Some(evicted) = hold.forwarded(id, press, down) {
            bridge.copy_evicted(evicted);
        }
        (id, press)
    };
    let (a, press_a) = take(&mut hold, K, "a down");
    let (c, _) = take(&mut hold, K + 1, "c down");
    let (d, press_d) = take(&mut hold, K + 2, "d down");
    let closed = bridge.native_released(B, K + 1);
    assert_eq!(
        hold.release(closed, "c up"),
        None,
        "결과 전 key-up 을 붙잡는다"
    );
    let a_before = bridge.book().decision(press_a);
    let mut released = Vec::new();
    for id in bridge.retire_page(B) {
        if let Some(settled) = hold.finish(id, false) {
            assert!(
                settled.replay.is_empty(),
                "처리된 결과는 key-down 을 넘기지 않는다"
            );
            released.extend(settled.release);
        }
    }
    assert_eq!(released, vec!["c up"], "붙잡은 key-up 은 한 번");
    assert_eq!(
        bridge.book().decision(press_a),
        a_before,
        "사본 없는 번호의 결정은 그대로"
    );
    assert_eq!(bridge.book().decision(press_d), Some(Decision::Acted(B)));
    assert_eq!(
        hold.repeat(bridge.native_open(B, K + 2), "d repeat"),
        RepeatRoute::Drop
    );
    for id in [a, c, d] {
        bridge.forward_settled(id, true);
        assert_eq!(
            hold.finish(id, true),
            None,
            "늦은 결과는 아무것도 내보내지 않는다"
        );
    }
    assert_eq!(bridge.book().forward_refs(), 0);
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
    bridge.forward_bound(id, B, Some(press), true);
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
    bridge.forward_bound(id, B, Some(press), true);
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
    bridge.forward_bound(first, B, Some(press), true);
    assert!(bridge.stray_decision(B, X, true).follows);
    let repeat = forward(&bridge, B);
    bridge.forward_bound(repeat, B, Some(press), false);
    let synthetic = forward(&bridge, B);
    bridge.forward_bound(synthetic, B, None, false);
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

/// host 가 가져간 키를 다리 대기열 순서로 소비하는 대역. 처리 콜백은 번호만 적고, 결과·버림은 다리의 장부와 view 의
/// 붙잡은 사본(`KeyHold`)에 알린다. 소비 루프는 제품 함수(`consume_native_inputs`)다. `nested` 번호를 처리하는
/// 콜백 안에서는 view B 가 키 K+1 을 새로 가져간다(사본 상한이 차 있으면 앞 사본이 밀려난다).
struct Consume<'a> {
    bridge: &'a WebViewKeyBridge,
    hold: &'a mut crate::host_api::webview::key_hold::KeyHold<&'static str>,
    dispatched: Vec<u64>,
    finished: Vec<u64>,
    discarded: Vec<u64>,
    released: Vec<&'static str>,
    nested: Option<u64>,
}

impl<'a> Consume<'a> {
    fn new(
        bridge: &'a WebViewKeyBridge,
        hold: &'a mut crate::host_api::webview::key_hold::KeyHold<&'static str>,
    ) -> Self {
        Self {
            bridge,
            hold,
            dispatched: Vec::new(),
            finished: Vec::new(),
            discarded: Vec::new(),
            released: Vec::new(),
            nested: None,
        }
    }
}

impl crate::app::webview::webview_keys::ForwardedKeyConsumer for Consume<'_> {
    fn dispatch(
        &mut self,
        _id: winit::window::WindowId,
        ev: crate::webview::WebViewKeyEvent,
    ) -> crate::app::webview::webview_keys::ForwardedKeyOutcome {
        self.dispatched.push(ev.id);
        if self.nested == Some(ev.id) {
            let id = forward(self.bridge, B);
            let press = self.bridge.native_forwarded(id, B, K + 1);
            if let Some(evicted) = self.hold.forwarded(id, press, "nested down") {
                self.bridge.copy_evicted(evicted);
            }
        }
        crate::app::webview::webview_keys::ForwardedKeyOutcome::Handled
    }

    fn apply_focus_opens(&mut self, _id: winit::window::WindowId) {}

    fn finish(
        &mut self,
        _id: winit::window::WindowId,
        _surface_id: u32,
        key_id: u64,
        outcome: crate::app::webview::webview_keys::ForwardedKeyOutcome,
    ) {
        self.finished.push(key_id);
        let pass = outcome == crate::app::webview::webview_keys::ForwardedKeyOutcome::NotHandled;
        self.bridge.forward_settled(key_id, pass);
        if let Some(settled) = self.hold.finish(key_id, pass) {
            self.released.extend(settled.release);
        }
    }

    fn forward_blocked(&mut self, _id: winit::window::WindowId, key_id: u64) -> bool {
        self.bridge.forward_blocked(key_id)
    }

    fn discard(&mut self, _id: winit::window::WindowId, _surface_id: u32, key_id: u64) {
        self.discarded.push(key_id);
        self.bridge.forward_discarded(key_id);
        self.hold.discard(key_id);
    }
}

impl crate::app::webview::webview_keys::NativeInputConsumer for Consume<'_> {
    fn begin_native_inputs(&mut self, _id: winit::window::WindowId) -> bool {
        self.bridge.begin_consuming()
    }

    fn next_native_input(
        &mut self,
        _id: winit::window::WindowId,
    ) -> Option<crate::webview::NativeInput> {
        self.bridge.pop_input()
    }

    fn end_native_inputs(&mut self, _id: winit::window::WindowId) {
        self.bridge.end_consuming();
    }

    fn publish_key_holder(&mut self, _id: winit::window::WindowId) {}

    fn native_press(
        &mut self,
        _id: winit::window::WindowId,
        _surface_id: u32,
        _kind: crate::webview::PressKind,
    ) {
    }
}

/// Given 사본 상한 1인 view B 가 키 A(Ctrl+B 첫 누름)를 가져간 뒤, A 를 쥔 채 키 C 를 가져가 A 의 사본이 밀려났다,
/// When 회차 끝에 대기열을 소비한다, Then A 의 번호는 처리 콜백 없이 버리고(host 동작 0) A 의 key-up 은 소비하며, C 는
/// 처리한다. 대조: 밀려나지 않으면 두 번호 모두 처리한다.
#[test]
fn an_evicted_forward_never_runs_its_host_action() {
    for evict in [true, false] {
        let bridge = bridge();
        let limit = if evict { 1 } else { 2 };
        let mut hold = crate::host_api::webview::key_hold::KeyHold::with_limit(limit);
        let a = forward(&bridge, B);
        let press_a = bridge.native_forwarded(a, B, K);
        assert_eq!(hold.forwarded(a, press_a, "a down"), None);
        let c = forward(&bridge, B);
        let press_c = bridge.native_forwarded(c, B, K + 1);
        if let Some(evicted) = hold.forwarded(c, press_c, "c down") {
            bridge.copy_evicted(evicted);
        }
        let closed = bridge.native_released(B, K);
        let a_up = hold.release(closed, "a up");
        let mut consume = Consume::new(&bridge, &mut hold);
        crate::app::webview::webview_keys::consume_native_inputs(
            &mut consume,
            winit::window::WindowId::from(1),
        );
        if evict {
            assert_eq!(consume.dispatched, vec![c], "밀려난 키의 host 동작 0");
            assert_eq!(a_up, None, "버린 누름의 key-up 은 페이지로 가지 않는다");
            assert!(consume.released.is_empty());
        } else {
            assert_eq!(consume.dispatched, vec![a, c]);
            assert_eq!(consume.released, vec!["a up"]);
        }
        assert_eq!(bridge.book().forward_refs(), 0);
    }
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

/// Given 사본 상한 1인 view B 가 키 A 를 가져갔다, When A 를 처리하는 콜백 안에서 B 가 다른 키를 가져가 A 의 사본이
/// 밀려난다, Then 이미 실행한 A 의 처리는 그대로 두고(콜백 1번) A 는 결과 대신 버림으로 끝나며(결과 통지 0, 버림 1),
/// 콜백 안에서 온 키는 A 뒤에 처리한다. 대조: 상한 2 에서는 A 도 결과로 끝난다.
#[test]
fn a_forward_evicted_during_its_callback_ends_as_discarded() {
    for evict in [true, false] {
        let bridge = bridge();
        let limit = if evict { 1 } else { 2 };
        let mut hold = crate::host_api::webview::key_hold::KeyHold::with_limit(limit);
        let a = forward(&bridge, B);
        let press_a = bridge.native_forwarded(a, B, K);
        assert_eq!(hold.forwarded(a, press_a, "a down"), None);
        let mut consume = Consume::new(&bridge, &mut hold);
        consume.nested = Some(a);
        crate::app::webview::webview_keys::consume_native_inputs(
            &mut consume,
            winit::window::WindowId::from(1),
        );
        assert_eq!(consume.dispatched.len(), 2, "콜백은 키마다 한 번");
        assert_eq!(consume.dispatched[0], a, "A 다음에 콜백 안에서 온 키");
        let nested = consume.dispatched[1];
        if evict {
            assert_eq!(consume.finished, vec![nested], "밀려난 A 의 결과 통지 0");
            assert_eq!(consume.discarded, vec![a], "A 는 버림 1");
        } else {
            assert_eq!(consume.finished, vec![a, nested]);
            assert!(consume.discarded.is_empty());
        }
        assert_eq!(bridge.book().forward_refs(), 0);
    }
}

/// Given 결과를 기다리는 사본에 key-up 이 붙잡혀 있는데 장부가 그 번호를 막았다(사건 단위 퇴출), When 대기열을 소비한다,
/// Then 처리 콜백 없이 버림으로 끝나 붙잡은 key-up 이 나가지 않는다. 대조: 막히지 않은 번호는 처리 뒤 결과로 key-up 을 낸다.
#[test]
fn a_blocked_forward_is_discarded_without_its_held_release() {
    for blocked in [true, false] {
        let bridge = bridge();
        let mut hold = crate::host_api::webview::key_hold::KeyHold::default();
        let id = forward(&bridge, B);
        let press = bridge.native_forwarded(id, B, K);
        assert_eq!(hold.forwarded(id, press, "down"), None);
        let closed = bridge.native_released(B, K);
        assert_eq!(
            hold.release(closed, "up"),
            None,
            "결과 전 key-up 을 붙잡는다"
        );
        if blocked {
            bridge.forward_bound(id, B, None, false);
            bridge.copy_evicted(id);
        }
        let mut consume = Consume::new(&bridge, &mut hold);
        crate::app::webview::webview_keys::consume_native_inputs(
            &mut consume,
            winit::window::WindowId::from(1),
        );
        if blocked {
            assert!(consume.dispatched.is_empty());
            assert!(
                consume.released.is_empty(),
                "막힌 번호의 key-up 은 나가지 않는다"
            );
        } else {
            assert_eq!(consume.dispatched, vec![id]);
            assert_eq!(consume.released, vec!["up"]);
        }
        assert_eq!(hold.finish(id, true), None, "사본이 남지 않는다");
    }
}
