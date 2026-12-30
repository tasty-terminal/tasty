use super::*;
use crate::runtime::engine::engine_session::EngineSession;
use crate::runtime::workflow_query::{ReadError, fixtures};
use serde_json::json;
use tasty_agent::TaskState;
use tasty_ipc::graph_hop::Gap;
use tasty_machines::Machine;
use tasty_network_nodes::{
    ConfigRecord, ConfigureResponse, LinkReport, LinkResult, NodeInfo, Outcome, ROLE_HUB,
    ROLE_LEAF, ROLE_MASTER,
};
use tasty_remote_profiles::RemoteProfile;
use tasty_task_runtime::run_card::PlacedOn;
use tasty_tutorial::{
    ActiveTutorial, AttachProfile, Judgement, MarkerTarget, PRACTICE_RUN_NAME, PracticeContext,
    RemoteAnswer, Step, Topic, Track,
};
use tasty_workflow::SlotState;

const fn step(id: &'static str, requirement: Requirement) -> Step {
    Step {
        id,
        target: MarkerTarget::Summary,
        title_key: "",
        body_key: "",
        requirement,
        action: None,
        card: tasty_tutorial::Card::Callout,
    }
}

static TOPICS: [Topic; 1] = [Topic {
    track: Track::InDepth,
    id: "network-reading",
    revision: 1,
    title_key: "",
    desc_key: "",
    steps: &[
        step("read", Requirement::Read),
        step("find", Requirement::FindMaster),
        step("confirm", Requirement::ConfirmMaster),
        step("prepare", Requirement::Prepare),
        step("profile", Requirement::AttachProfile),
        step("machine", Requirement::RegisteredMachine),
        step("role", Requirement::MasterRole),
        step("configure", Requirement::ConfiguredNetwork),
        step("runner", Requirement::RunnerOn),
        step("submit", Requirement::NewRun),
        step("result", Requirement::RunSucceeded),
    ],
    branches: &[],
}];

const PRACTICE_WORKSPACE: u32 = 7;

struct Bench {
    ctx: egui::Context,
    reader: NetworkReader,
    tutorial: TutorialRuntime,
    engine: EngineSession,
    /// 간격 판정에 넘기는 지금. 시험이 옮길 때만 흐른다.
    now: Instant,
}

impl Bench {
    fn new(role: tasty_settings::NetworkRole) -> Self {
        crate::i18n::init("en");
        let (_, mut engine) = crate::state::tests::test_state();
        engine.runtime.settings.network.role = role;
        let mut tutorial = TutorialRuntime::with_topics(&TOPICS);
        tutorial.request_start(0);
        tutorial.start_pending();
        Self {
            ctx: egui::Context::default(),
            reader: NetworkReader::default(),
            tutorial,
            engine,
            now: Instant::now(),
        }
    }

    fn master() -> Self {
        Self::new(tasty_settings::NetworkRole::Master)
    }

    fn enter(&mut self, requirement: Requirement) {
        let step = TOPICS[0]
            .steps
            .iter()
            .position(|step| step.requirement == requirement)
            .expect("a step with the requirement");
        self.tutorial.active = Some(ActiveTutorial { topic: 0, step });
    }

    fn poll_with(&mut self, show: impl FnOnce() -> Option<Result<Value, Refusal>>) {
        self.reader.poll_at(
            self.now,
            &self.ctx,
            &mut self.tutorial,
            &self.engine.read(),
            show,
        );
    }

    /// 그래프를 읽지 않아야 하는 폴링.
    fn poll(&mut self) {
        self.poll_with(|| panic!("the graph is not needed here"));
    }

    fn wait_out_the_interval(&mut self) {
        self.now += REREAD;
    }

    fn requested_locally(&self) -> Option<crate::runtime::workflow_query::PendingRead> {
        self.engine
            .runtime
            .workflow_reads
            .take(self.engine.journal_binding.as_ref())
    }

    /// 이 호스트에 낸 조회 하나에 답하고 받는다.
    fn answer(&mut self, result: Result<HostWorkflows, ReadError>) {
        self.answer_on(|| None, result);
    }

    /// [`Self::answer`]와 같되, 답을 받을 때 이 컴퓨터의 그래프를 `show`로 읽는다.
    fn answer_on(
        &mut self,
        show: impl FnOnce() -> Option<Result<Value, Refusal>>,
        result: Result<HostWorkflows, ReadError>,
    ) {
        self.poll();
        self.requested_locally()
            .expect("a local read")
            .complete(result);
        self.poll_with(show);
    }

    /// 원격 마스터를 확인하고 그 위에 연습 공간을 만든 상태로 만든다.
    fn practise_on_a_remote_master(&mut self) {
        self.enter(Requirement::ConfirmMaster);
        self.tutorial.observe_network(NetworkObservation {
            profiles: Reading::Ready(vec![AttachProfile {
                name: "desk".into(),
                ..AttachProfile::default()
            }]),
            ..Default::default()
        });
        self.tutorial.choose_profile("desk");
        let ticket = self.tutorial.begin_check().expect("a usable profile");
        assert!(self.tutorial.finish_check(
            &ticket,
            Ok(RemoteAnswer {
                role: Some(NetworkRole::Master),
                device: Some("master-id".into()),
                connected: vec!["rack".into()],
            })
        ));
        self.practise();
    }

    fn practise(&mut self) {
        self.tutorial.practice = Some(PracticeContext {
            workspace: PRACTICE_WORKSPACE,
            pane: 1,
            tab: 1,
        });
    }
}

fn refused(reason: &'static str) -> Option<Result<Value, Refusal>> {
    Some(Err(Refusal {
        reason,
        message: format!("{reason} message"),
    }))
}

fn info(id: &str, role: &str) -> NodeInfo {
    NodeInfo {
        device_id: id.into(),
        role: role.into(),
        version: None,
        labels: None,
        stop: None,
    }
}

fn link(machine: &str, id: &str, links: Vec<LinkReport>) -> LinkReport {
    // 허브가 아닌 노드의 아래는 연결된 것으로 세지 않는다.
    let role = if links.is_empty() {
        ROLE_LEAF
    } else {
        ROLE_HUB
    };
    LinkReport {
        machine: machine.into(),
        result: LinkResult::Reached,
        to: Some(id.into()),
        detail: None,
        response: Some(ConfigureResponse {
            node: info(id, role),
            too_large: false,
            links_unread: false,
            links,
        }),
    }
}

/// `network.show`의 답과 같은 모양의 그래프.
fn graph(links: &[LinkReport]) -> Option<Result<Value, Refusal>> {
    let record = ConfigRecord {
        config_id: "c".into(),
        configured_at_ms: 1,
        max_depth: 5,
        exclude: Vec::new(),
        timeout_ms: 1,
        max_response_bytes: 1,
        outcome: Outcome::Completed,
    };
    let mut shown = json!(tasty_network_nodes::merge(
        record,
        &info("m", ROLE_MASTER),
        links,
        1
    ));
    shown["config"] = Value::Null;
    shown["poll"] = json!({});
    Some(Ok(shown))
}

/// task 자리 하나로 된, 실습 이름의 실행.
fn practice_run(id: &str, state: SlotState, placed_on: Option<&str>) -> HostWorkflows {
    let task = format!("{id}-task");
    let slot = tasty_workflow_runtime::view::SlotView {
        task_run: Some(task.clone()),
        ..fixtures::slot_in("only", state)
    };
    let mut run = fixtures::run(id, vec![("job", vec![slot])]);
    run.name = Some(PRACTICE_RUN_NAME.into());
    let mut card = fixtures::card(&task, TaskState::Running);
    card.placed_on = placed_on.map(|machine| PlacedOn {
        machine: machine.into(),
        device_id: "id".into(),
    });
    fixtures::host(vec![run], vec![card])
}

fn on_machine(name: &str) -> Reading<Option<String>> {
    Reading::Ready(Some(name.to_owned()))
}

#[test]
fn a_computer_that_is_not_a_master_is_judged_without_its_graph() {
    let mut bench = Bench::new(tasty_settings::NetworkRole::Leaf);
    bench.enter(Requirement::FindMaster);
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));
    bench.enter(Requirement::ConfiguredNetwork);
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));
    bench.enter(Requirement::MasterRole);
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));

    bench.engine.runtime.settings.network.role = tasty_settings::NetworkRole::Master;
    bench.wait_out_the_interval();
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));
}

#[test]
fn a_master_is_configured_once_another_node_is_connected() {
    let mut bench = Bench::master();
    bench.enter(Requirement::ConfiguredNetwork);
    for loading in [None, refused("state_loading"), refused("not_master")] {
        bench.poll_with(|| loading);
        assert_eq!(bench.tutorial.judgement(), Some(Judgement::Loading));
        bench.wait_out_the_interval();
    }

    bench.poll_with(|| graph(&[]));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));
    assert_eq!(bench.tutorial.network().connected, Reading::Ready(vec![]));

    // 허브 아래의 노드는 허브가 붙인 이름이고, 닿지 않은 머신은 들지 않는다.
    let unreachable = LinkReport {
        machine: "off".into(),
        result: LinkResult::Unreachable,
        to: Some("o".into()),
        detail: None,
        response: None,
    };
    let links = [
        link("desk", "a", vec![link("rack", "b", Vec::new())]),
        unreachable,
    ];
    bench.wait_out_the_interval();
    bench.poll_with(|| graph(&links));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));
    let mut names = bench.tutorial.connected_nodes().to_vec();
    names.sort();
    assert_eq!(names, ["desk", "rack"]);

    bench.wait_out_the_interval();
    bench.poll_with(|| refused("graph_unreadable"));
    assert_eq!(
        bench.tutorial.judgement(),
        Some(Judgement::Unavailable("graph_unreadable message".into()))
    );
}

#[test]
fn a_step_reads_again_only_after_the_interval() {
    let mut bench = Bench::master();
    bench.enter(Requirement::ConfiguredNetwork);
    bench.poll_with(|| graph(&[]));
    bench.now += REREAD - Duration::from_millis(1);
    bench.poll();
    bench.now += Duration::from_millis(1);
    bench.poll_with(|| graph(&[link("desk", "a", Vec::new())]));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));

    bench.enter(Requirement::RunnerOn);
    bench.answer(Ok(HostWorkflows::default()));
    bench.now += REREAD - Duration::from_millis(1);
    bench.poll();
    assert!(bench.requested_locally().is_none());
    // 다음 단계는 간격을 기다리지 않는다.
    bench.enter(Requirement::NewRun);
    bench.poll();
    assert!(bench.requested_locally().is_some());
}

#[test]
fn unusable_profiles_and_this_machine_do_not_count() {
    let _home = tasty_test_support::IsolatedHome::new();
    let mut bench = Bench::master();
    bench.enter(Requirement::AttachProfile);
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));
    bench.enter(Requirement::RegisteredMachine);
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));

    let attach = |name: &str, ssh: &str| {
        RemoteProfile::new(name, "tasty-attach").with_field("ssh_ref", ssh.to_owned())
    };
    RemoteProfiles {
        version: 1,
        profiles: vec![
            attach("zeta", "box"),
            attach("dangling", "gone"),
            RemoteProfile::new("box", "ssh").with_field("host", "box.example".to_owned()),
            RemoteProfile::new("off", "ssh").with_field("detect_failed", "true"),
            attach("disabled", "off"),
            attach("alpha", "box"),
        ],
    }
    .save()
    .unwrap();
    let mut machines = Machines::default();
    machines.add_this_machine().unwrap();
    let path = Machines::path().unwrap();
    machines.save_to(&path).unwrap();
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));
    machines
        .add(
            "desk",
            Machine {
                profile: "zeta".into(),
                this_machine: false,
            },
        )
        .unwrap();
    machines.save_to(&path).unwrap();
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));
    assert_eq!(
        bench.tutorial.network().machines,
        Reading::Ready(vec!["desk".into()])
    );
    for requirement in [Requirement::AttachProfile, Requirement::ConfirmMaster] {
        bench.enter(requirement);
        bench.poll();
        let Reading::Ready(profiles) = &bench.tutorial.network().profiles else {
            panic!("the profiles are read");
        };
        let shown: Vec<_> = profiles
            .iter()
            .map(|p| (p.name.as_str(), p.target.as_str(), p.inactive))
            .collect();
        assert_eq!(
            shown,
            [
                ("zeta", "→ box", false),
                ("dangling", "→ gone", true),
                ("disabled", "→ off", true),
                ("alpha", "→ box", false),
            ]
        );
    }

    std::fs::write(&path, "not json").unwrap();
    bench.enter(Requirement::RegisteredMachine);
    bench.poll();
    assert!(matches!(
        bench.tutorial.judgement(),
        Some(Judgement::Unavailable(_))
    ));
}

#[test]
fn a_local_practice_reads_the_runner_and_the_runs_of_this_host() {
    let mut bench = Bench::master();
    bench.practise();
    bench.enter(Requirement::RunnerOn);
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Loading));
    let blocked = tasty_workflow_runtime::view::SlotView {
        blocked: true,
        ..fixtures::slot("blocked", None)
    };
    let mut finished = fixtures::run("old", vec![("job", vec![fixtures::slot("late", None)])]);
    finished.state = tasty_workflow::RunState::Finished;
    let waiting = fixtures::host(
        vec![
            fixtures::run(
                "queued",
                vec![(
                    "job",
                    vec![
                        fixtures::slot("ready", Some("r")),
                        fixtures::slot("next", None),
                        blocked,
                    ],
                )],
            ),
            finished,
        ],
        vec![fixtures::card("r", TaskState::Ready)],
    );
    bench
        .requested_locally()
        .expect("a local read")
        .complete(Ok(waiting));
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));
    assert_eq!(
        bench.tutorial.network().runner,
        Reading::Ready(RunnerObservation {
            on: false,
            waiting: 2
        })
    );
    bench.wait_out_the_interval();
    bench.answer(Ok(HostWorkflows {
        runner: (true, false),
        ..Default::default()
    }));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));

    // 처음 읽은 목록에 있던 실행은 새 실행이 아니다.
    bench.enter(Requirement::NewRun);
    bench.answer(Ok(practice_run("old", SlotState::Succeeded, None)));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Waiting));
    bench.wait_out_the_interval();
    bench.answer(Ok(practice_run("new", SlotState::Requested, Some("desk"))));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));

    bench.enter(Requirement::RunSucceeded);
    for (state, judged) in [
        (SlotState::Requested, Judgement::Waiting),
        (SlotState::Unknown, Judgement::Waiting),
        (SlotState::Failed, Judgement::RunFailed),
        (SlotState::Cancelled, Judgement::RunFailed),
        (SlotState::Succeeded, Judgement::Met),
    ] {
        bench.answer_on(|| graph(&[]), Ok(practice_run("new", state, Some("desk"))));
        assert_eq!(bench.tutorial.judgement(), Some(judged), "{state:?}");
        bench.wait_out_the_interval();
    }
    let run = bench.tutorial.practice_run().expect("the new run");
    assert_eq!(run.placed_on, on_machine("desk"));

    // 일시적인 실패는 마지막으로 읽은 값을 남긴다.
    bench.answer(Err("busy".into()));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));
}

/// 러너 단계에서 읽은 실행이 기준이 되어, 다음 단계의 첫 응답이 늦어도 그사이에 낸 실행은 새 실행이다.
#[test]
fn the_runs_seen_at_the_runner_step_are_the_baseline() {
    let mut bench = Bench::master();
    bench.practise();
    bench.enter(Requirement::ConfiguredNetwork);
    bench.poll_with(|| graph(&[link("desk", "a", Vec::new())]));
    assert!(!bench.tutorial.advance());
    let on = |host: HostWorkflows| HostWorkflows {
        runner: (true, false),
        ..host
    };
    bench.answer(Ok(on(practice_run("old", SlotState::Succeeded, None))));
    assert!(!bench.tutorial.advance());
    assert_eq!(bench.tutorial.requirement(), Some(Requirement::NewRun));
    bench.answer(Ok(on(practice_run("mine", SlotState::Requested, None))));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));
}

/// 마스터 자신의 ID를 모르는 동안에는 맡은 컴퓨터를 단정하지 않고, 읽지 못한 까닭을 보인다.
#[test]
fn a_finished_run_waits_until_the_master_is_known() {
    let mut bench = Bench::master();
    bench.practise();
    bench.enter(Requirement::NewRun);
    bench.answer(Ok(HostWorkflows::default()));
    bench.enter(Requirement::RunSucceeded);
    for (shown, judged) in [
        (None, Judgement::Loading),
        (refused("state_loading"), Judgement::Loading),
        (
            refused("graph_unreadable"),
            Judgement::Unavailable("graph_unreadable message".into()),
        ),
        (graph(&[]), Judgement::Met),
    ] {
        bench.wait_out_the_interval();
        bench.poll();
        let run = practice_run("new", SlotState::Succeeded, Some("this-machine"));
        bench
            .requested_locally()
            .expect("a local read")
            .complete(Ok(run));
        bench.poll_with(|| shown);
        assert_eq!(bench.tutorial.judgement(), Some(judged));
    }
}

/// 읽지 못한 프로필 파일은 프로필이 없는 것과 다르다. 까닭에는 파일의 내용이 들지 않는다.
#[test]
fn an_unreadable_profile_file_is_not_an_empty_list() {
    let _home = tasty_test_support::IsolatedHome::new();
    let mut bench = Bench::master();
    let path = RemoteProfiles::path().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for broken in [&b"password = secret-text"[..], &b"\xff\xfe"[..]] {
        std::fs::write(&path, broken).unwrap();
        bench.enter(Requirement::Read);
        bench.poll();
        bench.enter(Requirement::AttachProfile);
        bench.poll();
        let Some(Judgement::Unavailable(reason)) = bench.tutorial.judgement() else {
            panic!("{:?}", bench.tutorial.judgement());
        };
        assert!(
            !reason.is_empty() && !reason.contains("secret-text"),
            "{reason}"
        );
    }
    std::fs::remove_file(&path).unwrap();
    bench.enter(Requirement::ConfirmMaster);
    bench.poll();
    assert_eq!(bench.tutorial.network().profiles, Reading::Ready(vec![]));
}

#[test]
fn the_state_of_a_run_follows_its_slots() {
    for (state, expected) in [
        (SlotState::Pending, RunState::Waiting),
        (SlotState::Requesting, RunState::Waiting),
        (SlotState::Requested, RunState::Running),
        (SlotState::Unknown, RunState::Unknown),
        (SlotState::Succeeded, RunState::Succeeded),
        (SlotState::Failed, RunState::Failed),
        (SlotState::Cancelled, RunState::Cancelled),
        (SlotState::Skipped, RunState::Cancelled),
    ] {
        let host = practice_run("r", state, None);
        let seen = runs(&host, &Reading::Loading);
        assert_eq!(seen[0].state, expected, "{state:?}");
        assert_eq!(seen[0].placed_on, Reading::Ready(None));
    }
}

/// 마스터가 스스로 맡은 실행은 머신 목록의 이름이 있어도 다른 컴퓨터가 맡은 것으로 보이지 않는다.
#[test]
fn a_run_on_the_master_itself_names_no_computer() {
    let host = practice_run("r", SlotState::Succeeded, Some("this-machine"));
    let own = runs(&host, &Reading::Ready("id".into()));
    assert_eq!(own[0].placed_on, Reading::Ready(None));
    let other = runs(&host, &Reading::Ready("another".into()));
    assert_eq!(other[0].placed_on, on_machine("this-machine"));
}

/// 이 컴퓨터가 마스터면 자기 기기 ID를 저장된 그래프에서 읽는다.
#[test]
fn a_local_master_knows_the_run_it_kept_for_itself() {
    for (master, placed_on) in [
        ("id", Reading::Ready(None)),
        ("another", on_machine("this-machine")),
    ] {
        let mut bench = Bench::master();
        bench.practise();
        bench.enter(Requirement::RunSucceeded);
        bench.poll();
        bench
            .requested_locally()
            .expect("a local read")
            .complete(Ok(practice_run(
                "r",
                SlotState::Succeeded,
                Some("this-machine"),
            )));
        bench.poll_with(|| {
            Some(Ok(json!({"nodes": [
                {"device_id": master, "depth": 0, "state": "connected", "labels": [], "names": []}
            ]})))
        });
        let Reading::Ready(seen) = &bench.tutorial.network().runs else {
            panic!("the local runs")
        };
        assert_eq!(seen[0].placed_on, placed_on, "{master}");
    }
}

#[test]
fn a_failed_first_read_is_unavailable() {
    let mut bench = Bench::master();
    bench.enter(Requirement::RunnerOn);
    bench.answer(Err("no memory".into()));
    assert_eq!(
        bench.tutorial.judgement(),
        Some(Judgement::Unavailable("no memory".into()))
    );
}

#[test]
fn a_remote_practice_reads_the_host_of_its_mirror() {
    let mut bench = Bench::new(tasty_settings::NetworkRole::Leaf);
    bench.practise_on_a_remote_master();
    bench.enter(Requirement::RunnerOn);
    bench.poll();
    assert!(
        bench.requested_locally().is_none(),
        "this host is not asked"
    );
    // 이 시험에는 연결이 없으므로 조회는 끊김으로 끝난다.
    let reason = read_error_text(&ReadError::Remote(Gap::Disconnected));
    assert_eq!(
        bench.tutorial.judgement(),
        Some(Judgement::Unavailable(reason))
    );

    let host = HostRef::Mirror(PRACTICE_WORKSPACE);
    let mut seen = NetworkObservation::default();
    let remote = HostWorkflows {
        runner: (true, false),
        ..practice_run("far", SlotState::Succeeded, Some("rack"))
    };
    let elsewhere = Reading::Ready("another".to_owned());
    let both = || {
        Ok(vec![
            (HostRef::Local, HostWorkflows::default()),
            (host, remote.clone()),
        ])
    };
    receive(&mut seen, Requirement::RunnerOn, host, both(), &elsewhere);
    assert_eq!(
        seen.runner,
        Reading::Ready(RunnerObservation {
            on: true,
            waiting: 0
        })
    );
    receive(
        &mut seen,
        Requirement::RunSucceeded,
        host,
        both(),
        &elsewhere,
    );
    let Reading::Ready(far) = &seen.runs else {
        panic!("the remote runs")
    };
    assert_eq!(far[0].id, "far");
    assert_eq!(far[0].placed_on, on_machine("rack"));

    // 원격 마스터가 스스로 맡은 실행은 이름이 있어도 다른 컴퓨터로 보이지 않는다.
    let mut own = seen.clone();
    receive(
        &mut own,
        Requirement::RunSucceeded,
        host,
        both(),
        &Reading::Ready("id".into()),
    );
    let Reading::Ready(own) = &own.runs else {
        panic!("the remote runs")
    };
    assert_eq!(own[0].placed_on, Reading::Ready(None));

    // 끊김과 자리 상한은 읽은 값을 지우고, 시간 초과는 남긴다.
    let kept = seen.runs.clone();
    let lost = |gap| Err(ReadError::Remote(gap));
    receive(
        &mut seen,
        Requirement::RunSucceeded,
        host,
        lost(Gap::Timeout),
        &elsewhere,
    );
    assert_eq!(seen.runs, kept);
    receive(
        &mut seen,
        Requirement::RunSucceeded,
        host,
        lost(Gap::Limit),
        &elsewhere,
    );
    assert_eq!(
        seen.runs,
        Reading::Unavailable(read_error_text(&ReadError::Remote(Gap::Limit)))
    );
}

#[test]
fn values_of_another_host_or_visit_are_not_reused() {
    let mut bench = Bench::master();
    bench.enter(Requirement::RunnerOn);
    bench.answer(Ok(HostWorkflows {
        runner: (true, false),
        ..Default::default()
    }));
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Met));
    bench.enter(Requirement::Read);
    bench.poll();
    bench.enter(Requirement::RunnerOn);
    bench.poll();
    assert_eq!(bench.tutorial.judgement(), Some(Judgement::Loading));
}

/// 상태를 읽지 않는 단계와 닫힌 튜토리얼에서는 읽지도, 다시 그리기를 예약하지도 않는다.
#[test]
fn nothing_is_read_or_scheduled_when_no_step_needs_it() {
    let mut bench = Bench::master();
    let repaint_delay = |bench: &mut Bench| {
        let ctx = bench.ctx.clone();
        let mut delay = Duration::ZERO;
        // 새 context는 처음 몇 프레임을 스스로 예약한다.
        for _ in 0..4 {
            let mut output = ctx.run_pass(egui::RawInput::default(), |_| bench.poll());
            output.textures_delta.clear();
            delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        delay
    };
    for requirement in [Some(Requirement::Read), Some(Requirement::Prepare), None] {
        match requirement {
            Some(requirement) => bench.enter(requirement),
            None => bench.tutorial.interrupt(),
        }
        assert_eq!(repaint_delay(&mut bench), Duration::MAX, "{requirement:?}");
        assert!(bench.reader.step.is_none());
        assert!(bench.requested_locally().is_none());
        assert_eq!(*bench.tutorial.network(), NetworkObservation::default());
    }

    bench.tutorial.request_start(0);
    bench.tutorial.start_pending();
    bench.enter(Requirement::MasterRole);
    let delay = repaint_delay(&mut bench);
    assert!(delay > Duration::ZERO && delay <= REREAD, "{delay:?}");
    bench.enter(Requirement::RunnerOn);
    bench.poll();
    let request = bench.requested_locally().expect("a local read");
    bench.tutorial.interrupt();
    bench.poll();
    assert!(!request.is_live(), "the abandoned read is cancelled");
}
