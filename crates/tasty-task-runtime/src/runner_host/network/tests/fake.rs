//! 정해 둔 답을 내는 네트워크와, 맡기는 스레드를 시험에서 한 걸음씩 부르는 도우미.

use std::collections::{BTreeSet, VecDeque};

use tasty_network_nodes::placement::{
    Candidate, Choice as Chosen, Failure, Found, Stop, Submitted,
};
use tasty_network_nodes::{Needs, Progress, Report, StopCause, WorkflowNodes, WorkflowResults};

use super::*;

pub(super) type Answers<T> = Mutex<VecDeque<Result<T, Failure>>>;

type Hook = Box<dyn Fn(&str) + Send>;

/// 정해 둔 답을 차례로 주는 네트워크. 받은 요청을 적는다.
#[derive(Default)]
pub(super) struct FakeNetwork {
    pub(super) leaf: bool,
    pub(super) ready: Vec<&'static str>,
    pub(super) asked: Mutex<Vec<(Needs, bool)>>,
    pub(super) submits: Answers<Submitted>,
    pub(super) finds: Answers<Found>,
    pub(super) reads: Answers<Option<Value>>,
    /// 끝난 실행을 올릴 때의 모양으로 읽은 답.
    pub(super) reports: Answers<Option<Report>>,
    pub(super) unreachable: Vec<&'static str>,
    /// 키를 차지했는가. 비면 언제나 차지한다.
    pub(super) holds: Answers<bool>,
    /// 비면 언제나 받는다.
    pub(super) cancels: Answers<()>,
    /// 지금 답하는 호스트. 비면 언제나 `first` 다.
    pub(super) instances: Answers<&'static str>,
    /// 러너를 켰는가. 비면 언제나 켠다.
    pub(super) starts: Answers<()>,
    pub(super) expected: Mutex<BTreeSet<String>>,
    pub(super) ended: Mutex<Option<Report>>,
    /// 맡은 머신이 그 실행을 멈췄다고 알렸다.
    pub(super) stopped: Mutex<bool>,
    /// 멈춰야 하는 실행이다. 값은 확인을 더 기다리지 않는지다.
    pub(super) stopping: Mutex<Option<bool>>,
    pub(super) cause: Mutex<Option<StopCause>>,
    /// 마스터가 해제를 보내는 중이다.
    pub(super) leaving: AtomicBool,
    /// 맡은 머신이 마지막으로 올린 도는 중의 상태.
    pub(super) told: Mutex<Option<Report>>,
    /// 멈추라고 계속 알릴 실행.
    pub(super) stops: Mutex<Vec<(String, String)>>,
    /// 다음 `wait` 동안 도착하는 결과.
    pub(super) coming: Mutex<Option<Report>>,
    /// `done` 이 실패할 횟수.
    pub(super) keeps: Mutex<u32>,
    pub(super) unsettled: bool,
    /// 같은 키의 다른 실행이 열려 있다. 취소를 받으면 닫힌다.
    pub(super) open_beside: AtomicBool,
    pub(super) on_the_way: Answers<bool>,
    pub(super) calls: Mutex<Vec<String>>,
    /// 요청을 받을 때마다 그 요청으로 부른다.
    pub(super) hook: Mutex<Option<Hook>>,
}

impl FakeNetwork {
    pub(super) fn heard(&self, call: String) {
        if let Some(hook) = &*self.hook.lock().unwrap() {
            hook(&call);
        }
        self.calls.lock().unwrap().push(call);
    }

    pub(super) fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

pub(super) fn next<T>(answers: &Answers<T>) -> Result<T, Failure> {
    answers
        .lock()
        .unwrap()
        .pop_front()
        .expect("an expected request")
}

/// 정해 둔 답이 없으면 `usual` 이다.
pub(super) fn next_or<T>(answers: &Answers<T>, usual: T) -> Result<T, Failure> {
    answers.lock().unwrap().pop_front().unwrap_or(Ok(usual))
}

pub(super) fn answers<T>(all: Vec<Result<T, Failure>>) -> Answers<T> {
    Mutex::new(all.into())
}

impl WorkflowNodes for FakeNetwork {
    fn is_master(&self) -> bool {
        !self.leaf
    }

    fn is_here(&self, node: &str) -> bool {
        node == "id-here"
    }

    fn choose(&self, needs: &Needs, only_here: bool) -> Result<Chosen, String> {
        self.asked.lock().unwrap().push((needs.clone(), only_here));
        Ok(Chosen {
            ready: self
                .ready
                .iter()
                .map(|name| Candidate {
                    device_id: format!("id-{name}"),
                    name: (*name).to_string(),
                })
                .collect(),
            notes: vec!["far: full".into()],
        })
    }

    fn submit(&self, node: &str, key: &str, workflow: &Value) -> Result<Submitted, Failure> {
        assert!(workflow["definition"].is_object() || workflow["workflow"].is_object());
        self.heard(format!("submit {node} {key}"));
        next(&self.submits)
    }

    fn find(&self, node: &str, key: &str) -> Result<Found, Failure> {
        self.heard(format!("find {node} {key}"));
        next(&self.finds)
    }

    fn read(&self, node: &str, key: &str) -> Result<Option<Value>, Failure> {
        self.heard(format!("read {node} {key}"));
        next(&self.reads)
    }

    fn read_report(&self, node: &str, key: &str) -> Result<Option<Report>, Failure> {
        self.heard(format!("report {node} {key}"));
        next(&self.reports)
    }

    fn cancel(&self, node: &str, key: &str, why: Stop) -> Result<(), Failure> {
        self.heard(match why {
            Stop::Run => format!("cancel {node} {key}"),
            Stop::Cancelled => format!("cancelled task {node} {key}"),
        });
        next_or(&self.cancels, ())?;
        self.open_beside.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn fill(&self, node: &str, key: &str, _: &Value) -> Result<(), Failure> {
        self.heard(format!("fill {node} {key}"));
        Ok(())
    }

    fn answer_slot(&self, _: &str, _: &str, _: &str, _: &Value) -> Result<Value, Failure> {
        Err(Failure::NotSent("no answering host".into()))
    }

    fn cancel_slot(&self, node: &str, key: &str, slot: &str) -> Result<(), Failure> {
        self.heard(format!("cancel {node} {key} {slot}"));
        Ok(())
    }

    fn possible(&self, _: &Needs) -> Result<(), String> {
        Ok(())
    }

    fn settled(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("settled {node} {key}"));
        Ok(!self.unsettled && !self.open_beside.load(Ordering::Relaxed))
    }

    fn hold_key(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("hold {node} {key}"));
        next_or(&self.holds, true)
    }

    fn instance(&self, node: &str) -> Result<Option<String>, Failure> {
        if self.unreachable.contains(&node) {
            return Err(Failure::NotSent("the hub is down".into()));
        }
        self.heard(format!("instance {node}"));
        next_or(&self.instances, "first").map(|id| Some(id.to_string()))
    }

    fn start_runner(&self, node: &str) -> Result<(), Failure> {
        self.heard(format!("start {node}"));
        next_or(&self.starts, ())
    }
}

impl WorkflowResults for FakeNetwork {
    fn expect(&self, node: &str, key: &str) -> Result<(), String> {
        self.heard(format!("expect {node} {key}"));
        self.expected.lock().unwrap().insert(key.into());
        Ok(())
    }

    fn progress(&self, key: &str) -> Result<Progress, String> {
        if !self.expected.lock().unwrap().contains(key) {
            return Ok(Progress::NotExpected);
        }
        if *self.stopped.lock().unwrap() {
            return Ok(Progress::Stopped);
        }
        let ended = self.ended.lock().unwrap().clone();
        if let (None, Some(give_up)) = (&ended, *self.stopping.lock().unwrap()) {
            return Ok(Progress::Stopping { give_up });
        }
        Ok(ended.map_or_else(
            || Progress::Open(self.told.lock().unwrap().clone()),
            Progress::Ended,
        ))
    }

    fn wait(&self, key: &str, _: Duration) -> Result<Progress, String> {
        self.heard(format!("wait {key}"));
        if let Some(report) = self.coming.lock().unwrap().take() {
            *self.ended.lock().unwrap() = Some(report);
        }
        self.progress(key)
    }

    fn on_the_way(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("way {node} {key}"));
        next(&self.on_the_way)
    }

    fn confirm_stop(&self, node: &str, key: &str) -> Result<(), String> {
        self.heard(format!("stopped {node} {key}"));
        *self.stopped.lock().unwrap() = true;
        self.stops.lock().unwrap().retain(|(_, left)| left != key);
        Ok(())
    }

    fn must_stop(&self, key: &str, cause: StopCause) -> Result<(), String> {
        self.heard(format!("must stop {key}"));
        *self.stopping.lock().unwrap() = Some(false);
        *self.cause.lock().unwrap() = Some(cause);
        Ok(())
    }

    fn is_leaving(&self, _: &str) -> bool {
        self.leaving.load(Ordering::Relaxed)
    }

    fn stop_cause(&self, _: &str) -> Result<Option<StopCause>, String> {
        Ok(*self.cause.lock().unwrap())
    }

    fn stops_left(&self) -> Result<Vec<(String, String)>, String> {
        Ok(self.stops.lock().unwrap().clone())
    }

    fn done(&self, key: &str) -> Result<(), String> {
        self.heard(format!("done {key}"));
        let mut keeps = self.keeps.lock().unwrap();
        if *keeps > 0 {
            *keeps -= 1;
            return Err("the disk is full".into());
        }
        self.expected.lock().unwrap().remove(key);
        Ok(())
    }
}

pub(super) fn ways(network: &Arc<FakeNetwork>) -> Network {
    Network {
        nodes: network.clone(),
        results: network.clone(),
    }
}

pub(super) fn params() -> Value {
    json!({
        "tasks": [{"labels": ["os.linux"], "resources": {"cpu": "2", "memory": "1Gi"},
            "pools": ["gpu"], "now": true}],
        "definition": {"contract_version": 2,
            "jobs": [{"id": placed::REMOTE_TASK, "graph": {"tasks": [{"id": placed::REMOTE_TASK,
                "task": {"command": {"kind": "run", "command": ["true"]}}}]}}]}
    })
}

pub(super) fn sent_to(name: &str) -> Target {
    Target {
        machine: name.into(),
        device_id: format!("id-{name}"),
        key: "k".into(),
        resend: Resend::Allowed,
        runner_on: Some("first".into()),
    }
}

pub(super) fn accepted_on(name: &str) -> Placed {
    sent_to(name).accepted()
}

pub(super) fn no_answer() -> Failure {
    Failure::NoAnswer("late".into())
}

/// 멈춘 board 라 다시 해 보기 전의 대기가 없다. 보인 상태를 함께 돌려준다.
pub(super) fn piloted<T>(
    network: &Arc<FakeNetwork>,
    params: &Value,
    work: impl FnOnce(&Pilot<'_>) -> T,
) -> (T, Value) {
    let ways = ways(network);
    let board = Board::new(&Stand::Nowhere);
    board.stop.store(true, Ordering::Relaxed);
    let pilot = Pilot {
        ticket_key: "k",
        key_used: Cell::new(false),
        runner: RunnerWatch::default(),
        waiting: Waiting::default(),
        params,
        board: &board,
        nodes: Some(&ways),
        wake: &|| {},
    };
    let out = work(&pilot);
    let Status::Working(shown) = board.read() else {
        panic!("the board stays at work until the pilot ends");
    };
    (out, shown)
}

/// 네트워크의 머신 `a`.
pub(super) fn node(network: &Arc<FakeNetwork>) -> Node {
    Node::open("id-a", Some(&ways(network))).unwrap()
}

/// 맡은 머신이 오류로 답했다.
pub(super) fn answered(code: i64, data: Option<Value>) -> Failure {
    says(code, "no", data)
}

pub(super) fn says(code: i64, message: &str, data: Option<Value>) -> Failure {
    Failure::Answered {
        code,
        message: message.into(),
        data,
    }
}

pub(super) fn report(job: Value) -> Report {
    Report {
        key: "k".into(),
        state: "finished".into(),
        ended: true,
        jobs: [(placed::REMOTE_TASK.to_string(), job)].into(),
        too_large: None,
        slots: Default::default(),
    }
}

pub(super) fn succeeded() -> Report {
    report(json!({"state": "succeeded", "outputs": {"output": 7}, "output_missing": []}))
}

/// 맡은 머신에 있는 task 실행의 상태가 `state` 인 조회 응답.
pub(super) fn view(state: Value) -> Result<Option<Value>, Failure> {
    Ok(Some(json!({
        "workflow": {"state": "running", "jobs": [{"state": "running"}]},
        "task_runs": {"tr-1": {"state": state}}
    })))
}
