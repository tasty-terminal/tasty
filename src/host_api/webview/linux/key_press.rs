//! native WebView의 키 누름을 host 정책으로 판정한다. 키 쥘 곳이 아닌 이 페이지가 받은 키는 창으로 다시 보낸다.
//! 편집 바인딩은 입력 순서 경로로, host 단축키는 host 큐로 보내고 나머지는 WebKit 기본 처리에 둔다. 계약: `docs/design/systems/webview.md`.

use std::rc::Rc;

use gtk::prelude::*;
use webkit2gtk::WebView;

use super::super::keys::WebViewKeySink;
use super::super::{StrayDecision, StrayRoute};
use super::key_replay::KeyReplay;
use super::stray_send::{self, KeyFields, X11KeyOps};
use super::{edit, modifier_notify, selection};
use super::{gdk_keyval_to_winit_key, gdk_state_to_winit_mods, x11_keycode_to_physical};

pub(super) fn connect(
    webview: &WebView,
    surface_id: u32,
    bridge: Rc<dyn WebViewKeySink>,
    edit_guard: edit::EditGuard,
    key_replay: Rc<KeyReplay>,
    stray_ops: Option<Rc<X11KeyOps>>,
) {
    let release_bridge = bridge.clone();
    let release_ops = stray_ops.clone();
    webview.connect_key_press_event(move |wv, ev| {
        // 넘친 page를 다시 여는 키는 Tasty가 넣은 키다. 판정하지 않고 확장으로 보낸다.
        if selection::is_reopen_key(*ev.keyval(), ev.state(), ev.hardware_keycode()) {
            return gtk::glib::Propagation::Proceed;
        }
        // WebKit 기본 처리 전에 Super 계열을 DOM metaKey로 보이게 한다. UI 분류에는 영향이 없다.
        selection::add_meta_for_webkit(ev);
        // host가 처리하지 못해 다시 넣은 키와 페이지가 처리하지 않아 WebKit이 다시 보낸 키는 판정하지 않고
        // 엔진·페이지로 보낸다.
        if key_replay.is_judged(ev) {
            return gtk::glib::Propagation::Proceed;
        }
        key_replay.note_judged(ev);
        // 키 쥘 곳이 아닌 이 페이지가 받은 키는 수식키·편집·host 판정 전에 창으로 보낸다.
        let page = match route_stray(&*bridge, surface_id, stray_ops.as_deref(), ev, true) {
            Ok(page) => page,
            Err(propagation) => return propagation,
        };
        // 이 press 신호에는 repeat 플래그가 없어 반복 입력도 host로 전달한다.
        // `ev.is_modifier()`는 실제 수식키에도 거짓이라 keysym으로 판정한다(`modifier_notify`).
        if modifier_notify::is_modifier_keysym(*ev.keyval()) {
            return key_replay.pass_page_press(wv, ev);
        }
        // host가 직접 시작한 선택 질의는 이 키 뒤에 실행하지 않는다.
        let newer = edit_guard.note_key(ev.time());
        let Some(key) = gdk_keyval_to_winit_key(ev.keyval()) else {
            return key_replay.pass_page_press(wv, ev);
        };
        let physical = x11_keycode_to_physical(ev.hardware_keycode());
        let mods = gdk_state_to_winit_mods(ev.state());
        if bridge.blocks_edit_key(surface_id, &key, &physical, mods) {
            return gtk::glib::Propagation::Stop;
        }
        // 사용자 편집 바인딩은 키를 받은 이 WebView에서 입력 순서대로 엔진 명령으로 실행한다.
        if let Some(action) = bridge.edit_action(surface_id, &key, &physical, mods) {
            // 응답 전에 창 전체가 막히거나 이 surface 경로가 덮이면 실행하지 않도록 응답 때 다시 묻는다.
            let gate = bridge.clone();
            let blocked: edit::Blocked = Box::new(move || gate.edit_reply_blocked(surface_id));
            let arm_key = selection::ArmKey::from_gdk(ev.keyval(), ev.state());
            let (propagation, echo_arm) =
                edit::run_key_action(wv, ev, action, arm_key, &edit_guard, blocked);
            if let Some(arm) = echo_arm {
                // 대상이 없는 Copy·Cut·Paste는 확장이 엔진·페이지로 넘기고, 처리되지 않으면 WebKit이 다시 보낸다.
                // 그 반송이 다시 무장하지 않게 한다. 확장이 처리했다고 답하면 표지를 지운다.
                key_replay.note_passed_edit(ev, arm);
            }
            return match propagation {
                gtk::glib::Propagation::Proceed => key_replay.pass_page_press(wv, ev),
                gtk::glib::Propagation::Stop => gtk::glib::Propagation::Stop,
            };
        }
        // 바인딩에서 빠진 조합은 확장이 더 소유하지 않게 한다. 이 메시지는 키보다 먼저 도착한다.
        if newer
            && let Some(arm_key) = selection::ArmKey::from_gdk(ev.keyval(), ev.state())
            && edit_guard.unclaim(arm_key)
        {
            selection::unclaim(wv, arm_key);
        }
        if let Some(id) = bridge.forward_key(surface_id, key, physical, mods) {
            // 가져간 사건을 그 누름에 묶는다. 새로 연 누름의 down 이면 첫 down 이다. 이미 합성된 GDK 사건은 누름
            // 없이 사건 단위로 적는다. 사본이 상한에 밀려나면 장부가 그 사건(첫 down 이면 그 누름)을 버린다.
            let first = page.is_some_and(|d| d.opened);
            bridge.forward_bound(id, surface_id, page.and_then(|d| d.press), first);
            if let Some(evicted) = key_replay.note_forwarded(id, ev) {
                bridge.copy_evicted(evicted);
            }
            gtk::glib::Propagation::Stop
        } else {
            key_replay.pass_page_press(wv, ev)
        }
    });
    webview.connect_key_release_event(move |_wv, ev| {
        selection::add_meta_for_webkit(ev);
        route_stray(
            &*release_bridge,
            surface_id,
            release_ops.as_deref(),
            ev,
            false,
        )
        .err()
        .unwrap_or(gtk::glib::Propagation::Proceed)
    });
}

/// 이 페이지가 받은 키 사건의 행선을 다리에 묻고(`WebViewKeySink::stray_decision`), 창으로 갈 키는 운반 표지를 달아
/// 부모 창에 다시 보낸다(`stray_send::carry_to_parent`). 페이지가 처리할 키면 `Ok` 와 그 판정이다(이미 합성된 GDK 사건은
/// 판정 없이 `Ok(None)`, 다시 보내지 않고 페이지 경로에 둔다). 그 밖에는 `Err` 와 GTK 전파 값이다. 보내지 못한
/// 새 누름은 버리고 그 반복·뗌도 버리게 한다. 창 결정을 따른 누름(반복)을 보내지 못하면 그 사건만 버린다. X focus 를 돌린 창의 surface 는 송신 결과와 따로 적는다(`stray_send::settle`).
fn route_stray(
    bridge: &dyn WebViewKeySink,
    surface_id: u32,
    ops: Option<&X11KeyOps>,
    ev: &gtk::gdk::EventKey,
    press: bool,
) -> Result<Option<StrayDecision>, gtk::glib::Propagation> {
    if ev.is_send_event() {
        return Ok(None);
    }
    let keycode = ev.hardware_keycode();
    let decision = bridge.stray_decision(surface_id, keycode, press);
    match decision.route {
        StrayRoute::Page => return Ok(Some(decision)),
        StrayRoute::Drop => {}
        StrayRoute::Window => {
            let fields = KeyFields {
                press,
                keycode,
                state: ev.state().bits(),
                group: ev.group(),
                time: ev.time(),
                modifier: modifier_notify::is_modifier_keysym(*ev.keyval()),
            };
            let resend = ops.map(|ops| {
                stray_send::carry_to_parent(bridge, decision.press, |tag| {
                    stray_send::send_to_parent(
                        ops,
                        fields,
                        ops.display(),
                        ops.parent,
                        ops.root,
                        tag,
                    )
                })
            });
            stray_send::settle_with_page_windows(bridge, decision, press, resend);
        }
    }
    Err(gtk::glib::Propagation::Stop)
}
