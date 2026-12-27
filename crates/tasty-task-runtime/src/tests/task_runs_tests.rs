//! 창구로 요청한 실행이 실제 러너에서 도는 길. 다시 띄운 호스트는 같은 폴더의 저장소와 배정 표를 읽는다.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;
use tasty_agent::pool::{HeldRef, TakeRequest};
use tasty_memory::MemoryStore;
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::writer::MemoryAccess;
use tasty_network_nodes::placement::{self, Failure, Found, Submitted};
use tasty_network_nodes::{Needs, Progress, Report, StopCause, WorkflowNodes, WorkflowResults};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by_every;

use super::*;
use crate::pool::fixture::{define_slots, holders, outsider_takes, surface};
use crate::pool::{Moved, PoolManager};

const WS: u32 = 3;
const WAIT: Duration = Duration::from_secs(30);

struct Dirs {
    root: tempfile::TempDir,
}

impl Dirs {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for sub in ["pools", "defs"] {
            std::fs::create_dir(root.path().join_local(sub)).unwrap();
        }
        Self { root }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.path().join_local(name)
    }

    /// 배정 표 파일의 자리에 폴더를 두어 쓰지 못하게 한다.
    fn block_assignments(&self) {
        let path = self.at("pools").join_local(".assignments.json");
        std::fs::remove_file(&path).expect("the assignments written before");
        std::fs::create_dir(&path).unwrap();
    }

    fn allow_assignments(&self) {
        std::fs::remove_dir(self.at("pools").join_local(".assignments.json")).unwrap();
    }

    /// 배정 표를 새로 읽은 풀에서 요소를 쥔 task.
    fn saved_holders(&self) -> Vec<String> {
        let pools = PoolManager::new();
        pools.set_dir(self.at("pools"));
        holders(&pools, "dirs")
    }

    fn lines(&self, name: &str) -> usize {
        std::fs::read_to_string(self.at(name)).map_or(0, |text| text.lines().count())
    }

    /// 끝난 명령의 결과가 저장되기를 기다린다. 시험에서는 호스트를 내린 뒤에도 명령의 부모가 살아 있어 그
    /// 결과를 남긴다. 호스트를 다시 띄우기 전에 기다려야 어느 쪽이 먼저인지에 결과가 달라지지 않는다.
    fn saved_result(&self, run: &str) -> (MemoryStore, String) {
        let key = format!("tasty.agent.run_result.{run}");
        let store = MemoryStore::open(&self.at("mem.db")).unwrap();
        let global = tasty_memory::Scope::Global;
        assert!(holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(10),
            |_| store.exists(&global, &key).unwrap_or(false)
        ));
        (store, key)
    }

    /// 러너를 켜지 않은 호스트.
    fn stopped_host(&self) -> Host {
        self.host_on(MemoryStore::open(&self.at("mem.db")).unwrap())
    }

    fn host(&self) -> Host {
        let host = self.stopped_host();
        host.svc
            .purge_stale_agent_state_on_boot(&host.svc.host_scope(), &[WS]);
        host.svc.host_runner_start(&host.svc.host_scope());
        host
    }

    fn host_on(&self, store: impl MemoryStorage + 'static) -> Host {
        let svc = TaskService::new(
            MemoryAccess::inline(Arc::new(Mutex::new(store))),
            Arc::new(OnceLock::new()),
            Arc::new(crate::completion::fixture::Resolver::default()),
        );
        svc.set_workflow_workspace(WS);
        define_slots(svc.pools(), &self.at("pools"), "dirs", 1);
        let desk = TaskRunDesk::new(svc.clone(), self.at("defs"));
        Host { svc, desk }
    }
}

struct Host {
    svc: TaskService,
    desk: TaskRunDesk,
}

impl Host {
    fn definition(&self, content: Value) -> (String, String) {
        let id = self.desk.save(&content).unwrap();
        let version = self.desk.current_version(&id).unwrap().unwrap();
        (id, version)
    }

    fn asks(&self, key: &str, content: Value) -> RunRequest {
        // 입력 타입을 적지 않은 정의의 입력은 unit 이다.
        let input = match content.get("input_schema") {
            Some(_) => json!({}),
            None => Value::Null,
        };
        let (task_id, version) = self.definition(content);
        RunRequest {
            key: key.into(),
            task_id,
            version,
            input,
            elements: BTreeMap::new(),
            keep: Vec::new(),
            here: true,
        }
    }

    fn run(&self, key: &str, content: Value) -> String {
        self.desk.request(self.asks(key, content)).unwrap()
    }

    /// `place` 필드에 요소를 받는 실행.
    fn placed(&self, key: &str, script: &str, from: ElementOrigin, keep: bool) -> String {
        let mut asked = self.asks(key, placed(script));
        asked.elements.insert("place".into(), from);
        asked.keep = keep.then(|| "place".to_string()).into_iter().collect();
        self.desk.request(asked).unwrap()
    }

    fn until(&self, run: &str, what: impl Fn(&TaskState) -> bool) -> RunStatus {
        let mut last = None;
        holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
            let status = self.desk.status(run).unwrap();
            let there = what(&status.state);
            last = Some(status);
            there
        });
        let last = last.unwrap();
        assert!(what(&last.state), "{last:?}");
        last
    }

    fn ended(&self, run: &str) -> RunStatus {
        self.until(run, TaskState::is_terminal)
    }

    /// 러너 없이 실행을 `end` 로 끝내고 `place` 의 요소를 쥐게 한다.
    fn ended_holding(&self, key: &str, end: tasty_agent::task::Completion) -> String {
        let run = self.placed(key, "true", take(), true);
        self.finish(&run, end);
        self.holds(&run);
        run
    }

    fn finish(&self, run: &str, end: tasty_agent::task::Completion) {
        let id = run.to_string();
        self.svc
            .with_memory(move |mem| {
                let mut store = TaskStore::new(mem, HOST_OWNER);
                store.set_state(WS, &id, TaskState::Running, 1)?;
                store.complete(WS, &id, end.clone(), 1).map(drop)
            })
            .unwrap();
    }

    /// `task` 가 `place` 로 요소를 받는다.
    fn holds(&self, task: &str) {
        let owner = Owner::task(WS, task, "place");
        let stop = Arc::new(crate::script_exec::ScriptStop::new());
        self.svc
            .pools()
            .acquire("dirs", &owner, None, None, None, &stop)
            .expect("a free element");
    }

    fn holders_become(&self, expected: &[&str]) {
        let there = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
            holders(self.svc.pools(), "dirs") == expected
        });
        let seen = holders(self.svc.pools(), "dirs");
        assert!(there, "held by {seen:?}, expected {expected:?}");
    }
}

fn exited(code: i32) -> tasty_agent::TaskResult {
    tasty_agent::TaskResult {
        exit_code: Some(code),
        output: None,
        error: None,
    }
}

fn success() -> tasty_agent::task::Completion {
    tasty_agent::task::Completion::succeeded(None, exited(0))
}

/// Windows 에는 PATH 에 `sh` 가 없어 Git Bash 를 경로로 부른다.
const TEST_SHELL: &str = if cfg!(windows) {
    "C:/Program Files/Git/bin/bash.exe"
} else {
    "sh"
};

fn sh(script: &str) -> Value {
    json!({"command": {"kind": "run", "command": [TEST_SHELL, "-c", script]}})
}

fn placed(script: &str) -> Value {
    let mut content = sh(script);
    content["input_schema"] =
        json!({"type": "object", "fields": {"place": {"type": "pool_element"}}});
    content
}

fn take() -> ElementOrigin {
    ElementOrigin::Take(TakeRequest {
        take: "dirs".into(),
        input: None,
    })
}

fn handover(from: &str) -> ElementOrigin {
    ElementOrigin::Handover {
        task_run: from.into(),
        field: "place".into(),
    }
}

fn failure(status: &RunStatus) -> &TaskFailure {
    assert!(
        matches!(status.state, TaskState::Failed { .. }),
        "{status:?}"
    );
    status.error.as_ref().expect("a failure")
}

/// `log` 에 한 줄을 쓰고 `gate` 파일이 생길 때까지 도는 명령.
fn waits_for_gate(dirs: &Dirs) -> String {
    format!(
        "echo started >> '{}'; i=0; until [ -e '{}' ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done",
        dirs.at("log").display(),
        dirs.at("gate").display()
    )
}

fn open_gate(dirs: &Dirs) {
    std::fs::write(dirs.at("gate"), "").unwrap();
}

#[test]
fn asking_twice_with_one_key_runs_once() {
    let dirs = Dirs::new();
    let host = dirs.host();
    assert_eq!(host.desk.find("k1").unwrap(), None);
    let script = format!("echo x >> '{}'", dirs.at("log").display());
    let run = host.run("k1", sh(&script));
    assert_eq!(host.run("k1", sh(&script)), run);
    let status = host.ended(&run);
    assert_eq!(status.state, TaskState::Succeeded);
    assert_eq!(status.exit_code, Some(0));
    assert!(status.attempt_id.is_some());
    // 끝난 뒤에 다시 물어도 같은 실행이다.
    assert_eq!(host.run("k1", sh(&script)), run);
    assert_eq!(host.desk.find("k1").unwrap(), Some(run));
    // 대조: 다른 키는 따로 돈다.
    let other = host.run("k2", sh(&script));
    assert_eq!(host.ended(&other).state, TaskState::Succeeded);
    assert_eq!(dirs.lines("log"), 2);
}

#[test]
fn threads_asking_with_one_key_at_once_get_one_run() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let script = format!("echo x >> '{}'", dirs.at("log").display());
    let asked = host.asks("k1", sh(&script));
    let ids: std::collections::BTreeSet<String> = std::thread::scope(|s| {
        let asking: Vec<_> = (0..8)
            .map(|_| s.spawn(|| host.desk.request(asked.clone()).unwrap()))
            .collect();
        asking.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(ids.len(), 1, "{ids:?}");
    host.ended(ids.first().unwrap());
    assert_eq!(dirs.lines("log"), 1);
}

/// 요청 묶음을 쓴 단위가 실패하면 답을 받지 못한다. 그 요청은 나중에 확정될 수도 있으므로, 같은 키로 다시
/// 물었을 때 실행이 하나여야 한다.
#[test]
fn a_request_whose_write_failed_can_be_asked_again() {
    let dirs = Dirs::new();
    let faults = Arc::new(Faults::default().writing("tasty.task_run.key."));
    let host = dirs.host_on(FaultyStore::new(faults.clone()));
    let asked = host.asks("k1", sh("true"));
    Faults::arm(&faults.units_after_writing, u32::MAX);
    assert!(host.desk.request(asked.clone()).is_err());
    assert!(faults.units_after_writing.load(Ordering::SeqCst) < u32::MAX);
    Faults::arm(&faults.units_after_writing, 0);
    let run = host.desk.request(asked).unwrap();
    assert_eq!(host.desk.find("k1").unwrap(), Some(run.clone()));
    let runs = host.desk.read(|store| store.list_runs()).unwrap();
    assert_eq!(runs.iter().map(|t| &t.id).collect::<Vec<_>>(), [&run]);
}

#[test]
fn a_run_goes_on_after_the_host_restarts() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let script = waits_for_gate(&dirs);
    let mut asked = host.asks("k1", placed(&script));
    asked.elements.insert("place".into(), take());
    asked.keep = vec!["place".into()];
    let run = host.desk.request(asked.clone()).unwrap();
    let first = host.until(&run, |s| *s == TaskState::Running);
    drop(host);

    let host = dirs.host();
    assert_eq!(host.desk.request(asked).unwrap(), run);
    assert_eq!(holders(host.svc.pools(), "dirs"), [run.as_str()]);
    assert_eq!(host.desk.status(&run).unwrap().state, TaskState::Running);
    drop(host);

    open_gate(&dirs);
    drop(dirs.saved_result(&run));
    let host = dirs.host();
    let last = host.ended(&run);
    assert_eq!(last.state, TaskState::Succeeded, "{last:?}");
    assert_eq!(last.attempt_id, first.attempt_id);
    assert_eq!(dirs.lines("log"), 1);
    host.holders_become(&[&run]);
    drop(host);

    // 끝난 실행이 쥔 요소도 다시 띄운 뒤에 남는다.
    let host = dirs.host();
    host.holders_become(&[&run]);
    host.desk.release(&run, "place").unwrap();
    host.holders_become(&[]);
}

/// 호스트가 꺼진 사이에 결과를 남기지 못하고 죽은 실행은 결과를 알 수 없다. 다시 시키면 새 회차로 돈다.
#[cfg(unix)]
#[test]
fn a_run_lost_while_the_host_was_off_is_unknown_until_retried() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let script = format!(
        "echo $$ >> '{}'; {}",
        dirs.at("pid").display(),
        waits_for_gate(&dirs)
    );
    let run = host.placed("k1", &script, take(), false);
    let first = host.until(&run, |s| *s == TaskState::Running);
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| dirs.lines("log") == 1
    ));
    drop(host);
    let pid: i32 = std::fs::read_to_string(dirs.at("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: 시험이 띄운 명령이 적은 자기 PID 로 그 그룹에 신호만 보낸다. 메모리를 건드리지 않는다.
    assert_eq!(unsafe { libc::kill(-pid, libc::SIGKILL) }, 0);
    // 호스트와 함께 사라졌을 결과라 지운다.
    let (mut store, key) = dirs.saved_result(&run);
    let global = tasty_memory::Scope::Global;
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| store.delete(HOST_OWNER, &global, &key, None).is_ok()
    ));
    drop(store);

    let host = dirs.host();
    let lost = host.until(&run, |s| !matches!(s, TaskState::Running));
    assert!(matches!(lost.state, TaskState::Unknown { .. }), "{lost:?}");
    assert_eq!(lost.output, None);
    host.holders_become(&[]);
    open_gate(&dirs);
    host.desk.retry(&run).unwrap();
    let last = host.ended(&run);
    assert_eq!(last.state, TaskState::Succeeded, "{last:?}");
    assert_ne!(last.attempt_id, first.attempt_id);
    assert_eq!(dirs.lines("log"), 2);
    // 성공한 실행을 다시 시키면 그대로다.
    host.desk.retry(&run).unwrap();
    assert_eq!(host.desk.status(&run).unwrap(), last);
}

#[test]
fn a_kept_element_is_handed_over_and_then_released() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let first = host.placed("k1", "true", take(), true);
    assert_eq!(host.ended(&first).state, TaskState::Succeeded);
    host.holders_become(&[&first]);

    let second = host.placed("k2", "true", handover(&first), true);
    assert_eq!(host.ended(&second).state, TaskState::Succeeded);
    host.holders_become(&[&second]);
    // 넘긴 실행에게 돌려달라고 해도 넘겨받은 쪽의 것은 그대로다.
    host.desk.release(&first, "place").unwrap();
    host.holders_become(&[&second]);

    host.desk.release(&second, "other").unwrap();
    host.holders_become(&[&second]);
    host.desk.release(&second, "place").unwrap();
    host.holders_become(&[]);
    host.desk.release(&second, "place").unwrap();

    // 남은 요소가 없는 실행에서는 넘겨받지 못한다.
    let late = host.placed("k3", "true", handover(&second), false);
    assert!(
        failure(&host.ended(&late))
            .message
            .contains("no pool element")
    );
}

#[test]
fn an_element_goes_back_when_it_was_not_kept_or_the_run_failed() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let plain = host.placed("k1", "true", take(), false);
    assert_eq!(host.ended(&plain).state, TaskState::Succeeded);
    host.holders_become(&[]);
    let failed = host.placed("k2", "exit 3", take(), true);
    let status = host.ended(&failed);
    failure(&status);
    assert_eq!(status.exit_code, Some(3));
    host.holders_become(&[]);
}

#[test]
fn an_element_a_running_run_holds_is_not_released() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let run = host.placed("k1", &waits_for_gate(&dirs), take(), true);
    host.until(&run, |s| *s == TaskState::Running);
    assert!(host.desk.release(&run, "place").is_err());
    host.holders_become(&[&run]);
    open_gate(&dirs);
    assert_eq!(host.ended(&run).state, TaskState::Succeeded);
}

#[test]
fn cancelling_stops_the_run_and_returns_its_element() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let run = host.placed("k1", "sleep 600", take(), true);
    host.until(&run, |s| *s == TaskState::Running);
    host.desk.cancel(&run).unwrap();
    assert_eq!(host.desk.status(&run).unwrap().state, TaskState::Cancelled);
    host.holders_become(&[]);
    host.desk.cancel(&run).unwrap();
    // 대조: 끝난 실행의 취소는 결과를 바꾸지 않는다.
    let done = host.run("k2", sh("true"));
    let ended = host.ended(&done);
    host.desk.cancel(&done).unwrap();
    assert_eq!(host.desk.status(&done).unwrap(), ended);
}

#[test]
fn a_retry_takes_its_element_again_from_where_the_request_said() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let script = format!("[ -e '{}' ]", dirs.at("gate").display());
    let taken = host.placed("k1", &script, take(), false);
    failure(&host.ended(&taken));
    host.holders_become(&[]);

    let element = outsider_takes(host.svc.pools(), "dirs", 7).expect("a free element");
    let held = ElementOrigin::Held(HeldRef {
        pool: "dirs".into(),
        id: element.id,
    });
    let given = host.placed("k2", &script, held, false);
    failure(&host.ended(&given));
    host.holders_become(&[]);

    open_gate(&dirs);
    host.desk.retry(&taken).unwrap();
    assert_eq!(host.ended(&taken).state, TaskState::Succeeded);
    host.holders_become(&[]);
    // 터미널이 준 요소는 첫 회차가 끝날 때 풀로 돌아갔다. 그 뒤에 다른 터미널이 받은 것은 가져가지 않는다.
    let other = outsider_takes(host.svc.pools(), "dirs", 8).expect("a free element");
    host.desk.retry(&given).unwrap();
    let again = host.ended(&given);
    assert!(failure(&again).message.contains("is not taken again"));
    assert_eq!(
        host.svc.pools().terminal_owner_of("dirs", &other.id),
        Some(surface(8))
    );
}

/// 실패한 실행의 요소는 러너가 프로세스의 종료를 확인하고 돌려준다.
#[test]
fn only_a_succeeded_run_is_released_on_request() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let failed = tasty_agent::task::Completion::failed(None, "exit 3".into());
    let run = host.ended_holding("k1", failed);
    host.desk.release(&run, "place").unwrap();
    assert_eq!(holders(host.svc.pools(), "dirs"), [run.as_str()]);
    // 대조: 성공한 실행의 요소는 돌려준다.
    host.svc.pools().release_task(WS, &run);
    let run = host.ended_holding("k2", success());
    host.desk.release(&run, "place").unwrap();
    assert!(holders(host.svc.pools(), "dirs").is_empty());
}

#[test]
fn releasing_an_id_that_is_not_a_run_leaves_assignments_alone() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    host.holds("t-other");
    let refused = host.desk.release("t-other", "place").unwrap_err();
    assert_eq!(refused, Unanswered("no task run t-other".into()));
    assert_eq!(holders(host.svc.pools(), "dirs"), ["t-other"]);
}

#[test]
fn a_release_succeeds_only_after_the_assignments_are_written() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let run = host.ended_holding("k1", success());
    assert_eq!(dirs.saved_holders(), [run.as_str()]);
    dirs.block_assignments();
    assert!(host.desk.release(&run, "place").is_err());
    assert_eq!(holders(host.svc.pools(), "dirs"), [run.as_str()]);
    dirs.allow_assignments();
    host.desk.release(&run, "place").unwrap();
    assert!(holders(host.svc.pools(), "dirs").is_empty());
    assert!(dirs.saved_holders().is_empty());
}

/// 넘기는 것을 파일에 쓰는 동안에는 요소가 누구의 것이 될지 모른다. 쓰지 못하면 앞 실행의 것으로 남는다.
#[test]
fn a_release_during_a_handover_is_asked_again() {
    let dirs = Arc::new(Dirs::new());
    let host = dirs.stopped_host();
    let run = host.ended_holding("k1", success());
    let pools = host.svc.pools().clone();
    let element = pools.held_by_tasks(None).remove(0).element.id;
    let answers = Arc::new(Mutex::new(Vec::new()));
    pools.before_rename({
        let (dirs, desk, run) = (dirs.clone(), host.desk.clone(), run.clone());
        let answers = answers.clone();
        move || {
            answers.lock().unwrap().push(desk.release(&run, "place"));
            dirs.block_assignments();
        }
    });
    let from = Owner::task(WS, &run, "place");
    let to = Owner::task(WS, "tr-next", "place");
    let moved = pools.try_transfer("dirs", &element, &from, to);
    pools.before_rename(|| {});
    assert_eq!(moved, Moved::NotSaved);
    let answers = std::mem::take(&mut *answers.lock().unwrap());
    assert!(matches!(answers[..], [Err(_)]), "{answers:?}");
    assert_eq!(holders(&pools, "dirs"), [run.as_str()]);
    dirs.allow_assignments();
    host.desk.release(&run, "place").unwrap();
    assert!(holders(&pools, "dirs").is_empty());
    assert!(dirs.saved_holders().is_empty());
}

/// 요소를 쥔 실행과 끝나지 않은 실행은 지우지 않는다. 지운 뒤에는 같은 키로 새로 요청할 수 있다.
#[test]
fn only_a_settled_run_is_deleted() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let run = host.ended_holding("k1", success());
    assert!(!host.desk.settled(&run).unwrap());
    // 요소를 쥐고 있어도 프로세스는 끝났다.
    assert!(host.desk.processes_ended(&run).unwrap());
    assert!(host.desk.delete(&run).is_err());
    assert_eq!(host.desk.find("k1").unwrap(), Some(run.clone()));
    host.desk.release(&run, "place").unwrap();
    assert!(host.desk.settled(&run).unwrap());
    host.desk.delete(&run).unwrap();
    assert_eq!(host.desk.find("k1").unwrap(), None);
    assert!(host.desk.status(&run).is_err());
    // 없는 실행은 이미 정리된 것이다.
    assert!(host.desk.settled(&run).unwrap());
    assert!(host.desk.processes_ended(&run).unwrap());
    host.desk.delete(&run).unwrap();

    let waiting = host.run("k1", sh("true"));
    assert_ne!(waiting, run);
    assert!(!host.desk.settled(&waiting).unwrap());
    assert!(host.desk.delete(&waiting).is_err());
}

fn held(id: &str) -> HeldRef {
    HeldRef {
        pool: "dirs".into(),
        id: id.into(),
    }
}

/// 터미널이 쥔 요소를 요청에 앞서 확보하면 `Held` 로 요청한 실행이 그 요소로 돈다.
#[test]
fn a_run_takes_the_element_that_was_set_aside_for_it() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let element = outsider_takes(host.svc.pools(), "dirs", 7).expect("a free element");
    host.desk.hold("req-1", &[held(&element.id)]).unwrap();
    assert_eq!(host.desk.holders().unwrap(), ["req-1"]);
    // 이미 확보된 요소는 다시 확보하지 못한다.
    assert_eq!(
        host.desk.hold("req-2", &[held(&element.id)]),
        Err(HoldRefused::NotHeld {
            pool: "dirs".into(),
            id: element.id.clone()
        })
    );
    let run = host.placed("k1", "true", ElementOrigin::Held(held(&element.id)), true);
    assert_eq!(host.ended(&run).state, TaskState::Succeeded);
    host.holders_become(&[&run]);
    assert!(host.desk.holders().unwrap().is_empty());
    // 받아 간 뒤의 회수는 실행의 요소를 건드리지 않는다.
    host.desk.end_hold("req-1").unwrap();
    host.desk.undo_hold("req-1");
    host.holders_become(&[&run]);
}

/// 받아 간 실행이 없는 채 호스트가 다시 뜨면, 남은 이름을 보고 풀에 돌려준다.
#[test]
fn an_element_set_aside_and_never_taken_is_collected_after_a_restart() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let element = outsider_takes(host.svc.pools(), "dirs", 7).expect("a free element");
    host.desk.hold("req-1", &[held(&element.id)]).unwrap();
    drop(host);

    let host = dirs.stopped_host();
    assert_eq!(host.desk.holders().unwrap(), ["req-1"]);
    assert_eq!(holders(host.svc.pools(), "dirs"), ["other"]);
    dirs.block_assignments();
    assert!(host.desk.end_hold("req-1").is_err());
    dirs.allow_assignments();
    host.desk.end_hold("req-1").unwrap();
    assert!(host.desk.holders().unwrap().is_empty());
    assert!(holders(host.svc.pools(), "dirs").is_empty());
    host.desk.end_hold("req-1").unwrap();
}

#[test]
fn an_element_set_aside_goes_back_to_its_terminal_when_the_request_is_dropped() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let element = outsider_takes(host.svc.pools(), "dirs", 7).expect("a free element");
    host.desk.hold("req-1", &[held(&element.id)]).unwrap();
    assert_eq!(
        host.svc.pools().terminal_owner_of("dirs", &element.id),
        None
    );
    host.desk.undo_hold("req-1");
    assert!(host.desk.holders().unwrap().is_empty());
    assert_eq!(
        host.svc.pools().terminal_owner_of("dirs", &element.id),
        Some(surface(7))
    );
}

/// 확보한 요소를 받는 실행이 다른 자원을 받지 못해 끝나면, 요소는 확보한 이름에 남아 원래 터미널로 돌아간다.
#[test]
fn a_run_that_only_tries_leaves_the_element_set_aside_when_the_budget_is_short() {
    let dirs = Dirs::new();
    let host = dirs.host();
    host.svc
        .budget()
        .set_limits([("seat".to_string(), 1)].into());
    let element = outsider_takes(host.svc.pools(), "dirs", 7).expect("a free element");
    let tries = |key: &str, seats: u32, script: &str, from: Option<ElementOrigin>| {
        let mut content = match from {
            Some(_) => placed(script),
            None => sh(script),
        };
        content["metadata"] =
            json!({"workflow_admission": "try", "resources": {"limits": {"seat": seats}}});
        let mut asked = host.asks(key, content);
        asked
            .elements
            .extend(from.map(|from| ("place".to_string(), from)));
        host.desk.request(asked).unwrap()
    };
    let blocker = tries("k0", 1, &waits_for_gate(&dirs), None);
    host.until(&blocker, |s| *s == TaskState::Running);

    host.desk.hold("req-1", &[held(&element.id)]).unwrap();
    let given = || Some(ElementOrigin::Held(held(&element.id)));
    let busy = tries("k1", 1, "true", given());
    failure(&host.ended(&busy));
    assert!(matches!(
        host.desk.admission(&busy).unwrap(),
        Admission::Busy { .. }
    ));
    assert_eq!(host.desk.holders().unwrap(), ["req-1"]);
    host.desk.undo_hold("req-1");
    assert_eq!(
        host.svc.pools().terminal_owner_of("dirs", &element.id),
        Some(surface(7))
    );

    // 대조: 자리가 나면 같은 요소를 받아 돈다.
    open_gate(&dirs);
    host.ended(&blocker);
    host.desk.hold("req-2", &[held(&element.id)]).unwrap();
    let run = tries("k2", 1, "true", given());
    assert_eq!(host.ended(&run).state, TaskState::Succeeded);
    assert!(host.desk.holders().unwrap().is_empty());
}

/// 바로 받을 수 있을 때만 받기로 한 실행은 자원이 없으면 기다리지 않고 끝난다.
#[test]
fn a_run_that_only_tries_does_not_wait_for_an_element() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let tries = |key: &str| {
        let mut content = placed("true");
        content["metadata"] = json!({"workflow_admission": "try"});
        let mut asked = host.asks(key, content);
        asked.elements.insert("place".into(), take());
        host.desk.request(asked).unwrap()
    };
    let decided = |run: &str| {
        let mut seen = Admission::Pending;
        holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
            seen = host.desk.admission(run).unwrap();
            seen != Admission::Pending
        });
        seen
    };
    let taken = outsider_takes(host.svc.pools(), "dirs", 7).expect("a free element");
    let busy = tries("k1");
    let Admission::Busy { reason } = decided(&busy) else {
        panic!("{:?}", host.desk.status(&busy));
    };
    assert!(reason.contains("'dirs'"), "{reason}");
    failure(&host.ended(&busy));
    // 받지 않은 실행의 기록은 정리를 확인하고 지운다.
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| host.desk.settled(&busy).unwrap()
    ));
    host.desk.delete(&busy).unwrap();
    assert_eq!(host.desk.find("k1").unwrap(), None);

    // 대조: 표지가 없는 실행은 같은 때에 기다린다.
    let waits = host.placed("k2", "true", take(), false);
    assert_eq!(host.desk.admission(&waits).unwrap(), Admission::Admitted);
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert_eq!(host.desk.status(&waits).unwrap().state, TaskState::Ready);
    host.svc
        .pools()
        .release_terminal("dirs", &taken.id)
        .unwrap();
    assert_eq!(host.ended(&waits).state, TaskState::Succeeded);
    host.holders_become(&[]);

    // 요소가 있으면 받아서 돈다.
    let run = tries("k3");
    assert_eq!(decided(&run), Admission::Admitted);
    assert_eq!(host.ended(&run).state, TaskState::Succeeded);
}

#[test]
fn a_run_that_cannot_run_fails_with_the_reason() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let ends = |asked: RunRequest| {
        let run = host.desk.request(asked).unwrap();
        let status = host.ended(&run);
        let why = failure(&status).clone();
        assert_eq!(why.stage, FailureStage::Input, "{why:?}");
        assert_eq!(status.output, None);
        why
    };
    let mut missing = host.asks("k1", sh("true"));
    missing.version = "0".repeat(32);
    assert!(ends(missing).message.contains("is not stored"));

    let mut content = sh("true");
    content["local"] = json!(true);
    let mut asked = host.asks("k2", content);
    asked.here = false;
    assert_eq!(ends(asked).location.as_deref(), Some("/local"));

    // 입력이 타입에 맞지 않는다. 요소를 차지하지 않는다.
    let mut content = placed("true");
    content["input_schema"]["fields"]["n"] = json!({"type": "int64"});
    let mut asked = host.asks("k4", content);
    asked.elements.insert("place".into(), take());
    asked.input = json!({"n": "three"});
    ends(asked);
    host.holders_become(&[]);

    // 저장한 뒤에 바뀐 파일.
    let asked = host.asks("k5", sh("echo changed"));
    let stored = files::find(&dirs.at("defs"), &asked.task_id, None).unwrap();
    std::fs::write(&stored.path, "not json").unwrap();
    ends(asked);
}

/// 맡은 제출을 적고 바로 성공으로 답하는 머신 하나.
#[derive(Default)]
struct OneMachine {
    submitted: Mutex<Vec<Value>>,
}

impl WorkflowNodes for OneMachine {
    fn is_master(&self) -> bool {
        true
    }

    fn choose(&self, _: &Needs, _: bool) -> Result<placement::Choice, String> {
        Ok(placement::Choice {
            ready: vec![placement::Candidate {
                device_id: "id-a".into(),
                name: "a".into(),
            }],
            notes: Vec::new(),
        })
    }

    fn submit(&self, _: &str, _: &str, workflow: &Value) -> Result<Submitted, Failure> {
        self.submitted.lock().unwrap().push(workflow.clone());
        Ok(Submitted::Accepted)
    }

    fn find(&self, _: &str, _: &str) -> Result<Found, Failure> {
        Ok(Found::Here)
    }

    fn read(&self, _: &str, _: &str) -> Result<Option<Value>, Failure> {
        Ok(Some(json!({"workflow": {"state": "finished", "jobs": [
            {"state": "succeeded", "result": {"outputs": {"output": 0}}}]}})))
    }

    fn read_report(&self, _: &str, _: &str) -> Result<Option<Report>, Failure> {
        Ok(None)
    }

    fn cancel(&self, _: &str, _: &str) -> Result<(), Failure> {
        Ok(())
    }

    fn fill(&self, _: &str, _: &str, _: &Value) -> Result<(), Failure> {
        Ok(())
    }

    fn cancel_slot(&self, _: &str, _: &str, _: &str) -> Result<(), Failure> {
        Ok(())
    }

    fn possible(&self, _: &Needs) -> Result<(), String> {
        Ok(())
    }

    fn settled(&self, _: &str, _: &str) -> Result<bool, Failure> {
        Ok(true)
    }

    fn hold_key(&self, _: &str, _: &str) -> Result<bool, Failure> {
        Ok(true)
    }

    fn instance(&self, _: &str) -> Result<Option<String>, Failure> {
        Ok(Some("first".into()))
    }

    fn start_runner(&self, _: &str) -> Result<(), Failure> {
        Ok(())
    }
}

impl WorkflowResults for OneMachine {
    fn confirm_stop(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn must_stop(&self, _: &str, _: StopCause) -> Result<(), String> {
        Ok(())
    }

    fn is_leaving(&self, _: &str) -> bool {
        false
    }

    fn stop_cause(&self, _: &str) -> Result<Option<StopCause>, String> {
        Ok(None)
    }

    fn stops_left(&self) -> Result<Vec<(String, String)>, String> {
        Ok(Vec::new())
    }

    fn expect(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn progress(&self, key: &str) -> Result<Progress, String> {
        Ok(Progress::Ended(Report {
            key: key.into(),
            state: "finished".into(),
            ended: true,
            jobs: BTreeMap::from([(
                "task".to_string(),
                json!({"state": "succeeded", "outputs": {"output": 0}, "output_missing": []}),
            )]),
            too_large: None,
            slots: BTreeMap::new(),
        }))
    }

    fn wait(&self, key: &str, _: Duration) -> Result<Progress, String> {
        self.progress(key)
    }

    fn on_the_way(&self, _: &str, _: &str) -> Result<bool, Failure> {
        Ok(false)
    }

    fn done(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_task_placed_elsewhere_whose_only_input_is_taken_there_is_handed_over() {
    let dirs = Dirs::new();
    let mut host = dirs.host();
    let machine = Arc::new(OneMachine::default());
    host.svc = host.svc.with_network(machine.clone(), machine.clone());
    let mut asked = host.asks("k1", placed("true"));
    asked.here = false;
    assert_eq!(asked.input, json!({}));
    asked.elements.insert("place".into(), take());
    let run = host.desk.request(asked).unwrap();
    let status = host.ended(&run);
    assert_eq!(status.state, TaskState::Succeeded, "{status:?}");
    assert_eq!(status.output, Some(json!(0)));
    let submitted = machine.submitted.lock().unwrap();
    let [request] = &submitted[..] else {
        panic!("{submitted:?}");
    };
    // 요소는 맡은 머신에서 받으므로 이 머신의 풀은 그대로다.
    assert_eq!(
        request.pointer("/workflow/jobs/0/graph/tasks/0/bindings"),
        Some(&json!({"place": {"take": "dirs"}}))
    );
    host.holders_become(&[]);
}

/// 함께 맡길 task 들은 실행 하나가 되고, 저장한 판의 내용이 정의 하나에 담겨 간다. 터미널이 준 요소는 이 머신의
/// 실행이 쥔 채 그 문서만 입력으로 간다.
#[test]
fn tasks_placed_together_are_one_run_that_sends_one_workflow() {
    let dirs = Dirs::new();
    let mut host = dirs.host();
    let machine = Arc::new(OneMachine::default());
    host.svc = host.svc.with_network(machine.clone(), machine.clone());
    let element = outsider_takes(host.svc.pools(), "dirs", 7).expect("a free element");
    host.desk.hold("req-1", &[held(&element.id)]).unwrap();
    let task = |content: Value, opens: bool| {
        let (task_id, version) = host.definition(content);
        BundleTask {
            task_id,
            version,
            values: BTreeSet::new(),
            pools: BTreeSet::new(),
            sessions: BTreeSet::new(),
            opens,
            ended: false,
        }
    };
    let mut first = task(placed("true"), true);
    first.values.insert("place".into());
    let slots = json!([
        {"id": "a", "task": first.task_id, "bindings": {"place": {"from_input": "element:a.place"}}},
        {"id": "b", "task": "?", "depends_on": ["a"]}]);
    let from = ElementOrigin::Held(held(&element.id));
    let asked = BundleRequest {
        key: "k1".into(),
        definition: json!({"contract_version": 2,
            "inputs": {"element:a.place": {"type": "json"}},
            "jobs": [{"id": "main", "graph": {"tasks": slots}}]}),
        tasks: [
            ("a".to_string(), first),
            ("b".to_string(), task(sh("echo b"), false)),
        ]
        .into(),
        inputs: json!({"input:n": 1}),
        elements: [("element:a.place".to_string(), from)].into(),
        again: false,
    };
    let run = host.desk.entrust(asked.clone()).unwrap();
    assert_eq!(host.desk.entrust(asked.clone()).unwrap(), run);
    host.ended(&run);
    let submitted = machine.submitted.lock().unwrap().clone();
    let [request] = &submitted[..] else {
        panic!("{submitted:?}");
    };
    let slots = &request["workflow"]["jobs"][0]["graph"]["tasks"];
    assert_eq!(slots[1]["task"], sh("echo b"));
    assert_eq!(
        slots[0]["task"]["input_schema"]["fields"]["place"],
        json!({"type": "json"})
    );
    assert_eq!(request["inputs"]["input:n"], 1);
    assert_eq!(request["inputs"]["element:a.place"]["id"], element.id);

    // 다시 맡길 때 터미널이 준 요소는 이미 풀로 돌아갔으므로 다시 받지 않는다.
    let again = BundleRequest {
        key: "k2".into(),
        again: true,
        ..asked
    };
    let run = host.desk.entrust(again).unwrap();
    let why = failure(&host.ended(&run)).message.clone();
    assert!(why.contains("before this retry"), "{why}");
    assert_eq!(machine.submitted.lock().unwrap().len(), 1);
}

#[test]
fn a_task_that_cannot_run_fails_the_run_that_places_it_with_others() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let bad = BundleTask {
        task_id: "t-missing".into(),
        version: "0".repeat(32),
        values: BTreeSet::new(),
        pools: BTreeSet::new(),
        sessions: BTreeSet::new(),
        opens: true,
        ended: false,
    };
    let run = host.desk.entrust(BundleRequest {
        key: "k1".into(),
        definition: json!({"jobs": [{"id": "main", "graph": {"tasks": [{"id": "a", "task": "?"}]}}]}),
        tasks: [("a".to_string(), bad)].into(),
        inputs: json!({}),
        elements: BTreeMap::new(),
        again: false,
    });
    let run = run.unwrap();
    host.svc.host_runner_start(&host.svc.host_scope());
    let why = failure(&host.ended(&run)).message.clone();
    assert!(why.starts_with("task a: "), "{why}");
}

#[test]
fn values_come_back_as_plain_json() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let mut content = json!({"command": {"kind": "reduce",
        "strategy": {"kind": "first_success"}}});
    content["name"] = json!("Pick");
    let mut asked = host.asks("k1", content);
    let big = 9_007_199_254_740_993_i64;
    asked.input = json!({"records": [
        {"task_id": "a", "state": "failed", "has_output": false},
        {"task_id": "b", "state": "succeeded", "has_output": true, "output": {"n": big}}]});
    let run = host.desk.request(asked).unwrap();
    let status = host.ended(&run);
    assert_eq!(status.state, TaskState::Succeeded, "{status:?}");
    assert_eq!(status.output, Some(json!({"n": big})));
    assert_eq!(status.exit_code, None);

    let asked = host.asks("k2", sh("true"));
    let types = host.desk.types(&asked.task_id, &asked.version).unwrap();
    let output = serde_json::to_value(&types.output).unwrap();
    assert_eq!(output["type"], "int64");
    assert_eq!(types.session, None);
    let run = host.desk.request(asked).unwrap();
    assert_eq!(host.ended(&run).output, Some(json!(0)));
}

#[test]
fn a_desk_that_cannot_look_does_not_say_there_is_nothing() {
    let dirs = Dirs::new();
    let faults = Arc::new(Faults::default().reading("tasty.task_run."));
    let host = dirs.host_on(FaultyStore::new(faults.clone()));
    assert_eq!(host.desk.current_version("missing").unwrap(), None);
    Faults::arm(&faults.key_reads, u32::MAX);
    assert!(host.desk.find("k1").is_err());
    Faults::arm(&faults.key_reads, 0);
    assert_eq!(host.desk.find("k1").unwrap(), None);
    assert!(host.desk.status("tr-missing").is_err());
    // workflow workspace 가 없으면 실행을 만들지 않고 나중에 다시 묻게 한다.
    host.svc.clear_workflow_workspace();
    assert!(host.desk.request(host.asks("k1", sh("true"))).is_err());
    assert_eq!(host.desk.find("k1").unwrap(), None);
}

/// workspace 를 새로 만든 뒤의 실행이 앞 workspace 에서 돈 실행의 요소를 넘겨받는다.
#[test]
fn an_element_is_handed_over_across_a_recreated_workspace() {
    let dirs = Dirs::new();
    let host = dirs.host();
    let first = host.placed("k1", "true", take(), true);
    host.ended(&first);
    host.svc
        .adopt_workflow_workspace(&host.svc.host_scope(), WS + 1);
    let second = host.placed("k2", "true", handover(&first), true);
    let status = host.ended(&second);
    assert_eq!(status.state, TaskState::Succeeded, "{status:?}");
    host.holders_become(&[&second]);
    host.desk.release(&second, "place").unwrap();
    host.holders_become(&[]);
}

/// 오래전에 끝난 실행도 지워도 된다고 할 때까지 남는다. 결과를 옮겨 적는 쪽이 그때까지 읽는다. 요소를 쥔 실행은
/// 그 뒤에도 남아 요소를 돌려줄 수 있다.
#[test]
fn old_runs_are_deleted_only_once_it_is_allowed_and_not_while_they_hold_an_element() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let plain = host.run("k1", sh("true"));
    let holding = host.placed("k2", "true", take(), true);
    for run in [&plain, &holding] {
        host.finish(run, success());
    }
    host.holds(&holding);
    drop(host);

    let host = dirs.host();
    // 러너가 도는 동안에도 남는다.
    let later = host.run("k3", sh("true"));
    host.ended(&later);
    assert_eq!(host.desk.find("k1").unwrap(), Some(plain.clone()));
    assert_eq!(
        host.desk.status(&plain).unwrap().state,
        TaskState::Succeeded
    );

    host.svc.allow_run_cleanup();
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| host.desk.find("k1").unwrap().is_none()
    ));
    assert!(host.desk.status(&plain).is_err());
    // 얼마 전에 끝난 실행과 요소를 쥔 실행은 남는다.
    assert_eq!(host.desk.find("k3").unwrap(), Some(later));
    assert_eq!(host.desk.find("k2").unwrap(), Some(holding.clone()));
    host.holders_become(&[&holding]);
    host.desk.release(&holding, "place").unwrap();
    host.holders_become(&[]);
}

/// 취소는 러너가 시작하지 않은 실행에만 한다. 도는 실행과 끝난 실행은 그대로다.
#[test]
fn only_a_run_that_never_started_is_cancelled_as_unstarted() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let script = format!("echo x >> '{}'", dirs.at("log").display());
    let waiting = host.run("k1", sh(&script));
    assert!(host.desk.cancel_unstarted(&waiting).unwrap());
    assert_eq!(
        host.desk.status(&waiting).unwrap().state,
        TaskState::Cancelled
    );
    // 이미 취소한 것은 다시 취소하지 않는다.
    assert!(!host.desk.cancel_unstarted(&waiting).unwrap());
    // 바로 받을 수 있을 때만 받는 실행은 받지 못한 것으로 끝난다.
    let mut content = sh(&script);
    content["metadata"] = json!({"workflow_admission": "try"});
    let trying = host.run("k0", content);
    assert!(host.desk.cancel_unstarted(&trying).unwrap());
    assert!(matches!(
        host.desk.admission(&trying).unwrap(),
        Admission::Busy { .. }
    ));
    let status = host.desk.status(&trying).unwrap();
    assert_eq!(failure(&status).code, Some(FailureCode::AdmissionBusy));
    // 러너가 시작한다고 표시한 실행은 건드리지 않는다.
    let starting = host.run("k2", sh(&script));
    let mark = host.desk.scope.waker_hub().begin_start(WS, &starting);
    assert!(!host.desk.cancel_unstarted(&starting).unwrap());
    assert_eq!(host.desk.status(&starting).unwrap().state, TaskState::Ready);
    drop(mark);
    assert!(host.desk.cancel_unstarted(&starting).unwrap());
    host.svc.host_runner_start(&host.svc.host_scope());
    let run = host.run("k3", sh(&script));
    host.ended(&run);
    assert_eq!(dirs.lines("log"), 1);
}

#[path = "placed_together_tests.rs"]
mod placed_together;
