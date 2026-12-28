//! 양보를 밝힌 점유자의 자리를 다른 client가 이어받는 접수 규칙과, 새 점유의 로컬 레이아웃 허용 기본값을
//! 실제 준비 회차로 잰다. 레지스트리의 규칙 자체는 `tasty_attach_host::attach`의 시험이 본다.
use super::{PendingAttach, Requester, Target, begin, poll};
use crate::app::journal::JournalApplication;
use crate::runtime::engine::engine_session::EngineSession;
use serde_json::{Value, json};
use tasty_ipc::remote_link::{AttachOptions, ResumeClaim, parse_instance_id};
use tasty_ipc::stream::StreamTag;
use tasty_ipc::stream_hub::{SinkReceiver, StreamHub};

struct Scene {
    journal: JournalApplication,
    session: EngineSession,
    hub: StreamHub,
    workspace: u32,
    pending: Vec<PendingAttach>,
}

struct Client {
    id: u32,
    rx: SinkReceiver,
}

impl Client {
    /// 지금까지 받은 Control. Detach는 문자열로 둔다.
    fn events(&self) -> Vec<Value> {
        std::iter::from_fn(|| self.rx.try_recv().ok())
            .filter_map(|frame| match frame.tag {
                StreamTag::Control => serde_json::from_slice(&frame.payload).ok(),
                StreamTag::Detach => Some(json!("Detach")),
                _ => None,
            })
            .collect()
    }
}

fn own_instance() -> u128 {
    parse_instance_id(tasty_ipc::instance::instance_id()).expect("a hex instance id")
}

fn yielding() -> AttachOptions {
    AttachOptions {
        yields: true,
        ..AttachOptions::default()
    }
}

/// 양보하는 client가 직전 연결 `client`를 잇는 요청.
fn resuming(client: u32, instance: u128, explicit: bool) -> AttachOptions {
    AttachOptions {
        yields: true,
        resume: Some(ResumeClaim {
            client,
            instance,
            explicit,
        }),
        ..AttachOptions::default()
    }
}

/// 터미널 하나씩을 둔 로컬 workspace들.
fn session_with(workspaces: &[u32]) -> EngineSession {
    use tasty_core::DomainEvent as E;
    let mut events = vec![E::CategoryCreated {
        id: 0,
        name: "normal".into(),
        index: 0,
    }];
    for (index, &id) in workspaces.iter().enumerate() {
        events.push(E::WorkspaceCreated {
            id,
            name: format!("Workspace {id}"),
            category: 0,
            index,
            pane: id,
        });
        events.push(E::TabCreated {
            id,
            pane: id,
            index: 0,
            name: "Terminal".into(),
            surface: tasty_core::SurfaceSpec {
                id,
                kind: "terminal".into(),
                data: None,
            },
        });
    }
    crate::state::tests::test_state_from_model(crate::state::tests::test_model(events)).1
}

impl Scene {
    fn new() -> Self {
        Self::of(crate::state::tests::test_state().1)
    }

    /// 요청 보조 함수는 `session`의 첫 workspace를 대상으로 한다.
    fn of(mut session: EngineSession) -> Self {
        let journal = JournalApplication::new(std::sync::Arc::new(|| {})).expect("journal");
        let hub = StreamHub::new();
        session.borrow_mut().remote.set_notifier(hub.clone());
        let workspace = session.borrow_mut().workspace_at(0).expect("fixture").id;
        Self {
            journal,
            session,
            hub,
            workspace,
            pending: Vec::new(),
        }
    }

    fn request(&mut self, workspace: u32, options: AttachOptions) -> Client {
        let id = self.hub.alloc_id();
        let rx = self.hub.register(id);
        self.begin_as(id, workspace, options);
        Client { id, rx }
    }

    /// `client` 번호의 요청을 접수한다. hub에 등록돼 있는지는 부르는 쪽이 정한다.
    fn begin_as(&mut self, client: u32, workspace: u32, options: AttachOptions) {
        let engine = self.session.id;
        begin(
            &mut self.pending,
            &self.journal,
            engine,
            &mut self.session.borrow_mut(),
            Target::Workspace(workspace),
            Requester { client, options },
            &self.hub,
        );
    }

    fn attach(&mut self, options: AttachOptions) -> Client {
        self.request(self.workspace, options)
    }

    fn poll(&mut self) {
        poll(
            &mut self.pending,
            &mut self.journal,
            &mut [&mut self.session],
            &self.hub,
        );
    }

    /// 붙어서 첫 descriptor까지 받은 client.
    fn attached(&mut self, options: AttachOptions) -> Client {
        let client = self.attach(options);
        self.poll();
        assert_eq!(client.events()[0]["event"], "attached_workspace");
        assert_eq!(self.holder(), Some(client.id));
        client
    }

    fn holder(&self) -> Option<u32> {
        self.session.live.occupancy.workspace_holder(self.workspace)
    }

    /// 양보 없이 연결이 끊긴 client의 점유를 정리한다.
    fn lose(&mut self, client: u32) {
        self.hub.unregister(client);
        let occupancy = &mut self.session.live.occupancy;
        occupancy.mark_clients_disconnected(&[client]);
        occupancy.release_all_for_client(client);
    }
}

fn refused(reason: &str, holder: Option<u32>) -> Value {
    json!({"event": "attach_error", "reason": reason, "holder": holder})
}

fn yielded_notice() -> [Value; 2] {
    [
        json!({"event": "force_detached", "reason": "yielded"}),
        json!("Detach"),
    ]
}

/// 양보는 점유자의 의사만 본다. 요청자가 양보를 밝혔는지는 결과를 바꾸지 않는다.
#[test]
fn only_the_holders_own_choice_decides_a_takeover() {
    let _home = crate::test_support::IsolatedHome::new();
    for requester in [AttachOptions::default(), yielding()] {
        let mut scene = Scene::new();
        let first = scene.attached(AttachOptions::default());
        let second = scene.attach(requester.clone());
        assert_eq!(
            second.events()[0],
            refused("already_attached", Some(first.id))
        );
        assert_eq!(scene.holder(), Some(first.id));
        assert!(first.events().is_empty());

        let mut scene = Scene::new();
        let first = scene.attached(yielding());
        let second = scene.attach(requester);
        assert_eq!(first.events(), yielded_notice());
        scene.poll();
        assert_eq!(second.events()[0]["event"], "attached_workspace");
        assert_eq!(scene.holder(), Some(second.id));
    }
}

/// 양쪽이 양보해도 한 번만 넘어간다. 통지를 놓친 옛 점유자의 재연결은 상대가 자리를 비운 뒤에도 거절한다.
#[test]
fn a_yielded_link_cannot_resume_by_itself() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attached(yielding());
    let second = scene.attached(yielding());

    let back = scene.attach(resuming(first.id, own_instance(), false));
    assert_eq!(back.events()[0], refused("force_detached", None));
    assert_eq!(scene.holder(), Some(second.id));
    assert!(second.events().is_empty(), "the new holder is untouched");

    scene
        .session
        .borrow_mut()
        .force_detach_workspace(scene.workspace)
        .expect("the second client holds it");
    let back = scene.attach(resuming(first.id, own_instance(), false));
    assert_eq!(back.events()[0], refused("force_detached", None));
    assert_eq!(scene.holder(), None);

    // 사용자가 고른 연결은 받는다.
    let chosen = scene.attached(resuming(first.id, own_instance(), true));
    assert_eq!(scene.holder(), Some(chosen.id));
}

/// 거절까지 받지 못한 재시도는 거절된 그 연결의 번호를 잇는다. 그 요청도 거절하고, 사용자가 고른 연결만 받는다.
#[test]
fn a_refused_retry_cannot_be_resumed_by_itself_either() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attached(yielding());
    let second = scene.attached(yielding());

    let mut previous = first.id;
    for _ in 0..3 {
        let retry = scene.attach(resuming(previous, own_instance(), false));
        assert_eq!(retry.events()[0], refused("force_detached", None));
        assert_eq!(scene.holder(), Some(second.id));
        assert!(second.events().is_empty(), "the holder is untouched");
        previous = retry.id;
    }

    let chosen = scene.attached(resuming(previous, own_instance(), true));
    assert_eq!(second.events(), yielded_notice());
    assert_eq!(scene.holder(), Some(chosen.id));
}

/// 재시도 링크가 접수 전에 끊겨 hub 등록이 이미 풀렸으면 거절을 보낼 곳이 없다. 그래도 그 번호를 남겨, 그 번호를
/// 잇는 다음 재시도가 새 점유자를 끊지 못한다.
#[test]
fn a_retry_that_ended_before_admission_is_still_remembered() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attached(yielding());
    let second = scene.attached(yielding());

    let gone = scene.hub.alloc_id();
    drop(scene.hub.register(gone));
    scene.hub.unregister(gone);
    let workspace = scene.workspace;
    scene.begin_as(gone, workspace, resuming(first.id, own_instance(), false));
    assert!(scene.session.live.occupancy.was_yielded(gone));
    assert!(scene.pending.is_empty());
    assert_eq!(scene.holder(), Some(second.id));

    let next = scene.attach(resuming(gone, own_instance(), false));
    assert_eq!(next.events()[0], refused("force_detached", None));
    assert_eq!(scene.holder(), Some(second.id));
    assert!(second.events().is_empty(), "the holder is untouched");
}

/// 서버가 양보를 몇 건 기억하든 자동 재연결은 실제로 양보한 연결만 거절한다. 통지를 놓친 옛 점유자는 새 점유자를
/// 끊지 못하고, 같은 엔진의 다른 workspace에서 양보 없이 끊긴 더 오래된 연결은 스스로 다시 붙는다. 사용자가 고른
/// 연결, 다른 서버 실행의 같은 번호, 직전 연결을 밝히지 않은 요청은 평소처럼 이어받는다.
#[test]
fn only_yielded_links_stay_refused_however_many_the_server_remembers() {
    const OTHER: u32 = 910_002;
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::of(session_with(&[910_001, OTHER]));
    let other_holder = |scene: &Scene| scene.session.live.occupancy.workspace_holder(OTHER);
    let bystander = scene.request(OTHER, yielding());
    scene.poll();
    assert_eq!(bystander.events()[0]["event"], "attached_workspace");
    let first = scene.attached(yielding());
    let second = scene.attached(yielding());
    scene.lose(bystander.id);
    assert!(bystander.id < first.id);
    let grant = |scene: &Scene| {
        let locks = scene.session.live.occupancy.workspaces_snapshot();
        locks.into_iter().find(|(id, _)| *id == scene.workspace)
    };
    let before = grant(&scene);
    assert!(before.is_some());

    let mut remembered = 0;
    for records in [0, 256, 257, 65_536, 65_537] {
        while remembered < records {
            let refused = scene.hub.alloc_id();
            let occupancy = &mut scene.session.live.occupancy;
            occupancy.remember_refused_resume(refused);
            remembered += 1;
        }

        let back = scene.attach(resuming(first.id, own_instance(), false));
        assert_eq!(
            back.events()[0],
            refused("force_detached", None),
            "{records}"
        );
        assert_eq!(scene.holder(), Some(second.id));
        assert_eq!(grant(&scene), before, "the grant is untouched");
        assert!(second.events().is_empty(), "the holder is untouched");

        let again = scene.request(OTHER, resuming(bystander.id, own_instance(), false));
        scene.poll();
        assert_eq!(
            again.events()[0]["event"],
            "attached_workspace",
            "{records}"
        );
        assert_eq!(other_holder(&scene), Some(again.id));
        scene.lose(again.id);
        assert_eq!(other_holder(&scene), None);
    }

    let elsewhere = scene.attached(resuming(first.id, own_instance() ^ 1, false));
    assert_eq!(second.events(), yielded_notice());
    let fresh = scene.attached(yielding());
    assert_eq!(elsewhere.events(), yielded_notice());
    let chosen = scene.attached(resuming(first.id, own_instance(), true));
    assert_eq!(fresh.events(), yielded_notice());
    assert_eq!(scene.holder(), Some(chosen.id));
}

/// 번호가 같아도 다른 서버 인스턴스가 발급한 직전 연결은 이 서버의 점유와 상관없다.
#[test]
fn a_resume_claim_from_another_server_run_is_ignored() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attached(yielding());
    let second = scene.attached(resuming(first.id, own_instance() ^ 1, false));
    assert_eq!(first.events(), yielded_notice());
    let third = scene.attached(resuming(first.id, own_instance() ^ 1, false));
    assert_eq!(second.events(), yielded_notice());
    assert_eq!(scene.holder(), Some(third.id));
}

/// 자기 직전 연결의 정리가 늦으면 양보를 밝힌 점유라도 이어받지 않고 지금처럼 번호와 함께 거절한다.
#[test]
fn a_late_cleanup_of_the_own_link_is_reported_not_taken_over() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attached(yielding());
    for explicit in [false, true] {
        let again = scene.attach(resuming(first.id, own_instance(), explicit));
        assert_eq!(
            again.events()[0],
            refused("already_attached", Some(first.id))
        );
    }
    assert_eq!(scene.holder(), Some(first.id));
    assert!(first.events().is_empty());
}

/// 점유를 얻을 수 없는 요청은 양보를 밝힌 점유도 풀지 않는다.
#[test]
fn an_invalid_request_does_not_release_a_yielding_holder() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attached(yielding());
    let missing = scene.request(987_654, AttachOptions::default());
    assert_eq!(missing.events()[0], refused("workspace_not_found", None));
    assert_eq!(scene.holder(), Some(first.id));
    assert!(first.events().is_empty());
}

/// 다른 서버 인스턴스에서 고른 대상이면 양보 점유자를 끊기 전에 거절한다. 이 서버를 기대하는 요청은 이어받는다.
#[test]
fn a_request_for_another_server_does_not_release_a_yielding_holder() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attached(yielding());
    let expecting = |instance| AttachOptions {
        expect_instance: Some(instance),
        ..AttachOptions::default()
    };
    let astray = scene.attach(expecting(own_instance() ^ 1));
    assert_eq!(astray.events()[0], refused("target_changed", None));
    assert_eq!(scene.holder(), Some(first.id));
    assert!(first.events().is_empty());

    let second = scene.attached(expecting(own_instance()));
    assert_eq!(first.events(), yielded_notice());
    assert_eq!(scene.holder(), Some(second.id));
}

/// 저장 행을 다시 붙이는 요청도 같다. 직전 연결을 어느 서버의 것으로 밝혔든, 명시적이든 자동이든 다른 서버를
/// 기대하면 양보 점유자를 끊기 전에 거절한다.
#[test]
fn a_row_reconnect_for_another_server_does_not_release_a_yielding_holder() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let previous = scene.attached(yielding());
    scene.lose(previous.id);
    let holder = scene.attached(yielding());
    let elsewhere = own_instance() ^ 1;
    let row_request = |instance, explicit, expected| AttachOptions {
        expect_instance: Some(expected),
        ..resuming(previous.id, instance, explicit)
    };
    for instance in [elsewhere, own_instance()] {
        for explicit in [true, false] {
            let astray = scene.attach(row_request(instance, explicit, elsewhere));
            assert_eq!(astray.events()[0], refused("target_changed", None));
            assert_eq!(scene.holder(), Some(holder.id));
            assert!(holder.events().is_empty(), "the holder is untouched");
        }
    }

    let chosen = scene.attached(row_request(own_instance(), true, own_instance()));
    assert_eq!(holder.events(), yielded_notice());
    assert_eq!(scene.holder(), Some(chosen.id));
}

/// 준비 중인 점유자도 양보한다. 그쪽의 첫 Control은 강제 끊김 거절이고, 남은 준비는 새 점유를 건드리지 않는다.
#[test]
fn a_holder_still_preparing_yields_and_its_wait_leaves_the_new_holder_alone() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let first = scene.attach(yielding());
    let second = scene.attach(AttachOptions::default());
    assert_eq!(scene.pending.len(), 2);
    scene.poll();
    assert!(scene.pending.is_empty());
    assert_eq!(
        first.events(),
        [refused("force_detached", None), json!("Detach")]
    );
    assert_eq!(second.events()[0]["event"], "attached_workspace");
    assert_eq!(scene.holder(), Some(second.id));
}

/// 허용 설정은 새 점유의 처음 값이다. 켜고 끄는 일은 이미 있는 점유를 바꾸지 않는다.
#[test]
fn the_local_layout_setting_applies_to_the_next_occupancy() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut scene = Scene::new();
    let blocked = |scene: &Scene| {
        scene
            .session
            .live
            .occupancy
            .blocks_structure(scene.workspace)
    };
    let allow = |scene: &mut Scene, on: bool| {
        scene
            .session
            .runtime
            .settings
            .remote_attach
            .allow_local_layout = on;
    };
    scene.attached(yielding());
    assert!(blocked(&scene), "off by default");
    allow(&mut scene, true);
    assert!(blocked(&scene), "a live occupancy keeps its state");
    scene.attached(yielding());
    assert!(!blocked(&scene));
    allow(&mut scene, false);
    assert!(!blocked(&scene));
    scene.attached(yielding());
    assert!(blocked(&scene));
}
