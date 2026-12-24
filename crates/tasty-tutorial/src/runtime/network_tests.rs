use super::*;
use crate::{
    AttachProfile, Branch, CheckFailure, ChoiceMove, Judgement, MarkerTarget, MasterState,
    NetworkRole, PRACTICE_RUN_NAME, Reading, RemoteAnswer, RunObservation, RunState,
    RunnerObservation, Step, Track,
};

const fn step(id: &'static str, requirement: Requirement) -> Step {
    Step {
        id,
        target: MarkerTarget::Summary,
        title_key: "",
        body_key: "",
        requirement,
        action: None,
        card: crate::Card::Callout,
    }
}

const fn branch(id: &'static str, start: usize, resume: BranchResume) -> Branch {
    Branch {
        id,
        title_key: "",
        desc_key: "",
        start,
        resume,
    }
}

const READY: usize = 1;
const SETUP: usize = 9;
const SINGLE: usize = 19;

static TOPICS: [Topic; 1] = [Topic {
    track: Track::InDepth,
    id: "branched",
    revision: 1,
    title_key: "",
    desc_key: "",
    steps: &[
        step("choose", Requirement::ChooseBranch),
        step("ready_find", Requirement::FindMaster),
        step("ready_confirm", Requirement::ConfirmMaster),
        step("ready_prepare", Requirement::Prepare),
        step("ready_center", Requirement::Read),
        step("ready_runner", Requirement::RunnerOn),
        step("ready_submit", Requirement::NewRun),
        step("ready_result", Requirement::RunSucceeded),
        step("ready_done", Requirement::Read),
        step("setup_intro", Requirement::Read),
        step("setup_prepare", Requirement::Prepare),
        step("setup_profile", Requirement::AttachProfile),
        step("setup_machine", Requirement::RegisteredMachine),
        step("setup_role", Requirement::MasterRole),
        step("setup_configure", Requirement::ConfiguredNetwork),
        step("setup_runner", Requirement::RunnerOn),
        step("setup_submit", Requirement::NewRun),
        step("setup_result", Requirement::RunSucceeded),
        step("setup_done", Requirement::Read),
        step("single_center", Requirement::Read),
        step("single_configure", Requirement::Read),
        step("single_submit", Requirement::Read),
        step("single_result", Requirement::Read),
    ],
    branches: &[
        branch("ready", READY, BranchResume::FirstStep),
        branch("setup", SETUP, BranchResume::FirstStep),
        branch("single", SINGLE, BranchResume::SameStep),
    ],
}];

const PRACTICE: PracticeContext = PracticeContext {
    workspace: 1,
    pane: 2,
    tab: 3,
};

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn run(id: &str, state: RunState) -> RunObservation {
    RunObservation {
        id: id.into(),
        name: PRACTICE_RUN_NAME.into(),
        state,
        placed_on: Reading::Ready(Some("desk".into())),
    }
}

fn profile(name: &str, inactive: bool) -> AttachProfile {
    AttachProfile {
        name: name.into(),
        inactive,
        ..AttachProfile::default()
    }
}

/// 구성을 마친 마스터.
fn configured() -> NetworkObservation {
    NetworkObservation {
        role: NetworkRole::Master,
        connected: Reading::Ready(names(&["desk"])),
        profiles: Reading::Ready(vec![
            profile("one", false),
            profile("off", true),
            profile("two", false),
        ]),
        machines: Reading::Ready(names(&["desk"])),
        runner: Reading::Ready(RunnerObservation {
            on: true,
            waiting: 0,
        }),
        runs: Reading::Ready(Vec::new()),
    }
}

fn leaf() -> NetworkObservation {
    NetworkObservation {
        role: NetworkRole::Leaf,
        ..configured()
    }
}

fn started() -> TutorialRuntime {
    let mut runtime = TutorialRuntime::with_topics(&TOPICS);
    runtime.request_start(0);
    runtime.start_pending();
    runtime
}

/// 갈래를 골라 그 첫 단계에 들어간다.
fn entered(branch: usize, network: NetworkObservation) -> TutorialRuntime {
    let mut runtime = started();
    runtime.observe_network(network);
    runtime.choose_branch(branch);
    assert!(!runtime.advance());
    runtime
}

fn at(runtime: &TutorialRuntime) -> &'static str {
    TOPICS[0].steps[runtime.active.expect("active").step].id
}

fn prepare(runtime: &mut TutorialRuntime) {
    assert!(!runtime.ready());
    runtime.begin_preparation();
    runtime.prepared(PRACTICE);
}

fn observe_runs(runtime: &mut TutorialRuntime, runs: Vec<RunObservation>) {
    let network = NetworkObservation {
        runs: Reading::Ready(runs),
        ..runtime.network().clone()
    };
    runtime.observe_network(network);
}

fn answer(role: Option<NetworkRole>, connected: &[&str]) -> Result<RemoteAnswer, CheckFailure> {
    Ok(RemoteAnswer {
        role,
        device: Some("master-id".into()),
        connected: names(connected),
    })
}

/// 모든 주제의 갈래가 고르는 단계 뒤에서 시작해 순서대로 비지 않은 구간을 차지한다.
#[test]
fn branches_follow_the_choice_step_in_order() {
    for topic in all_topics().iter().chain(&TOPICS) {
        let choice = topic
            .steps
            .iter()
            .position(|step| step.requirement == Requirement::ChooseBranch);
        assert_eq!(choice, (!topic.branches.is_empty()).then_some(0));
        let starts: Vec<usize> = topic.branches.iter().map(|branch| branch.start).collect();
        assert!(starts.first().is_none_or(|start| *start == 1));
        assert!(starts.is_sorted_by(|a, b| a < b));
        assert!(starts.last().is_none_or(|start| *start < topic.steps.len()));
    }
}

#[test]
fn the_choice_waits_for_a_selection_and_moves_with_the_keys() {
    let mut runtime = started();
    assert_eq!(
        runtime.position(),
        Some(StepPosition {
            number: 1,
            total: 1,
            first: true,
            last: false
        })
    );
    assert!(!runtime.advance());
    assert_eq!(at(&runtime), "choose");

    assert!(runtime.move_choice(ChoiceMove::Down));
    assert_eq!(runtime.selected_branch(), Some(0));
    runtime.move_choice(ChoiceMove::Up);
    assert_eq!(runtime.selected_branch(), Some(0));
    for _ in 0..5 {
        runtime.move_choice(ChoiceMove::Down);
    }
    assert_eq!(runtime.selected_branch(), Some(2));
    runtime.advance();
    assert_eq!(at(&runtime), "single_center");
    assert!(!runtime.move_choice(ChoiceMove::Down));
}

#[test]
fn every_branch_counts_its_own_steps_and_returns_to_the_choice() {
    for (branch, total) in [(0, 8), (1, 10), (2, 4)] {
        let mut runtime = entered(branch, NetworkObservation::default());
        assert_eq!(
            runtime.position(),
            Some(StepPosition {
                number: 1,
                total,
                first: false,
                last: false
            })
        );
        runtime.back();
        assert_eq!(at(&runtime), "choose");
        assert_eq!(runtime.selected_branch(), Some(branch));
        assert_eq!(runtime.progress[0].resume, 0);
    }
}

#[test]
fn the_single_computer_branch_ends_without_entering_another() {
    let mut runtime = entered(2, NetworkObservation::default());
    for _ in 0..3 {
        assert!(!runtime.position().unwrap().last);
        assert!(!runtime.advance());
    }
    assert!(runtime.position().unwrap().last);
    assert_eq!(at(&runtime), "single_result");
    assert!(runtime.advance());
    assert!(runtime.progress[0].completed);
}

#[test]
fn a_local_master_finishes_the_ready_branch_without_a_profile() {
    let mut runtime = entered(0, configured());
    runtime.advance();
    assert_eq!(at(&runtime), "ready_prepare");
    assert_eq!(runtime.position().unwrap().number, 3);
    runtime.back();
    assert_eq!(at(&runtime), "ready_find");
    runtime.advance();
    prepare(&mut runtime);
    runtime.advance();
    assert_eq!(runtime.connected_nodes(), ["desk"]);
    runtime.advance();
    runtime.advance();
    assert_eq!(at(&runtime), "ready_submit");
    assert!(!runtime.ready());
    observe_runs(&mut runtime, vec![run("a", RunState::Running)]);
    runtime.advance();
    assert_eq!(runtime.judgement(), Some(Judgement::Waiting));
    observe_runs(&mut runtime, vec![run("a", RunState::Succeeded)]);
    assert_eq!(
        runtime.practice_run().unwrap().placed_on,
        Reading::Ready(Some("desk".into()))
    );
    runtime.advance();
    assert!(runtime.advance());
}

#[test]
fn the_setup_branch_passes_each_step_when_its_state_appears() {
    let mut now = NetworkObservation {
        role: NetworkRole::Leaf,
        connected: Reading::Loading,
        profiles: Reading::Ready(Vec::new()),
        machines: Reading::Ready(Vec::new()),
        runner: Reading::Ready(RunnerObservation {
            on: false,
            waiting: 2,
        }),
        runs: Reading::Ready(Vec::new()),
    };
    let done = configured();
    let mut runtime = entered(1, now.clone());
    runtime.advance();
    prepare(&mut runtime);
    runtime.advance();
    for id in [
        "setup_profile",
        "setup_machine",
        "setup_role",
        "setup_configure",
        "setup_runner",
    ] {
        assert_eq!(at(&runtime), id);
        assert!(!runtime.ready(), "{id}");
        match id {
            "setup_profile" => now.profiles = done.profiles.clone(),
            "setup_machine" => now.machines = done.machines.clone(),
            "setup_role" => now.role = NetworkRole::Master,
            "setup_configure" => now.connected = done.connected.clone(),
            _ => now.runner = done.runner.clone(),
        }
        runtime.observe_network(now.clone());
        assert_eq!(runtime.judgement(), Some(Judgement::Met), "{id}");
        runtime.advance();
    }
    observe_runs(&mut runtime, vec![run("a", RunState::Succeeded)]);
    runtime.advance();
    runtime.advance();
    assert!(runtime.advance());
}

#[test]
fn a_configured_master_needs_the_role_and_another_connected_node() {
    let network = |role, connected| NetworkObservation {
        role,
        connected,
        ..NetworkObservation::default()
    };
    let master = NetworkRole::Master;
    let desk = || Reading::Ready(names(&["desk"]));
    for (observed, state, judged) in [
        (
            network(NetworkRole::Leaf, Reading::Loading),
            Reading::Ready(MasterState::NotMaster),
            Judgement::Waiting,
        ),
        (
            network(NetworkRole::Hub, desk()),
            Reading::Ready(MasterState::NotMaster),
            Judgement::Waiting,
        ),
        (
            network(master, Reading::Ready(Vec::new())),
            Reading::Ready(MasterState::NoConnectedNode),
            Judgement::Waiting,
        ),
        (
            network(master, desk()),
            Reading::Ready(MasterState::Configured),
            Judgement::Met,
        ),
        (
            network(master, Reading::Loading),
            Reading::Loading,
            Judgement::Loading,
        ),
        (
            network(master, Reading::Unavailable("broken".into())),
            Reading::Unavailable("broken".into()),
            Judgement::Unavailable("broken".into()),
        ),
    ] {
        assert_eq!(observed.master_state(), state);
        assert_eq!(
            observed.judge(Requirement::ConfiguredNetwork, None),
            Some(judged)
        );
    }
}

#[test]
fn a_remote_master_is_confirmed_through_the_chosen_profile() {
    let mut runtime = entered(0, leaf());
    runtime.advance();
    assert_eq!(at(&runtime), "ready_confirm");
    assert!(runtime.begin_check().is_none(), "no profile is chosen");
    for name in ["gone", "off"] {
        runtime.choose_profile(name);
        assert_eq!(runtime.selected_profile(), None, "{name}");
    }
    runtime.move_choice(ChoiceMove::Down);
    runtime.move_choice(ChoiceMove::Down);
    assert_eq!(runtime.selected_profile(), Some("two"));

    for (result, failure) in [
        (answer(None, &[]), CheckFailure::OldVersion),
        (
            answer(Some(NetworkRole::Leaf), &["desk"]),
            CheckFailure::NotMaster,
        ),
        (
            answer(Some(NetworkRole::Master), &[]),
            CheckFailure::NoConnectedNode,
        ),
        (
            Err(CheckFailure::Unreachable("refused".into())),
            CheckFailure::Unreachable("refused".into()),
        ),
        (
            Err(CheckFailure::TimedOut { secs: 20 }),
            CheckFailure::TimedOut { secs: 20 },
        ),
    ] {
        let ticket = runtime.begin_check().unwrap();
        assert_eq!(runtime.check_state(), &CheckState::Running);
        assert!(runtime.finish_check(&ticket, result));
        assert_eq!(runtime.check_state(), &CheckState::Failed(failure));
        assert!(!runtime.ready());
        assert_eq!(runtime.remote_master(), None);
    }

    let ticket = runtime.begin_check().unwrap();
    runtime.finish_check(&ticket, answer(Some(NetworkRole::Master), &["far"]));
    assert_eq!(runtime.remote_master(), Some("two"));
    assert_eq!(runtime.connected_nodes(), ["far"]);
    runtime.advance();
    assert_eq!(at(&runtime), "ready_prepare");
}

#[test]
fn a_late_check_result_is_dropped_after_cancelling_or_leaving() {
    let leave: [fn(&mut TutorialRuntime); 3] = [
        TutorialRuntime::cancel_check,
        TutorialRuntime::back,
        TutorialRuntime::interrupt,
    ];
    for leave in leave {
        let mut runtime = entered(0, leaf());
        runtime.advance();
        runtime.choose_profile("one");
        let old = runtime.begin_check().unwrap();
        runtime.choose_profile("two");
        assert_eq!(runtime.selected_profile(), Some("one"), "locked");
        leave(&mut runtime);
        assert_eq!(runtime.check_state(), &CheckState::Idle);
        assert!(!runtime.finish_check(&old, answer(Some(NetworkRole::Master), &["far"])));
        assert_eq!(runtime.check_state(), &CheckState::Idle);
    }
}

#[test]
fn leaving_the_preparation_step_drops_its_late_result() {
    let mut runtime = entered(1, leaf());
    runtime.advance();
    let old = runtime.begin_preparation();
    runtime.back();
    assert!(!runtime.matches_preparation(&old));
    runtime.advance();
    assert!(!runtime.ready());
}

/// 연결된 컴퓨터가 없는 마스터와 읽지 못한 상태에서는 다른 마스터를 고르러 가지 않는다.
#[test]
fn a_master_without_nodes_stays_on_the_first_step() {
    for (connected, judged) in [
        (Reading::Ready(Vec::new()), Judgement::Waiting),
        (
            Reading::Unavailable("broken".into()),
            Judgement::Unavailable("broken".into()),
        ),
    ] {
        let mut runtime = entered(
            0,
            NetworkObservation {
                connected,
                ..configured()
            },
        );
        assert_eq!(runtime.judgement(), Some(judged));
        runtime.advance();
        assert_eq!(at(&runtime), "ready_find");
    }
}

/// 고를 수 없는 프로필만 있으면 접속 정보가 있는 것으로 보지 않고, 위아래 키도 받지 않는다.
#[test]
fn an_inactive_profile_is_not_a_connection() {
    let only_off = NetworkObservation {
        profiles: Reading::Ready(vec![profile("off", true)]),
        ..leaf()
    };
    assert_eq!(
        only_off.judge(Requirement::AttachProfile, None),
        Some(Judgement::Waiting)
    );
    let mut runtime = entered(0, only_off);
    runtime.advance();
    assert_eq!(at(&runtime), "ready_confirm");
    assert!(!runtime.has_choices());
    assert!(!runtime.move_choice(ChoiceMove::Down));
    runtime.observe_network(leaf());
    assert!(runtime.has_choices());
}

/// 다른 마스터를 고르면 앞 마스터에 만든 연습 공간으로 이어 가지 않는다.
#[test]
fn changing_the_master_asks_for_a_new_practice_space() {
    let mut runtime = entered(0, leaf());
    runtime.advance();
    runtime.choose_profile("one");
    let ticket = runtime.begin_check().unwrap();
    runtime.finish_check(&ticket, answer(Some(NetworkRole::Master), &["far"]));
    runtime.advance();
    prepare(&mut runtime);
    runtime.back();
    assert!(runtime.ready(), "the confirmed master is kept");

    runtime.choose_profile("two");
    assert!(!runtime.ready());
    assert_eq!(runtime.practice, None);
    let ticket = runtime.begin_check().unwrap();
    runtime.finish_check(&ticket, answer(Some(NetworkRole::Master), &["far"]));
    runtime.advance();
    prepare(&mut runtime);

    // 그 사이 이 컴퓨터가 구성된 마스터가 되면 여기서 진행한다.
    runtime.observe_network(configured());
    runtime.back();
    assert_eq!(at(&runtime), "ready_find");
    runtime.advance();
    assert_eq!(at(&runtime), "ready_prepare");
    assert_eq!(runtime.remote_master(), None);
    assert!(!runtime.ready());
}

#[test]
fn only_a_run_created_after_entering_the_step_counts() {
    let mut network = configured();
    network.runs = Reading::Ready(vec![run("old", RunState::Succeeded)]);
    let mut runtime = entered(0, network);
    runtime.advance();
    prepare(&mut runtime);
    for _ in 0..3 {
        runtime.advance();
    }
    assert_eq!(at(&runtime), "ready_submit");
    assert_eq!(runtime.judgement(), Some(Judgement::Waiting));
    let other = RunObservation {
        name: "other".into(),
        ..run("other", RunState::Succeeded)
    };
    let old = run("old", RunState::Succeeded);
    observe_runs(&mut runtime, vec![old.clone(), other.clone()]);
    assert!(!runtime.ready());

    let failed = run("first", RunState::Failed);
    observe_runs(
        &mut runtime,
        vec![old.clone(), other.clone(), failed.clone()],
    );
    runtime.advance();
    assert_eq!(runtime.judgement(), Some(Judgement::RunFailed));
    observe_runs(
        &mut runtime,
        vec![old, other, failed, run("second", RunState::Succeeded)],
    );
    assert_eq!(runtime.practice_run().unwrap().id, "second");
    assert!(runtime.ready());
}

/// 단계에 들어올 때 아직 읽지 못했으면 처음 읽은 목록이 기준이다.
#[test]
fn runs_read_first_after_entering_become_the_baseline() {
    let mut network = configured();
    network.runs = Reading::Loading;
    let mut runtime = entered(0, network);
    runtime.advance();
    prepare(&mut runtime);
    for _ in 0..3 {
        runtime.advance();
    }
    assert_eq!(runtime.judgement(), Some(Judgement::Loading));
    observe_runs(&mut runtime, vec![run("old", RunState::Succeeded)]);
    assert_eq!(runtime.judgement(), Some(Judgement::Waiting));
}

#[test]
fn resuming_restarts_a_practice_branch_and_keeps_the_reading_place() {
    for (saved, resumed, branch) in [
        (0, 0, None),
        (READY + 5, READY, Some(0)),
        (SETUP + 9, SETUP, Some(1)),
        (SINGLE + 2, SINGLE + 2, Some(2)),
    ] {
        let mut runtime = TutorialRuntime::with_topics(&TOPICS);
        runtime.progress[0].resume = saved;
        runtime.request_start(0);
        runtime.start_pending();
        assert_eq!(runtime.active.unwrap().step, resumed);
        assert_eq!(runtime.selected_branch(), branch);
    }
}

/// 만든 workspace는 같은 프로필의 같은 호스트에서만 다시 쓴다. 단계를 떠나거나 튜토리얼을 닫아도 남는다.
#[test]
fn the_created_workspace_is_kept_for_the_same_host_only() {
    let mut runtime = entered(0, leaf());
    runtime.advance();
    runtime.choose_profile("one");
    runtime.remember_created("one", "host", 41);
    assert_eq!(runtime.created_practice("one", "host"), Some(41));
    assert_eq!(runtime.created_practice("one", "other"), None);
    runtime.interrupt();
    runtime.request_start(0);
    runtime.start_pending();
    runtime.choose_branch(0);
    runtime.advance();
    runtime.advance();
    assert_eq!(at(&runtime), "ready_confirm");
    runtime.choose_profile("one");
    runtime.keep_created_on(Some("host"));
    assert_eq!(runtime.created_practice("one", "host"), Some(41));

    runtime.choose_profile("two");
    assert_eq!(runtime.created_practice("one", "host"), None);
    // 다른 프로필을 고른 뒤에 온 결과는 받지 않는다.
    runtime.remember_created("one", "host", 42);
    assert_eq!(runtime.created_practice("one", "host"), None);
    runtime.remember_created("two", "host", 43);
    runtime.keep_created_on(Some("other"));
    assert_eq!(runtime.created_practice("two", "host"), None);
}
