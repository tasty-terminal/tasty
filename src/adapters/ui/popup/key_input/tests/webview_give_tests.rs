//! OS 키 포커스 주기(`webview_sync::key_give::give_webview_key_focus`): 게시 키 쥘 곳 WebView 가 이번 동기화에 보이도록
//! 결정됐고 창이 OS 키 소유를 가지며 대기열이 비었으면, 사건 하나당 한 번 OS 키 포커스를 준다. 장면은 좌우 두
//! surface(L·R)의 실제 엔진이고 엔진 포커스는 L 이다. 동기화는 회수·게시·주기·정산 꼬리(`sync_tail`)를 같은 순서로
//! 돌고, 표시 결정은 `shown` 이 대신한다.

use std::cell::{Cell, RefCell};

use super::webview_release::{FakeWebView, SyncTail, defs_scene, holding, sync_tail};
use super::{SURFACE_L, SURFACE_R};
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::{PopupScope, PopupState};
use crate::app::webview::webview_sync::key_give::last_given;
use crate::app::webview::webview_sync::key_release::{KeyFocusWebView, key_focus_retry_due};
use crate::core::CoreState;
use crate::host_api::webview::keys::{HostShortcutPolicy, ShortcutSources, WebViewKeySink};
use crate::intent::OpenRequest;
use crate::state::RequestContext;
use crate::state::pointer::webview_overlay::OverlayMode;
use crate::webview::{
    GiveOutcome, GiveRefusal, KeyMap, NativeInput, WebViewKeyBridge, WindowSample,
};

/// 키 쥘 곳이 L 이고 host 조합 Ctrl+J 를 가져가는 다리.
fn bridge() -> WebViewKeyBridge {
    let bridge = WebViewKeyBridge::default();
    bridge.set_policy(HostShortcutPolicy::new(ShortcutSources {
        host: vec!["ctrl+j".to_string()],
        ..Default::default()
    }));
    bridge.set_key_holder(Some(SURFACE_L));
    bridge
}

/// `sid` 가 넘긴 host 키 한 건을 대기열에 넣는다.
fn forward(bridge: &WebViewKeyBridge, sid: u32) {
    use winit::keyboard::{Key, ModifiersState, NativeKeyCode, PhysicalKey};
    let holder = bridge.key_holder();
    bridge.set_key_holder(Some(sid));
    let forwarded = bridge.forward_key(
        sid,
        Key::Character("j".into()),
        PhysicalKey::Unidentified(NativeKeyCode::Unidentified),
        ModifiersState::CONTROL,
    );
    bridge.set_key_holder(holder);
    assert!(forwarded.is_some(), "키가 대기열에 든다");
}

/// 동기화 한 번. 모드는 Opaque, overlay 값은 동기화처럼 지금 상태에서 읽는다.
fn sync<W: KeyFocusWebView>(
    state: &mut RequestContext,
    core: &CoreState,
    bridge: &WebViewKeyBridge,
    wvs: &[(u32, &W)],
    shown: &[u32],
) -> SyncTail {
    let overlay_open = state.has_egui_overlay_open();
    sync_tail(
        state,
        core,
        bridge,
        &|_| true,
        OverlayMode::Opaque,
        overlay_open,
        wvs,
        shown,
    )
}

/// 회차 끝 소비: 대기열을 도착 순서대로 꺼내 누름 알림의 전이와 게시를 적용한다(전달 키는 처리한 것으로 버린다).
/// 선택이 바뀐 누름이 있었으면 참이다(소비 자체의 다시 그리기).
fn drain(state: &mut RequestContext, core: &CoreState, bridge: &WebViewKeyBridge) -> bool {
    let mut changed = false;
    while let Some(input) = bridge.pop_input() {
        if let NativeInput::Press { surface_id, kind } = input {
            changed |= crate::app::webview::webview_keys::press_and_publish(
                state,
                core,
                bridge,
                surface_id,
                kind,
                &|_| true,
            );
        }
    }
    changed
}

/// surface `sid` 범위 덮개를 등록하고 포커스 없이 연다.
fn open_surface_cover(state: &mut RequestContext, id: &'static str, sid: u32) {
    let mut p = PopupState::new(
        id,
        "cover".to_string(),
        egui::vec2(120.0, 60.0),
        PopupScope::Surface(sid),
    );
    p.look = p.look.covering(true);
    p.declared_look = p.look;
    state.popups.register(p);
    state
        .popups
        .open_request(&OpenRequest::new(id, PopupScope::Surface(sid)), false)
        .expect("덮개가 열린다");
}

fn open_palette(state: &mut RequestContext) {
    state
        .popups
        .open_request(
            &OpenRequest::new(COMMAND_PALETTE_POPUP_ID, PopupScope::Window)
                .centered()
                .focused(),
            true,
        )
        .expect("팔레트가 열린다");
}

/// T1: Given 키 쥘 곳 L, L 이 보이도록 결정됐고 창이 OS 키 소유를 가지며 대기열이 비었을 때, When 동기화하면, Then L 에
/// 한 번 주고 같은 사건으로는 다시 주지 않는다. 대조(모두 0): 창 소유가 아님, Hide 가 아닌 모드에서 그림이 준비되지
/// 않아 표시 결정만 빔(W2 의 드러남은 참), Hide 모드, 주소 띠가 키를 쥠, L 이 이미 쥠, 키 쥘 곳이 터미널(R).
#[test]
fn the_published_holder_webview_gets_the_os_key_focus_once_it_is_shown() {
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    let tail = sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(tail.published, Some(SURFACE_L));
    assert_eq!(l.gives.get(), 1);
    assert!(l.holds.get());
    assert!(last_given(&state.webview_key_give));
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 1, "같은 사건으로는 다시 주지 않는다");

    type Setup = fn(&mut RequestContext, &CoreState, &FakeWebView) -> (OverlayMode, bool, Vec<u32>);
    let controls: [(&str, Setup); 6] = [
        ("창 소유 아님", |_, _, l| {
            l.sample.set(WindowSample::NotOwned);
            (OverlayMode::Opaque, false, vec![SURFACE_L])
        }),
        ("그림 미준비", |_, _, _| {
            (OverlayMode::Opaque, false, vec![])
        }),
        ("Hide", |_, _, _| (OverlayMode::Hide, true, vec![])),
        ("주소 띠", |state, _, _| {
            state.html_address.set_focused_for_test(SURFACE_L);
            (OverlayMode::Opaque, false, vec![SURFACE_L])
        }),
        ("이미 쥠", |_, _, l| {
            l.holds.set(true);
            (OverlayMode::Opaque, false, vec![SURFACE_L])
        }),
        ("터미널", |state, core, _| {
            assert!(state.focus_surface_by_id(core, SURFACE_R));
            (OverlayMode::Opaque, false, vec![SURFACE_L])
        }),
    ];
    for (label, setup) in controls {
        let (mut state, mut session) = defs_scene();
        let bridge = self::bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        let (mode, overlay_open, shown) = setup(&mut state, &core, &l);
        sync_tail(
            &mut state,
            &core,
            &bridge,
            &|_| true,
            mode,
            overlay_open,
            &[(SURFACE_L, &l)],
            &shown,
        );
        assert_eq!(l.gives.get(), 0, "{label}");
    }
}

/// T2: Given L·R 이 계속 보이고 L 에 줬을 때, When 키 쥘 곳이 R 로 옮겨지면(R 누름), Then 같은 동기화가 L 을 회수하고 R
/// 에 한 번 준다. When 창 팔레트가 열렸다 닫혀 R 이 다시 키 쥘 곳이 되면, Then R 에 한 번 더 준다.
#[test]
fn an_already_shown_webview_gets_the_focus_when_the_holder_moves_to_it() {
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let (l, r) = (FakeWebView::default(), FakeWebView::default());
    let wvs = [(SURFACE_L, &l), (SURFACE_R, &r)];
    let shown = [SURFACE_L, SURFACE_R];
    let engine = session.borrow_mut();
    let core = engine.read();
    sync(&mut state, &core, &bridge, &wvs, &shown);
    assert_eq!((l.gives.get(), r.gives.get()), (1, 0));
    bridge.note_press(SURFACE_R);
    let tail = sync(&mut state, &core, &bridge, &wvs, &shown);
    assert_eq!(tail.published, Some(SURFACE_R));
    assert_eq!(l.released.get(), 1, "L 을 회수했다");
    assert_eq!(r.gives.get(), 1, "R 에 줬다");
    open_palette(&mut state);
    let tail = sync(&mut state, &core, &bridge, &wvs, &shown);
    assert_eq!(tail.published, None);
    assert_eq!(r.released.get(), 1, "팔레트가 키를 쥐어 R 을 회수했다");
    state.popups.close(COMMAND_PALETTE_POPUP_ID);
    let tail = sync(&mut state, &core, &bridge, &wvs, &shown);
    assert_eq!(tail.published, Some(SURFACE_R));
    assert_eq!(r.gives.get(), 2, "R 로 돌아와 한 번 더 줬다");
    assert_eq!(l.gives.get(), 1);
}

/// T3: 대기열 때문에 보류한 주기는 대기열이 비는 경로마다 한 번 다시 판정된다. (a) 회차 끝 소비가 [L 키, R 누름] 을
/// 비움: 소비가 선택을 바꾸고(소비의 다시 그리기) 의무가 한 번 예약하며 다음 동기화가 R 에 준다. (b) 마지막 항목의
/// 발신 view(R)를 지움: 키 쥘 곳 L 이 남아 다음 동기화가 L 에 준다. (c) 대기열이 [R 누름] 뿐: 같은 동기화가 선두에서
/// 소비하고 바로 R 에 준다(의무 0). (d) 키 쥘 곳 R 의 키만 남았다가 R 문서가 바뀜(`retire_page`): 다음 동기화가 R 에
/// 준다. 대조: L 의 키도 남으면 의무가 남는다. 소비 중(꺼낸 항목을 처리하는 동안)의 동기화는 보류한다.
#[test]
fn a_give_held_by_the_queue_runs_once_after_each_drain_path() {
    drain_by_round_end();
    drain_by_retire_view();
    drain_at_the_sync_head();
    drain_by_retire_page();
    hold_while_consuming();
}

/// T3 (a) L 이 쥐지 않아 키 뒤 R 누름 때문에 L 주기를 보류한다.
fn drain_by_round_end() {
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        forward(&bridge, SURFACE_L);
        bridge.note_press(SURFACE_R);
        let (l, r) = (FakeWebView::default(), FakeWebView::default());
        let wvs = [(SURFACE_L, &l), (SURFACE_R, &r)];
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &wvs, &[SURFACE_L, SURFACE_R]);
        assert_eq!(
            (l.gives.get(), r.gives.get()),
            (0, 0),
            "대기열이 남아 보류한다"
        );
        assert!(state.webview_key_focus_due);
        assert!(
            !key_focus_retry_due(&mut state, &bridge),
            "남은 동안 예약하지 않는다"
        );
        assert!(drain(&mut state, &core, &bridge));
        let mut reservations = 0;
        while key_focus_retry_due(&mut state, &bridge) {
            reservations += 1;
        }
        assert_eq!(reservations, 1, "(a) 의무 예약은 한 번이다");
        sync(&mut state, &core, &bridge, &wvs, &[SURFACE_L, SURFACE_R]);
        assert_eq!((l.gives.get(), r.gives.get()), (0, 1), "(a)");
        assert!(!state.webview_key_focus_due);
    }
}

/// T3 (b)
fn drain_by_retire_view() {
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        forward(&bridge, SURFACE_L);
        bridge.note_press(SURFACE_R);
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 0);
        assert!(matches!(
            bridge.pop_input(),
            Some(NativeInput::Forwarded(_))
        ));
        bridge.retire_view(SURFACE_R);
        state.webview_key_give.forget(SURFACE_R);
        assert!(
            key_focus_retry_due(&mut state, &bridge),
            "(b) 한 번 예약한다"
        );
        assert!(!key_focus_retry_due(&mut state, &bridge));
        let tail = sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(tail.published, Some(SURFACE_L));
        assert_eq!(l.gives.get(), 1, "(b)");
    }
}

/// T3 (c)
fn drain_at_the_sync_head() {
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        bridge.note_press(SURFACE_R);
        let r = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        let tail = sync(&mut state, &core, &bridge, &[(SURFACE_R, &r)], &[SURFACE_R]);
        assert!(tail.moved);
        assert_eq!(r.gives.get(), 1, "(c) 같은 동기화가 준다");
        assert!(!key_focus_retry_due(&mut state, &bridge), "(c) 의무 0");
    }
}

/// T3 (d)
fn drain_by_retire_page() {
    for other_key in [false, true] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let r = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        assert!(state.focus_surface_by_id(&core, SURFACE_R));
        forward(&bridge, SURFACE_R);
        if other_key {
            forward(&bridge, SURFACE_L);
        }
        sync(&mut state, &core, &bridge, &[(SURFACE_R, &r)], &[SURFACE_R]);
        assert_eq!(r.gives.get(), 0, "(d) 대기열이 남아 보류한다");
        let retired = bridge.retire_page(SURFACE_R);
        assert_eq!(retired.len(), 1);
        state.webview_key_give.forget(SURFACE_R);
        assert_eq!(
            key_focus_retry_due(&mut state, &bridge),
            !other_key,
            "(d) 다른 키가 남으면 예약하지 않는다"
        );
        assert_eq!(state.webview_key_focus_due, other_key, "(d) 의무 유지");
        if !other_key {
            sync(&mut state, &core, &bridge, &[(SURFACE_R, &r)], &[SURFACE_R]);
            assert_eq!(r.gives.get(), 1, "(d)");
        }
    }
}

/// T3 소비 중
fn hold_while_consuming() {
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        assert!(bridge.begin_consuming());
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 0, "소비 중에는 보류한다");
        assert!(state.webview_key_focus_due);
        bridge.end_consuming();
        assert!(key_focus_retry_due(&mut state, &bridge));
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1);
    }
}

/// T4: Given 키 쥘 곳 L(아직 OS 키 포커스 없음)이고 R 이 surface 범위 덮개에 덮였으며 R WebView 가 OS 키 포커스를 쥘 때,
/// 대기열이 [L 키(R 덮개를 닫는 키), R 누름] 이면, When 동기화하면, Then 덮인 R 누름은 R 을 키 쥘 곳으로 만들지 못해 R
/// 을 회수하고 L 주기는 보류해 의무를 남긴다. When 회차 끝 소비에서 키가 덮개를 닫고 R 누름이 R 을 키 쥘 곳으로
/// 만들면, Then 의무가 예약한 동기화가 R 에 한 번 준다. 대조: 덮개가 그대로면 R 누름은 덮개가 가져 R 에 주지 않는다.
#[test]
fn a_forwarded_key_that_opens_a_covered_page_gives_it_the_focus_after_the_queue() {
    for closes in [true, false] {
        let (mut state, mut session) = defs_scene();
        open_surface_cover(&mut state, "r_cover", SURFACE_R);
        let bridge = bridge();
        forward(&bridge, SURFACE_L);
        bridge.note_press(SURFACE_R);
        let (l, r) = (FakeWebView::default(), holding());
        let wvs = [(SURFACE_L, &l), (SURFACE_R, &r)];
        let shown = [SURFACE_L, SURFACE_R];
        let engine = session.borrow_mut();
        let core = engine.read();
        let tail = sync(&mut state, &core, &bridge, &wvs, &shown);
        assert_eq!(tail.published, Some(SURFACE_L), "closes={closes}");
        assert_eq!(r.released.get(), 1, "덮인 누름은 회수를 보류하지 않는다");
        assert_eq!(l.gives.get(), 0, "대기열 때문에 보류한다");
        assert!(state.webview_key_focus_due);
        assert!(matches!(
            bridge.pop_input(),
            Some(NativeInput::Forwarded(_))
        ));
        if closes {
            state.popups.close("r_cover");
        }
        drain(&mut state, &core, &bridge);
        assert!(key_focus_retry_due(&mut state, &bridge));
        sync(&mut state, &core, &bridge, &wvs, &shown);
        assert_eq!(r.gives.get(), u32::from(closes), "closes={closes}");
        assert_eq!(r.holds.get(), closes, "closes={closes}");
    }
}

/// T5: 대기열에 L 키만 있어 주기만 보류해도 의무가 하나 서고 대기열이 빈 뒤 L 에 준다. Given 키 쥘 곳 L(아직 OS 키
/// 포커스 없음)이고 R WebView 가 OS 키 포커스를 쥐며 대기열이 [L 키, R 누름] 일 때, When
/// 동기화하면, Then R 회수 보류와 L 주기 보류가 의무 하나가 된다. When 대기 중 R 이 닫혀(view 지움) 대기열이 비면,
/// Then 의무가 한 번 예약하고 그 동기화가 L 에 주며 의무가 풀린다. R 에는 주지 않는다.
#[test]
fn a_held_release_and_a_held_give_settle_into_one_duty() {
    // 주기 보류 하나만으로도 의무가 선다.
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        forward(&bridge, SURFACE_L);
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 0, "주기만 보류했다");
        assert!(state.webview_key_focus_due, "주기 보류가 의무가 된다");
        assert!(bridge.pop_input().is_some());
        assert!(key_focus_retry_due(&mut state, &bridge));
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1);
        assert!(!state.webview_key_focus_due);
    }
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    forward(&bridge, SURFACE_L);
    bridge.note_press(SURFACE_R);
    let (l, r) = (FakeWebView::default(), holding());
    let engine = session.borrow_mut();
    let core = engine.read();
    sync(
        &mut state,
        &core,
        &bridge,
        &[(SURFACE_L, &l), (SURFACE_R, &r)],
        &[SURFACE_L, SURFACE_R],
    );
    assert_eq!((r.released.get(), l.gives.get()), (0, 0), "둘 다 보류했다");
    assert!(state.webview_key_focus_due);
    assert!(matches!(
        bridge.pop_input(),
        Some(NativeInput::Forwarded(_))
    ));
    bridge.retire_view(SURFACE_R);
    state.webview_key_give.forget(SURFACE_R);
    let mut reservations = 0;
    while key_focus_retry_due(&mut state, &bridge) {
        reservations += 1;
    }
    assert_eq!(reservations, 1, "의무는 하나다");
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!((l.gives.get(), r.gives.get()), (1, 0));
    assert!(!state.webview_key_focus_due, "의무가 풀렸다");
}

/// T6: 기록은 사건마다 다시 열리고 사건 없이는 닫혀 있다. 각 장면은 L 에 한 번 준 뒤 시작한다. (i) 사건 없이 L 이
/// 쥐지 않게 됨 → 추가 0. (ii) 두 동기화 사이에 L→R(터미널)→L → 추가 0. (iii) L 이 쥐지 않은 채 동기화마다 L→R→L →
/// 추가 1. (iv) 숨음→
/// 보임 → 추가 1. (v) view 교체(`drop_stale_views`) → 추가 1. (vi) 실패 뒤 세 동기화 → 호출은 처음 1 뿐. (vii) HTTP 문서
/// 교체(`retire_page` 자리의 `forget`) → 추가 1. (viii) `NotViewable` 뒤 보임이 이어지는 동안 native 보임이 돌아옴 →
/// 추가 0(한계).
#[test]
fn the_record_reopens_on_each_event_and_stays_shut_without_one() {
    type Step = fn(
        &mut RequestContext,
        &CoreState,
        &WebViewKeyBridge,
        &FakeWebView,
        &dyn Fn(&mut RequestContext, &[u32]),
    );
    let scenes: [(&str, u32, Option<GiveOutcome>, Step); 8] = [
        ("(i)", 1, None, |state, _, _, l, sync| {
            l.holds.set(false);
            sync(state, &[SURFACE_L]);
        }),
        ("(ii)", 1, None, |state, core, _, l, sync| {
            l.holds.set(false);
            assert!(state.focus_surface_by_id(core, SURFACE_R));
            assert!(state.focus_surface_by_id(core, SURFACE_L));
            sync(state, &[SURFACE_L]);
        }),
        ("(iii)", 2, None, |state, core, _, l, sync| {
            // L 이 쥐지 않으니 회수 시도가 없다. 다시 여는 것은 키 쥘 곳 바뀜뿐이다.
            l.holds.set(false);
            assert!(state.focus_surface_by_id(core, SURFACE_R));
            sync(state, &[SURFACE_L]);
            assert!(state.focus_surface_by_id(core, SURFACE_L));
            sync(state, &[SURFACE_L]);
        }),
        ("(iv)", 2, None, |state, _, _, l, sync| {
            // 숨은 native view 는 OS 키 포커스를 잃는다.
            l.holds.set(false);
            sync(state, &[]);
            sync(state, &[SURFACE_L]);
        }),
        ("(v)", 2, None, |state, core, bridge, l, sync| {
            let mut views = std::collections::HashMap::from([(SURFACE_L, FakeWebView::default())]);
            let bound = std::collections::HashSet::new();
            crate::app::webview::webview_sync::key_release::drop_stale_views(
                state,
                core,
                bridge,
                &bound,
                &mut views,
                &[SURFACE_L],
            );
            l.holds.set(false);
            sync(state, &[SURFACE_L]);
        }),
        (
            "(vi)",
            1,
            Some(GiveOutcome::Refused(GiveRefusal::Failed)),
            |state, _, _, _, sync| {
                for _ in 0..3 {
                    sync(state, &[SURFACE_L]);
                }
            },
        ),
        ("(vii)", 2, None, |state, _, bridge, l, sync| {
            bridge.retire_page(SURFACE_L);
            state.webview_key_give.forget(SURFACE_L);
            l.holds.set(false);
            sync(state, &[SURFACE_L]);
        }),
        (
            "(viii)",
            1,
            Some(GiveOutcome::Refused(GiveRefusal::NotViewable)),
            |state, _, _, _, sync| {
                for _ in 0..3 {
                    sync(state, &[SURFACE_L]);
                }
            },
        ),
    ];
    for (label, gives, first, step) in scenes {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        if let Some(outcome) = first {
            l.give_result.set(outcome);
        }
        let engine = session.borrow_mut();
        let core = engine.read();
        let run = |state: &mut RequestContext, shown: &[u32]| {
            sync(state, &core, &bridge, &[(SURFACE_L, &l)], shown);
        };
        run(&mut state, &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1, "{label} 처음 준다");
        step(&mut state, &core, &bridge, &l, &run);
        assert_eq!(l.gives.get(), gives, "{label}");
    }
}

/// T7: Given L 의 binding 이 맞지 않지만 표시 결정에 L 이 남은 조합일 때, When 동기화하면, Then 게시 키 쥘 곳은 없고
/// 주기 호출도 0이다(주기 대상은 게시값이다).
#[test]
fn a_stale_binding_holder_gets_no_give() {
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let tail = sync_tail(
        &mut state,
        &engine.read(),
        &bridge,
        &|sid| sid != SURFACE_L,
        OverlayMode::Opaque,
        false,
        &[(SURFACE_L, &l)],
        &[SURFACE_L],
    );
    assert_eq!(tail.holder, Some(SURFACE_L), "원시 키 쥘 곳은 L 이다");
    assert_eq!(tail.published, None);
    assert_eq!(l.gives.get(), 0);
}

/// T8: Given 앞 패스에서 L 에 줘 기록이 L 을 판정함으로 가질 때, When 주소 띠가 키보드 포커스를 새로 얻고 대기열 선두에
/// L 본문 누름이 있으면, Then 같은 패스에서 띠 자리가 L 을 회수하고(1), 누름이 띠를 놓아 L 이 게시되며, 회수 시도
/// 사건으로 다시 열린 기록이 L 에 한 번 더 줘 L 이 쥔다. 대조: 띠가 이미 포커스를 가져 회수하지 않는 패스는 주지 않는다.
#[test]
fn an_address_band_release_and_a_click_on_its_page_give_it_once() {
    for newly in [true, false] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert!(state.webview_key_give.judged(SURFACE_L));
        if newly {
            state.html_address.set_newly_focused_for_test(SURFACE_L);
        } else {
            state.html_address.set_focused_for_test(SURFACE_L);
        }
        bridge.note_press(SURFACE_L);
        crate::app::webview::webview_sync::key_release::release_page_under_band(
            &mut state,
            &[(SURFACE_L, &l)],
        );
        let tail = sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(tail.published, Some(SURFACE_L), "newly={newly}");
        assert_eq!(l.released.get(), u32::from(newly), "newly={newly}");
        assert_eq!(l.gives.get(), 1 + u32::from(newly), "newly={newly}");
        assert!(l.holds.get(), "newly={newly}");
    }
}

/// T9: W2 회수(`holder != sid || !revealed`)와 주기(`published == sid && sid ∈ shown`)는 한 동기화에서 같은 sid 에 겹치지
/// 않는다. 키 쥘 곳(L·R 터미널) × 모드와 표시 결정(Opaque 보임, Opaque 그림 미준비, Hide 열림) × L 이 처음 쥠 여부의
/// 12행. 판별 행: Hide·overlay 열림·키 쥘 곳 L·L 쥠 → 회수 1, 주기 0, 끝에 쥐지 않음.
#[test]
fn the_w2_release_and_the_give_never_meet_on_one_sid() {
    for holder in [SURFACE_L, SURFACE_R] {
        for (mode, overlay_open, shown) in [
            (OverlayMode::Opaque, false, &[SURFACE_L][..]),
            (OverlayMode::Opaque, false, &[][..]),
            (OverlayMode::Hide, true, &[][..]),
        ] {
            for holds in [true, false] {
                let (mut state, mut session) = defs_scene();
                let bridge = bridge();
                let l = FakeWebView::default();
                l.holds.set(holds);
                let engine = session.borrow_mut();
                let core = engine.read();
                assert!(state.focus_surface_by_id(&core, holder) || holder == SURFACE_L);
                sync_tail(
                    &mut state,
                    &core,
                    &bridge,
                    &|_| true,
                    mode,
                    overlay_open,
                    &[(SURFACE_L, &l)],
                    shown,
                );
                let label = format!("holder {holder} {mode:?} shown {shown:?} holds {holds}");
                let revealed = !(overlay_open && mode == OverlayMode::Hide);
                let release = (holder != SURFACE_L || !revealed) && holds;
                let give = holder == SURFACE_L && shown.contains(&SURFACE_L) && !holds;
                assert_eq!(l.released.get(), u32::from(release), "{label}");
                assert_eq!(l.gives.get(), u32::from(give), "{label}");
                assert!(l.released.get() + l.gives.get() <= 1, "{label}: 겹쳤다");
                if holder == SURFACE_L && mode == OverlayMode::Hide && holds {
                    assert!(!l.holds.get(), "{label}: 판별 행");
                }
            }
        }
    }
}

/// 주기 호출 안에서 다리에 알림을 넣는 시험용 WebView(포커스 반향·다른 콜백의 대역). 호출 안에서 읽은 대기 알림
/// 반영 키 쥘 곳(`holder_after_pending`)을 적는다.
struct EchoWebView<'a> {
    bridge: &'a WebViewKeyBridge,
    holds: Cell<bool>,
    released: Cell<u32>,
    gives: Cell<u32>,
    give_result: GiveOutcome,
    during: Box<dyn Fn(&WebViewKeyBridge) + 'a>,
    seen_holder: RefCell<Option<Option<u32>>>,
}

impl<'a> EchoWebView<'a> {
    fn new(bridge: &'a WebViewKeyBridge, during: impl Fn(&WebViewKeyBridge) + 'a) -> Self {
        Self {
            bridge,
            holds: Cell::new(false),
            released: Cell::new(0),
            gives: Cell::new(0),
            give_result: GiveOutcome::Given,
            during: Box::new(during),
            seen_holder: RefCell::new(None),
        }
    }
}

impl KeyFocusWebView for EchoWebView<'_> {
    fn holds_keyboard_focus(&self) -> bool {
        self.holds.get()
    }

    fn release_keyboard_focus(&self) {
        self.released.set(self.released.get() + 1);
        self.holds.set(false);
    }

    fn give_keyboard_focus(&self) -> GiveOutcome {
        self.gives.set(self.gives.get() + 1);
        (self.during)(self.bridge);
        *self.seen_holder.borrow_mut() = Some(self.bridge.holder_after_pending());
        if self.give_result == GiveOutcome::Given {
            self.holds.set(true);
        }
        self.give_result
    }

    fn window_sample(&self) -> WindowSample {
        WindowSample::Owned
    }

    fn key_map(&self) -> Option<crate::webview::KeyMap> {
        Some(crate::webview::KeyMap::default())
    }
}

/// 대기열의 (surface, 누름 종류) 목록. 전달 키는 `None` 이다.
fn queue(bridge: &WebViewKeyBridge) -> Vec<Option<(u32, crate::webview::PressKind)>> {
    let mut out = Vec::new();
    while let Some(input) = bridge.pop_input() {
        out.push(match input {
            NativeInput::Press { surface_id, kind } => Some((surface_id, kind)),
            _ => None,
        });
    }
    out
}

/// T11(J2 b-sync 거름과 소비 계약). 1: 호출 안 같은 sid 반향은 대기열에 들지 않는다. 2: 호출 안 전달 키와 다른 sid 의
/// 포커스 획득·누름은 순서대로 남는다. 3: 같은 호출 안 뒤 콜백의 대기 알림 판정에 반향이 없다. 4: 알림이 없으면
/// 대기열 그대로. 5·7: 호출 뒤 온 같은 sid 의 포커스 획득은 사용자 획득으로 소비된다(Windows 의 늦은 GotFocus 포함).
/// 6: [주기 L, 키 쥘 곳 R, 늦은 Focus(L)] 은 선택이 L 로 돌아온다(한계 고정). 11: 호출 안 다른 콜백이 Focus(R) 을
/// 넣고 반향 Focus(L) 은 걸러져 소비 뒤 모델 R, 다음 동기화 W2 가 L 회수 1. 14: 거절(`Refused(Failed)`)에도 반향은
/// 거르고 결과를 기록한다.
#[test]
fn a_focus_echo_inside_the_give_call_stays_out_of_the_queue() {
    use crate::webview::PressKind::{Click, Focus};
    // 1·4
    for echo in [true, false] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = EchoWebView::new(&bridge, move |b| {
            if echo {
                b.note_focus(SURFACE_L);
            }
        });
        let engine = session.borrow_mut();
        sync(
            &mut state,
            &engine.read(),
            &bridge,
            &[(SURFACE_L, &l)],
            &[SURFACE_L],
        );
        assert_eq!(l.gives.get(), 1, "echo={echo}");
        assert!(!bridge.has_focus_requests(), "echo={echo}: 대기열 0건");
    }
    // 2·3
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = EchoWebView::new(&bridge, |b| {
            b.note_focus(SURFACE_L);
            forward(b, SURFACE_L);
            b.note_focus(SURFACE_R);
            b.note_press(SURFACE_R);
            b.note_focus(SURFACE_L);
        });
        let engine = session.borrow_mut();
        sync(
            &mut state,
            &engine.read(),
            &bridge,
            &[(SURFACE_L, &l)],
            &[SURFACE_L],
        );
        assert_eq!(
            *l.seen_holder.borrow(),
            Some(Some(SURFACE_R)),
            "3: 뒤 콜백의 판정은 R 알림만 반영한다"
        );
        assert_eq!(
            queue(&bridge),
            [None, Some((SURFACE_R, Focus)), Some((SURFACE_R, Click))],
            "2: 다른 알림은 순서대로 남는다"
        );
    }
    // 5·7: 호출 뒤 같은 sid 포커스 획득은 사용자 획득이다. 6: 그 사이 키 쥘 곳이 R 로 바뀌었으면 L 로 돌아온다.
    for moved_to_r in [false, true] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = EchoWebView::new(&bridge, |_| {});
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        if moved_to_r {
            assert!(state.focus_surface_by_id(&core, SURFACE_R));
        }
        bridge.note_focus(SURFACE_L);
        assert!(bridge.has_focus_requests(), "호출 밖 알림은 대기열에 든다");
        let tail = sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(tail.moved, moved_to_r, "moved_to_r={moved_to_r}");
        assert_eq!(tail.published, Some(SURFACE_L), "moved_to_r={moved_to_r}");
    }
    // 11
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = EchoWebView::new(&bridge, |b| {
            b.note_focus(SURFACE_R);
            b.note_focus(SURFACE_L);
        });
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(
            queue(&bridge),
            [Some((SURFACE_R, Focus))],
            "Focus(L) 은 걸렀다"
        );
        crate::app::webview::webview_keys::press_and_publish(
            &mut state,
            &core,
            &bridge,
            SURFACE_R,
            Focus,
            &|_| true,
        );
        let tail = sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(tail.published, Some(SURFACE_R), "소비 뒤 모델 R");
        assert_eq!(l.released.get(), 1, "다음 동기화 W2 가 L 회수");
    }
    // 14
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let mut l = EchoWebView::new(&bridge, |b| b.note_focus(SURFACE_L));
        l.give_result = GiveOutcome::Refused(GiveRefusal::Failed);
        let engine = session.borrow_mut();
        sync(
            &mut state,
            &engine.read(),
            &bridge,
            &[(SURFACE_L, &l)],
            &[SURFACE_L],
        );
        assert!(!bridge.has_focus_requests(), "거절에도 반향은 걸렀다");
        assert_eq!(
            state.webview_key_give.outcome(),
            Some(GiveOutcome::Refused(GiveRefusal::Failed))
        );
        assert!(!last_given(&state.webview_key_give));
    }
}

/// T11 행 12·13(회차 끝 소비 입구, `press_needs_sync`): 선택을 바꾸지 않은 Focus(L) 소비 뒤 게시 키 쥘 곳이 R 이고 L 이
/// 쥐면 다시 그리고(12) 다음 동기화 W2 가 L 을 회수한다. 게시 키 쥘 곳이 L 이고 L 이 쥐지 않으며 판정함이면 다시
/// 그리지 않고(13) 주기도 0이다. 동기화 선두 입구는 같은 동기화가 이어서 회수·판정한다(12: 회수 1, 13: 주기 0).
#[test]
fn a_late_focus_that_keeps_the_selection_redraws_only_when_the_owner_differs() {
    for leading in [false, true] {
        // 12: L 이 덮여 Focus(L) 은 선택을 바꾸지 않는다. 키 쥘 곳은 R(터미널).
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let engine = session.borrow_mut();
        let core = engine.read();
        assert!(state.focus_surface_by_id(&core, SURFACE_R));
        open_surface_cover(&mut state, "l_cover", SURFACE_L);
        let l = holding();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        let released = l.released.get();
        l.holds.set(true);
        bridge.note_focus(SURFACE_L);
        if leading {
            sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
            assert_eq!(
                l.released.get(),
                released + 1,
                "12 선두: 같은 동기화가 회수"
            );
        } else {
            let redraw = pop_press_needs_sync(&mut state, &core, &bridge, &l);
            assert!(redraw, "12 회차 끝: 다시 그린다");
            sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
            assert_eq!(
                l.released.get(),
                released + 1,
                "12 회차 끝: 다음 동기화가 회수"
            );
        }

        // 13: 키 쥘 곳 L, 판정함, L 은 쥐지 않음(포커스는 부모).
        let (mut state, mut session) = defs_scene();
        let bridge = self::bridge();
        let engine = session.borrow_mut();
        let core = engine.read();
        let l = FakeWebView::default();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        l.holds.set(false);
        bridge.note_focus(SURFACE_L);
        if !leading {
            let redraw = pop_press_needs_sync(&mut state, &core, &bridge, &l);
            assert!(!redraw, "13 회차 끝: 다시 그리지 않는다");
        }
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1, "13 leading={leading}: 주기 0");
    }
}

/// 회차 끝 소비의 누름 한 건(`press_needs_sync`)을 대기열 앞 항목에 적용한다.
fn pop_press_needs_sync(
    state: &mut RequestContext,
    core: &CoreState,
    bridge: &WebViewKeyBridge,
    wv: &impl KeyFocusWebView,
) -> bool {
    let Some(NativeInput::Press { surface_id, kind }) = bridge.pop_input() else {
        panic!("누름 알림이 앞에 있다");
    };
    crate::app::webview::webview_keys::press_needs_sync(
        state,
        core,
        bridge,
        surface_id,
        kind,
        &|_| true,
        || wv.holds_keyboard_focus(),
    )
}

/// Windows 의 `Requested`(요청은 성공했지만 직후 관측이 아직 WebView 밖): 판정함으로 기록하고 같은 사건으로 다시 부르지
/// 않는다. 준 결과(`Given`)로 세지 않는다.
#[test]
fn a_requested_give_is_judged_once_and_is_not_counted_as_given() {
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    l.give_result.set(GiveOutcome::Requested);
    let engine = session.borrow_mut();
    let core = engine.read();
    for _ in 0..3 {
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    }
    assert_eq!(l.gives.get(), 1);
    assert_eq!(
        state.webview_key_give.outcome(),
        Some(GiveOutcome::Requested)
    );
    assert!(!last_given(&state.webview_key_give));
}

/// 주기 호출 동안 다리를 빌리지 않는다: backend 호출 안의 native 콜백이 다리의 모든 입구(포커스 획득·누름 알림, 전달
/// 키, 대기 알림 판정, 대기열 조회·꺼냄)를 불러도 빌림이 겹치지 않고, 호출 뒤 대기열과 게시값이 그 콜백의 결과다.
#[test]
fn the_give_call_does_not_hold_a_bridge_borrow() {
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = EchoWebView::new(&bridge, |b| {
        forward(b, SURFACE_L);
        b.note_focus(SURFACE_R);
        b.note_press(SURFACE_R);
        assert!(b.has_focus_requests());
        assert_eq!(b.holder_after_pending(), Some(SURFACE_R));
        assert!(
            matches!(b.pop_input(), Some(NativeInput::Forwarded(_))),
            "꺼낼 수 있다"
        );
    });
    let engine = session.borrow_mut();
    sync(
        &mut state,
        &engine.read(),
        &bridge,
        &[(SURFACE_L, &l)],
        &[SURFACE_L],
    );
    assert_eq!(l.gives.get(), 1);
    assert_eq!(
        queue(&bridge),
        [
            Some((SURFACE_R, crate::webview::PressKind::Focus)),
            Some((SURFACE_R, crate::webview::PressKind::Click))
        ]
    );
}

/// T10: Given L 에 준 뒤 같은 키 쥘 곳·같은 view·계속 보이는 채 창이 비활성인 동안 L 이 OS 키 포커스를 잃었을 때, When
/// 창 소유 표본이 `NotOwned` 에서 `Owned` 로 바뀌면(다른 앱에서 돌아옴, 같은 앱 다른 창에서 돌아옴), Then L 에 한 번 더
/// 준다. 대조(추가 0): 표본이 `Owned` 로 이어짐(자식→부모 알림 지연 패스와 그 뒤 패스), `Unknown`(X focus None·
/// PointerRoot) 경유, 두 동기화 사이에 비활성→활성이 끝남, 키 쥘 곳이 터미널. 호출이 `Refused(NotActive)` 로 끝나면
/// 다음 `Owned` 표본에서 다시 준다.
#[test]
fn regaining_window_activity_gives_the_holder_again() {
    let scenes: [(&str, &[WindowSample], u32); 5] = [
        ("다른 앱", &[WindowSample::NotOwned, WindowSample::Owned], 2),
        (
            "같은 앱 다른 창",
            &[
                WindowSample::NotOwned,
                WindowSample::NotOwned,
                WindowSample::Owned,
            ],
            2,
        ),
        (
            "알림 지연 패스와 뒤 패스",
            &[WindowSample::Owned, WindowSample::Owned],
            1,
        ),
        (
            "Unknown 경유",
            &[WindowSample::Unknown, WindowSample::Owned],
            1,
        ),
        ("동기화 사이 비활성→활성", &[WindowSample::Owned], 1),
    ];
    for (label, samples, gives) in scenes {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1, "{label}");
        l.holds.set(false);
        for &sample in samples {
            l.sample.set(sample);
            sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        }
        assert_eq!(l.gives.get(), gives, "{label}");
    }
    // 키 쥘 곳이 터미널(R): L 표본이 바뀌어도 주지 않는다.
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        assert!(state.focus_surface_by_id(&core, SURFACE_R));
        for sample in [WindowSample::NotOwned, WindowSample::Owned] {
            l.sample.set(sample);
            sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        }
        assert_eq!(l.gives.get(), 0, "터미널");
    }
    // 호출 안의 재확인이 비활성을 보면(`NotActive`) 표본이 `Owned` 였어도 다음 `Owned` 를 재활성으로 본다.
    {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        l.give_result
            .set(GiveOutcome::Refused(GiveRefusal::NotActive));
        let engine = session.borrow_mut();
        let core = engine.read();
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1);
        l.give_result.set(GiveOutcome::Given);
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2, "NotActive 뒤 Owned 는 재활성 사건이다");
    }
}

/// T12(다리): 키를 받은 surface 가 다음 키가 볼 키 쥘 곳이 아니면 창으로 간다. 대기 알림까지 적용한 값으로 보고, OS
/// 모달이 열리면 키 쥘 곳 페이지의 키도 창으로 간다.
#[test]
fn a_key_reaching_a_page_that_is_not_the_holder_goes_to_the_window() {
    use crate::webview::StrayRoute;
    const X: u16 = 38;
    let bridge = bridge();
    assert_eq!(bridge.stray_route(SURFACE_R, X, true), StrayRoute::Window);
    assert_eq!(bridge.stray_route(SURFACE_R, X, false), StrayRoute::Window);
    assert_eq!(bridge.stray_route(SURFACE_L, X, true), StrayRoute::Page);
    assert_eq!(bridge.stray_route(SURFACE_L, X, false), StrayRoute::Page);
    bridge.set_modal_open(true);
    assert_eq!(
        bridge.stray_route(SURFACE_L, X, true),
        StrayRoute::Window,
        "OS 모달"
    );
    assert_eq!(bridge.stray_route(SURFACE_L, X, false), StrayRoute::Window);
    bridge.set_modal_open(false);
    let (mut state, mut session) = defs_scene();
    let engine = session.borrow_mut();
    let core = engine.read();
    crate::app::webview::webview_sync::key_release::publish_key_holder(
        &mut state,
        &core,
        &bridge,
        &|_| true,
    );
    bridge.note_press(SURFACE_R);
    assert_eq!(
        bridge.stray_route(SURFACE_R, X, true),
        StrayRoute::Page,
        "대기 R 누름을 적용한 키 쥘 곳은 R 이다"
    );
}

/// 창 입구에 온 실제 뗌을 누름 장부에 귀속하고(`WebViewKeyBridge::window_key`), 미룬 OS 키 포커스 주기를 이제 판정할
/// 수 있는지 돌려준다.
fn real_window_release(bridge: &crate::webview::WebViewKeyBridge, keycode: u16) -> bool {
    bridge
        .window_key(
            keycode,
            false,
            crate::webview::press_book::WindowOrigin::Real,
        )
        .1
}

/// T12(창 경로 뗌): [R 엇나간 누름, 부모 창이 직접 받은 뗌, 키 쥘 곳 L 의 같은 keycode 새 누름]에서 창 키 경로가 다리에
/// 알린 뗌이 표를 지워 L 누름은 페이지다. 대조: 뗌 알림이 없으면 L 누름을 반복으로 보고 창으로 보낸다.
#[test]
fn a_window_release_through_the_bridge_clears_the_stray_press() {
    use crate::webview::StrayRoute;
    const X: u16 = 38;
    for window_release in [true, false] {
        let bridge = bridge();
        assert_eq!(bridge.stray_route(SURFACE_R, X, true), StrayRoute::Window);
        if window_release {
            real_window_release(&bridge, X);
        }
        let expected = if window_release {
            StrayRoute::Page
        } else {
            StrayRoute::Window
        };
        assert_eq!(
            bridge.stray_route(SURFACE_L, X, true),
            expected,
            "window_release={window_release}"
        );
    }
}

/// T12(창 소유 표본 `NotOwned`): 창이 OS 키 소유를 잃은 동기화가 엇나간 키 표를 비운다. 보내지 못한 누름의 반복이
/// 버려지던 키도 새로 판정한다. 키 쥘 곳이 터미널이어도 창의 WebView 로 관측한다.
#[test]
fn losing_window_ownership_clears_the_stray_key_table() {
    use crate::webview::StrayRoute;
    const X: u16 = 38;
    for holder_terminal in [false, true] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        if holder_terminal {
            assert!(state.focus_surface_by_id(&core, SURFACE_R));
            crate::app::webview::webview_sync::key_release::publish_key_holder(
                &mut state,
                &core,
                &bridge,
                &|_| true,
            );
        }
        let stray = if holder_terminal {
            SURFACE_L
        } else {
            SURFACE_R
        };
        let press = bridge.stray_decision(stray, X, true);
        assert_eq!(press.route, StrayRoute::Window);
        bridge.note_stray_dropped(press.press.expect("열린 누름"));
        assert_eq!(bridge.stray_route(stray, X, true), StrayRoute::Drop);
        l.sample.set(WindowSample::NotOwned);
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(
            bridge.stray_route(stray, X, true),
            StrayRoute::Window,
            "holder_terminal={holder_terminal}"
        );
    }
}

/// T12(포커스 먼저 돌림): 엇나간 키를 보내려고 X focus 를 L WebView 에서 부모로 돌렸으면 다음 동기화가 L 의 회수
/// 기록과 주기 기록의 회수 시도로 옮긴다. 그래서 L 이 키 쥘 곳이면 같은 동기화에서 다시 판정해 준다.
#[test]
fn a_focus_returned_for_a_stray_key_counts_as_a_release_attempt() {
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 1);
    l.holds.set(false);
    bridge.note_focus_returned(SURFACE_L);
    crate::app::webview::webview_sync::key_release::note_focus_returned_by_stray_keys(
        &mut state, &bridge,
    );
    assert!(bridge.take_focus_returned().is_empty(), "옮겼다");
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 2, "회수 시도 사건으로 다시 판정했다");
}

/// L8b: [L 에 준 뒤 R 의 x 누름을 창으로 보냄, x 반복이 L 페이지 창에 와 창으로 보내며 X focus 를 부모로 돌림]에서
/// x 가 눌린 동안은 다시 주지 않고, 창 경로가 x 의 뗌을 받은 뒤 첫 동기화에서 한 번 준다. 뗌은 부모 창이 직접 받거나
/// (`via_page` 거짓) 페이지 창이 받아 창으로 보낸 것이다(표는 그때 이미 지워짐). 창으로 보낸 키가 둘이면 마지막 뗌
/// 뒤다. 창 소유를 잃어도 표를 비워 다시 Owned 가 된 동기화에서 준다.
#[test]
fn a_give_waits_while_a_key_sent_to_the_window_is_held() {
    use crate::webview::StrayRoute;
    const X: u16 = 53;
    const Y: u16 = 29;
    for via_page in [false, true] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        let returned = |state: &mut RequestContext| {
            l.holds.set(false);
            bridge.note_focus_returned(SURFACE_L);
            crate::app::webview::webview_sync::key_release::note_focus_returned_by_stray_keys(
                state, &bridge,
            );
        };
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1);
        assert_eq!(bridge.stray_route(SURFACE_R, X, true), StrayRoute::Window);
        assert_eq!(bridge.stray_route(SURFACE_R, Y, true), StrayRoute::Window);
        l.keys.set(Some(KeyMap::pressed(&[X, Y])));
        for _ in 0..3 {
            assert_eq!(bridge.stray_route(SURFACE_L, X, true), StrayRoute::Window);
            returned(&mut state);
            sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
            assert_eq!(l.gives.get(), 1, "창으로 보낸 키가 눌린 동안 주지 않는다");
        }
        let release = |key: u16| {
            let still: Vec<u16> = [X, Y].into_iter().filter(|k| *k != key).collect();
            l.keys.set(Some(KeyMap::pressed(&still)));
            if via_page {
                assert_eq!(
                    bridge.stray_route(SURFACE_L, key, false),
                    StrayRoute::Window
                );
            }
            real_window_release(&bridge, key)
        };
        assert!(!release(Y), "x 가 아직 눌려 있다 via_page={via_page}");
        assert!(release(X), "via_page={via_page}");
        assert!(
            !real_window_release(&bridge, X),
            "한 번만 다시 판정하게 한다"
        );
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2, "뗀 뒤 첫 동기화에서 한 번 준다");
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2);

        // 뗌 대신 창 소유 상실.
        assert_eq!(bridge.stray_route(SURFACE_R, X, true), StrayRoute::Window);
        l.keys.set(Some(KeyMap::pressed(&[X])));
        returned(&mut state);
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2);
        l.sample.set(WindowSample::NotOwned);
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert!(!bridge.window_key_held(), "창 소유를 잃으면 표를 비운다");
        assert!(
            crate::app::webview::webview_sync::key_give::held_give_settled(&bridge, || l.key_map()),
            "미룸이 끝나 다음 동기화를 예약한다"
        );
        l.sample.set(WindowSample::Owned);
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 3, "창 소유를 되찾은 동기화에서 준다");
    }
}

/// 창으로 보낸 X 누름으로 L 주기를 미룬 장면: L 에 준 뒤 R 의 X 누름을 창으로 보내고, X 반복이 L 페이지 창에 와 창으로
/// 보내며 X focus 를 부모로 돌린 동기화가 미룬다. 서버 키 상태는 X 가 눌려 있다.
fn hold_for_window_key(
    state: &mut RequestContext,
    core: &CoreState,
    bridge: &WebViewKeyBridge,
    l: &FakeWebView,
    x: u16,
) {
    use crate::webview::StrayRoute;
    sync(state, core, bridge, &[(SURFACE_L, l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 1);
    assert_eq!(bridge.stray_route(SURFACE_R, x, true), StrayRoute::Window);
    l.keys.set(Some(KeyMap::pressed(&[x])));
    assert_eq!(bridge.stray_route(SURFACE_L, x, true), StrayRoute::Window);
    l.holds.set(false);
    bridge.note_focus_returned(SURFACE_L);
    crate::app::webview::webview_sync::key_release::note_focus_returned_by_stray_keys(
        state, bridge,
    );
    sync(state, core, bridge, &[(SURFACE_L, l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 1, "X 가 눌린 동안 미룬다");
    assert!(bridge.give_is_held());
}

/// GTK 펌프 한 번: 시작, 그 사이 GTK 사건(`events`), 끝. 그 뒤 펌프의 미룸 확인(`held_give_settled`)이 다음 동기화를
/// 예약하는지 돌려준다.
fn gtk_pump(bridge: &WebViewKeyBridge, l: &FakeWebView, events: impl FnOnce()) -> bool {
    bridge.begin_gtk_pump();
    events();
    bridge.end_gtk_pump();
    crate::app::webview::webview_sync::key_give::held_give_settled(bridge, || l.key_map())
}

/// 미룸의 근거는 X 서버의 키 상태다. X 의 물리 뗌이 창 경로에 오지 않았어도(창 관리자의 키보드 잡기 중 뗌, 다른
/// 앱에서 뗀 뒤 같은 창으로 돌아옴) 키 상태에 X 가 없으면, 그 뒤 GTK 펌프가 끝나 다음 동기화가 L 에 준다. 키 상태에
/// X 가 있으면 미룸을 이어 간다.
#[test]
fn a_window_key_released_where_the_window_cannot_see_it_ends_the_hold() {
    const X: u16 = 64;
    for up in [true, false] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        hold_for_window_key(&mut state, &core, &bridge, &l, X);
        if up {
            l.keys.set(Some(KeyMap::default()));
        }
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 1, "같은 동기화에서 주지 않는다 up={up}");
        assert_eq!(gtk_pump(&bridge, &l, || {}), up, "펌프 뒤 미룸 끝 up={up}");
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        let expected = if up { 2 } else { 1 };
        assert_eq!(l.gives.get(), expected, "키 상태로 판정한다 up={up}");
        assert_eq!(bridge.window_key_held(), !up, "up={up}");
    }
}

/// 마지막 WebView 를 닫은 동안 다른 앱에서 X 를 떼면 뗌은 오지 않고 표는 창에 남는다. 새 html pane 이 처음 Owned 로
/// 보인 동기화가 키 상태로 X 행을 뗀 것으로 표시하고, 그 뒤 GTK 펌프가 끝나 다음 동기화가 그 pane 에 준다.
#[test]
fn a_window_key_released_while_no_webview_is_open_gives_the_next_pane_after_a_gtk_pump() {
    const X: u16 = 64;
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    hold_for_window_key(&mut state, &core, &bridge, &l, X);
    bridge.retire_view(SURFACE_L);
    state.webview_key_give.forget(SURFACE_L);
    sync::<FakeWebView>(&mut state, &core, &bridge, &[], &[]);
    assert!(bridge.window_key_held(), "WebView 가 없어 표는 남는다");
    let fresh = FakeWebView::default();
    sync(
        &mut state,
        &core,
        &bridge,
        &[(SURFACE_L, &fresh)],
        &[SURFACE_L],
    );
    assert_eq!(fresh.gives.get(), 0, "같은 동기화에서 주지 않는다");
    assert!(gtk_pump(&bridge, &fresh, || {}), "펌프 뒤 미룸 끝");
    sync(
        &mut state,
        &core,
        &bridge,
        &[(SURFACE_L, &fresh)],
        &[SURFACE_L],
    );
    assert_eq!(fresh.gives.get(), 1, "새 pane 에 준다");
    assert!(!bridge.window_key_held());
}

/// 키 상태 조회가 실패하면 창 행을 뗀 것으로 보고, 그 뒤 GTK 펌프가 끝나 다음 동기화가 판정한다.
#[test]
fn a_failed_key_state_query_gives_after_a_gtk_pump() {
    const X: u16 = 64;
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    hold_for_window_key(&mut state, &core, &bridge, &l, X);
    l.keys.set(None);
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 1, "같은 동기화에서 주지 않는다");
    assert!(gtk_pump(&bridge, &l, || {}), "펌프 뒤 미룸 끝");
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 2, "조회 실패면 준다");
}

/// 키 상태가 X 를 뗀 것으로 본 동기화는 아직 주지 않는다(그 뗌이 키 쥘 곳 L 의 페이지 창에 와 있을 수 있다). 그 뒤
/// GTK 펌프가 L 에 온 X 뗌을 처리하면 그 뗌은 누름처럼 창으로 가고 행은 지워진다. 그 펌프 끝에 미룸이 끝나 다음 동기화가
/// 한 번 준다. 창으로 다시 보낼 때 X focus 는 아직 부모다. 조회 실패 뒤에도 같다.
#[test]
fn a_release_after_the_key_state_shows_it_up_goes_to_the_window() {
    use crate::webview::StrayRoute;
    const X: u16 = 64;
    for keys in [Some(KeyMap::default()), None] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        hold_for_window_key(&mut state, &core, &bridge, &l, X);
        l.keys.set(keys);
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(
            l.gives.get(),
            1,
            "같은 동기화에서 주지 않는다 keys={keys:?}"
        );
        let settled = gtk_pump(&bridge, &l, || {
            assert_eq!(
                bridge.stray_route(SURFACE_L, X, false),
                StrayRoute::Window,
                "창으로 보낸 누름의 뗌 keys={keys:?}"
            );
        });
        assert!(settled, "펌프 끝에 미룸 끝 keys={keys:?}");
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2, "뒤 동기화에서 한 번 keys={keys:?}");
        assert_eq!(
            bridge.stray_route(SURFACE_L, X, false),
            StrayRoute::Page,
            "행을 지웠다 keys={keys:?}"
        );
    }
}

/// 키 상태가 X 를 뗀 것으로 본 뒤, 그 뒤 GTK 펌프가 끝난 다음의 X 누름은 새 누름이다: 키 쥘 곳 L 에 오면 페이지가
/// 받는다(반복으로 보고 창으로 보내지 않는다).
#[test]
fn a_press_after_the_key_state_shows_it_up_is_a_new_press() {
    use crate::webview::StrayRoute;
    const X: u16 = 64;
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    hold_for_window_key(&mut state, &core, &bridge, &l, X);
    l.keys.set(Some(KeyMap::default()));
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert!(gtk_pump(&bridge, &l, || {}), "펌프 끝에 미룸 끝");
    assert_eq!(bridge.stray_route(SURFACE_L, X, true), StrayRoute::Page);
    assert_eq!(bridge.stray_route(SURFACE_L, X, false), StrayRoute::Page);
}

/// 키 상태가 X 를 뗀 것으로 본 뒤 비우는 GTK 펌프에 [X 누름, X 뗌]이 오면 그 누름은 서버가 본 뗌보다 앞선 원래
/// 누름의 반복이다: 둘 다 창으로 가고 행은 뗌에서 사라지며, 그 펌프 끝에 미룸이 끝나 다음 동기화가 한 번 준다.
#[test]
fn a_repeat_before_the_release_in_the_pump_after_the_key_state_goes_to_the_window() {
    use crate::webview::StrayRoute;
    const X: u16 = 64;
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    hold_for_window_key(&mut state, &core, &bridge, &l, X);
    l.keys.set(Some(KeyMap::default()));
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    let settled = gtk_pump(&bridge, &l, || {
        assert_eq!(
            bridge.stray_route(SURFACE_L, X, true),
            StrayRoute::Window,
            "반복 누름"
        );
        assert_eq!(
            bridge.stray_route(SURFACE_L, X, false),
            StrayRoute::Window,
            "뗌"
        );
    });
    assert!(settled, "펌프 끝에 미룸 끝");
    assert_eq!(
        bridge.stray_route(SURFACE_L, X, false),
        StrayRoute::Page,
        "행을 지웠다"
    );
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 2, "뒤 동기화에서 한 번");
}

/// 키 상태가 X 를 뗀 것으로 본 뒤 비우는 GTK 펌프에 [X 뗌, X 누름]이 오면 뗌은 창으로 가 행을 지우고, 뒤 누름은 새
/// 누름으로 판정한다(키 쥘 곳 L 이 받는다).
#[test]
fn a_new_press_after_the_release_in_the_pump_is_judged_anew() {
    use crate::webview::StrayRoute;
    const X: u16 = 64;
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    hold_for_window_key(&mut state, &core, &bridge, &l, X);
    l.keys.set(Some(KeyMap::default()));
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    gtk_pump(&bridge, &l, || {
        assert_eq!(
            bridge.stray_route(SURFACE_L, X, false),
            StrayRoute::Window,
            "뗌"
        );
        assert_eq!(
            bridge.stray_route(SURFACE_L, X, true),
            StrayRoute::Page,
            "새 누름"
        );
    });
}

/// 키 상태가 뗀 것으로 본 행만 남고 그 뒤 GTK 펌프에 그 키의 뗌이 오지 않으면(입력기 소비, 다른 클라이언트의 잡기)
/// 그 펌프 끝에 미룸이 끝나 다음 동기화를 한 번 예약하고, 다음 동기화가 한 번 준다. 조회 실패에서도 같다.
#[test]
fn only_rows_the_key_state_shows_up_end_the_hold() {
    use crate::app::webview::webview_sync::key_give::held_give_settled;
    const X: u16 = 64;
    for keys in [Some(KeyMap::default()), None] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        hold_for_window_key(&mut state, &core, &bridge, &l, X);
        l.keys.set(keys);
        assert!(
            !held_give_settled(&bridge, || l.key_map()),
            "펌프 전 keys={keys:?}"
        );
        assert!(bridge.window_key_held(), "펌프 전 keys={keys:?}");
        assert!(
            gtk_pump(&bridge, &l, || {}),
            "펌프 끝에 미룸 끝 keys={keys:?}"
        );
        assert!(!bridge.window_key_held());
        assert!(!real_window_release(&bridge, X), "한 번");
        assert!(!held_give_settled(&bridge, || l.key_map()), "한 번");
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2, "keys={keys:?}");
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2, "keys={keys:?}");
    }
}

/// 키 상태를 읽기 전부터 돌던 GTK 펌프의 끝은 미룸을 끝내지 않는다. 그 펌프는 키 상태가 본 뗌을 아직 받지 못했을 수
/// 있다. 키 상태를 읽은 뒤 시작한 펌프가 끝나야 끝난다.
#[test]
fn a_gtk_pump_begun_before_the_key_state_does_not_end_the_hold() {
    use crate::app::webview::webview_sync::key_give::held_give_settled;
    const X: u16 = 64;
    let (mut state, mut session) = defs_scene();
    let bridge = bridge();
    let l = FakeWebView::default();
    let engine = session.borrow_mut();
    let core = engine.read();
    hold_for_window_key(&mut state, &core, &bridge, &l, X);
    bridge.begin_gtk_pump();
    l.keys.set(Some(KeyMap::default()));
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    bridge.end_gtk_pump();
    assert!(
        !held_give_settled(&bridge, || l.key_map()),
        "키 상태 전에 시작한 펌프"
    );
    assert!(gtk_pump(&bridge, &l, || {}), "키 상태 뒤 시작한 펌프");
    sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
    assert_eq!(l.gives.get(), 2);
}

/// 미룸이 끝나는 길마다 펌프의 확인(`held_give_settled`)이 다음 동기화를 한 번 예약한다: 페이지 창이 받은 X 뗌이 마지막
/// 행을 지우고 창으로 다시 보낸 뗌은 창 콜백에 오지 않음(XIM 에 소비), 키 상태가 X 를 뗀 것으로 보임, 창 소유 상실.
/// 미루는 동안 X 가 눌려 있으면 예약하지 않는다.
#[test]
fn every_end_of_the_hold_schedules_one_sync() {
    use crate::app::webview::webview_sync::key_give::held_give_settled;
    use crate::webview::StrayRoute;
    const X: u16 = 64;
    for end in ["page_release", "key_state", "not_owned"] {
        let (mut state, mut session) = defs_scene();
        let bridge = bridge();
        let l = FakeWebView::default();
        let engine = session.borrow_mut();
        let core = engine.read();
        hold_for_window_key(&mut state, &core, &bridge, &l, X);
        assert!(
            !held_give_settled(&bridge, || l.key_map()),
            "X 가 눌려 있다"
        );
        match end {
            "page_release" => {
                assert_eq!(bridge.stray_route(SURFACE_L, X, false), StrayRoute::Window);
            }
            "key_state" => {
                l.keys.set(Some(KeyMap::default()));
                assert!(!held_give_settled(&bridge, || l.key_map()), "펌프 전");
                bridge.begin_gtk_pump();
                bridge.end_gtk_pump();
            }
            _ => {
                l.sample.set(WindowSample::NotOwned);
                sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
                l.sample.set(WindowSample::Owned);
            }
        }
        assert!(held_give_settled(&bridge, || l.key_map()), "예약 end={end}");
        assert!(
            !held_give_settled(&bridge, || l.key_map()),
            "한 번 end={end}"
        );
        sync(&mut state, &core, &bridge, &[(SURFACE_L, &l)], &[SURFACE_L]);
        assert_eq!(l.gives.get(), 2, "다음 동기화에서 준다 end={end}");
    }
}
