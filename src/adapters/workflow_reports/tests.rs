use std::sync::Weak;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::{Value, json};
use tasty_memory::testing::faults::{Faults, FaultyStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryValue, PutOpts, Scope};

use super::*;

const WAIT: Duration = Duration::from_secs(20);

/// 받은 부름을 적고, 정한 횟수만큼 먼저 실패한다.
#[derive(Default)]
struct Reports {
    calls: Mutex<Vec<String>>,
    /// 앞으로 실패할 `report`의 수.
    failing: AtomicUsize,
    /// 앞으로 실패할 `entrusted`의 수.
    unlisted: AtomicUsize,
    /// 끝났다고 올리거나 잊으면 빠진다.
    entrusted: Mutex<Vec<String>>,
}

fn fails(left: &AtomicUsize) -> bool {
    left.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
        left.checked_sub(1)
    })
    .is_ok()
}

impl Reports {
    fn of(keys: &[&str]) -> Arc<Self> {
        let reports = Self::default();
        keys.iter().for_each(|key| reports.entrust(key));
        Arc::new(reports)
    }

    fn entrust(&self, key: &str) {
        self.entrusted.lock().unwrap().push(key.into());
    }

    fn drop_key(&self, key: &str) {
        self.entrusted.lock().unwrap().retain(|kept| kept != key);
    }

    /// 부름이 `expected`가 될 때까지 기다린다.
    fn until(&self, expected: &[&str]) {
        let until = Instant::now() + WAIT;
        while self.calls() != expected {
            let now = self.calls();
            assert!(Instant::now() < until, "{now:?} is not {expected:?}");
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
    }

    fn note(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl WorkflowReports for Reports {
    fn entrusted(&self) -> Result<Vec<String>, String> {
        if fails(&self.unlisted) {
            return Err("not read yet".into());
        }
        Ok(self.entrusted.lock().unwrap().clone())
    }

    fn report(&self, report: Report, needed: &BTreeSet<String>) -> Result<bool, String> {
        let failed = fails(&self.failing);
        let outcome = if failed { "lost" } else { "kept" };
        let mut call = format!("{outcome} {} {}", report.key, report.state);
        for (id, slot) in &report.slots {
            let read = if needed.contains(id) { "!" } else { "" };
            call.push_str(&format!(" {id}{read}={}", slot["state"].as_str().unwrap()));
        }
        self.note(call);
        assert_eq!(report.ended, report.state == "finished");
        if failed {
            return Err("the disk is full".into());
        }
        if report.ended {
            self.drop_key(&report.key);
        }
        Ok(true)
    }

    fn forget(&self, key: &str) -> Result<bool, String> {
        self.note(format!("forget {key}"));
        self.drop_key(key);
        Ok(true)
    }

    /// 시험의 실행은 id가 요청 키와 같다.
    fn not_taken(&self, key: &str, run_id: &str) -> Result<(), String> {
        assert_eq!(key, run_id);
        let failed = fails(&self.failing);
        self.note(format!("{} {key}", if failed { "lost" } else { "dropped" }));
        if failed {
            return Err("the disk is full".into());
        }
        self.drop_key(key);
        Ok(())
    }

    fn checked(&self) {
        self.note("checked".into());
    }
}

const RUNS: &str = "tasty.workflow.run.";

struct World {
    memory: MemoryAccess,
    faults: Arc<Faults>,
    every: Every,
    durable: bool,
    /// 자원을 받지 못해 시작하지 않은 실행.
    not_admitted: Arc<Mutex<Vec<String>>>,
    /// 앞으로 그것을 답하지 못할 횟수.
    unjudged: Arc<AtomicUsize>,
}

impl World {
    /// 다시 해 보는 간격은 짧고, 놓친 끝을 보는 간격은 시험 동안 오지 않는다.
    fn new() -> Self {
        // 도는 실행의 자리만 바뀌면 실행의 기록은 쓰지 않는다.
        let faults = Faults::default()
            .reading(RUNS)
            .listing(RUNS)
            .writing("tasty.workflow.");
        let faults = Arc::new(faults);
        let store = FaultyStore::new(faults.clone());
        Self {
            memory: MemoryAccess::inline(Arc::new(Mutex::new(store))),
            faults,
            every: Every {
                retry: Duration::from_millis(20),
                check: 10 * WAIT,
            },
            durable: true,
            not_admitted: Arc::default(),
            unjudged: Arc::default(),
        }
    }

    /// 놓친 끝을 자주 본다.
    fn looking() -> Self {
        let mut world = Self::new();
        world.every.check = Duration::from_millis(20);
        world
    }

    fn write(&self, body: impl Fn(&mut dyn MemoryStorage) + Send + Sync + 'static) {
        self.memory.run_blocking(0, body).unwrap();
    }

    fn put(&self, key: &str, value: Value) {
        let (key, value) = (key.to_string(), MemoryValue::Json(value));
        self.write(move |mem| {
            mem.put(
                HOST_OWNER,
                &Scope::Global,
                &key,
                &value,
                &PutOpts::default(),
            )
            .unwrap();
        });
    }

    fn delete(&self, key: &str) {
        let key = key.to_string();
        self.write(move |mem| {
            mem.delete(HOST_OWNER, &Scope::Global, &key, None).unwrap();
        });
    }

    /// job이 없는 실행의 기록. id는 요청 키와 같다.
    fn run(&self, key: &str, state: &str) {
        let record = json!({"record_format": "tasty.workflow_run/v2", "run_id": key,
            "created_at": 1, "request_key": key, "state": state, "jobs": []});
        self.put(&format!("{RUNS}{key}"), record);
    }

    fn started(&self, reports: &Arc<Reports>) -> ReportUp {
        let (memory, reports) = (self.memory.clone(), reports.clone());
        let (refused, unjudged) = (self.not_admitted.clone(), self.unjudged.clone());
        let judge: NotAdmitted = Arc::new(move |run_id| {
            if fails(&unjudged) {
                return Err("not read yet".into());
            }
            Ok(refused.lock().unwrap().iter().any(|id| id == run_id))
        });
        let up = ReportUp::with(memory, reports, self.durable, judge, self.every);
        up.start().unwrap();
        up
    }
}

fn change(key: Option<&str>, state: RunState) -> RunChange {
    RunChange {
        run_id: "w".into(),
        request_key: key.map(str::to_string),
        state,
        jobs: Default::default(),
        slots: Default::default(),
        read_outside: Default::default(),
        failed_runs: BTreeMap::new(),
    }
}

/// 확인을 마칠 때까지 기다린다.
fn check(up: &ReportUp) {
    let (tx, rx) = channel();
    up.check(Box::new(move || tx.send(()).unwrap()));
    rx.recv_timeout(WAIT).unwrap();
}

#[test]
fn changes_are_reported_in_order_and_a_failed_one_holds_the_ones_behind_it() {
    let world = World::new();
    let reports = Arc::new(Reports {
        failing: AtomicUsize::new(2),
        ..Default::default()
    });
    let up = world.started(&reports);
    up.changed(change(Some("a"), RunState::Open));
    up.changed(change(None, RunState::Finished));
    up.changed(change(Some("a"), RunState::Finished));
    up.changed(change(Some("b"), RunState::Open));
    reports.until(&[
        "lost a open",
        "lost a open",
        "kept a open",
        "kept a finished",
        "kept b open",
    ]);
}

#[test]
fn the_check_after_a_start_reports_ended_runs_and_forgets_absent_ones() {
    let world = World::new();
    world.run("ended", "finished");
    world.run("open", "open");
    let reports = Arc::new(Reports {
        unlisted: AtomicUsize::new(1),
        entrusted: Mutex::new(["ended", "open", "gone"].map(str::to_string).to_vec()),
        ..Default::default()
    });
    check(&world.started(&reports));
    assert_eq!(
        reports.calls(),
        ["kept ended finished", "forget gone", "checked"]
    );
}

#[test]
fn a_key_that_cannot_be_read_is_neither_forgotten_nor_counted_as_checked() {
    let world = World::new();
    world.run("ended", "finished");
    // 어느 키의 것인지 모르는 기록이 있으면 없다고 할 수 없다.
    let unreadable = "tasty.workflow.run.unreadable";
    world.put(unreadable, json!({"record_format": "other"}));
    let reports = Reports::of(&["ended", "gone"]);
    let up = world.started(&reports);
    let (tx, rx) = channel();
    up.check(Box::new(move || tx.send(()).unwrap()));
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(reports.calls(), ["kept ended finished"]);

    world.delete(unreadable);
    rx.recv_timeout(WAIT).unwrap();
    assert_eq!(
        reports.calls(),
        ["kept ended finished", "forget gone", "checked"]
    );
}

#[test]
fn the_thread_ends_with_the_last_sender() {
    let world = World::new();
    let reports = Arc::new(Reports::default());
    let gone: Weak<Reports> = Arc::downgrade(&reports);
    drop(world.started(&reports));
    drop(reports);
    let until = Instant::now() + WAIT;
    while gone.upgrade().is_some() {
        assert!(Instant::now() < until, "the reporting thread did not end");
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
}

/// 다시 시작한 뒤에 남지 않는 저장소에 실행이 없는 것은 원래의 기록을 보지 못한 것이다.
#[test]
fn a_store_that_does_not_survive_a_restart_forgets_no_key() {
    let mut world = World::looking();
    world.durable = false;
    let reports = Reports::of(&["gone"]);
    let up = world.started(&reports);
    check(&up);
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert_eq!(reports.calls(), ["checked"]);
    assert_eq!(reports.entrusted(), Ok(vec!["gone".to_string()]));
}

/// 켠 뒤의 확인을 마친 다음에도 알림 없이 끝난 실행을 찾고, 그때는 그 실행의 기록만 읽는다.
#[test]
fn a_missed_end_is_found_later_without_listing_the_runs() {
    let world = World::looking();
    world.run("a", "open");
    let reports = Reports::of(&["a"]);
    let up = world.started(&reports);
    check(&up);
    Faults::arm(&world.faults.prefix_lists, u32::MAX);
    world.run("a", "finished");
    reports.until(&["checked", "kept a finished"]);
    // 그 뒤에 접수한 실행은 엔진의 알림으로 id를 안다.
    reports.entrust("w");
    world.run("w", "finished");
    up.changed(change(Some("w"), RunState::Open));
    reports.until(&[
        "checked",
        "kept a finished",
        "kept w open",
        "kept w finished",
    ]);
}

#[test]
fn a_run_without_a_record_is_not_forgotten_after_the_first_check() {
    let world = World::looking();
    let reports = Reports::of(&[]);
    let up = world.started(&reports);
    check(&up);
    reports.entrust("late");
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert_eq!(reports.calls(), ["checked"]);
    drop(up);
}

/// 접수를 정하기 전의 변화는 올리지 않고, 놓친 끝을 보는 확인도 그 실행을 건너뛴다.
#[test]
fn an_undecided_run_is_reported_only_once_it_is_taken() {
    let world = World::looking();
    let reports = Reports::of(&[]);
    let up = world.started(&reports);
    check(&up);
    let mut before = vec!["checked"];
    for (removed, left) in [(true, false), (false, true)] {
        let deciding = up.undecided("w", Some("w"));
        reports.entrust("w");
        up.changed(change(Some("w"), RunState::Open));
        up.changed(change(Some("w"), RunState::Finished));
        world.run("w", "finished");
        tasty_utils::time::sleep(Duration::from_millis(200));
        assert_eq!(reports.calls(), before, "{removed}");
        if !left {
            world.delete(&format!("{RUNS}w"));
        }
        deciding.refused(removed);
        // 받지 않은 실행은 남아 있어도 올리지 않는다. 남지 않았으면 제출한 쪽이 떠났어도 키를 지운다.
        if removed {
            before.push("dropped w");
        }
        tasty_utils::time::sleep(Duration::from_millis(200));
        assert_eq!(reports.calls(), before, "{removed}");
        reports.drop_key("w");
    }
    let deciding = up.undecided("t", Some("t"));
    reports.entrust("t");
    let changed = |state| RunChange {
        run_id: "t".into(),
        ..change(Some("t"), state)
    };
    up.changed(changed(RunState::Open));
    up.changed(changed(RunState::Finished));
    drop(deciding);
    before.extend(["kept t open", "kept t finished"]);
    reports.until(&before);
}

/// job 하나가 `state`로 끝난 실행의 알림. id는 요청 키와 같다.
fn ended(key: &str, state: &str) -> RunChange {
    let result = json!({"state": state, "outputs": {}, "output_missing": []});
    RunChange {
        run_id: key.into(),
        jobs: [("main".to_string(), result)].into(),
        ..change(Some(key), RunState::Finished)
    }
}

/// 접수를 정하는 중에 꺼졌다 켜진 실행이 자원을 받지 못해 끝나면 결과가 아니다. 그런 것인지 읽지 못하면 다시 본다.
#[test]
fn a_run_that_ended_without_being_admitted_is_not_reported() {
    let world = World::new();
    world.not_admitted.lock().unwrap().push("busy".into());
    world.unjudged.store(1, Ordering::SeqCst);
    let reports = Reports::of(&["busy", "failed", "good"]);
    reports.failing.store(1, Ordering::SeqCst);
    let up = world.started(&reports);
    up.changed(ended("busy", "failed"));
    up.changed(ended("failed", "failed"));
    up.changed(ended("good", "succeeded"));
    reports.until(&[
        "lost busy",
        "dropped busy",
        "kept failed finished",
        "kept good finished",
    ]);
}

/// 실제 엔진이 끝을 저장하고도 알리지 못하는 순서.
mod lost_ends {
    use tasty_contract::types::{TypeDefs, TypeSchema};
    use tasty_workflow::{
        BundleRequest, CancelCause, PinnedTask, Place, Prepared, Refused, RunRequest, SaveError,
        TaskContract, TaskRunReport, TaskRunState, TaskRuns, Unavailable,
    };
    use tasty_workflow_runtime::{Submission, WorkflowService};

    use super::*;

    /// 실행마다의 (요청 키, 취소했는가). 취소하면 끝난다.
    #[derive(Default)]
    struct Tasks(Mutex<BTreeMap<String, (String, bool)>>);

    type Answer<T> = Result<T, Unavailable>;

    impl TaskRuns for Tasks {
        fn save(&self, _: &Value) -> Result<String, SaveError> {
            Ok("task".into())
        }
        fn pin(&self, task_id: &str) -> Answer<Option<PinnedTask>> {
            Ok(Some(PinnedTask {
                task_id: task_id.into(),
                version: "v1".into(),
            }))
        }
        fn contract(&self, _: &PinnedTask) -> Answer<TaskContract> {
            Ok(TaskContract {
                types: TypeDefs::default(),
                input: TypeSchema::unit(),
                output: TypeSchema::json(),
                session: None,
            })
        }
        fn placeable(&self, _: &PinnedTask) -> Answer<Result<Place, Refused>> {
            Ok(Ok(Place::Away { session: None }))
        }
        fn request(&self, request: &RunRequest) -> Answer<String> {
            let mut runs = self.0.lock().unwrap();
            let id = format!("r-{}", runs.len());
            runs.insert(id.clone(), (request.key.clone(), false));
            Ok(id)
        }
        fn entrust(&self, _: &BundleRequest) -> Answer<String> {
            unreachable!("no bundle is entrusted here")
        }
        fn find(&self, key: &str) -> Answer<Option<String>> {
            let runs = self.0.lock().unwrap();
            let found = runs.iter().find(|(_, (known, _))| known == key);
            Ok(found.map(|(id, _)| id.clone()))
        }
        fn status(&self, id: &str) -> Answer<TaskRunReport> {
            let cancelled = self.0.lock().unwrap()[id].1;
            Ok(TaskRunReport {
                state: if cancelled {
                    TaskRunState::Cancelled
                } else {
                    TaskRunState::Running
                },
                attempt_id: None,
                exit_code: None,
                output: None,
                session: None,
                error: None,
                slots: BTreeMap::new(),
            })
        }
        fn exists(&self, _: &str) -> Answer<bool> {
            Ok(true)
        }
        fn processes_ended(&self, _: &str) -> Answer<bool> {
            unreachable!("nothing is retried here")
        }
        fn cancel(&self, id: &str) -> Answer<()> {
            self.0.lock().unwrap().get_mut(id).unwrap().1 = true;
            Ok(())
        }
        fn fill(&self, _: &str, _: &Value) -> Answer<()> {
            unreachable!("nothing is filled here")
        }
        fn withdraw(&self, _: &str) -> Answer<bool> {
            unreachable!("no bundle is entrusted here")
        }
        fn cancel_slot(&self, _: &str, _: &str) -> Answer<()> {
            unreachable!("no bundle is entrusted here")
        }
        fn retry(&self, _: &str) -> Answer<()> {
            unreachable!("nothing is retried here")
        }
        fn release(&self, _: &str, _: &str) -> Answer<()> {
            Ok(())
        }
    }

    /// 엔진의 알림을 그대로 적는다.
    #[derive(Default)]
    struct Told(Mutex<Vec<RunChange>>);

    impl RunObserver for Told {
        fn changed(&self, change: RunChange) {
            self.0.lock().unwrap().push(change);
        }
    }

    fn wait<T: Send + 'static>(
        command: impl FnOnce(Box<dyn FnOnce(Result<T, tasty_workflow::Error>) + Send>),
    ) -> Result<T, tasty_workflow::Error> {
        let (tx, rx) = channel();
        command(Box::new(move |answer| tx.send(answer).unwrap()));
        rx.recv_timeout(WAIT).unwrap()
    }

    /// `tasks`를 자리로 둔 실행을 맡아 자리 `a`를 취소하고, 그것을 적는 쓰기에서 `fail`을 부른다. 엔진은 바뀐 것을
    /// 알리지 못하고, 뒤의 확인이 올린다. `before`는 그 전에 올라간 것, `after`는 확인이 올리는 것이다.
    fn the_change_is_reported_though(
        fail: impl Fn(&Faults) + Send + 'static,
        tasks: Value,
        before: &[&str],
        after: &str,
    ) {
        let before = [&["checked"], before].concat();
        let after = [before.as_slice(), &[after]].concat();
        let world = World::looking();
        let reports = Reports::of(&[]);
        let up = world.started(&reports);
        check(&up);
        let slots = tasks;
        let (tasks, told) = (Arc::new(Tasks::default()), Arc::new(Told::default()));
        let service = WorkflowService::new(
            world.memory.clone(),
            tasks.clone(),
            vec![told.clone(), Arc::new(up.clone())],
        );
        let (tx, rx) = channel();
        service
            .start(Box::new(move || tx.send(()).unwrap()))
            .unwrap();
        rx.recv_timeout(WAIT).unwrap();

        let definition = json!({"contract_version": 2, "jobs": [
            {"id": "main", "graph": {"tasks": slots}}]});
        let submission = Submission {
            run_id: "w-lost".into(),
            prepared: Prepared::read(&definition, &Value::Null, &*tasks).unwrap(),
            request_key: Some("k".into()),
            request_digest: None,
            created_by_surface: None,
            answering: Default::default(),
            local: false,
        };
        wait(|done| service.submit(submission, done)).unwrap();
        reports.until(&before);

        let faults = Arc::downgrade(&world.faults);
        // 첫 쓰기는 취소한 까닭만 적는다. 취소된 것은 그다음에 적는다.
        let noted = AtomicBool::new(false);
        *world.faults.on_write.lock().unwrap() = Some(Box::new(move || {
            if noted.swap(true, Ordering::AcqRel)
                && let Some(faults) = faults.upgrade()
            {
                fail(&faults);
            }
        }));
        let cancelled = wait(|done| {
            service.cancel_slot("w-lost".into(), "a".into(), CancelCause::Requested, done)
        });
        // 뒤의 확인은 맡은 키만 읽는다. 엔진이 적고 되읽는 동안 확인이 끼어들면 도중의 상태를 먼저 올리거나 심어 둔
        // 읽기 실패를 대신 받는다. 제품도 제출을 처리하는 동안에는 그 키를 맡은 것으로 내지 않는다.
        reports.entrust("k");
        reports.until(&after);
        // 올라간 것은 엔진의 알림이 아니라 뒤의 확인이 읽은 것이다.
        let told = told.0.lock().unwrap().len();
        assert_eq!(told, before.len() - 1, "{cancelled:?}");
        *world.faults.on_write.lock().unwrap() = None;
        service.request_stop();
    }

    fn the_end_is_reported_though(fail: impl Fn(&Faults) + Send + 'static) {
        let alone = json!([{"id": "a", "task": {}}]);
        the_change_is_reported_though(fail, alone, &["kept k open"], "kept k finished a=cancelled");
    }

    #[test]
    fn the_states_of_an_open_run_could_not_be_read_back() {
        the_change_is_reported_though(
            |faults| Faults::arm(&faults.key_reads, 1),
            json!([{"id": "a", "task": {}}, {"id": "b", "task": {}}]),
            &["kept k open", "kept k open a=requested b=requested"],
            "kept k open a=cancelled b=requested",
        );
    }

    #[test]
    fn the_ended_run_could_not_be_read_back() {
        the_end_is_reported_though(|faults| Faults::arm(&faults.key_reads, 1));
    }

    #[test]
    fn the_write_of_the_end_was_stored_but_answered_with_a_failure() {
        the_end_is_reported_though(|faults| Faults::arm(&faults.batches_stored_unknown, 1));
    }
}

/// 자리가 둘인 실행은 자리의 상태를 맡긴 쪽이 읽는 자리의 표시와 함께 올린다.
#[test]
fn the_states_of_several_tasks_are_reported_with_the_ones_read_outside() {
    let world = World::new();
    let reports = Reports::of(&[]);
    let up = world.started(&reports);
    check(&up);
    reports.entrust("w");
    let slot = |state: &str| {
        let slot: SlotReport = serde_json::from_value(json!({ "state": state })).unwrap();
        slot
    };
    let moved = |a: &str, b: &str| RunChange {
        slots: [("a".to_string(), slot(a)), ("b".to_string(), slot(b))].into(),
        read_outside: ["a".to_string()].into(),
        ..change(Some("w"), RunState::Open)
    };
    up.changed(moved("requested", "pending"));
    up.changed(moved("succeeded", "requested"));
    let told = [
        "checked",
        "kept w open a!=requested b=pending",
        "kept w open a!=succeeded b=requested",
    ];
    reports.until(&told);
}

/// 직접 물은 답도 올리는 것과 같은 크기 안에 들고, 맡긴 쪽이 읽는 출력이 남는다.
#[test]
fn an_asked_report_fits_in_one_result() {
    let bytes = usize::try_from(REPORT_BYTES).unwrap() * 3 / 5;
    let big: SlotReport = serde_json::from_value(
        json!({"state": "succeeded", "output": {"value": "x".repeat(bytes)}}),
    )
    .unwrap();
    let report = asked(
        RunChange {
            slots: [("a".to_string(), big.clone()), ("b".to_string(), big)].into(),
            read_outside: ["b".to_string()].into(),
            ..change(Some("w"), RunState::Finished)
        },
        BTreeMap::new(),
    );
    assert!(report.slots["a"]["output"].is_null());
    assert!(report.slots["b"]["output"].is_object());
}

/// 실패한 까닭에 붙은 표준 출력과 표준 오류는 떼고, 출력의 끝부분은 따로 싣는다.
#[test]
fn a_reported_failure_keeps_what_the_task_printed_apart_from_the_reason() {
    for (said, sent) in [
        (
            "Run exited with code 3\n--- stdout ---\nsecret\n--- stderr ---\nsecret",
            "Run exited with code 3",
        ),
        (
            "preprocess: exited with code 1; stderr: secret",
            "preprocess: exited with code 1",
        ),
        ("agent_exited: it is gone", "agent_exited: it is gone"),
    ] {
        let slot: SlotReport = serde_json::from_value(json!({"state": "failed", "exit_code": 3,
            "error": {"stage": "execution", "message": said, "exit_code": 3}}))
        .unwrap();
        let printed = json!({"stderr": {"text": "secret", "truncated": false, "dropped_bytes": 0}});
        let ended = RunChange {
            slots: [("a".to_string(), slot)].into(),
            ..change(Some("w"), RunState::Finished)
        };
        let report = asked(ended, [("a".to_string(), printed.clone())].into());
        assert_eq!(report.slots["a"][STREAMS], printed);
        assert_eq!(report.slots["a"]["error"]["message"], sent);
        assert_eq!(report.slots["a"]["exit_code"], 3);
    }
}
