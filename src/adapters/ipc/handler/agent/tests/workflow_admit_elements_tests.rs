//! 계획이 저장된 뒤에 확보한 요소를 task 로 옮기는 일. 모두 옮기거나 하나도 옮기지 않는다. 옮기지 못하거나
//! 접수하지 못해도 요소는 주인 하나에만 이어져 있다.

use std::sync::Arc;

use serde_json::json;
use tasty_agent::pool::{ElementSource, HeldRef, TakeRequest};
use tasty_task_runtime::pool::{Owner, PoolManager, TerminalOwner};
use tasty_task_runtime::script_exec::ScriptStop;

use super::{connect, give_back, secure};

fn task_owners(pools: &PoolManager) -> Vec<(String, String, String)> {
    pools
        .held_by_tasks(None)
        .into_iter()
        .map(|h| (h.task_id, h.slot, h.element.id))
        .collect()
}

/// 요소 둘짜리 풀 `slots` 와, 그 가운데 `e1` 을 쥔 터미널(surface 3).
fn slots_with_a_terminal() -> (tempfile::TempDir, PoolManager, Owner) {
    let dir = tempfile::tempdir().expect("a pool folder");
    let pools = PoolManager::new();
    pools.set_dir(dir.path().to_path_buf());
    let def = json!({"name": "slots", "elements": [
        {"id": "e1", "value": "/1"}, {"id": "e2", "value": "/2"}]});
    std::fs::write(
        tasty_agent::pool::def_path(dir.path(), "slots"),
        def.to_string(),
    )
    .expect("a pool definition");
    let terminal = Owner::Terminal(TerminalOwner {
        surface_id: Some(3),
        ..Default::default()
    });
    let stop = Arc::new(ScriptStop::new());
    pools
        .acquire("slots", &terminal, None, None, None, &stop)
        .expect("the element the terminal holds");
    (dir, pools, terminal)
}

fn held_and_taken() -> Vec<(usize, String, ElementSource)> {
    let held = ElementSource::Held(HeldRef {
        pool: "slots".into(),
        id: "e1".into(),
    });
    let take = ElementSource::Take(TakeRequest {
        take: "slots".into(),
        input: None,
    });
    vec![
        (0, "tree".to_string(), held),
        (0, "spare".to_string(), take),
    ]
}

/// 배정 표 파일 자리에 폴더를 둬서 쓰지 못하게 한다. 그 폴더의 경로를 돌려준다.
fn block_writes(dir: &tempfile::TempDir) -> std::path::PathBuf {
    use tasty_utils::local_path::LocalPathExt as _;

    let file = dir.path().join_local(".assignments.json");
    if file.is_file() {
        std::fs::remove_file(&file).expect("the file removed");
    }
    std::fs::create_dir(&file).expect("a folder in its place");
    file
}

#[test]
fn secured_elements_go_to_the_tasks_of_the_stored_plan() {
    let (_dir, pools, _terminal) = slots_with_a_terminal();
    let holder = Owner::Admission { id: 77 };
    let Ok(secured) = secure(&pools, &holder, held_and_taken()) else {
        panic!("both elements are secured");
    };
    // 계획을 저장하는 동안에는 어느 task 에도 이어져 있지 않다.
    assert!(task_owners(&pools).is_empty(), "nothing is on a task yet");
    let task = "run-a.build".to_string();
    assert_eq!(connect(&pools, &holder, &secured, (1, &[&task])), Ok(()));
    assert_eq!(
        task_owners(&pools),
        [
            (task.clone(), "spare".to_string(), "e2".to_string()),
            (task.clone(), "tree".to_string(), "e1".to_string()),
        ]
    );
}

#[test]
fn a_refused_submit_gives_the_terminal_back_the_same_assignment_and_frees_what_it_took() {
    let (_dir, pools, _terminal) = slots_with_a_terminal();
    let before = pools.terminal_grant("slots", "e1").expect("the grant");
    let holder = Owner::Admission { id: 78 };
    let Ok(secured) = secure(&pools, &holder, held_and_taken()) else {
        panic!("both elements are secured");
    };
    assert_eq!(pools.terminal_grant("slots", "e1"), None);
    give_back(&pools, &holder, secured);
    // 주인도 배정의 시각도 그대로다. 처음 받을 때의 멱등 키로 물으면 같은 배정으로 답한다.
    assert_eq!(pools.terminal_grant("slots", "e1"), Some(before));
    assert!(pools.wait_settled(std::time::Duration::from_secs(30)));
    let stop = Arc::new(ScriptStop::new());
    let free = pools
        .acquire(
            "slots",
            &Owner::Admission { id: 79 },
            None,
            None,
            None,
            &stop,
        )
        .expect("the element taken for the submit is free again");
    assert_eq!(free.id, "e2");
}

/// 계획은 저장됐는데 배정 표를 쓸 수 없다. 요소는 하나도 task 로 가지 않고, 되돌리면 원래 자리로 돌아간다.
#[test]
fn a_connection_that_cannot_be_saved_moves_nothing_and_the_elements_go_back() {
    let (dir, pools, _terminal) = slots_with_a_terminal();
    let before = pools.terminal_grant("slots", "e1").expect("the grant");
    let holder = Owner::Admission { id: 81 };
    let Ok(secured) = secure(&pools, &holder, held_and_taken()) else {
        panic!("both elements are secured");
    };
    let file = block_writes(&dir);
    let task = "run-a.build".to_string();
    let refused = connect(&pools, &holder, &secured, (1, &[&task]));
    assert!(
        matches!(&refused, Err(why) if why.contains("could not be written")),
        "{refused:?}"
    );
    assert!(task_owners(&pools).is_empty(), "no task holds an element");
    give_back(&pools, &holder, secured);
    assert_eq!(pools.terminal_grant("slots", "e1"), Some(before));
    std::fs::remove_dir(&file).expect("the folder removed");
    assert!(pools.wait_settled(std::time::Duration::from_secs(30)));
    // 다시 뜬 호스트가 읽는 파일에도 어느 task 의 것도 없다.
    let again = PoolManager::new();
    again.set_dir(dir.path().to_path_buf());
    assert!(again.held_by_tasks(None).is_empty());
}

/// 계획에 없는 task 자리를 가리키는 요소가 하나라도 있으면 하나도 옮기지 않는다.
#[test]
fn a_secured_element_whose_task_is_not_in_the_plan_stops_every_move() {
    let (_dir, pools, terminal) = slots_with_a_terminal();
    let holder = Owner::Admission { id: 82 };
    let mut wanted = held_and_taken();
    wanted[0].0 = 1;
    let Ok(secured) = secure(&pools, &holder, wanted) else {
        panic!("both elements are secured");
    };
    let task = "run-a.build".to_string();
    let refused = connect(&pools, &holder, &secured, (1, &[&task]));
    assert!(
        matches!(&refused, Err(why) if why.contains("the plan has no such task")),
        "{refused:?}"
    );
    assert!(
        task_owners(&pools).is_empty(),
        "the other element stayed too"
    );
    give_back(&pools, &holder, secured);
    assert_eq!(pools.terminal_owner_of("slots", "e1"), Some(terminal));
}

/// 접수하는 동안 요소를 쥐고 있던 surface 가 닫혔다. 그 터미널의 배정은 거기서 끝났으므로 그 요소는 task 로
/// 넘어가지 않고, 함께 옮기려던 다른 요소도 옮기지 않는다. 되돌리면 둘 다 풀로 돌아간다.
#[test]
fn an_element_of_a_surface_that_closed_during_the_submit_stops_every_move() {
    let (_dir, pools, _terminal) = slots_with_a_terminal();
    let holder = Owner::Admission { id: 83 };
    let Ok(secured) = secure(&pools, &holder, held_and_taken()) else {
        panic!("both elements are secured");
    };
    pools.surface_closed(3);
    let task = "run-a.build".to_string();
    let refused = connect(&pools, &holder, &secured, (1, &[&task]));
    assert!(
        matches!(&refused, Err(why) if why.contains("'e1'") && why.contains("no longer held")),
        "{refused:?}"
    );
    assert!(task_owners(&pools).is_empty(), "nothing is connected");
    give_back(&pools, &holder, secured);
    assert!(pools.wait_settled(std::time::Duration::from_secs(30)));
    assert_eq!(pools.terminal_owner_of("slots", "e1"), None);
    let views = pools.list(Some("slots")).expect("the pool");
    assert!(
        views[0].elements.iter().all(|e| e.owner.is_none()),
        "both elements are free"
    );
}

#[test]
fn an_element_is_not_given_back_to_a_surface_that_closed_during_the_submit() {
    let (_dir, pools, _terminal) = slots_with_a_terminal();
    let holder = Owner::Admission { id: 84 };
    let Ok(secured) = secure(&pools, &holder, held_and_taken()) else {
        panic!("both elements are secured");
    };
    pools.surface_closed(3);
    give_back(&pools, &holder, secured);
    assert!(pools.wait_settled(std::time::Duration::from_secs(30)));
    assert_eq!(pools.terminal_owner_of("slots", "e1"), None);
    let views = pools.list(Some("slots")).expect("the pool");
    assert!(
        views[0].elements.iter().all(|e| e.owner.is_none()),
        "both elements are free"
    );
}

#[test]
fn the_mark_of_a_submit_that_is_storing_its_plan_stands_until_the_last_one_ends() {
    let (_dir, pools, _terminal) = slots_with_a_terminal();
    assert!(!pools.admitting(1));
    let (first, second) = (pools.admission_gate(1), pools.admission_gate(1));
    assert!(pools.admitting(1));
    assert!(!pools.admitting(2), "another workspace is not held back");
    drop(first);
    assert!(pools.admitting(1));
    drop(second);
    assert!(!pools.admitting(1));
}

/// 사용 시간이 다한 터미널 배정은 주기 점검이 반납하기 전이라도 제출이 가져가지 못한다.
#[test]
fn a_submit_does_not_take_over_an_element_whose_use_time_ran_out() {
    let (_dir, pools, _terminal) = slots_with_a_terminal();
    let brief = Owner::Terminal(TerminalOwner {
        surface_id: Some(4),
        for_ms: Some(50),
        ..Default::default()
    });
    let stop = Arc::new(ScriptStop::new());
    let lapsed = pools
        .acquire("slots", &brief, None, None, None, &stop)
        .expect("the other element");
    tasty_utils::time::sleep(std::time::Duration::from_millis(90));
    let held = ElementSource::Held(HeldRef {
        pool: "slots".into(),
        id: lapsed.id,
    });
    let holder = Owner::Admission { id: 88 };
    let refused = secure(&pools, &holder, vec![(0, "tree".to_string(), held)]);
    assert!(
        matches!(&refused, Err(error) if error.to_string().contains("not held by a terminal")),
        "the lapsed assignment is not handed over"
    );
    assert!(pools.held_by_tasks(None).is_empty());
}

/// 미리 확보한 요소가 없는 제출은 배정 표를 건드리지 않는다. 표를 쓸 수 없는 동안에도 잇기는 실패하지 않는다.
#[test]
fn a_submit_that_secured_nothing_does_not_touch_the_assignment_record() {
    let (dir, pools, _terminal) = slots_with_a_terminal();
    let file = block_writes(&dir);
    let task = "run-a.build".to_string();
    let holder = Owner::Admission { id: 90 };
    assert_eq!(connect(&pools, &holder, &[], (1, &[&task])), Ok(()));
    std::fs::remove_dir(&file).expect("the folder removed");
}

mod withdrawing {
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use tasty_agent::AgentError;
    use tasty_agent::task::WorkflowPlan;
    use tasty_agent::task::workflow::run::WorkflowSpec;
    use tasty_memory::MemoryStorage;
    use tasty_memory::testing::faults::{Faults, FaultyStore};
    use tasty_task_runtime::{TaskScope, TaskService};

    use super::super::{Admitted, withdraw};
    use crate::adapters::ipc::handler::pipeline::deferred::tests::writer_core_with;

    const REASON: &str = "pool: not connected";

    /// writer 를 쥔 서비스 묶음. 버려지면 writer 가 요청을 받지 않으므로 시험이 끝날 때까지 쥔다.
    type Core = crate::app::services::AppServices;

    /// 실행 머리의 키. 지우는 본문과 저장돼 있는지 묻는 읽기가 둘 다 읽는다.
    const RUN_HEAD: &str = "tasty.agent.workflow_run.";
    /// 예산 장부의 키. 지우는 본문만 읽는다.
    const LEDGER: &str = "tasty.budget.state";

    /// `unreadable` 로 시작하는 키의 읽기를 실패시킬 수 있는 저장소 위의 서비스와, 거기에 접수한 실행 하나.
    fn admitted(unreadable: &str) -> (Arc<Faults>, (Core, TaskService), TaskScope, WorkflowPlan) {
        let faults = Arc::new(Faults::default().reading(unreadable));
        let memory: Arc<Mutex<dyn MemoryStorage>> =
            Arc::new(Mutex::new(FaultyStore::new(faults.clone())));
        let core = writer_core_with(memory, usize::MAX);
        let tasks = core.tasks.clone();
        let scope = TaskScope::new(tasks.runner_registry().clone());
        let workflow = json!({"contract_version": 2, "name": "plain",
            "jobs": [{"id": "work", "graph": {"tasks": [{"id": "build",
                "command": {"kind": "custom", "ipc_method": "system.ping"}}]}}]});
        let spec = WorkflowSpec::from_json_for(&workflow, None).expect("a workflow");
        let (service, in_scope) = (tasks.clone(), scope.clone());
        // 접수 본문은 응답을 거두는 스레드가 아닌 곳에서 돈다.
        let plan = std::thread::spawn(move || {
            service.transact(move |tx| tx.workflow_admit(&in_scope, 1, spec.clone(), false, 1))
        })
        .join()
        .expect("the admission thread")
        .expect("admitted")
        .expect("a plan");
        (faults, (core, tasks), scope, plan)
    }

    fn withdrawn(
        tasks: &TaskService,
        scope: &TaskScope,
        plan: &WorkflowPlan,
        tries: bool,
    ) -> Result<Admitted, AgentError> {
        let (tasks, scope, plan) = (tasks.clone(), scope.clone(), plan.clone());
        std::thread::spawn(move || withdraw(&tasks, &scope, plan, REASON.to_string(), tries))
            .join()
            .expect("the admission thread")
    }

    fn stored(tasks: &TaskService, scope: &TaskScope, plan: &WorkflowPlan) -> bool {
        let (tasks, scope, run) = (tasks.clone(), scope.clone(), plan.run_id.clone());
        std::thread::spawn(move || {
            tasks.transact(move |tx| tx.workflow_run_stored(&scope, 1, &run))
        })
        .join()
        .expect("the thread")
        .expect("the run is read")
    }

    /// 지웠으면 접수하지 못했다고 답한다. 받을 수 있을 때만 받는 실행에는 지금은 받지 못한다는 답이다.
    #[test]
    fn a_withdrawn_run_is_answered_as_not_admitted() {
        let (_faults, (_core, tasks), scope, plan) = admitted(RUN_HEAD);
        match withdrawn(&tasks, &scope, &plan, false) {
            Err(AgentError::InvalidArgument(reason)) => assert_eq!(reason, REASON),
            other => panic!("expected a refusal, got {:?}", other.is_ok()),
        }
        assert!(!stored(&tasks, &scope, &plan));

        let (_faults, (_core, tasks), scope, plan) = admitted(RUN_HEAD);
        let answer = withdrawn(&tasks, &scope, &plan, true);
        assert!(matches!(answer, Ok(Admitted::Busy(Some(reason))) if reason == REASON));
    }

    /// 지우지 못했고 실행이 저장된 채다. 그 실행은 접수된 것이므로 접수했다고 답하고 경고를 싣는다.
    #[test]
    fn a_run_that_could_not_be_withdrawn_is_answered_as_admitted_with_a_warning() {
        let (faults, (_core, tasks), scope, plan) = admitted(LEDGER);
        // 지우는 본문은 예산 장부를 읽지 못해 실패한다. 저장돼 있는지 묻는 읽기는 장부를 읽지 않는다.
        Faults::arm(&faults.key_reads, u32::MAX);
        let answer = withdrawn(&tasks, &scope, &plan, true);
        Faults::arm(&faults.key_reads, 0);
        let Ok(Admitted::Plan(answered)) = answer else {
            panic!("the run that is still stored is answered as admitted");
        };
        assert_eq!(answered.run_id, plan.run_id);
        assert!(
            answered
                .warnings
                .iter()
                .any(|w| w.contains(REASON) && w.contains("could not be withdrawn")),
            "{:?}",
            answered.warnings
        );
        assert!(stored(&tasks, &scope, &plan));
    }

    /// 지우는 요청은 실패로 끝났는데 실행은 이미 없다(앞선 지우기가 확정된 뒤 답을 잃은 경우와 같다). 사라진
    /// 실행을 접수했다고 답하지 않는다.
    #[test]
    fn a_run_that_is_gone_is_never_answered_as_admitted() {
        let (_faults, (_core, tasks), scope, plan) = admitted(RUN_HEAD);
        assert!(withdrawn(&tasks, &scope, &plan, false).is_err());
        // 같은 실행을 다시 지우려 하면 지우는 요청은 실패한다(없는 실행). 답은 저장 상태를 따른다.
        match withdrawn(&tasks, &scope, &plan, false) {
            Err(AgentError::InvalidArgument(reason)) => assert_eq!(reason, REASON),
            other => panic!("expected a refusal, got {:?}", other.is_ok()),
        }
        let answer = withdrawn(&tasks, &scope, &plan, true);
        assert!(matches!(answer, Ok(Admitted::Busy(Some(_)))));
    }

    /// 지우지도 못했고 저장돼 있는지도 읽지 못했다. 접수했다고도 못했다고도 답하지 않고 저장 오류로 답한다.
    #[test]
    fn an_unreadable_store_is_answered_with_its_error() {
        let (faults, (_core, tasks), scope, plan) = admitted(RUN_HEAD);
        Faults::arm(&faults.key_reads, u32::MAX);
        let answer = withdrawn(&tasks, &scope, &plan, true);
        Faults::arm(&faults.key_reads, 0);
        assert!(
            matches!(&answer, Err(error) if !matches!(error, AgentError::InvalidArgument(_))),
            "{:?}",
            answer.is_ok()
        );
        assert!(stored(&tasks, &scope, &plan), "the run is still there");
    }
}
