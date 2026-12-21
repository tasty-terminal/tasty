//! 접수 회신 붙여넣기의 서버 몫(표시한 연결의 구독별 대상 토큰, 접수 판정). 판정은 GUI·headless가 같은
//! 함수를 쓴다. 루프 시험이 함께 쓰는 사례도 여기 둔다.

use super::admit_receipted_paste;
use crate::runtime::engine::engine_access::EngineMut;
use std::sync::mpsc;
use tasty_ipc::stream::{
    INPUT_RECEIPT_INPUT_CLOSED, INPUT_RECEIPT_NOT_HOLDER, INPUT_RECEIPT_TARGET_RETIRED,
    INPUT_RECEIPT_UNSUPPORTED, StreamControl, StreamTag,
};
use tasty_ipc::stream_hub::{PushResult, ReceiptedPaste, SINK_CAPACITY, SinkReceiver, StreamHub};

/// 지금까지 받은 프레임에서 그 surface의 마지막 대상 토큰을 꺼낸다.
pub(crate) fn last_target_token(rx: &SinkReceiver, surface: u32) -> Option<u64> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|frame| frame.tag == StreamTag::Control)
        .filter_map(|frame| serde_json::from_slice::<StreamControl>(&frame.payload).ok())
        .filter_map(|control| match control {
            StreamControl::InputTarget { surface_id, token } if surface_id == surface => {
                Some(token)
            }
            _ => None,
        })
        .last()
}

/// 첫 workspace의 첫 터미널에 입력 수신기를 단다. (surface, 입력 수신기).
fn terminal_with_input(engine: &mut EngineMut<'_>) -> (u32, mpsc::Receiver<Vec<u8>>) {
    let sid = engine
        .workspace_at(0)
        .expect("workspace")
        .all_surface_ids()
        .into_iter()
        .find(|id| engine.runtime.terminals.contains(*id))
        .expect("fixture workspace has a terminal");
    let (tx, input) = mpsc::channel();
    engine
        .runtime
        .terminals
        .get_mut(sid)
        .expect("terminal")
        .set_input_sink(tx);
    (sid, input)
}

/// 첫 workspace의 터미널 하나에 입력 수신기를 달고, 접수 회신을 밝히지 않은 연결로 단일 surface 점유·구독한다.
/// (surface, client, 연결 수신기, 입력 수신기).
pub(crate) fn attach_without_opt_in(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
) -> (u32, u32, SinkReceiver, mpsc::Receiver<Vec<u8>>) {
    let (sid, input) = terminal_with_input(engine);
    let client = hub.alloc_id();
    let rx = hub.register(client);
    engine.attach_surface_for_stream(sid, client, hub);
    (sid, client, rx, input)
}

/// [`attach_without_opt_in`]과 같되 접수 회신을 밝힌 연결로 구독하고 알린 토큰을 꺼낸다.
/// (surface, client, 연결 수신기, 입력 수신기, 토큰).
pub(crate) fn attach_with_input(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
) -> (u32, u32, SinkReceiver, mpsc::Receiver<Vec<u8>>, u64) {
    let (sid, input) = terminal_with_input(engine);
    let client = hub.alloc_id();
    let rx = hub.register(client);
    hub.enable_input_receipt(client);
    engine.attach_surface_for_stream(sid, client, hub);
    let token = last_target_token(&rx, sid).expect("subscription announces a target token");
    (sid, client, rx, input, token)
}

/// 첫 workspace를 점유하고 그 터미널 하나에 입력 수신기를 단다. tap은 하지 않는다. (surface, 입력 수신기).
fn hold_workspace(engine: &mut EngineMut<'_>, client: u32) -> (u32, mpsc::Receiver<Vec<u8>>) {
    let ws = engine.workspace_at(0).expect("workspace");
    let (ws_id, members) = (ws.id, ws.all_surface_ids());
    engine
        .live
        .occupancy
        .acquire_workspace(ws_id, &members, &members, client)
        .expect("workspace is free in the fixture");
    terminal_with_input(engine)
}

fn paste(sequence: u64, surface: u32, token: u64) -> ReceiptedPaste {
    ReceiptedPaste {
        epoch: 1,
        sequence,
        surface_id: surface,
        target_token: token,
        path: format!("/srv/{sequence}.png"),
    }
}

/// 헤드리스처럼 이 engine 하나로 판정한다.
fn admit(
    engine: &mut EngineMut<'_>,
    hub: &StreamHub,
    client: u32,
    sequence: u64,
    surface: u32,
    token: u64,
) -> Result<(), &'static str> {
    admit_receipted_paste(hub, client, Some(engine), &paste(sequence, surface, token))
}

fn written(input: &mpsc::Receiver<Vec<u8>>) -> Vec<String> {
    std::iter::from_fn(|| input.try_recv().ok())
        .map(|bytes| String::from_utf8(bytes).expect("utf8"))
        .collect()
}

/// Given 단일 surface 구독, When 붙여넣기를 접수한다, Then 경로를 그 순간의 bracketed 모드로 감싸 쓴다.
/// 모드는 접수마다 다시 읽는다(앞 요청 뒤에 모드가 바뀌면 다음 요청이 따른다).
#[test]
fn a_receipted_paste_uses_the_bracketed_mode_at_admission() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let (sid, client, _rx, input, token) = attach_with_input(&mut engine, &hub);

    assert_eq!(admit(&mut engine, &hub, client, 1, sid, token), Ok(()));
    let terminal = engine.runtime.terminals.get_mut(sid).expect("terminal");
    terminal.process_bytes(b"\x1b[?2004h");
    assert_eq!(admit(&mut engine, &hub, client, 2, sid, token), Ok(()));
    let terminal = engine.runtime.terminals.get_mut(sid).expect("terminal");
    terminal.process_bytes(b"\x1b[?2004l");
    assert_eq!(admit(&mut engine, &hub, client, 3, sid, token), Ok(()));
    assert_eq!(
        written(&input),
        ["/srv/1.png", "\x1b[200~/srv/2.png\x1b[201~", "/srv/3.png"]
    );
}

/// Given 구독한 터미널이 같은 surface의 새 터미널로 바뀜, When 옛 토큰으로 요청한다, Then 다시 구독하기
/// 전에도 뒤에도 거절하고 아무것도 쓰지 않는다. 다시 구독하면 새 토큰을 알리고 그 토큰만 받는다.
#[test]
fn a_replaced_terminal_gets_a_new_token_and_the_old_one_is_rejected() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let (sid, client, rx, old_input, old) = attach_with_input(&mut engine, &hub);

    let mut replacement = tasty_terminal::Terminal::new_detached(80, 24);
    let (tx, input) = mpsc::channel();
    replacement.set_input_sink(tx);
    engine.runtime.terminals.replace(sid, replacement, None);
    assert_eq!(
        admit(&mut engine, &hub, client, 1, sid, old),
        Err(INPUT_RECEIPT_TARGET_RETIRED),
        "옛 구독이 아직 남은 동안"
    );

    engine.poll_attach_subscriptions();
    let snapshot = rx
        .try_recv()
        .expect("the replacement sends a snapshot before its token");
    assert_eq!(snapshot.tag, StreamTag::Data);
    let new = last_target_token(&rx, sid).expect("new subscription announces a token");
    assert_ne!(new, old);
    engine
        .runtime
        .terminals
        .get_mut(sid)
        .unwrap()
        .process_bytes(b"new output");
    engine.poll_attach_subscriptions();
    let data = rx.try_recv().expect("the new terminal continues streaming");
    assert_eq!(data.tag, StreamTag::Data);
    assert_eq!(&data.payload[..], b"new output");
    assert_eq!(
        admit(&mut engine, &hub, client, 1, sid, old),
        Err(INPUT_RECEIPT_TARGET_RETIRED),
        "다시 구독한 뒤"
    );
    assert_eq!(admit(&mut engine, &hub, client, 2, sid, new), Ok(()));
    assert_eq!(written(&input), ["/srv/2.png"]);
    assert!(written(&old_input).is_empty());
}

/// Given 다른 연결이 점유·구독한 surface, When 밝혔지만 구독이 없는 연결이 그 토큰으로 요청한다, Then 대상이
/// 없는 것으로 거절한다. Given 입력 경로가 닫힌 터미널, When 요청한다, Then 쓰기 접수 실패로 거절한다.
/// Given 구독의 grant는 그대로인데 같은 연결이 점유한 그 surface의 workspace가 준비되지 않음, When 맞는
/// 토큰으로 요청한다, Then 점유자가 아니라고 거절한다. Given 점유를 푼 연결, When 맞는 토큰으로 요청한다,
/// Then 토큰이 묶인 grant가 사라졌으므로 holder 검사보다 먼저 대상이 없는 것으로 거절한다.
#[test]
fn a_paste_from_a_non_holder_or_into_a_closed_input_is_rejected() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let (sid, client, _rx, input, token) = attach_with_input(&mut engine, &hub);
    let other = hub.alloc_id();
    let _other_rx = hub.register(other);
    hub.enable_input_receipt(other);

    assert_eq!(
        admit(&mut engine, &hub, other, 1, sid, token),
        Err(INPUT_RECEIPT_TARGET_RETIRED)
    );
    assert!(written(&input).is_empty());

    drop(input);
    assert_eq!(
        admit(&mut engine, &hub, client, 2, sid, token),
        Err(INPUT_RECEIPT_INPUT_CLOSED)
    );

    let ws = engine.workspace_at(0).expect("workspace");
    let (ws_id, members) = (ws.id, ws.all_surface_ids());
    let workspace_grant = engine
        .live
        .occupancy
        .acquire_workspace(ws_id, &members, &members, client)
        .expect("the same connection may hold the workspace")
        .granted_seq;
    engine
        .live
        .occupancy
        .set_attachment_ready(client, workspace_grant, false);
    assert_eq!(
        admit(&mut engine, &hub, client, 3, sid, token),
        Err(INPUT_RECEIPT_NOT_HOLDER)
    );

    engine.live.occupancy.release_all_for_client(client);
    assert_eq!(
        admit(&mut engine, &hub, client, 4, sid, token),
        Err(INPUT_RECEIPT_TARGET_RETIRED)
    );
}

/// Given workspace 점유의 터미널 tap, When 그 토큰으로 요청한다, Then 받는다. 점유를 풀면 거절한다.
#[test]
fn a_workspace_tap_announces_a_token_and_admits_only_its_holder() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let client = hub.alloc_id();
    let rx = hub.register(client);
    hub.enable_input_receipt(client);
    let (sid, input) = hold_workspace(&mut engine, client);
    engine.tap_surface_for_stream(sid, client, &hub);
    let token = last_target_token(&rx, sid).expect("workspace tap announces a token");

    assert!(engine.has_input_target(sid, client));
    assert_eq!(admit(&mut engine, &hub, client, 1, sid, token), Ok(()));
    assert_eq!(written(&input), ["/srv/1.png"]);

    engine.live.occupancy.release_all_for_client(client);
    assert_eq!(
        admit(&mut engine, &hub, client, 2, sid, token),
        Err(INPUT_RECEIPT_TARGET_RETIRED)
    );
    assert!(written(&input).is_empty());
}

/// 연결 수신기에 남은 접수 회신 프레임(InputTarget·InputReceipt)만 순서대로 꺼낸다.
fn receipt_frames(rx: &SinkReceiver) -> Vec<StreamControl> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|frame| frame.tag == StreamTag::Control)
        .filter_map(|frame| serde_json::from_slice::<StreamControl>(&frame.payload).ok())
        .filter(|control| {
            matches!(
                control,
                StreamControl::InputTarget { .. } | StreamControl::InputReceipt { .. }
            )
        })
        .collect()
}

/// Given 접수 회신을 밝히지 않은 연결, When 단일 surface와 workspace tap으로 구독한다, Then InputTarget을
/// 하나도 받지 않는다. Given 송신 큐에 snapshot 한 자리만 남음, When tap한다, Then 밝히지 않은 연결은 등록과
/// 구독이 남고, 같은 상태의 밝힌 연결은 토큰을 넣지 못해 끝난다.
#[test]
fn opt_in_less_connection_gets_no_input_target() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let (sid, client, rx, _input) = attach_without_opt_in(&mut engine, &hub);
    let frames: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(
        frames.iter().any(|frame| frame.tag == StreamTag::Data),
        "구독이 snapshot을 보내지 않았다"
    );
    assert!(
        !frames.iter().any(|frame| matches!(
            serde_json::from_slice::<StreamControl>(&frame.payload),
            Ok(StreamControl::InputTarget { .. })
        )),
        "밝히지 않은 연결이 토큰을 받았다"
    );
    assert!(engine.has_input_target(sid, client));

    for opt_in in [false, true] {
        let (_, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let client = hub.alloc_id();
        let rx = hub.register(client);
        if opt_in {
            hub.enable_input_receipt(client);
        }
        let (sid, _input) = hold_workspace(&mut engine, client);
        for _ in 0..SINK_CAPACITY - 1 {
            let frame = tasty_ipc::stream::StreamFrame::new(StreamTag::Data, b"x".to_vec());
            assert_eq!(hub.push(client, frame), PushResult::Sent);
        }
        engine.tap_surface_for_stream(sid, client, &hub);
        let frames = std::iter::from_fn(|| rx.try_recv().ok()).count();
        assert_eq!(
            frames, SINK_CAPACITY,
            "snapshot이 마지막 자리에 들어가야 한다"
        );
        assert_eq!(
            hub.client_binding(client).is_some(),
            !opt_in,
            "opt_in={opt_in}: 밝힌 연결만 토큰을 잃고 끝난다"
        );
        assert_eq!(engine.has_input_target(sid, client), !opt_in);
    }
}

/// Given 밝히지 않은 채 구독한 연결, When 접수 회신을 밝힌다, Then 지금 구독의 토큰을 받고 그 토큰의 요청이
/// 수락된다. 반복해 밝혀도 토큰을 다시 보내지 않는다(루프는 처음 기록일 때만 알린다).
#[test]
fn opt_in_announces_tokens_for_existing_subscriptions() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let (sid, client, rx, input) = attach_without_opt_in(&mut engine, &hub);
    assert_eq!(last_target_token(&rx, sid), None);

    assert!(hub.enable_input_receipt(client));
    engine.announce_input_targets(client, &hub);
    let token = last_target_token(&rx, sid).expect("opt-in announces the existing subscription");
    assert_eq!(admit(&mut engine, &hub, client, 1, sid, token), Ok(()));
    assert_eq!(written(&input), ["/srv/1.png"]);
    assert!(!hub.enable_input_receipt(client));
}

/// Given 밝히지 않은 연결의 구독 둘(하나는 밝히기 전에 터미널이 바뀌어 출력 poll이 버릴 구독), 송신 큐에 한
/// 자리만 남음, When 접수 회신을 밝힌다, Then 유효한 구독의 토큰만 그 자리에 들어가고 낡은 구독 때문에 연결이
/// 끝나지 않는다.
#[test]
fn opt_in_announces_only_subscriptions_the_output_poll_keeps() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let client = hub.alloc_id();
    let rx = hub.register(client);
    let (sid, _input) = hold_workspace(&mut engine, client);
    engine.tap_surface_for_stream(sid, client, &hub);
    let stale = u32::MAX - 7;
    engine
        .runtime
        .terminals
        .insert(stale, tasty_terminal::Terminal::new_detached(80, 24), None);
    engine
        .live
        .occupancy
        .acquire(stale, client)
        .expect("the extra surface is free");
    engine.subscribe_terminal(stale, client, &hub, true, false);
    assert!(engine.has_input_target(stale, client));
    engine
        .runtime
        .terminals
        .replace(stale, tasty_terminal::Terminal::new_detached(80, 24), None);
    let drained = std::iter::from_fn(|| rx.try_recv().ok()).count();
    assert!(drained >= 2, "두 구독이 snapshot을 보냈다: {drained}");
    for _ in 0..SINK_CAPACITY - 1 {
        let frame = tasty_ipc::stream::StreamFrame::new(StreamTag::Data, b"x".to_vec());
        assert_eq!(hub.push(client, frame), PushResult::Sent);
    }

    assert!(hub.enable_input_receipt(client));
    engine.announce_input_targets(client, &hub);
    assert!(
        hub.client_binding(client).is_some(),
        "낡은 구독의 토큰 때문에 연결이 끝났다"
    );
    let frames: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(frames.len(), SINK_CAPACITY);
    let targets: Vec<u32> = frames
        .iter()
        .filter_map(
            |frame| match serde_json::from_slice::<StreamControl>(&frame.payload) {
                Ok(StreamControl::InputTarget { surface_id, .. }) => Some(surface_id),
                _ => None,
            },
        )
        .collect();
    assert_eq!(targets, [sid]);
}

/// Given 밝히지 않은 연결의 구독, When 그 surface로 요청한다, Then 쓰지 않고 unsupported로 거절한다.
#[test]
fn receipted_paste_without_opt_in_is_refused_as_unsupported() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let (sid, client, rx, input) = attach_without_opt_in(&mut engine, &hub);
    let result = admit(&mut engine, &hub, client, 1, sid, 1);
    assert_eq!(result, Err(INPUT_RECEIPT_UNSUPPORTED));
    assert!(hub.reply_input_receipt(client, 1, 1, result));
    assert_eq!(
        receipt_frames(&rx),
        [StreamControl::InputReceipt {
            epoch: 1,
            sequence: 1,
            accepted: false,
            reason: Some(INPUT_RECEIPT_UNSUPPORTED.into()),
        }]
    );
    assert!(written(&input).is_empty());
}

/// GUI·headless 루프 시험이 함께 쓰는 사례. `apply`는 각 루프의 입력 사건 처리다. 밝히지 않은 연결의 단일
/// surface 구독(`attach_without_opt_in`)에서 시작한다.
/// - 밝히기 전 요청: unsupported, 쓰기 0, 토큰 0개.
/// - 밝히면 지금 구독의 토큰이 온다.
/// - 연결이 터미널을 점유한 채 없는 surface, 틀린 토큰: target_retired. 밝히지 않은 다른 연결: unsupported.
/// - 맞는 토큰: 수락하고 쓴다.
/// - `retire`로 터미널을 바꾸고 점유를 푼 뒤 옛 토큰: holder 검사보다 먼저 target_retired.
// 두 루프 시험이 X11·make_headless를 쓰는 Linux 전용이라 이 사례도 Linux에서만 컴파일한다.
#[cfg(target_os = "linux")]
pub(crate) fn the_loop_gives_the_shared_receipt_reasons(
    hub: &StreamHub,
    (sid, client, rx, input): (u32, u32, SinkReceiver, mpsc::Receiver<Vec<u8>>),
    mut apply: impl FnMut(Vec<(u32, tasty_ipc::stream_hub::InputEvent)>),
    mut retire: impl FnMut(u32, u32),
) {
    use tasty_ipc::stream_hub::InputEvent;
    let request = |client: u32, sequence, surface, token| {
        (
            client,
            InputEvent::ReceiptedPaste(paste(sequence, surface, token)),
        )
    };
    let reply = |sequence, reason: Option<&str>| StreamControl::InputReceipt {
        epoch: 1,
        sequence,
        accepted: reason.is_none(),
        reason: reason.map(str::to_string),
    };
    apply(vec![request(client, 1, sid, 1)]);
    assert!(written(&input).is_empty());
    assert_eq!(
        receipt_frames(&rx),
        [reply(1, Some(INPUT_RECEIPT_UNSUPPORTED))]
    );

    apply(vec![(client, InputEvent::InputReceiptOptIn)]);
    let token = last_target_token(&rx, sid).expect("opt-in announces the existing subscription");

    let other = hub.alloc_id();
    let other_rx = hub.register(other);
    apply(vec![
        request(client, 2, u32::MAX, token),
        request(client, 3, sid, token + 1000),
        request(other, 4, sid, token),
        request(client, 5, sid, token),
    ]);
    assert_eq!(written(&input), ["/srv/5.png"]);
    assert_eq!(
        receipt_frames(&rx),
        [
            reply(2, Some(INPUT_RECEIPT_TARGET_RETIRED)),
            reply(3, Some(INPUT_RECEIPT_TARGET_RETIRED)),
            reply(5, None),
        ]
    );
    assert_eq!(
        receipt_frames(&other_rx),
        [reply(4, Some(INPUT_RECEIPT_UNSUPPORTED))]
    );

    retire(sid, client);
    apply(vec![request(client, 6, sid, token)]);
    assert!(written(&input).is_empty());
    assert_eq!(
        receipt_frames(&rx),
        [reply(6, Some(INPUT_RECEIPT_TARGET_RETIRED))]
    );
}

/// 공통 사례의 `retire`: 구독한 터미널을 같은 surface의 새 터미널로 바꾸고 그 연결의 점유를 푼다. 구독은
/// 출력 poll 전이라 남아 있다.
#[cfg(target_os = "linux")]
pub(crate) fn retire_target(engine: &mut EngineMut<'_>, sid: u32, client: u32) {
    engine
        .runtime
        .terminals
        .replace(sid, tasty_terminal::Terminal::new_detached(80, 24), None);
    engine.live.occupancy.release_all_for_client(client);
}

#[test]
fn a_reverse_terminal_offers_one_leaf_and_never_grants_the_parent_workspace() {
    let (_, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let (sid, _input) = terminal_with_input(&mut engine);
    let client = hub.alloc_id();
    let rx = hub.register_provider(client, Some(sid));
    engine.attach_surface_for_stream(sid, client, &hub);
    let descriptor = rx.try_recv().unwrap();
    assert_eq!(descriptor.tag, StreamTag::Control);
    let value: serde_json::Value = serde_json::from_slice(&descriptor.payload).unwrap();
    assert_eq!(value["tree"]["panes"][0]["tabs"][0]["layout"]["id"], sid);
    assert_eq!(value["surfaces"].as_array().unwrap().len(), 1);
    assert_eq!(value["surfaces"][0]["role"], "terminal");
    assert_eq!(engine.live.occupancy.workspace_held_by(client), None);
    assert!(engine.holds_offered_terminal(client, sid));
    assert!(!engine.holds_offered_terminal(client, sid + 1));
    let first = rx.try_recv().unwrap();
    assert_eq!(
        tasty_ipc::stream::decode_mux(&first.payload).unwrap().0,
        sid
    );
    hub.unregister(client);
    assert!(!engine.holds_offered_terminal(client, sid));
}
