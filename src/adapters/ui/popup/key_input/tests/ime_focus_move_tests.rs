//! 조합 중 포커스 이동의 기점 동작(계획 §2.10·D11·E2-6 전). 실제 `App` 의 창 사건 입구(`window_event`)로 IME 사건을
//! 보내고, 창이 터미널에 보낸 글자를 창 상태의 명령 큐에서 읽는다. 장면은 좌우 두 pane(L·R) 터미널이다.
//! 포커스를 옮기는 단축키는 키 사건을 만들 수 없어(winit `KeyEvent` 는 밖에서 만들 수 없다) 단축키 처리기가 하는
//! 일(엔진 선택을 옮김)과 그 뒤 창이 부르는 후처리(`MainView::after_shortcut_consumed`)를 차례로 부른다.

use std::collections::HashMap;

use winit::event::{Ime, WindowEvent};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::WindowId;

use super::{PANE_L, PANE_R, SURFACE_L, SURFACE_R, scene};
use crate::app::App;
use crate::app::attach::auto_attach::test_rig::{event_loop, restore_hidden_window};
use crate::app::command::{DomainIntent, SendPayload};
use crate::view::main::MainView;

fn main(app: &mut App, window: WindowId) -> &mut MainView {
    app.view
        .views
        .get_mut(&window)
        .unwrap()
        .as_main_mut()
        .unwrap()
}

/// 이번까지 창이 터미널에 보낸 글자(surface, 글자). 큐를 비운다.
fn sent_text(app: &mut App, window: WindowId) -> Vec<(u32, String)> {
    main(app, window)
        .state
        .take_pending_intents()
        .into_iter()
        .filter_map(|d| match d.body {
            crate::intent::Intent::Domain(DomainIntent::SendToSurface {
                surface_id,
                payload: SendPayload::Text(text),
            }) => Some((surface_id, text)),
            _ => None,
        })
        .collect()
}

fn ime(app: &mut App, active: &winit::event_loop::ActiveEventLoop, window: WindowId, ime: Ime) {
    winit::application::ApplicationHandler::window_event(
        app,
        active,
        window,
        WindowEvent::Ime(ime),
    );
}

/// 조합 중인 surface(없으면 None).
fn preedit_surface(app: &mut App, window: WindowId) -> Option<u32> {
    main(app, window)
        .presentation
        .ime_preedit
        .as_ref()
        .map(|p| p.surface_id)
}

/// 포커스를 옮기는 단축키 하나: 엔진 선택을 `pane` 으로 옮기고 창의 단축키 후처리를 부른다.
fn focus_shortcut(app: &mut App, window: WindowId, pane: u32) {
    let engine = app.engines.window_read(window).unwrap();
    let w = app
        .view
        .views
        .get_mut(&window)
        .unwrap()
        .as_main_mut()
        .unwrap();
    w.state
        .navigation
        .select_pane(&engine.workspaces(), engine.workspace_at(0).unwrap(), pane);
    w.state.normalize_focus(&engine);
    w.after_shortcut_consumed(&engine);
}

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_focus_move_flushes_each_composition_once_to_its_original_terminal() {
    let display = std::env::var("DISPLAY").expect("isolated test DISPLAY");
    let declared = std::env::var("TASTY_E2E_DISPLAY").expect("explicit E2E display");
    assert!(declared == "inherit" || declared == display);
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    if let Some(pending) = app.engines.pending_id() {
        app.engines.attach_window(
            WindowId::from(u64::MAX - 1),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
    }
    let (state, session) = scene(PANE_L);
    let engine = app
        .engines
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("a pending engine is left"));
    let parked = WindowId::from(u64::MAX - 2);
    app.engines
        .attach_window(parked, engine, state.window_focus.clone());
    assert_eq!(app.engines.park(parked, state), Some(engine));
    let mut ran = false;
    #[allow(deprecated)]
    events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) || ran {
            return;
        }
        ran = true;
        let window = restore_hidden_window(&mut app, active);
        let mut seen = HashMap::new();

        // (1) 단축키로 L → R. 조합 "가" 는 L 에서 시작했다.
        ime(&mut app, active, window, Ime::Enabled);
        ime(
            &mut app,
            active,
            window,
            Ime::Preedit("가".into(), Some((3, 3))),
        );
        assert_eq!(
            preedit_surface(&mut app, window),
            Some(SURFACE_L),
            "L 이 조합한다"
        );
        focus_shortcut(&mut app, window, PANE_R);
        assert_eq!(
            preedit_surface(&mut app, window),
            None,
            "조합 표시는 지워진다"
        );
        seen.insert("shortcut_move_old_node", sent_text(&mut app, window));
        // 옛 조합의 늦은 Commit.
        ime(&mut app, active, window, Ime::Commit("가".into()));
        seen.insert(
            "late_commit_after_shortcut_move",
            sent_text(&mut app, window),
        );
        // 이동 뒤 R 에서 시작한 조합.
        ime(
            &mut app,
            active,
            window,
            Ime::Preedit("나".into(), Some((3, 3))),
        );
        assert_eq!(
            preedit_surface(&mut app, window),
            Some(SURFACE_R),
            "R 이 조합한다"
        );
        ime(&mut app, active, window, Ime::Commit("나".into()));
        seen.insert("new_composition_commit", sent_text(&mut app, window));

        // (2) 대조: 창이 OS 포커스를 잃는다(`WindowEvent::Focused(false)`). 조합 "다" 는 R 에서 시작했다.
        ime(
            &mut app,
            active,
            window,
            Ime::Preedit("다".into(), Some((3, 3))),
        );
        winit::application::ApplicationHandler::window_event(
            &mut app,
            active,
            window,
            WindowEvent::Focused(false),
        );
        assert_eq!(preedit_surface(&mut app, window), None);
        seen.insert("window_focus_loss", sent_text(&mut app, window));
        // 창 포커스 상실 뒤 같은 조합의 늦은 Commit(포커스 surface 는 그대로 R 이다).
        ime(&mut app, active, window, Ime::Commit("다".into()));
        seen.insert(
            "late_commit_after_window_focus_loss",
            sent_text(&mut app, window),
        );

        let r = |s: &str| vec![(SURFACE_R, s.to_string())];
        assert_eq!(
            seen["shortcut_move_old_node"],
            vec![(SURFACE_L, "가".into())]
        );
        assert_eq!(
            seen["late_commit_after_shortcut_move"],
            vec![],
            "늦은 Commit 은 R 에 0번"
        );
        assert_eq!(
            seen["new_composition_commit"],
            r("나"),
            "새 조합은 R 에 한 번"
        );
        assert_eq!(
            seen["window_focus_loss"],
            r("다"),
            "창 포커스 상실은 조합을 확정 전송한다"
        );
        assert!(seen["late_commit_after_window_focus_loss"].is_empty());
    });
    assert!(ran);
}
