//! 창이 없는 GUI 도 큐에 온 질문을 남은 엔진의 알림으로 옮기고, 닫히면 읽음으로 돌린다.

use tasty_task_runtime::event_feed::AgentEvent;
use winit::window::WindowId;

use crate::state::focusing::focus_node::WindowFocus;

#[test]
fn a_parked_engine_takes_the_notice_of_its_workspace_and_reads_it_on_close() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_parked_engine_takes_the_notice_of_its_workspace_and_reads_it_on_close",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::app::attach::auto_attach::test_rig::event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    if let Some(pending) = app.engines.pending_id() {
        let window = WindowId::from(u64::MAX - 1);
        app.engines
            .attach_window(window, pending, WindowFocus::new());
    }
    let (state, mut session) = crate::state::tests::test_state();
    let workspace = state.active_workspace(&session.borrow_mut()).id;
    let target = app
        .engines
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("unexpected pending engine"));
    let window = WindowId::from(u64::MAX - 2);
    app.engines
        .attach_window(window, target, WindowFocus::new());
    assert_eq!(app.engines.park(window, state), Some(target));

    let push = |app: &crate::app::App, event: AgentEvent| {
        let engine = app.engines.get(target).expect("the parked engine");
        engine.task_scope.event_queue().push(event);
    };
    let stored = |app: &crate::app::App| -> Vec<(Option<u32>, bool)> {
        let engine = app.engines.get(target).expect("the parked engine");
        let all = engine.live.notifications.all();
        all.map(|n| (n.source.workspace(), n.read)).collect()
    };
    let opened = AgentEvent::QuestionOpened {
        run_id: "tr-1".into(),
        key: "1.1".into(),
        question: serde_json::json!({"run_id": "tr-1", "workspace_id": workspace, "name": "review",
            "awaiting_input": {"source": "node", "prompt": "Ship it?", "since": 1,
                "wait_id": "1.1", "answer_command": "tasty agent task-answer"}}),
    };
    push(&app, opened.clone());
    push(&app, opened);
    app.dispatch_pending_agent_events();
    assert_eq!(stored(&app), [(Some(workspace), false)]);

    push(
        &app,
        AgentEvent::QuestionClosed {
            run_id: "tr-1".into(),
            key: "1.1".into(),
        },
    );
    app.dispatch_pending_agent_events();
    assert_eq!(stored(&app), [(Some(workspace), true)]);
}
