//! 마스터가 네트워크의 머신에 맡기는 길의 기록과 판단.

use std::collections::VecDeque;

use tasty_network_nodes::placement::{Candidate, Choice as Chosen, Failure, Found, Submitted};
use tasty_network_nodes::{Needs, WorkflowNodes};

use super::*;

type Answers<T> = Mutex<VecDeque<Result<T, Failure>>>;

/// 정해 둔 답을 차례로 주는 네트워크. 받은 요청을 적는다.
#[derive(Default)]
struct Network {
    leaf: bool,
    ready: Vec<&'static str>,
    asked: Mutex<Vec<(Needs, bool)>>,
    submits: Answers<Submitted>,
    finds: Answers<Found>,
    reads: Answers<Option<Value>>,
    unreachable: Vec<&'static str>,
    calls: Mutex<Vec<String>>,
}

impl Network {
    fn heard(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

fn next<T>(answers: &Answers<T>) -> Result<T, Failure> {
    answers
        .lock()
        .unwrap()
        .pop_front()
        .expect("an expected request")
}

fn answers<T>(all: Vec<Result<T, Failure>>) -> Answers<T> {
    Mutex::new(all.into())
}

impl WorkflowNodes for Network {
    fn is_master(&self) -> bool {
        !self.leaf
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

    fn cancel(&self, node: &str, key: &str) -> Result<(), Failure> {
        self.heard(format!("cancel {node} {key}"));
        Ok(())
    }

    fn settled(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("settled {node} {key}"));
        Ok(true)
    }

    fn hold_key(&self, node: &str, key: &str) -> Result<bool, Failure> {
        self.heard(format!("hold {node} {key}"));
        Ok(true)
    }

    fn instance(&self, node: &str) -> Result<Option<String>, Failure> {
        if self.unreachable.contains(&node) {
            return Err(Failure::NotSent("the hub is down".into()));
        }
        Ok(Some("first".into()))
    }

    fn start_runner(&self, _node: &str) -> Result<(), Failure> {
        Ok(())
    }
}

fn params() -> Value {
    json!({
        "labels": ["os.linux"], "resources": {"cpu": "2", "memory": "1Gi"}, "pools": ["gpu"],
        "definition": {"contract_version": 2,
            "jobs": [{"id": placed::REMOTE_TASK, "graph": {"tasks": [{"id": placed::REMOTE_TASK,
                "task": {"command": {"kind": "run", "command": ["true"]}}}]}}]}
    })
}

fn placed_on(network: Network, announce: bool) -> (Arc<Network>, Result<Choice, String>) {
    let network = Arc::new(network);
    let nodes: Nodes = network.clone();
    let choice = place("k", &params(), None, Some(&nodes), &|_| announce);
    (network, choice)
}

fn stand(choice: Result<Choice, String>) -> Stand {
    match choice {
        Ok(Choice::Stand(stand, _)) => stand,
        Ok(_) => panic!("the workflow has no place"),
        Err(why) => panic!("{why}"),
    }
}

fn sent_to(name: &str) -> Target {
    Target {
        machine: name.into(),
        device: Some(format!("id-{name}")),
        key: "k".into(),
        resend: Resend::Allowed,
        runner_on: Some("first".into()),
    }
}

fn accepted_on(name: &str) -> Placed {
    sent_to(name).accepted_by(&format!("id-{name}"))
}

fn no_answer() -> Failure {
    Failure::NoAnswer("late".into())
}

#[test]
fn a_record_names_the_device_and_the_request_key_and_reads_back() {
    let sent = sent_to("a");
    let status = sent.status("placing");
    assert_eq!(status["device_id"], "id-a");
    assert_eq!(Stand::of(&status), Stand::Maybe(sent));
    let at = accepted_on("a");
    let status = at.status("running");
    assert_eq!(
        status,
        json!({"state": "running", "machine": "a", "device_id": "id-a", "request_key": "k",
               "accepted": true, "runner_instance": "first"})
    );
    assert_eq!(Stand::of(&status), Stand::At(at));
}

#[test]
fn a_machine_that_refuses_or_is_not_reached_is_followed_by_the_next() {
    let (network, choice) = placed_on(
        Network {
            ready: vec!["down", "full", "cut", "free"],
            unreachable: vec!["id-down"],
            submits: answers(vec![
                Ok(Submitted::Busy),
                Err(Failure::NotSent("the hub is down".into())),
                Ok(Submitted::Accepted),
            ]),
            ..Default::default()
        },
        true,
    );
    assert_eq!(stand(choice), Stand::At(accepted_on("free")));
    assert_eq!(
        network.calls(),
        ["submit id-full k", "submit id-cut k", "submit id-free k"]
    );
    let asked = network.asked.lock().unwrap();
    let [(needs, false)] = &asked[..] else {
        panic!("{asked:?}");
    };
    let [task] = &needs.tasks[..] else {
        panic!("{needs:?}");
    };
    assert_eq!(task.labels, ["os.linux"]);
    assert_eq!((task.cpu_millis, task.memory_mib), (2000, 1024));
    assert_eq!(task.pools, ["gpu"]);
}

#[test]
fn a_submission_without_an_answer_keeps_its_machine() {
    let (network, choice) = placed_on(
        Network {
            ready: vec!["a", "b"],
            submits: answers(vec![Err(no_answer())]),
            ..Default::default()
        },
        true,
    );
    assert_eq!(stand(choice), Stand::Maybe(sent_to("a")));
    assert_eq!(network.calls(), ["submit id-a k"]);
}

#[test]
fn nothing_is_submitted_before_its_place_is_recorded() {
    let (network, choice) = placed_on(
        Network {
            ready: vec!["a"],
            ..Default::default()
        },
        false,
    );
    assert!(matches!(choice, Ok(Choice::Stopped)));
    assert!(network.calls().is_empty());
}

fn reach(network: &Arc<Network>) -> Reach {
    let nodes: Nodes = network.clone();
    open(("a", Some("id-a")), None, Some(&nodes)).unwrap()
}

#[test]
fn a_run_is_read_by_its_key_and_only_a_missing_one_is_absent() {
    let network = Arc::new(Network {
        reads: answers(vec![
            Ok(Some(json!({"workflow": {"state": "running"}}))),
            Ok(None),
            Err(no_answer()),
            Err(Failure::NotSent("the hub is down".into())),
        ]),
        ..Default::default()
    });
    let (reach, at) = (reach(&network), accepted_on("a"));
    assert_eq!(
        read_run(&reach, &at).unwrap()["workflow"]["state"],
        "running"
    );
    let mut meanings = Vec::new();
    for _ in 0..3 {
        meanings.push(meaning(&read_run(&reach, &at).unwrap_err()));
    }
    assert_eq!(
        meanings,
        [Meaning::Absent, Meaning::Unknown, Meaning::NotTaken]
    );
    assert_eq!(network.calls(), ["read id-a k"; 4]);
}

#[test]
fn a_withdrawal_goes_to_the_same_machine_with_the_same_key() {
    let finished = json!({"workflow": {"state": "finished"}});
    let network = Arc::new(Network {
        reads: answers(vec![Ok(Some(finished))]),
        finds: answers(vec![Ok(Found::Absent), Ok(Found::Absent)]),
        ..Default::default()
    });
    let reach = reach(&network);
    let over = withdraw::cancel(&reach, &accepted_on("a"));
    assert_eq!(over, withdraw::Step::Over);
    assert_eq!(
        network.calls(),
        ["cancel id-a k", "read id-a k", "settled id-a k"]
    );
    let mut sent = sent_to("a");
    let none = withdraw::accepted_run(&reach, &mut sent, &params(), &mut |_| {});
    assert_eq!(none, Ok(None));
    assert_eq!(
        network.calls(),
        ["find id-a k", "hold id-a k", "find id-a k"]
    );
}

/// 직접 맡긴 기록에는 기기 ID 가 없다. 그 뒤 마스터가 되어도 맡긴 길로 잇는다.
#[test]
fn a_run_handed_over_directly_does_not_move_to_the_network() {
    let nodes: Nodes = Arc::new(Network::default());
    let direct = Target {
        device: None,
        ..sent_to("no-such-machine-in-tests")
    };
    let at = direct.accepted_as("abc");
    assert_eq!(at.site(), ("no-such-machine-in-tests", None));
    assert!(!matches!(
        open(at.site(), None, Some(&nodes)),
        Ok(Reach::Node(_))
    ));
}

#[test]
fn a_tasty_that_is_not_a_master_does_not_ask_the_network() {
    let _home = tasty_test_support::IsolatedHome::new();
    let (network, choice) = placed_on(
        Network {
            leaf: true,
            ready: vec!["a"],
            ..Default::default()
        },
        true,
    );
    assert!(choice.is_err_and(|why| why.contains("no machine is registered")));
    assert!(network.asked.lock().unwrap().is_empty());
}
