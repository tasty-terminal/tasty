//! 연결을 준비하는 동안(점유는 잡았고 첫 Control은 아직 보내지 않음) 점유를 풀면 client의 첫 Control이
//! `attach_error`이고, 준비가 끝난 뒤에 풀면 지금처럼 `force_detached`인지 본다.
use super::{PendingAttach, Target, begin, poll};
use crate::app::journal::JournalApplication;
use crate::runtime::engine::engine_session::EngineSession;
use serde_json::Value;
use tasty_ipc::stream::StreamTag;
use tasty_ipc::stream_hub::{SinkReceiver, StreamHub};

/// client 큐에 쌓인 프레임. Control은 JSON, 그 밖은 태그 이름이다.
fn frames(rx: &SinkReceiver) -> Vec<Value> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|frame| match frame.tag {
            StreamTag::Control => {
                serde_json::from_slice(&frame.payload).expect("control payload is JSON")
            }
            tag => Value::String(format!("{tag:?}")),
        })
        .collect()
}

struct Scene {
    journal: JournalApplication,
    session: EngineSession,
    hub: StreamHub,
    client: u32,
    rx: SinkReceiver,
    workspace: u32,
    terminal: u32,
    pending: Vec<PendingAttach>,
}

/// 기본 fixture의 workspace에 `target`을 attach하기 시작한다. 터미널 활성화를 기다리는 동안이다.
fn begin_attach(target: impl FnOnce(u32, u32) -> Target) -> Scene {
    let journal = JournalApplication::new(std::sync::Arc::new(|| {})).expect("journal");
    let (_, mut session) = crate::state::tests::test_state();
    let hub = StreamHub::new();
    session.borrow_mut().remote.set_notifier(hub.clone());
    let client = hub.alloc_id();
    let rx = hub.register(client);
    let (workspace, terminal) = {
        let engine = session.borrow_mut();
        let workspace = engine.workspace_at(0).expect("fixture workspace").id;
        let terminal = *engine
            .classify_attach_surfaces(workspace)
            .terminals
            .first()
            .expect("fixture workspace has a terminal");
        (workspace, terminal)
    };
    let mut pending: Vec<PendingAttach> = Vec::new();
    let id = session.id;
    begin(
        &mut pending,
        &journal,
        id,
        &mut session.borrow_mut(),
        target(workspace, terminal),
        super::Requester {
            client,
            options: Default::default(),
        },
        &hub,
    );
    assert_eq!(pending.len(), 1, "attach waits for activation");
    Scene {
        journal,
        session,
        hub,
        client,
        rx,
        workspace,
        terminal,
        pending,
    }
}

impl Scene {
    fn poll(&mut self) {
        poll(
            &mut self.pending,
            &mut self.journal,
            &mut [&mut self.session],
            &self.hub,
        );
    }
}

fn attach_error(reason: &str) -> Value {
    serde_json::json!({"event": "attach_error", "reason": reason, "holder": null})
}

/// Given 준비 중인 workspace attach, When 그 workspace 점유를 강제로 풀면, Then 첫 Control은 강제
/// 해제 사유를 실은 `attach_error`이고 Detach가 뒤따른다. 대기 중이던 준비는 더 보내지 않는다.
#[test]
fn a_workspace_force_detached_before_its_descriptor_is_refused_as_force_detached() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = begin_attach(|workspace, _| Target::Workspace(workspace));
    let workspace = scene.workspace;
    let detached = scene
        .session
        .borrow_mut()
        .force_detach_workspace(workspace)
        .expect("the pending attach holds the workspace");
    assert_eq!(detached.holder, scene.client);
    assert!(detached.notified, "the refusal is queued");
    scene.poll();
    assert!(scene.pending.is_empty(), "the lost lease ends the wait");
    assert_eq!(
        frames(&scene.rx),
        [
            attach_error(tasty_ipc::stream::ATTACH_REJECTED_FORCE_DETACHED),
            Value::String("Detach".into())
        ]
    );
}

/// Given 준비 중인 터미널 surface attach, When 그 surface 점유를 강제로 풀면, Then 첫 Control은 강제
/// 해제 사유를 실은 `attach_error`다.
#[test]
fn a_surface_force_detached_before_it_is_attached_is_refused_as_force_detached() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = begin_attach(|_, terminal| Target::Surface(terminal));
    let terminal = scene.terminal;
    let detached = scene
        .session
        .borrow_mut()
        .force_detach(terminal)
        .expect("the pending attach holds the surface");
    assert_eq!(detached.holder, scene.client);
    scene.poll();
    assert!(scene.pending.is_empty(), "the lost lease ends the wait");
    assert_eq!(
        frames(&scene.rx),
        [
            attach_error(tasty_ipc::stream::ATTACH_REJECTED_FORCE_DETACHED),
            Value::String("Detach".into())
        ]
    );
}

/// Given 준비 중인 workspace attach, When 그 workspace가 사라져 점유를 정리하면, Then 첫 Control은
/// workspace가 없다는 `attach_error`다. 연결된 뒤라면 client가 다시 붙어 보고 받을 거절과 같다.
#[test]
fn a_workspace_gone_before_its_descriptor_is_refused_as_missing() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = begin_attach(|workspace, _| Target::Workspace(workspace));
    let workspace = scene.workspace;
    scene
        .session
        .borrow_mut()
        .detach_missing_workspace(workspace)
        .expect("the pending attach holds the workspace");
    scene.poll();
    assert_eq!(
        frames(&scene.rx),
        [
            attach_error("workspace_not_found"),
            Value::String("Detach".into())
        ]
    );
}

/// Given descriptor를 받은 workspace attach, When 점유를 강제로 풀면, Then 지금처럼 `force_detached`
/// Control과 Detach가 descriptor 뒤에 간다.
#[test]
fn a_workspace_force_detached_after_its_descriptor_still_gets_force_detached() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = begin_attach(|workspace, _| Target::Workspace(workspace));
    scene.poll();
    assert!(scene.pending.is_empty(), "live terminals are ready at once");
    let workspace = scene.workspace;
    scene
        .session
        .borrow_mut()
        .force_detach_workspace(workspace)
        .expect("the attach holds the workspace");
    let frames = frames(&scene.rx);
    let events: Vec<&Value> = frames.iter().map(|frame| &frame["event"]).collect();
    assert_eq!(
        events.first().copied(),
        Some(&Value::from("attached_workspace"))
    );
    let tail = &frames[frames.len() - 2..];
    assert_eq!(
        tail,
        [
            serde_json::json!({"event": "force_detached", "reason": "force_detach_workspace"}),
            Value::String("Detach".into())
        ],
        "{frames:?}"
    );
}

/// 준비 회차가 workspace의 부재를 먼저 보면 대상이 바뀐 것이 아니라 없는 것으로 거절한다.
#[test]
fn a_missing_workspace_is_told_apart_from_a_changed_one() {
    use super::workspace_refusal;
    assert_eq!(
        workspace_refusal(None, &[1, 2]),
        Some("workspace_not_found")
    );
    assert_eq!(workspace_refusal(Some(&[2, 1]), &[1, 2]), None);
    for changed in [&[1][..], &[1, 3], &[1, 2, 3]] {
        assert_eq!(
            workspace_refusal(Some(changed), &[1, 2]),
            Some("target_changed")
        );
    }
}
