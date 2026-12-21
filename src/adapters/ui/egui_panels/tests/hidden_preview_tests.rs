//! 미리보기 경계선을 끄는 중에 가려진 탐색기. 가려진 탐색기는 그리지 않으므로 그 끌기를 그리기 쪽에서 끝낼 수 없다.

use crate::app::engine_action::EngineAction;
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::RequestContext;
use egui::{Event, Modifiers, PointerButton, pos2, vec2};
use tasty_model::{ExplorerPanel, ExplorerPreview, PhysicalRect};
use tasty_type_geometry::length::{LogicalPx, PhysicalPx};

const W: f32 = 1000.0;
const H: f32 = 600.0;

/// 한 프레임을 그린다. `pane` 이 없으면 탐색기가 다른 탭에 가려진 프레임이다. 그 프레임이 model 에 남기려는
/// 미리보기 값을 돌려준다.
fn frame(
    ctx: &egui::Context,
    state: &mut RequestContext,
    session: &mut EngineSession,
    pane: Option<u32>,
    events: Vec<Event>,
) -> Vec<ExplorerPreview> {
    let engine = session.borrow_mut();
    let read = engine.read();
    let rect = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(W),
        height: PhysicalPx(H),
    };
    let panes: Vec<_> = pane.map(|id| (id, rect)).into_iter().collect();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(W, H))),
        events,
        ..Default::default()
    };
    ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::draw_egui_panels(ctx, state, &read, &panes, 1.0);
    })
    .textures_delta
    .clear();
    state
        .take_pending_intents()
        .into_iter()
        .filter_map(|intent| match intent.body {
            crate::intent::Intent::Engine(EngineAction::ExplorerPreview { preview, .. }) => {
                Some(preview)
            }
            _ => None,
        })
        .collect()
}

/// 미리보기가 열린 탐색기의 경계선을 왼쪽으로 40 끌고 누른 채 둔다. 끌기 시작 폭을 함께 돌려준다.
fn dragging(mirror: bool) -> (egui::Context, RequestContext, EngineSession, u32, f32) {
    let (mut state, mut session, sid, _root) = crate::state::tests::explorer_fixture(mirror);
    session
        .surface_object_mut(sid)
        .expect("탐색기 surface")
        .as_any_mut()
        .downcast_mut::<ExplorerPanel>()
        .expect("ExplorerPanel")
        .preview
        .open = true;
    let ctx = tasty_egui_theme::new_context();
    let start = crate::theme::theme().explorer_preview_width().value();
    let grip = pos2(W - start, H / 2.0);
    let moved = |x: f32| vec![Event::PointerMoved(pos2(x, grip.y))];
    let press = vec![Event::PointerButton {
        pos: grip,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }];
    for events in [vec![], moved(grip.x), press, moved(grip.x - 40.0)] {
        let sent = frame(&ctx, &mut state, &mut session, Some(sid), events);
        assert_eq!(sent, [], "끄는 동안에는 남기지 않는다");
    }
    (ctx, state, session, sid, start)
}

fn widened(start: f32) -> ExplorerPreview {
    ExplorerPreview {
        open: true,
        width: Some(LogicalPx(start + 40.0)),
    }
}

/// Given 미리보기 경계선을 끌어 폭을 바꾸는 중인 탐색기, When 버튼을 누른 채 다른 탭이 그 탐색기를 가리면, Then
/// 탐색기를 다시 그리지 않아도 마지막으로 보인 폭이 한 번 나간다.
#[test]
fn a_width_dragged_in_an_explorer_that_gets_hidden_is_kept() {
    for mirror in [false, true] {
        let (ctx, mut state, mut session, _, start) = dragging(mirror);
        let mut sent = Vec::new();
        for _ in 0..3 {
            sent.extend(frame(&ctx, &mut state, &mut session, None, vec![]));
        }
        assert_eq!(sent, [widened(start)], "mirror={mirror}");
    }
}

/// Given 원격 탐색기의 폭을 끄는 중, When 연결이 끊겨 요약이 대신 그려지면, Then 그 폭은 나가지 않고, 다시 연결돼
/// 탐색기를 그려도 나가지 않는다.
#[test]
fn a_width_dragged_in_an_explorer_that_gets_disconnected_is_dropped() {
    let (ctx, mut state, mut session, sid, _) = dragging(true);
    let mut sent = Vec::new();
    session.borrow_mut().live.disconnected_surfaces.insert(sid);
    sent.extend(frame(&ctx, &mut state, &mut session, Some(sid), vec![]));
    sent.extend(frame(&ctx, &mut state, &mut session, None, vec![]));
    session.borrow_mut().live.disconnected_surfaces.clear();
    sent.extend(frame(&ctx, &mut state, &mut session, Some(sid), vec![]));
    assert_eq!(sent, []);
}

/// Given 탐색기의 폭을 끄는 중, When 최소화하면, Then 사용자가 마지막으로 본 폭이 한 번 나간다.
#[test]
fn a_width_dragged_in_an_explorer_that_gets_minimized_is_kept() {
    use crate::core::display_mode::SurfaceDisplayMode::{Minimized, Normal};
    let (ctx, mut state, mut session, sid, start) = dragging(false);
    let mut sent = Vec::new();
    for mode in [Minimized, Normal] {
        session.borrow_mut().live.display_modes.set(sid, mode);
        sent.extend(frame(&ctx, &mut state, &mut session, Some(sid), vec![]));
    }
    assert_eq!(sent, [widened(start)]);
}
