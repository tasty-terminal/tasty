//! plugin `surface.unfocused` 감지. 이동 재구성(`key_focus_moves`)과, 창이 도는 감지 단계(`observe_window_focus`)가
//! 실제 plugin surface 판정으로 내는 이벤트를 본다.

use super::{KeyFocusMove, key_focus_moves};
use crate::adapters::ui::popup::PopupScope;
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::{PendingHostEvent, RequestContext};

const fn left(surface_id: u32, next: Option<u32>) -> KeyFocusMove {
    KeyFocusMove::Left {
        surface_id,
        next,
        plugin: true,
    }
}

/// 떠난 surface는 모두 plugin surface로 적힌 것으로 본다.
fn moves(
    told: Option<u32>,
    entries: &[(u32, Option<u32>)],
    shown: Option<u32>,
) -> (Vec<KeyFocusMove>, Option<u32>) {
    key_focus_moves(told, entries, shown, |_| true)
}
const fn entered(surface_id: u32, prev: Option<u32>) -> KeyFocusMove {
    KeyFocusMove::Entered { surface_id, prev }
}

/// 진입 큐와 낸 값으로 이동을 다시 만든다: 다른 surface로 가면 떠남이 들어옴보다 먼저이고, 진입 사이나 마지막 진입
/// 뒤의 surface 없는 값(키를 가진 팝업)은 떠남 하나가 된다. 바뀐 것이 없으면 이동도 없다.
#[test]
fn moves_are_rebuilt_in_order_from_the_entries_and_the_shown_value() {
    assert_eq!(moves(None, &[], None), (vec![], None));
    assert_eq!(moves(Some(1), &[], Some(1)), (vec![], Some(1)));
    assert_eq!(
        moves(None, &[(1, None)], Some(1)),
        (vec![entered(1, None)], Some(1))
    );
    assert_eq!(
        moves(Some(1), &[], None),
        (vec![left(1, None)], None),
        "keys went to a popup"
    );
    assert_eq!(
        moves(Some(1), &[(2, Some(1))], Some(2)),
        (vec![left(1, Some(2)), entered(2, Some(1))], Some(2)),
        "to another surface: left first"
    );
    assert_eq!(
        moves(Some(1), &[(1, None)], Some(1)),
        (vec![left(1, None), entered(1, None)], Some(1)),
        "to a popup and back between two polls"
    );
    assert_eq!(
        moves(Some(1), &[(1, None)], None),
        (vec![left(1, None), entered(1, None), left(1, None)], None),
        "back and away again between two polls"
    );
    assert_eq!(
        key_focus_moves(Some(1), &[(2, Some(1))], Some(2), |sid| sid == 2),
        (
            vec![
                KeyFocusMove::Left {
                    surface_id: 1,
                    next: Some(2),
                    plugin: false
                },
                entered(2, Some(1))
            ],
            Some(2)
        ),
        "the left surface carries what it was when shown"
    );
}

/// 선택이 201인 두 pane 장면. 201은 egui-mesh plugin surface로 바꾸고 101은 터미널로 둔다.
fn scene() -> (RequestContext, EngineSession) {
    crate::i18n::init("en");
    let (state, mut session) = crate::state::tests::two_pane_fixture();
    session.install_surface_object(
        201,
        Box::new(
            crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface::new(
                201,
                "demo",
                "com.example.demo".into(),
                "Mesh".into(),
                None,
            ),
        ),
    );
    assert_eq!(
        state.key_focus_surface(&session.borrow_mut().read()),
        Some(201)
    );
    (state, session)
}

/// 창이 프레임 하나를 화면에 낸 뒤의 키 포커스 상태를 만든다. `show_key_focus_frame`이 프레임 값을 다시 정하고
/// `finish_frame_key_focus`까지 부르며, 이어 `note_shown_key_focus`를 부른다. 제품의 `finish_surface_frame`은 이미 정한
/// 값으로 `finish_frame_key_focus`와 `note_shown_key_focus`를 부르고 텍스처 재전송 요청도 처리한다. 재전송은 여기서 다루지 않는다.
fn show(state: &mut RequestContext, session: &mut EngineSession) {
    let engine = session.borrow_mut();
    let read = engine.read();
    state.show_key_focus_frame(&read);
    state.note_shown_key_focus(&read, true);
}

#[derive(Debug, PartialEq, Eq)]
enum Ev {
    Focused(u32, Option<u32>),
    Unfocused(u32, Option<u32>),
}

/// App이 창마다 도는 감지 단계를 돌리고 쌓인 포커스 이벤트를 순서대로 꺼낸다.
fn poll(state: &mut RequestContext, session: &mut EngineSession) -> Vec<Ev> {
    let mut engine = session.borrow_mut();
    crate::app::dispatch::host_events::observe_window_focus(state, &mut engine);
    crate::app::dispatch::host_events::take_current_host_events(&mut engine)
        .into_iter()
        .filter_map(|e| match e {
            PendingHostEvent::SurfaceFocused {
                surface_id,
                prev_surface_id,
            } => Some(Ev::Focused(surface_id, prev_surface_id)),
            PendingHostEvent::SurfaceUnfocused {
                surface_id,
                next_surface_id,
            } => Some(Ev::Unfocused(surface_id, next_surface_id)),
            _ => None,
        })
        .collect()
}

fn open_focused_popup(state: &mut RequestContext) {
    state
        .popups
        .open_centered_focused("notifications", PopupScope::Window)
        .expect("opens");
}

/// 키를 가져가는 팝업이 열리면 plugin surface는 포커스 잃음을 받고(간 곳 없음), 닫혀 돌아오면 앞 값 없는
/// `surface.focused`를 받는다. 화면에 낸 프레임이 없으면 아무것도 나지 않는다.
#[test]
fn a_popup_taking_the_keys_unfocuses_the_plugin_surface_and_closing_it_focuses_it_again() {
    let (mut state, mut session) = scene();
    show(&mut state, &mut session);
    assert_eq!(poll(&mut state, &mut session), vec![Ev::Focused(201, None)]);

    open_focused_popup(&mut state);
    assert_eq!(poll(&mut state, &mut session), vec![], "no frame shown yet");
    show(&mut state, &mut session);
    assert_eq!(
        poll(&mut state, &mut session),
        vec![Ev::Unfocused(201, None)]
    );
    show(&mut state, &mut session);
    assert_eq!(poll(&mut state, &mut session), vec![], "once");

    state.popups.close("notifications");
    show(&mut state, &mut session);
    assert_eq!(poll(&mut state, &mut session), vec![Ev::Focused(201, None)]);
}

/// 키 포커스가 plugin surface에서 다른 surface로 가면 같은 감지에서 잃음이 얻음보다 먼저 온다. 터미널(plugin이
/// 아닌 surface)은 키를 잃어도 잃음 이벤트가 없다.
#[test]
fn moving_to_another_surface_sends_unfocused_before_focused_and_not_for_a_terminal() {
    let (mut state, mut session) = scene();
    show(&mut state, &mut session);
    poll(&mut state, &mut session);

    assert!(state.focus_surface_by_id(&session.borrow_mut().read(), 101));
    show(&mut state, &mut session);
    assert_eq!(
        poll(&mut state, &mut session),
        vec![Ev::Unfocused(201, Some(101)), Ev::Focused(101, Some(201))]
    );

    open_focused_popup(&mut state);
    show(&mut state, &mut session);
    assert_eq!(poll(&mut state, &mut session), vec![], "terminal 101");
    state.popups.close("notifications");
    assert!(state.focus_surface_by_id(&session.borrow_mut().read(), 201));
    show(&mut state, &mut session);
    assert_eq!(
        poll(&mut state, &mut session),
        vec![Ev::Focused(201, None)],
        "from the popup to 201: no unfocused for 101"
    );
}

/// 키 포커스를 가져가지 않은 팝업이 키 하나를 받아 그 입력의 키 주인으로 묶여도(창의 키 처리가 묶는 결속) 포커스
/// 위치는 surface 그대로라 잃음이 나지 않는다.
#[test]
fn a_popup_bound_for_one_key_does_not_unfocus_the_surface() {
    let (mut state, mut session) = scene();
    show(&mut state, &mut session);
    poll(&mut state, &mut session);

    let iid = state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new("notifications", PopupScope::Window),
            true,
        )
        .expect("opens passive");
    state.normalize_focus(&session.borrow_mut().read());
    state
        .popups
        .bind_input_key_owner(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(iid));
    assert!(state.popups.bound_input_key_owner().is_some(), "bound");
    assert_eq!(
        state.key_focus_surface(&session.borrow_mut().read()),
        Some(201)
    );
    show(&mut state, &mut session);
    assert_eq!(poll(&mut state, &mut session), vec![]);
}

/// plugin surface는 egui-mesh·webview surface다. 터미널과 없는 surface는 아니다.
#[test]
fn plugin_surfaces_are_the_mesh_and_webview_surfaces() {
    let (_state, mut session) = scene();
    session.install_surface_object(
        101,
        Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
            101,
            "html",
            "com.tasty.html".into(),
            "html".into(),
        )),
    );
    let (_terminal_state, mut terminal_session) = crate::state::tests::two_pane_fixture();
    let read = session.borrow_mut();
    let read = read.read();
    assert!(super::is_plugin_surface(&read, 201), "egui-mesh");
    assert!(super::is_plugin_surface(&read, 101), "webview");
    assert!(!super::is_plugin_surface(&read, 999), "missing");
    let terminal = terminal_session.borrow_mut();
    assert!(!super::is_plugin_surface(&terminal.read(), 101), "terminal");
}

/// 떠남의 plugin 판정은 그 surface를 화면에 낸 프레임의 값이다. 터미널로 낸 201이 감지 전에 같은 ID의 webview로
/// 바뀌어도 잃음은 없다.
#[test]
fn a_terminal_turned_into_a_webview_after_it_was_shown_gets_no_unfocused() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::two_pane_fixture();
    show(&mut state, &mut session);
    assert_eq!(poll(&mut state, &mut session), vec![Ev::Focused(201, None)]);

    open_focused_popup(&mut state);
    show(&mut state, &mut session);
    session.install_surface_object(
        201,
        Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
            201,
            "html",
            "com.tasty.html".into(),
            "html".into(),
        )),
    );
    assert_eq!(
        poll(&mut state, &mut session),
        vec![],
        "shown as a terminal"
    );
}

/// plugin surface로 낸 201이 감지 전에 같은 ID의 터미널로 바뀌어도(레이아웃에는 남음) 낸 프레임의 사실대로 잃음이
/// 온다.
#[test]
fn a_plugin_surface_turned_into_a_terminal_after_it_was_shown_still_gets_unfocused() {
    let (mut state, mut session) = scene();
    show(&mut state, &mut session);
    poll(&mut state, &mut session);

    open_focused_popup(&mut state);
    show(&mut state, &mut session);
    assert!(session.take_surface_object(201).is_some(), "now a terminal");
    assert_eq!(
        poll(&mut state, &mut session),
        vec![Ev::Unfocused(201, None)],
        "shown as a plugin surface"
    );
}

/// 낸 프레임에서 plugin surface였어도 감지할 때 레이아웃에서 사라졌으면(탭을 닫음) 잃음을 내지 않는다. 왼쪽 pane의
/// 활성 탭 101을 plugin surface로 바꿔 키 포커스를 주고, 키를 가져가는 팝업 아래 프레임을 낸 뒤 그 탭을 닫고 창의 감지
/// 단계(`observe_window_focus`)를 돌린다.
#[test]
fn a_plugin_surface_closed_before_the_poll_gets_no_unfocused() {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::two_pane_fixture();
    session.install_surface_object(
        101,
        Box::new(
            crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface::new(
                101,
                "demo",
                "com.example.demo".into(),
                "Mesh".into(),
                None,
            ),
        ),
    );
    assert!(state.focus_surface_by_id(&session.borrow_mut().read(), 101));
    show(&mut state, &mut session);
    poll(&mut state, &mut session);

    open_focused_popup(&mut state);
    show(&mut state, &mut session);
    let before = crate::state::tests::test_model(crate::state::tests::two_pane_events());
    let revision = before.applied.revision.unwrap_or(0) + 1;
    let mut retired = Vec::new();
    tasty_core::projection::apply(
        session.borrow_mut().core,
        &before,
        &tasty_core::DomainBatch {
            batch_id: 2,
            events: vec![tasty_core::RecordedEvent {
                revision,
                event: tasty_core::DomainEvent::TabClosed { id: 101 },
            }],
        },
        &mut retired,
    )
    .expect("the tab closes");
    session.take_surface_object(101);
    assert!(!session.borrow_mut().core.has_surface(101), "closed");
    assert_eq!(
        poll(&mut state, &mut session),
        vec![],
        "closed, not unfocused"
    );
}

/// 화면에 내지 못한 프레임(제출 실패)은 키를 가진 팝업 값을 적지 않아 잃음이 없다. 다음에 낸 프레임에서 온다.
#[test]
fn a_frame_that_was_not_shown_sends_no_unfocused() {
    let (mut state, mut session) = scene();
    show(&mut state, &mut session);
    poll(&mut state, &mut session);

    open_focused_popup(&mut state);
    {
        let engine = session.borrow_mut();
        let read = engine.read();
        state.refresh_frame_key_focus(&read);
        assert_eq!(state.frame_key_focus(), None, "the popup holds the keys");
        state.finish_frame_key_focus(&read, false);
        state.note_shown_key_focus(&read, false);
    }
    assert_eq!(poll(&mut state, &mut session), vec![], "not shown");
    show(&mut state, &mut session);
    assert_eq!(
        poll(&mut state, &mut session),
        vec![Ev::Unfocused(201, None)]
    );
}

/// 조합 중인 mesh surface에서 같은 창의 터미널이나 키를 가진 팝업으로 포커스가 옮겨 가면, 입력기가 아무 사건도
/// 보내지 않아도 조합이 끝난다. 뒤늦은 확정은 시작도 끝도 더 만들지 않고, 돌아온 뒤의 조합은 새로 시작한다.
#[test]
fn a_composition_ends_when_the_keys_leave_its_surface() {
    use crate::state::focusing::input_destination::InputDestination as To;
    use crate::view::main::keys::ime_events::tests::{Seen, compose, finish_late, told};
    let (mut state, mut session) = scene();
    let told = |state: &mut RequestContext, session: &mut EngineSession| {
        show(state, session);
        told(state, &mut session.borrow_mut())
    };
    for popup in [false, true] {
        show(&mut state, &mut session);
        compose(&mut state, &session.read(), To::EguiMesh(201));
        assert_eq!(
            told(&mut state, &mut session),
            [Seen::Start(201)],
            "keys still there"
        );
        assert_eq!(told(&mut state, &mut session), []);
        if popup {
            open_focused_popup(&mut state);
        } else {
            assert!(state.focus_surface_by_id(&session.borrow_mut().read(), 101));
        }
        assert_eq!(
            told(&mut state, &mut session),
            [Seen::End(201)],
            "popup {popup}"
        );
        let late = if popup {
            To::Overlay
        } else {
            To::Terminal(101)
        };
        finish_late(&mut state, &session.read(), late);
        assert_eq!(told(&mut state, &mut session), [], "popup {popup}");
        if popup {
            state.popups.close("notifications");
        } else {
            assert!(state.focus_surface_by_id(&session.borrow_mut().read(), 201));
        }
    }
}

/// 조합을 받는 surface가 키 포커스와 달라도 포커스가 바뀌지 않았으면 조합을 끝내지 않는다.
#[test]
fn a_composition_away_from_the_keys_lasts_while_the_focus_stays() {
    use crate::state::focusing::input_destination::InputDestination as To;
    use crate::view::main::keys::ime_events::tests::{Seen, compose, told};
    let (mut state, mut session) = scene();
    show(&mut state, &mut session);
    compose(&mut state, &session.read(), To::Terminal(101));
    show(&mut state, &mut session);
    assert_eq!(
        told(&mut state, &mut session.borrow_mut()),
        [Seen::Start(101)]
    );
    show(&mut state, &mut session);
    assert_eq!(told(&mut state, &mut session.borrow_mut()), []);
}

/// 주소 띠가 키를 가지면 키 포커스 surface는 그대로지만 입력은 호스트 입력칸으로 가므로 조합이 끝난다.
#[test]
fn a_composition_ends_when_the_address_band_takes_the_keys() {
    use crate::state::focusing::input_destination::InputDestination as To;
    use crate::view::main::keys::ime_events::tests::{Seen, compose, told};
    let (mut state, mut session) = scene();
    show(&mut state, &mut session);
    compose(&mut state, &session.read(), To::EguiMesh(201));
    show(&mut state, &mut session);
    assert_eq!(
        told(&mut state, &mut session.borrow_mut()),
        [Seen::Start(201)]
    );
    state.html_address.set_focused_for_test(201);
    show(&mut state, &mut session);
    assert_eq!(state.frame_key_focus(), Some(201));
    assert_eq!(
        told(&mut state, &mut session.borrow_mut()),
        [Seen::End(201)]
    );
}
