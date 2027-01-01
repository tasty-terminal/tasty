//! 한 머신에 함께 맡긴 task 마다의 상태를 받아 두고, 아직 없던 값을 채우고, 그 가운데 하나를 취소한다.

use std::sync::atomic::{AtomicBool, AtomicUsize};

use super::*;

/// 시험이 정한 만큼 나아간 것으로 답하는 머신 하나.
#[derive(Default)]
struct Far {
    /// 지금 받을 자리가 없다.
    full: AtomicBool,
    /// 결과를 기다린다고 알린 요청 키. 회차마다 하나다.
    keys: Mutex<Vec<String>>,
    /// 회차마다의 지금. 없으면 올라온 것이 없다.
    progress: Mutex<Vec<Progress>>,
    /// 채우기의 (요청 키, 값).
    fills: Mutex<Vec<(String, Value)>>,
    /// 앞으로 실패할 채우기의 수.
    fails: AtomicUsize,
    /// 있으면 이 번째 채우기가 실패한다.
    breaks_at: Mutex<Option<usize>>,
    /// 채우기의 답이 오지 않고 있다.
    slow: AtomicBool,
    /// 취소한 자리.
    cancels: Mutex<Vec<String>>,
    /// 있으면 실행은 끝났고 올라오던 결과는 사라졌다. 물으면 이것으로 답한다.
    only_there: Mutex<Option<Report>>,
    /// 끝난 실행의 프로세스가 아직 남아 있다.
    unsettled: AtomicBool,
    submits: AtomicUsize,
}

impl Far {
    fn now(&self, progress: Progress) {
        self.progress.lock().unwrap().push(progress);
    }

    fn goes_on(&self, progress: Progress) {
        *self.progress.lock().unwrap().last_mut().unwrap() = progress;
    }

    fn fills(&self) -> Vec<(String, Value)> {
        self.fills.lock().unwrap().clone()
    }

    fn key(&self, attempt: usize) -> String {
        self.keys.lock().unwrap()[attempt].clone()
    }
}

impl WorkflowNodes for Far {
    fn is_master(&self) -> bool {
        true
    }

    fn choose(&self, _: &Needs, _: bool) -> Result<placement::Choice, String> {
        let one = placement::Candidate {
            device_id: "id-a".into(),
            name: "a".into(),
        };
        let full = self.full.load(Ordering::SeqCst);
        Ok(placement::Choice {
            ready: if full { Vec::new() } else { vec![one] },
            notes: Vec::new(),
        })
    }

    fn submit(&self, _: &str, _: &str, _: &Value) -> Result<Submitted, Failure> {
        self.submits.fetch_add(1, Ordering::SeqCst);
        Ok(Submitted::Accepted)
    }

    fn find(&self, _: &str, _: &str) -> Result<Found, Failure> {
        Ok(Found::Here)
    }

    fn read(&self, _: &str, _: &str) -> Result<Option<Value>, Failure> {
        let ended = self.only_there.lock().unwrap().is_some();
        let state = if ended { "finished" } else { "running" };
        Ok(Some(
            json!({"workflow": {"state": state, "jobs": []}, "task_runs": {}}),
        ))
    }

    fn read_report(&self, _: &str, _: &str) -> Result<Option<Report>, Failure> {
        Ok(self.only_there.lock().unwrap().clone())
    }

    fn cancel(&self, _: &str, _: &str, _: placement::Stop) -> Result<(), Failure> {
        Ok(())
    }

    fn fill(&self, _: &str, key: &str, inputs: &Value) -> Result<(), Failure> {
        let filled = (key.to_string(), inputs.clone());
        self.fills.lock().unwrap().push(filled);
        holds_by_every(Instant::now() + WAIT, Duration::from_millis(5), |_| {
            !self.slow.load(Ordering::SeqCst)
        });
        let nth = self.fills.lock().unwrap().len() - 1;
        if *self.breaks_at.lock().unwrap() == Some(nth) {
            return Err(Failure::NoAnswer("the hub went down".into()));
        }
        let failing = self
            .fails
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        match failing {
            Ok(_) => Err(Failure::NotSent("the hub is down".into())),
            Err(_) => Ok(()),
        }
    }

    fn answer_slot(&self, _: &str, _: &str, _: &str, _: &Value) -> Result<Value, Failure> {
        Err(Failure::NotSent("no answering host".into()))
    }

    fn cancel_slot(&self, _: &str, _: &str, slot: &str) -> Result<(), Failure> {
        self.cancels.lock().unwrap().push(slot.into());
        Ok(())
    }

    fn possible(&self, _: &Needs) -> Result<(), String> {
        Ok(())
    }

    fn settled(&self, _: &str, _: &str) -> Result<bool, Failure> {
        Ok(!self.unsettled.load(Ordering::SeqCst))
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

impl WorkflowResults for Far {
    fn expect(&self, _: &str, key: &str) -> Result<(), String> {
        let mut keys = self.keys.lock().unwrap();
        if !keys.iter().any(|known| known == key) {
            keys.push(key.into());
        }
        Ok(())
    }

    fn progress(&self, key: &str) -> Result<Progress, String> {
        let keys = self.keys.lock().unwrap();
        let at = keys.iter().position(|known| known == key);
        let progress = self.progress.lock().unwrap();
        let now = at.and_then(|at| progress.get(at)).cloned();
        Ok(now.unwrap_or(Progress::Open(None)))
    }

    fn wait(&self, key: &str, _: Duration) -> Result<Progress, String> {
        tasty_utils::time::sleep(Duration::from_millis(10));
        self.progress(key)
    }

    fn on_the_way(&self, _: &str, _: &str) -> Result<bool, Failure> {
        Ok(self.only_there.lock().unwrap().is_none())
    }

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

    fn done(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// 나아갔다는 알림을 센다.
#[derive(Default)]
struct Watching(Mutex<Vec<String>>);

impl crate::RunWatcher for Watching {
    fn finished(&self, _: &str, done: Box<dyn FnOnce(bool) + Send>) {
        done(true);
    }

    fn progressed(&self, task_run: &str) {
        self.0.lock().unwrap().push(task_run.into());
    }
}

struct Bench {
    dirs: Dirs,
    host: Host,
    far: Arc<Far>,
    watching: Arc<Watching>,
}

impl Bench {
    fn new() -> Self {
        Self::on(Dirs::host)
    }

    fn on(host: impl FnOnce(&Dirs) -> Host) -> Self {
        let dirs = Dirs::new();
        let mut host = host(&dirs);
        let far = Arc::new(Far::default());
        host.svc = host.svc.with_network(far.clone(), far.clone());
        let watching = Arc::new(Watching::default());
        host.svc.set_run_watcher(watching.clone());
        Self {
            dirs,
            host,
            far,
            watching,
        }
    }

    /// `a` 다음에 `b` 를 돌리고 `a` 의 출력을 이 머신이 읽는 실행.
    fn entrusted(&self) -> String {
        let task = |opens| {
            let (task_id, version) = self.host.definition(sh("true"));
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
        let slots = json!([{"id": "a", "task": "?", "read_outside": true},
            {"id": "b", "task": "?", "depends_on": ["a"]}]);
        let asked = BundleRequest {
            key: "k1".into(),
            definition: json!({"contract_version": 2,
                "jobs": [{"id": "main", "graph": {"tasks": slots}}]}),
            tasks: [("a".into(), task(true)), ("b".into(), task(false))].into(),
            inputs: json!({}),
            elements: BTreeMap::new(),
            again: false,
        };
        self.host.desk.entrust(asked).unwrap()
    }

    fn status(&self, run: &str) -> RunStatus {
        self.host.desk.status(run).unwrap()
    }

    fn until(&self, run: &str, what: impl Fn(&RunStatus) -> bool) -> RunStatus {
        let mut last = self.status(run);
        let there = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
            last = self.status(run);
            what(&last)
        });
        assert!(there, "{last:?}");
        last
    }

    fn placed(&self) {
        assert!(holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(10),
            |_| self.far.submits.load(Ordering::SeqCst) > 0
        ));
    }

    /// 창구가 받을 때까지 다시 채운다. 받지 않은 답은 모두 아직 전하지 못했다는 것이다.
    fn filled(&self, run: &str, inputs: &Value) {
        let mut last = Ok(());
        let there = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
            last = self.host.desk.fill(run, inputs);
            last.is_ok()
        });
        assert!(there, "{last:?}");
    }
}

fn slot(state: &str) -> Value {
    json!({ "state": state })
}

fn of(ended: bool, a: Value, b: Value) -> Report {
    Report {
        key: String::new(),
        state: "?".into(),
        ended,
        jobs: BTreeMap::new(),
        too_large: None,
        slots: [("a".to_string(), a), ("b".to_string(), b)].into(),
    }
}

/// 도는 동안의 상태가 보이고 알림이 간다. 끝난 뒤에는 호스트를 다시 띄워도 남는다.
#[test]
fn the_state_of_each_task_is_kept_while_it_runs_and_after_it_ended() {
    let bench = Bench::new();
    let first = json!({"state": "succeeded", "output": {"value": 7}});
    let running = of(false, first.clone(), slot("requested"));
    bench.far.now(Progress::Open(Some(running.clone())));
    let run = bench.entrusted();
    let status = bench.until(&run, |status| !status.slots.is_empty());
    assert_eq!(status.slots, running.slots);
    assert_eq!(status.state, TaskState::Running);
    let told = || bench.watching.0.lock().unwrap().clone();
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| told() == [run.clone()]
    ));

    // 자리 하나가 실패해도 맡긴 실행은 끝난 것이고 출력은 없다.
    let ended = of(true, first, slot("failed"));
    bench.far.goes_on(Progress::Ended(ended.clone()));
    let status = bench.host.ended(&run);
    assert_eq!(status.state, TaskState::Succeeded, "{status:?}");
    assert_eq!(
        (status.output, &status.slots),
        (Some(Value::Null), &ended.slots)
    );
    drop(bench.host);
    let again = bench.dirs.stopped_host();
    assert_eq!(again.desk.status(&run).unwrap().slots, ended.slots);
}

/// 새 회차의 상태에는 앞 회차의 것이 섞이지 않는다.
#[test]
fn a_new_attempt_starts_without_the_states_of_the_last_one() {
    let bench = Bench::new();
    let running = of(false, slot("succeeded"), slot("requested"));
    bench.far.now(Progress::Open(Some(running.clone())));
    let run = bench.entrusted();
    let first = bench.until(&run, |status| !status.slots.is_empty());

    bench.far.goes_on(Progress::Stopped);
    let second = bench.until(&run, |status| {
        // 회차가 바뀌기 전에는 앞 회차의 것이거나 비어 있다.
        let old = status.attempt_id == first.attempt_id;
        assert!(status.slots.is_empty() || (old && status.slots == running.slots));
        !old
    });
    assert!(second.slots.is_empty());
    let running = of(false, slot("requested"), slot("pending"));
    bench.far.now(Progress::Open(Some(running.clone())));
    let status = bench.until(&run, |status| !status.slots.is_empty());
    assert_eq!(status.attempt_id, second.attempt_id);
    assert_eq!(status.slots, running.slots);
    assert_ne!(bench.far.key(0), bench.far.key(1));
}

/// 자리마다의 상태를 저장하지 못하는 동안에는 끝났다고 적지 않는다.
#[test]
fn the_end_waits_until_the_states_are_stored() {
    let faults = Arc::new(Faults::default().writing("tasty.agent.slots."));
    Faults::arm(&faults.key_writes, 2);
    let bench = Bench::on(|dirs| {
        let host = dirs.host_on(FaultyStore::new(faults.clone()));
        host.svc.host_runner_start(&host.svc.host_scope());
        host
    });
    let ended = of(true, slot("succeeded"), slot("succeeded"));
    bench.far.now(Progress::Ended(ended.clone()));
    let run = bench.entrusted();
    let status = bench.host.ended(&run);
    assert_eq!(status.state, TaskState::Succeeded, "{status:?}");
    assert_eq!(status.slots, ended.slots);
    assert_eq!(faults.key_writes.load(Ordering::SeqCst), 0);
}

/// 값은 따로 전하고, 전한 뒤에 다시 물으면 받았다고 답한다. 실패하면 다시 보내고 새 회차에는 새로 보낸다.
#[test]
fn values_are_sent_aside_until_they_arrive_and_again_to_a_new_attempt() {
    let bench = Bench::new();
    bench.far.now(Progress::Open(None));
    bench.far.full.store(true, Ordering::SeqCst);
    let run = bench.entrusted();
    let x = json!({"x": {"state": "succeeded", "output": {"value": 1}}});
    let early = bench.host.desk.fill(&run, &x);
    assert!(early.is_err_and(|why| why.0.contains("no machine")));
    bench.far.full.store(false, Ordering::SeqCst);
    bench.placed();

    bench.far.fails.store(1, Ordering::SeqCst);
    bench.filled(&run, &x);
    let first = bench.far.key(0);
    let sent = (first.clone(), x.clone());
    assert_eq!(bench.far.fills(), [sent.clone(), sent.clone()]);
    // 닿은 것을 알린 다음에 답이 바뀐다.
    assert_eq!(
        *bench.watching.0.lock().unwrap(),
        std::slice::from_ref(&run)
    );

    // 답을 기다리는 동안 같은 값을 또 보내지 않는다.
    let both = json!({"x": x["x"], "y": {"state": "failed"}});
    bench.far.slow.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        assert!(bench.host.desk.fill(&run, &both).is_err());
        tasty_utils::time::sleep(Duration::from_millis(30));
    }
    assert_eq!(bench.far.fills()[2..], [(first, both.clone())]);
    bench.far.slow.store(false, Ordering::SeqCst);
    let told = || bench.watching.0.lock().unwrap().len() == 2;
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| told()
    ));

    // 닿은 것을 확인하기 전에 회차가 바뀌었다.
    let old = bench.status(&run).attempt_id;
    bench.far.goes_on(Progress::Stopped);
    bench.until(&run, |status| status.attempt_id != old);
    let submitted = || bench.far.submits.load(Ordering::SeqCst) == 2;
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| submitted()
    ));
    bench.filled(&run, &both);
    let second = bench.far.key(1);
    assert_eq!(bench.far.fills()[3..], [(second, both)]);
}

/// 요청 하나에 다 들지 않는 값은 나눠 보내고 출력을 버리지 않는다. 가다가 끊기면 닿은 것은 두고 나머지만 다시
/// 보낸다. 새 회차에는 모두 다시 보낸다.
#[test]
fn values_too_large_for_one_request_are_sent_in_parts() {
    let limit = tasty_network_nodes::upward::REPORT_BYTES;
    let value = "x".repeat(usize::try_from(limit).unwrap() / 4);
    let outcome = json!({"state": "succeeded", "output": {"value": value}});
    let names = ["x1", "x2", "x3", "x4", "x5"];
    let all: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| ((*name).to_string(), outcome.clone()))
        .collect();
    let all = Value::Object(all);
    let bench = Bench::new();
    bench.far.now(Progress::Open(None));
    let run = bench.entrusted();
    bench.placed();

    // 첫 요청은 닿고 둘째가 끊긴다.
    *bench.far.breaks_at.lock().unwrap() = Some(1);
    bench.filled(&run, &all);
    let fits = |sent: &[(String, Value)]| {
        for (_, part) in sent {
            assert!(part.to_string().len() as u64 <= limit);
            let part = part.as_object().unwrap();
            assert!(part.values().all(|sent| *sent == outcome));
        }
    };
    let of = |sent: &(String, Value)| -> Vec<String> {
        sent.1.as_object().unwrap().keys().cloned().collect()
    };
    let sent = bench.far.fills();
    fits(&sent);
    // 끊긴 둘째를 다시 보내고, 닿은 첫째는 다시 보내지 않는다.
    assert_eq!(
        sent.len(),
        3,
        "{:?}",
        sent.iter().map(of).collect::<Vec<_>>()
    );
    assert_eq!(of(&sent[1]), of(&sent[2]));
    let mut arrived = [of(&sent[0]), of(&sent[2])].concat();
    arrived.sort();
    assert_eq!(arrived, names);

    let old = bench.status(&run).attempt_id;
    bench.far.goes_on(Progress::Stopped);
    bench.until(&run, |status| status.attempt_id != old);
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| bench.far.submits.load(Ordering::SeqCst) == 2
    ));
    bench.filled(&run, &all);
    let again = bench.far.fills().split_off(3);
    fits(&again);
    let mut arrived: Vec<String> = again.iter().flat_map(of).collect();
    arrived.sort();
    assert_eq!(arrived, names);
    assert!(again.iter().all(|(key, _)| *key == bench.far.key(1)));
}

/// 앞에 보낸 것이 닿았어도 더 담긴 값은 닿은 것으로 보지 않는다.
#[test]
fn values_added_after_the_last_ones_arrived_are_sent_too() {
    let bench = Bench::new();
    bench.far.now(Progress::Open(None));
    let run = bench.entrusted();
    bench.placed();
    let x = json!({"x": {"state": "failed"}});
    let told = || bench.watching.0.lock().unwrap().len() == 1;
    // 접수가 저장되기 전에는 보내지 않으므로 보낼 때까지 부른다. 닿은 답은 확인하지 않고 둔다.
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| {
            if bench.far.fills().is_empty() {
                assert!(bench.host.desk.fill(&run, &x).is_err());
            }
            told()
        }
    ));
    let both = json!({"x": x["x"], "y": {"state": "failed"}});
    assert!(bench.host.desk.fill(&run, &both).is_err());
    bench.filled(&run, &both);
    // 이미 닿은 것은 다시 보내지 않는다.
    let y = json!({"y": {"state": "failed"}});
    assert_eq!(bench.far.fills().last().unwrap().1, y);
}

/// 어느 머신도 맡지 않은 실행은 거두고, 맡은 실행의 task 는 그 머신에서만 취소한다.
#[test]
fn a_run_is_taken_back_only_before_a_machine_has_it() {
    let bench = Bench::new();
    bench.far.full.store(true, Ordering::SeqCst);
    let run = bench.entrusted();
    bench.host.until(&run, |state| *state == TaskState::Running);
    let early = bench.host.desk.cancel_slot(&run, "b");
    assert!(early.is_err_and(|why| why.0.contains("no machine")));
    assert_eq!(bench.host.desk.cancel_unplaced(&run), Ok(true));
    assert_eq!(bench.status(&run).state, TaskState::Cancelled);
    assert_eq!(bench.host.desk.cancel_unplaced(&run), Ok(false));
    bench.far.full.store(false, Ordering::SeqCst);
    tasty_utils::time::sleep(Duration::from_millis(300));
    assert_eq!(bench.far.submits.load(Ordering::SeqCst), 0);

    let bench = Bench::new();
    let run = bench.entrusted();
    bench.placed();
    assert_eq!(bench.host.desk.cancel_unplaced(&run), Ok(false));
    let cancelled = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
        bench.host.desk.cancel_slot(&run, "b").is_ok()
    });
    assert!(cancelled);
    assert_eq!(*bench.far.cancels.lock().unwrap(), ["b"]);
    assert_eq!(bench.status(&run).state, TaskState::Running);
}

/// 올라오던 결과가 사라져도 맡은 머신에 물어 자리마다의 상태까지 받는다.
#[test]
fn a_result_that_got_lost_is_read_with_the_state_of_each_task() {
    let bench = Bench::new();
    let ended = of(true, slot("succeeded"), slot("failed"));
    *bench.far.only_there.lock().unwrap() = Some(ended.clone());
    let run = bench.entrusted();
    let status = bench.host.ended(&run);
    assert_eq!(status.state, TaskState::Succeeded, "{status:?}");
    assert_eq!(status.slots, ended.slots);
}

/// 자리가 모두 끝났다고 올라와도, 맡은 머신이 프로세스까지 정리하기 전에는 프로세스가 끝났다고 답하지 않는다.
#[test]
fn the_processes_of_an_entrusted_run_are_not_ended_until_the_machine_settles() {
    let bench = Bench::new();
    bench.far.unsettled.store(true, Ordering::SeqCst);
    let ended = of(true, slot("succeeded"), slot("succeeded"));
    bench.far.now(Progress::Ended(ended));
    let run = bench.entrusted();
    let status = bench.host.ended(&run);
    assert_eq!(status.state, TaskState::Succeeded, "{status:?}");
    let gone = || bench.host.desk.processes_ended(&run).unwrap();
    for _ in 0..10 {
        assert!(!gone());
        tasty_utils::time::sleep(Duration::from_millis(30));
    }
    bench.far.unsettled.store(false, Ordering::SeqCst);
    assert!(holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(10),
        |_| gone()
    ));
}

/// 큰 상태에서는 이 머신이 읽지 않는 출력부터 뺀다. 다 빼도 크면 저장할 수 없으므로 실패다.
#[test]
fn states_too_large_to_keep_lose_the_outputs_nobody_reads_here_first() {
    let big = |bytes: usize| json!({"state": "succeeded", "output": {"value": "x".repeat(bytes)}});
    let half = usize::try_from(tasty_network_nodes::upward::REPORT_BYTES).unwrap() * 3 / 5;
    let bench = Bench::new();
    bench
        .far
        .now(Progress::Ended(of(true, big(half), big(half))));
    let run = bench.entrusted();
    let status = bench.host.ended(&run);
    assert_eq!(status.slots["a"], big(half));
    assert_eq!(status.slots["b"], slot("succeeded"));

    let bench = Bench::new();
    let endless = json!({"state": "failed", "error": "x".repeat(2 * half)});
    bench
        .far
        .now(Progress::Ended(of(true, endless, slot("failed"))));
    let run = bench.entrusted();
    let status = bench.host.ended(&run);
    assert!(
        matches!(status.state, TaskState::Failed { .. }),
        "{:?}",
        status.state
    );
    assert!(status.slots.is_empty());
}

/// 저장소의 기록 하나가 결과 하나보다 작게 정해져 있으면 그 크기에 맞춘다.
#[test]
fn the_kept_states_fit_an_entry_of_the_store() {
    let bench = Bench::on(|dirs| {
        let config = tasty_memory::MemoryConfig {
            entry_max_bytes: 64 * 1024,
            ..Default::default()
        };
        let store = MemoryStore::open_with_config(&dirs.at("mem.db"), config).unwrap();
        let host = dirs.host_on(store);
        host.svc.host_runner_start(&host.svc.host_scope());
        host
    });
    let big = json!({"state": "succeeded", "output": {"value": "x".repeat(40 * 1024)}});
    let ended = of(true, big.clone(), big.clone());
    bench.far.now(Progress::Ended(ended));
    let run = bench.entrusted();
    let status = bench.host.ended(&run);
    assert_eq!(status.slots["a"], big);
    assert_eq!(status.slots["b"], slot("succeeded"));
}

/// 실행을 지우면 저장한 상태도 지운다.
#[test]
fn the_kept_states_go_with_the_run() {
    let bench = Bench::new();
    bench
        .far
        .now(Progress::Ended(of(true, slot("succeeded"), slot("failed"))));
    let run = bench.entrusted();
    bench.host.ended(&run);
    let key = format!("tasty.agent.slots.{run}");
    let kept = || {
        let (scope, key) = (tasty_memory::Scope::Global, key.clone());
        let read = bench
            .host
            .svc
            .with_memory(move |mem| mem.exists(&scope, &key));
        read.unwrap()
    };
    assert!(kept());
    let deleted = holds_by_every(Instant::now() + WAIT, Duration::from_millis(10), |_| {
        bench.host.desk.delete(&run).is_ok()
    });
    assert!(deleted);
    assert!(!kept());
}
