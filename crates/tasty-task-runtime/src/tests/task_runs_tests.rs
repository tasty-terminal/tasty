//! 창구로 요청한 실행이 실제 러너에서 도는 길. 다시 띄운 호스트는 같은 폴더의 저장소와 배정 표를 읽는다.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;
use tasty_agent::pool::{HeldRef, TakeRequest};
use tasty_memory::MemoryStore;
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::writer::MemoryAccess;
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
                let seq = std::sync::atomic::AtomicU64::new(0);
                let mut store = TaskStore::new(mem, HOST_OWNER, &seq);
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

fn sh(script: &str) -> Value {
    json!({"command": {"kind": "run", "command": ["sh", "-c", script]}})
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
    host.holds("t-graph");
    let refused = host.desk.release("t-graph", "place").unwrap_err();
    assert_eq!(refused, Unanswered("no task run t-graph".into()));
    assert_eq!(holders(host.svc.pools(), "dirs"), ["t-graph"]);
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

#[test]
fn a_run_is_not_deleted_on_request() {
    let dirs = Dirs::new();
    let host = dirs.stopped_host();
    let run = host.ended_holding("k1", success());
    for (cascade, force) in [(false, false), (true, false), (false, true), (true, true)] {
        let opts = tasty_agent::task::TaskDeleteOpts { cascade, force };
        let scope = host.svc.host_scope();
        let refused = host.svc.task_delete(&scope, WS, &run, opts);
        assert!(
            matches!(&refused, Err(AgentError::InvalidArgument(why)) if why.contains(&run)),
            "{refused:?}"
        );
    }
    assert_eq!(host.desk.find("k1").unwrap(), Some(run.clone()));
    host.desk.release(&run, "place").unwrap();
    assert!(holders(host.svc.pools(), "dirs").is_empty());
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
    content["placement"] = json!("network");
    let why = ends(host.asks("k2", content));
    assert_eq!(why.location.as_deref(), Some("/placement"));

    let content = sh("echo ${task.other.output}");
    let why = ends(host.asks("k3", content));
    assert_eq!(why.location.as_deref(), Some("/command"));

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

/// 오래전에 끝난 실행은 부팅 정리가 지운다. 요소를 쥔 실행은 남아 그 요소를 돌려줄 수 있다.
#[test]
fn old_runs_are_deleted_at_boot_unless_they_hold_an_element() {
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
    assert_eq!(host.desk.find("k1").unwrap(), None);
    assert!(host.desk.status(&plain).is_err());
    assert_eq!(host.desk.find("k2").unwrap(), Some(holding.clone()));
    host.holders_become(&[&holding]);
    host.desk.release(&holding, "place").unwrap();
    host.holders_become(&[]);
}
