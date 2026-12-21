//! GUI 메인 루프가 접수 회신 붙여넣기를 구독을 가진 engine에서 판정하고 요청마다 회신하는지 잰다.
//! `App`을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop`는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use tasty_ipc::stream::{INPUT_RECEIPT_TARGET_RETIRED, StreamControl, StreamFrame, StreamTag};
use tasty_ipc::stream_hub::{InputEvent, PushResult, ReceiptedPaste};
use winit::window::WindowId;

fn receipted(client: u32, sequence: u64, surface: u32, token: u64) -> (u32, InputEvent) {
    (
        client,
        InputEvent::ReceiptedPaste(ReceiptedPaste {
            epoch: 1,
            sequence,
            surface_id: surface,
            target_token: token,
            path: format!("/srv/{sequence}.png"),
        }),
    )
}

/// 창 View 없이 parked된 engine 하나를 가진 GUI App. `setup`은 그 engine을 넘기기 전에 구독을 만든다.
fn app_with_parked_session<T>(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    setup: impl FnOnce(
        &mut crate::runtime::engine::engine_access::EngineMut<'_>,
        &tasty_ipc::stream_hub::StreamHub,
    ) -> T,
) -> (crate::app::App, T) {
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    if let Some(pending) = app.engines.pending_id() {
        app.engines.attach_window(
            WindowId::from(u64::MAX - 1),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
    }
    let hub = app.stream_hub.clone();
    // 구독 없는 engine을 먼저 park해 둔다. 회신은 구독을 가진 engine을 골라 맡겨야 한다.
    let (_, empty) = crate::state::tests::test_state();
    let empty_id = app
        .engines
        .insert_pending(empty)
        .unwrap_or_else(|_| panic!("a pending engine is left"));
    app.engines.attach_window(
        WindowId::from(u64::MAX - 3),
        empty_id,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
    let (state, _) = crate::state::tests::test_state();
    app.engines
        .park(WindowId::from(u64::MAX - 3), state)
        .expect("the empty window is parked");
    let (_, mut session) = crate::state::tests::test_state();
    let fixture = setup(&mut session.borrow_mut(), &hub);
    let id = app
        .engines
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("a pending engine is left"));
    app.engines.attach_window(
        WindowId::from(u64::MAX - 2),
        id,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
    // 창 View가 없는 engine은 순회에 들지 않으므로 park한다. 메인 루프는 parked engine도 본다.
    let (state, _) = crate::state::tests::test_state();
    app.engines
        .park(WindowId::from(u64::MAX - 2), state)
        .expect("the window is parked");
    (app, fixture)
}

/// Given parked engine의 구독, When 맞는 토큰·옛 토큰·어느 engine에도 없는 surface의 붙여넣기를
/// 받는다, Then 첫째만 쓰고 수락, 나머지는 거절을 요청마다 회신한다. Given 송신 큐가 가득 참, When 붙여넣기를
/// 받는다, Then 회신을 넣지 못해 연결을 끝낸다.
#[test]
fn the_gui_loop_answers_every_receipted_paste_or_ends_the_connection() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_gui_loop_answers_every_receipted_paste_or_ends_the_connection",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let (mut app, (sid, client, rx, input, token)) = app_with_parked_session(
        &event_loop,
        crate::remote::subscription::tests::attach_with_input,
    );
    let hub = app.stream_hub.clone();

    app.apply_input_events_batch(
        [
            receipted(client, 1, sid, token),
            receipted(client, 2, sid, token + 1000),
            receipted(client, 3, u32::MAX, token),
        ],
        &hub,
    );
    assert_eq!(input.try_recv().ok(), Some(b"/srv/1.png".to_vec()));
    assert!(input.try_recv().is_err(), "거절한 요청을 썼다");
    let replies: Vec<StreamControl> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|frame| serde_json::from_slice(&frame.payload).expect("control"))
        .collect();
    let rejected = |sequence| StreamControl::InputReceipt {
        epoch: 1,
        sequence,
        accepted: false,
        reason: Some(INPUT_RECEIPT_TARGET_RETIRED.into()),
    };
    assert_eq!(
        replies,
        [
            StreamControl::InputReceipt {
                epoch: 1,
                sequence: 1,
                accepted: true,
                reason: None
            },
            rejected(2),
            rejected(3),
        ]
    );

    while hub.push(client, StreamFrame::new(StreamTag::Data, b"x".to_vec())) == PushResult::Sent {}
    app.apply_input_events_batch([receipted(client, 4, sid, token)], &hub);
    assert_eq!(input.try_recv().ok(), Some(b"/srv/4.png".to_vec()));
    assert_eq!(hub.client_count(), 0, "회신을 잃고도 연결이 남았다");
}

/// GUI 루프가 headless 루프와 같은 요청에 같은 회신을 하는지 공통 사례로 잰다(밝힘 전후, 대상 없음, 틀린
/// 토큰, 밝히지 않은 다른 연결, 수락).
#[test]
fn the_gui_loop_gives_the_shared_receipt_reasons() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_gui_loop_gives_the_shared_receipt_reasons",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let (app, fixture) = app_with_parked_session(
        &event_loop,
        crate::remote::subscription::tests::attach_without_opt_in,
    );
    let hub = app.stream_hub.clone();
    let app = std::cell::RefCell::new(app);
    crate::remote::subscription::tests::the_loop_gives_the_shared_receipt_reasons(
        &hub,
        fixture,
        |events| app.borrow_mut().apply_input_events_batch(events, &hub),
        |sid, client| {
            let retired = app.borrow_mut().any_engine(|engine| {
                if !engine.has_input_target(sid, client) {
                    return false;
                }
                crate::remote::subscription::tests::retire_target(engine, sid, client);
                true
            });
            assert!(retired, "an engine holds the subscription");
        },
    );
}
