//! 실제 memory 저장소와 엔진 스레드로 본다. task 쪽만 가짜다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_contract::types::{TypeDefs, TypeSchema};
use tasty_memory::writer::MemoryAccess;
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryStore, MemoryValue, PutOpts, Scope};
use tasty_utils::local_path::LocalPathExt as _;
use tasty_workflow::*;

use crate::store::MemoryRuns;
use crate::view::*;
use crate::*;

const WAIT: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Tasks {
    contents: Mutex<BTreeMap<String, Value>>,
    /// 실행 id → (요청 키, 지금 모습).
    runs: Mutex<BTreeMap<String, (String, TaskRunReport)>>,
    down: AtomicBool,
}

fn report(state: TaskRunState, output: Option<Value>) -> TaskRunReport {
    TaskRunReport {
        state,
        attempt_id: None,
        output,
        session: None,
        error: None,
    }
}

impl Tasks {
    fn up(&self) -> std::result::Result<(), Unavailable> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Unavailable("down".into()));
        }
        Ok(())
    }

    fn end(&self, id: &str, state: TaskRunState, output: Option<Value>) {
        self.runs.lock().unwrap().get_mut(id).unwrap().1 = report(state, output);
    }
}

type Answer<T> = std::result::Result<T, Unavailable>;

impl TaskRuns for Tasks {
    fn save(&self, content: &Value) -> std::result::Result<String, SaveError> {
        let mut contents = self.contents.lock().unwrap();
        if let Some((id, _)) = contents.iter().find(|(_, c)| *c == content) {
            return Ok(id.clone());
        }
        let id = format!("task-{}", contents.len());
        contents.insert(id.clone(), content.clone());
        Ok(id)
    }

    fn pin(&self, task_id: &str) -> Answer<Option<PinnedTask>> {
        let known = self.contents.lock().unwrap().contains_key(task_id);
        Ok(known.then(|| PinnedTask {
            task_id: task_id.into(),
            version: "v1".into(),
        }))
    }

    fn contract(&self, task: &PinnedTask) -> Answer<TaskContract> {
        let contents = self.contents.lock().unwrap();
        let schema = |key: &str, default| {
            let found = contents[&task.task_id].get(key);
            found.map_or(default, |v| TypeSchema::from_json(v).unwrap())
        };
        Ok(TaskContract {
            types: TypeDefs::default(),
            input: schema("input_schema", TypeSchema::unit()),
            output: schema("output_schema", TypeSchema::json()),
            session: None,
        })
    }

    fn placeable(&self, _: &PinnedTask) -> Answer<std::result::Result<(), Refused>> {
        Ok(Ok(()))
    }

    fn request(&self, request: &RunRequest) -> Answer<String> {
        self.up()?;
        if let Some(id) = self.find(&request.key)? {
            return Ok(id);
        }
        let mut runs = self.runs.lock().unwrap();
        let id = format!("r-{}", runs.len());
        let fresh = report(TaskRunState::Running, None);
        runs.insert(id.clone(), (request.key.clone(), fresh));
        Ok(id)
    }

    fn find(&self, key: &str) -> Answer<Option<String>> {
        self.up()?;
        let runs = self.runs.lock().unwrap();
        let found = runs.iter().find(|(_, (k, _))| k == key);
        Ok(found.map(|(id, _)| id.clone()))
    }

    fn status(&self, task_run: &str) -> Answer<TaskRunReport> {
        self.up()?;
        Ok(self.runs.lock().unwrap()[task_run].1.clone())
    }

    fn exists(&self, task_run: &str) -> Answer<bool> {
        self.up()?;
        Ok(self.runs.lock().unwrap().contains_key(task_run))
    }

    fn cancel(&self, task_run: &str) -> Answer<()> {
        self.up()?;
        self.end(task_run, TaskRunState::Cancelled, None);
        Ok(())
    }

    fn retry(&self, task_run: &str) -> Answer<()> {
        self.up()?;
        self.end(task_run, TaskRunState::Running, None);
        Ok(())
    }

    fn release(&self, _task_run: &str, _field: &str) -> Answer<()> {
        self.up()
    }
}

struct Listener(Mutex<Sender<RunChange>>);

impl RunObserver for Listener {
    fn changed(&self, change: RunChange) {
        self.0.lock().unwrap().send(change).unwrap();
    }
}

struct World {
    memory: MemoryAccess,
    tasks: Arc<Tasks>,
    _dir: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryStore::open(&dir.path().join_local("memory.db")).unwrap();
        let store: Arc<Mutex<dyn MemoryStorage>> = Arc::new(Mutex::new(store));
        Self {
            memory: MemoryAccess::inline(store),
            tasks: Arc::default(),
            _dir: dir,
        }
    }

    fn service(&self) -> (WorkflowService, Receiver<RunChange>) {
        let (tx, rx) = channel();
        let listener = Arc::new(Listener(Mutex::new(tx)));
        let service = WorkflowService::new(self.memory.clone(), self.tasks.clone(), vec![listener]);
        (service, rx)
    }

    /// 띄우고 꺼진 동안의 것을 다 읽을 때까지 기다린다.
    fn started(&self) -> (WorkflowService, Receiver<RunChange>) {
        let (service, changes) = self.service();
        let (tx, rx) = channel();
        service
            .start(Box::new(move || tx.send(()).unwrap()))
            .unwrap();
        rx.recv_timeout(WAIT).unwrap();
        (service, changes)
    }

    fn read<T: Send + 'static>(
        &self,
        body: impl Fn(&dyn MemoryStorage) -> T + Send + Sync + 'static,
    ) -> T {
        self.memory.run_blocking(0, move |mem| body(mem)).unwrap()
    }

    fn view(&self, run_id: &str) -> WorkflowRun {
        let id = run_id.to_string();
        self.read(move |mem| read::run(mem, &id)).unwrap().unwrap()
    }

    fn submission(&self, definition: &Value, key: Option<&str>) -> Submission {
        Submission {
            run_id: WorkflowService::new_run_id(),
            prepared: Prepared::read(definition, &Value::Null, &*self.tasks).unwrap(),
            request_key: key.map(str::to_string),
            request_digest: key.map(|key| format!("digest of {key}")),
            created_by_surface: Some(3),
            local: false,
        }
    }

    fn submit(&self, service: &WorkflowService, definition: &Value) -> String {
        let submission = self.submission(definition, Some("key"));
        answer(|done| service.submit(submission, done))
            .unwrap()
            .run_id
    }

    fn finish(&self, service: &WorkflowService, run: &str, slot: &str, state: TaskRunState) {
        let task_run = self.slot(run, slot).task_run.unwrap();
        self.tasks.end(&task_run, state, Some(json!({})));
        assert!(notify(service, &task_run));
    }

    fn slot(&self, run: &str, slot: &str) -> SlotView {
        find(&self.view(run), slot)
    }
}

fn find(view: &WorkflowRun, slot: &str) -> SlotView {
    let mut slots = view.jobs.iter().flat_map(|j| &j.slots);
    slots.find(|s| s.id == slot).unwrap().clone()
}

type Reply<T> = std::result::Result<T, Error>;

fn answer<T: Send + 'static>(command: impl FnOnce(Done<T>)) -> Reply<T> {
    let (tx, rx) = channel();
    command(Box::new(move |result| tx.send(result).unwrap()));
    rx.recv_timeout(WAIT).unwrap()
}

fn notify(service: &WorkflowService, task_run: &str) -> bool {
    let (tx, rx) = channel();
    service.task_run_finished(task_run.into(), Box::new(move |ok| tx.send(ok).unwrap()));
    rx.recv_timeout(WAIT).unwrap()
}

fn workflow(slots: Value) -> Value {
    json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": slots}}]})
}

fn stop(service: &WorkflowService) {
    service.request_stop();
    let until = Instant::now() + WAIT;
    while !service.stopped() {
        assert!(Instant::now() < until, "the engine thread did not stop");
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_run_is_submitted_finished_and_announced_in_order() {
    let w = World::new();
    let (service, changes) = w.started();
    let run = w.submit(&service, &workflow(json!([{"id": "a", "task": {}}])));
    let opened = changes.recv_timeout(WAIT).unwrap();
    assert_eq!(
        (opened.run_id.as_str(), opened.state),
        (&*run, RunState::Open)
    );
    assert!(opened.jobs.is_empty());
    w.finish(&service, &run, "a", TaskRunState::Succeeded);
    let finished = changes.recv_timeout(WAIT).unwrap();
    assert_eq!(finished.state, RunState::Finished);
    assert_eq!(finished.request_key.as_deref(), Some("key"));
    assert_eq!(finished.jobs["main"]["state"], "succeeded");
    let read = w.read(|mem| read::change_by_request_key(mem, "key"));
    assert_eq!(read, Ok(Some(finished)));
    let view = w.view(&run);
    assert_eq!(view.created_by_surface, Some(3));
    assert_eq!(w.read(read::list).unwrap().runs, [view]);
    stop(&service);
}

#[test]
fn ends_missed_while_stopped_are_read_before_the_caller_is_told() {
    let w = World::new();
    let (service, _changes) = w.started();
    let run = w.submit(&service, &workflow(json!([{"id": "a", "task": {}}])));
    stop(&service);
    let task_run = w.slot(&run, "a").task_run.unwrap();
    w.tasks
        .end(&task_run, TaskRunState::Succeeded, Some(json!({})));

    let (service, _changes) = w.service();
    let (tx, rx) = channel();
    let (memory, id) = (w.memory.clone(), run.clone());
    let caught_up = move || {
        let state = memory.run_blocking(0, move |mem| read::run(mem, &id).unwrap().unwrap().state);
        tx.send(state.unwrap()).unwrap();
    };
    service.start(Box::new(caught_up)).unwrap();
    assert_eq!(rx.recv_timeout(WAIT), Ok(RunState::Finished));
    stop(&service);
}

#[test]
fn the_caller_is_not_told_while_the_task_side_does_not_answer() {
    let w = World::new();
    let (service, _changes) = w.started();
    let run = w.submit(&service, &workflow(json!([{"id": "a", "task": {}}])));
    stop(&service);

    w.tasks.down.store(true, Ordering::SeqCst);
    let (service, _changes) = w.service();
    let (tx, rx) = channel();
    service
        .start(Box::new(move || tx.send(()).unwrap()))
        .unwrap();
    let task_run = w.slot(&run, "a").task_run.unwrap();
    // 명령은 처리하지만 결과를 옮기지 못했으므로 알림을 다시 받아야 한다.
    assert!(!notify(&service, &task_run));
    assert!(rx.try_recv().is_err());
    w.tasks.down.store(false, Ordering::SeqCst);
    rx.recv_timeout(WAIT).unwrap();
    stop(&service);
}

/// 오래전에 끝난 실행의 기록.
fn put_old(w: &World, id: &str) {
    let record = json!({"record_format": "tasty.workflow_run/v2", "run_id": id, "created_at": 1,
        "finished_at": 1, "request_key": format!("key-{id}"), "state": "finished", "jobs": []});
    let key = format!("tasty.workflow.run.{id}");
    let put = move |mem: &mut dyn MemoryStorage| {
        let value = MemoryValue::Json(record.clone());
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            &key,
            &value,
            &PutOpts::default(),
        )
        .map(drop)
    };
    w.memory.run_blocking(0, put).unwrap().unwrap();
}

#[test]
fn old_runs_are_deleted_once_allowed_except_the_ones_still_needed() {
    let w = World::new();
    put_old(&w, "old");
    put_old(&w, "needed");
    let kept = |id: &'static str| w.read(move |mem| read::run(mem, id)).unwrap().is_some();

    let (service, _changes) = w.started();
    // 이 명령은 다 읽은 차례의 정리 뒤에 처리된다.
    let deletable = answer(|done| service.delete_run("old".into(), true, done));
    assert_eq!(deletable, Ok(vec!["old".to_string()]));
    assert!(kept("old"));
    service.allow_run_cleanup(Box::new(|| Ok(["key-needed".to_string()].into())));
    let until = Instant::now() + WAIT;
    while kept("old") {
        assert!(Instant::now() < until, "the old run was not deleted");
        tasty_utils::time::sleep(Duration::from_millis(20));
    }
    assert!(kept("needed"));
    stop(&service);
}

#[test]
fn nothing_is_deleted_while_the_needed_runs_are_unknown() {
    let w = World::new();
    put_old(&w, "old");
    let (service, _changes) = w.started();
    let (tx, asked) = channel();
    service.allow_run_cleanup(Box::new(move || {
        tx.send(()).unwrap();
        Err("not read yet".into())
    }));
    asked.recv_timeout(WAIT).unwrap();
    // 이 명령은 그 차례의 정리 뒤에 처리된다.
    let deletable = answer(|done| service.delete_run("old".into(), true, done));
    assert_eq!(deletable, Ok(vec!["old".to_string()]));
    stop(&service);
}

#[test]
fn a_stopped_engine_drops_commands_without_answering() {
    let w = World::new();
    let (service, _changes) = w.started();
    stop(&service);
    let submission = w.submission(&workflow(json!([{"id": "a", "task": {}}])), None);
    let (tx, rx) = channel::<()>();
    service.submit(submission, Box::new(move |_| tx.send(()).unwrap()));
    assert!(rx.recv_timeout(WAIT).is_err());
    assert!(w.read(read::list).unwrap().runs.is_empty());

    let (never, _changes) = w.service();
    never.request_stop();
    never.start(Box::new(|| panic!("not started"))).unwrap();
    assert!(never.stopped());
}

#[test]
fn slots_are_cancelled_retried_and_runs_deleted_by_command() {
    let w = World::new();
    let (service, _changes) = w.started();
    let slots = json!([{"id": "a", "task": {}}, {"id": "b", "task": {}}]);
    let run = w.submit(&service, &workflow(slots));
    let on = |slot: &str| (run.clone(), slot.to_string());
    let cancel = |slot| {
        let (run, slot) = on(slot);
        answer(|done| service.cancel_slot(run, slot, done))
    };
    cancel("a").unwrap();
    assert_eq!(w.slot(&run, "a").state, SlotState::Cancelled);
    let (id, slot) = on("a");
    answer(|done| service.retry_slot(id, slot, done)).unwrap();
    assert_eq!(w.slot(&run, "a").state, SlotState::Requested);
    let delete = |dry| answer(|done| service.delete_run(run.clone(), dry, done));
    assert!(matches!(delete(true), Err(Error::Refused { .. })));
    cancel("a").unwrap();
    cancel("b").unwrap();
    assert_eq!(delete(true), Ok(vec![run.clone()]));
    assert_eq!(w.read(read::list).unwrap().runs.len(), 1);
    assert_eq!(delete(false), Ok(vec![run.clone()]));
    assert_eq!(w.read(read::list).unwrap(), read::Listing::default());
    assert_eq!(delete(false), Err(Error::RunNotFound(run.clone())));
    stop(&service);
}

#[test]
fn a_task_run_and_a_task_lead_back_to_their_run() {
    let w = World::new();
    let (service, _changes) = w.started();
    let run = w.submit(&service, &workflow(json!([{"id": "a", "task": {}}])));
    let slot = w.slot(&run, "a");
    let SlotWork::Task(pinned) = slot.work else {
        panic!("a task slot");
    };
    let task_run = slot.task_run.unwrap();
    let address = w.read(move |mem| read::slot_of(mem, &task_run)).unwrap();
    let expected = read::SlotAddress {
        run_id: run.clone(),
        slot_id: "a".into(),
    };
    assert_eq!(address, Some(expected));
    let users = w.read(move |mem| read::runs_using_task(mem, &pinned.task_id));
    assert_eq!(users, Ok(vec![run]));
    assert_eq!(
        w.read(|mem| read::runs_using_task(mem, "other")),
        Ok(vec![])
    );
    stop(&service);
}

#[test]
fn slots_that_wait_for_an_unknown_result_are_blocked() {
    let w = World::new();
    let (service, _changes) = w.started();
    let definition = json!({"contract_version": 2, "jobs": [
        {"id": "first", "graph": {"tasks": [
            {"id": "a", "task": {}},
            {"id": "b", "task": {}, "depends_on": ["a"]},
            {"id": "c", "task": {}, "depends_on": ["b"]},
            {"id": "free", "task": {}},
            {"id": "after_free", "task": {}, "depends_on": ["free"]}]}},
        {"id": "second", "needs": ["first"], "graph": {"tasks": [{"id": "d", "task": {}}]}}]});
    let run = w.submit(&service, &definition);
    let blocked = |view: &WorkflowRun| -> Vec<String> {
        let slots = view.jobs.iter().flat_map(|j| &j.slots);
        let blocked = slots.filter(|s| s.blocked);
        blocked.map(|s| s.id.clone()).collect()
    };
    assert_eq!(blocked(&w.view(&run)), Vec::<String>::new());
    w.finish(&service, &run, "a", TaskRunState::Unknown);
    let view = w.view(&run);
    assert_eq!(find(&view, "a").state, SlotState::Unknown);
    assert_eq!(blocked(&view), ["b", "c", "d"]);
    stop(&service);
}

#[test]
fn edges_and_recovery_are_shown() {
    let w = World::new();
    let (service, _changes) = w.started();
    let slots = json!([
        {"id": "pick", "task": {"output_schema": {"type": "boolean"}}, "transitions": {
            "cases": [{"when": {"compare": {"op": "eq", "value": true}}, "to": ["yes"]}],
            "otherwise": ["no"]}},
        {"id": "yes", "task": {}, "on_failure": {"kind": "fallback", "task": "spare"}},
        {"id": "no", "task": {}},
        {"id": "spare", "task": {}},
        {"id": "end", "task": {}, "depends_on": ["yes"]}]);
    let run = w.submit(&service, &workflow(slots));
    let chosen = |view: &WorkflowRun| -> Vec<(String, Selection)> {
        let edges = view.edges.iter();
        edges
            .filter_map(|e| Some((e.to.clone(), e.selection?)))
            .collect()
    };
    let pending = Selection::Pending;
    assert_eq!(
        chosen(&w.view(&run)),
        [("yes".into(), pending), ("no".into(), pending)]
    );
    let pick = w.slot(&run, "pick").task_run.unwrap();
    w.tasks
        .end(&pick, TaskRunState::Succeeded, Some(json!(true)));
    assert!(notify(&service, &pick));
    assert_eq!(
        chosen(&w.view(&run)),
        [
            ("yes".into(), Selection::Selected),
            ("no".into(), Selection::NotSelected)
        ]
    );
    w.finish(&service, &run, "yes", TaskRunState::Failed);
    assert!(!w.slot(&run, "yes").recovered);
    w.finish(&service, &run, "spare", TaskRunState::Succeeded);
    let view = w.view(&run);
    assert!(find(&view, "yes").recovered);
    let kinds: Vec<(EdgeKind, &str)> = view.edges.iter().map(|e| (e.kind, &*e.to)).collect();
    assert!(kinds.contains(&(EdgeKind::Fallback, "spare")));
    assert!(kinds.contains(&(EdgeKind::DependsOn, "end")));
    let copy: WorkflowRun = serde_json::from_value(serde_json::to_value(&view).unwrap()).unwrap();
    assert_eq!(copy, view);
    stop(&service);
}

struct Counter(std::cell::Cell<u32>);

impl Host for Counter {
    fn now_ms(&self) -> u64 {
        1
    }

    fn new_key(&self) -> String {
        self.0.set(self.0.get() + 1);
        format!("k{}", self.0.get())
    }
}

/// 엔진이 메모리에서 따라간 열린 실행이 저장소를 훑은 것과 늘 같다. 하위 실행도 든다.
#[test]
fn the_followed_open_runs_match_the_records() {
    let w = World::new();
    let mut store = MemoryRuns::new(w.memory.clone());
    assert_eq!(store.open_runs(), None);
    store.follow_open_runs(open_runs(&store).unwrap().ids);
    let host = Counter(std::cell::Cell::new(0));
    let same = |store: &MemoryRuns, count: usize| {
        let scanned = open_runs(store).unwrap().ids;
        assert_eq!(store.open_runs(), Some(&scanned));
        assert_eq!(scanned.len(), count, "{scanned:?}");
    };
    let child = json!({"contract_version": 2, "jobs": [{"id": "main",
        "graph": {"tasks": [{"id": "inner", "task": {}}]}}]});
    let whole = workflow(json!([{"id": "outer", "call": {"definition": child, "job": "main"}}]));
    let run = {
        let mut engine = Engine::new(&mut store, Runners::this_machine(&*w.tasks), &host);
        engine.submit(&whole, &Value::Null, None).unwrap().run_id
    };
    same(&store, 2);
    let task_run = w.tasks.runs.lock().unwrap().keys().next().unwrap().clone();
    w.tasks
        .end(&task_run, TaskRunState::Succeeded, Some(json!({})));
    let open = store.open_runs().unwrap().clone();
    let mut engine = Engine::new(&mut store, Runners::this_machine(&*w.tasks), &host);
    let report = engine.reconcile_runs(&open).unwrap();
    assert!(report.finished_runs.contains(&run), "{report:?}");
    same(&store, 0);
}

/// 쓰기가 실패하면 무엇이 남았는지 모르므로 다음 확인이 저장소를 다시 훑는다.
#[test]
fn a_failed_write_makes_the_next_check_read_the_records_again() {
    let w = World::new();
    let mut store = MemoryRuns::new(w.memory.clone());
    store.follow_open_runs(BTreeSet::from(["w-1".to_string()]));
    let too_large = Value::String("x".repeat(store.entry_max_bytes() + 1));
    let key = "tasty.workflow.run.w-2".to_string();
    let refused = store.commit(vec![Write::Put {
        key,
        value: too_large,
    }]);
    assert!(refused.is_err());
    assert_eq!(store.open_runs(), None);
}

#[test]
fn a_run_that_finished_on_another_machine_is_shown_with_that_machine_and_its_outputs() {
    let there = World::new();
    let (service, _changes) = there.started();
    let definition = workflow(json!([{"id": "a", "task": {}}]));
    let run = there.submit(&service, &definition);
    let id = run.clone();
    let open = there.read(move |mem| read::finished(mem, &id)).unwrap();
    assert_eq!(open, Some(None));
    there.finish(&service, &run, "a", TaskRunState::Succeeded);
    let id = run.clone();
    let finished = there.read(move |mem| read::finished(mem, &id)).unwrap();
    let finished = finished.flatten().expect("a finished run");
    assert_eq!(there.view(&run).ran_on, None);
    assert_eq!(there.slot(&run, "a").output, None);
    stop(&service);

    let here = World::new();
    let (service, changes) = here.started();
    let arrived = Arrived {
        run_id: "moved".into(),
        request_key: "key".into(),
        request_digest: "digest of key".into(),
        prepared: Prepared::read(&definition, &Value::Null, &*here.tasks).unwrap(),
        finished,
        ran_on: "laptop".into(),
        recorded_at: 40,
    };
    answer(|done| service.keep_finished(arrived, done)).unwrap();
    let view = here.view("moved");
    let ran_on = view.ran_on.clone().expect("where it ran");
    assert_eq!(
        (ran_on.device_id.as_str(), ran_on.recorded_at),
        ("laptop", 40)
    );
    assert_eq!(find(&view, "a").output.unwrap().value, json!({}));
    assert!(here.tasks.runs.lock().unwrap().is_empty());

    // 오래전에 끝났어도 방금 받은 기록은 지우지 않는다.
    put_old(&here, "old");
    service.allow_run_cleanup(Box::new(|| Ok(BTreeSet::new())));
    let kept = |id: &'static str| here.read(move |mem| read::run(mem, id)).unwrap().is_some();
    let until = Instant::now() + WAIT;
    while kept("old") {
        assert!(Instant::now() < until, "the old run was not deleted");
        tasty_utils::time::sleep(Duration::from_millis(20));
    }
    assert!(kept("moved"));
    assert!(changes.try_recv().is_err(), "no change is announced");
    stop(&service);
}
