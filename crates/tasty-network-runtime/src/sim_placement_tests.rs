//! 마스터가 네트워크의 머신에 workflow를 맡기는 길을 여러 노드로 돌려 본다. 각 노드의 프로그램은
//! [`Programs`]가 흉내 낸다.

use tasty_network_nodes::placement::{Failure, Found, Stop, Submitted};
use tasty_network_nodes::upward::REPORT_BYTES;
use tasty_network_nodes::{Needs, TaskNeeds, WorkflowNodes};

use super::leave::{chain, eventually, fast, network, rejecting, state};
use super::*;

/// 노드마다의 프로그램: 받은 요청과 접수한 workflow.
#[derive(Default)]
pub(super) struct Programs {
    /// `(노드, 메서드, 멱등 키)`.
    asked: Mutex<Vec<(String, String, Option<String>)>>,
    /// `(노드, 멱등 키)`마다의 workflow id. 제출은 하나만 남긴다.
    taken: Mutex<BTreeMap<(String, String), Vec<String>>>,
    /// 자리가 없는 노드.
    full: Mutex<Vec<String>>,
    /// 앞의 러너가 아직 멈추는 중인 노드.
    stopping: Mutex<Vec<String>>,
    /// 제출에 하는 오류 답. 없으면 접수한다.
    pub(super) submit_error: Mutex<Option<Value>>,
    /// 받은 채우기의 인자.
    fills: Mutex<Vec<Value>>,
    /// 받은 취소의 인자.
    cancels: Mutex<Vec<Value>>,
    /// 자리 취소만 받는 노드와 실행마다의 조회 내용.
    legacy: Mutex<BTreeSet<String>>,
    jobs: Mutex<BTreeMap<String, Value>>,
    /// 거절된 요청도 포함한다.
    cancel_requests: Mutex<Vec<Value>>,
    cancel_error: Mutex<Option<Value>>,
    viewed: Mutex<Vec<String>>,
    /// 끝나지 않은 실행. 취소를 받으면 끝난다.
    open: Mutex<Vec<String>>,
    /// 조회에 읽지 못한 기록으로 나오는 실행.
    unreadable: Mutex<Vec<String>>,
    /// 조회에는 나오지만 취소가 닿기 전에 지워진 실행.
    gone: Mutex<Vec<String>>,
    /// 취소를 받지 못하는 실행.
    stuck: Mutex<Vec<String>>,
}

impl Programs {
    pub(super) fn install(net: &Net) -> Arc<Self> {
        let programs = Arc::new(Self::default());
        let answering = Arc::clone(&programs);
        *lock(&net.program) = Some(Arc::new(move |node, method, params, key| {
            answering.answer(node, method, params, key)
        }));
        programs
    }

    fn answer(
        &self,
        node: &str,
        method: &str,
        params: &Value,
        key: Option<&str>,
    ) -> Result<Value, Value> {
        // 마스터가 아래에서 받은 제출은 멱등 키 없이 오고 요청 키를 인자에 싣는다.
        let below = params["from_below"].as_str();
        let asked = key.or(below).map(str::to_string);
        lock(&self.asked).push((node.into(), method.into(), asked));
        let of = |key: &str| (node.to_string(), key.to_string());
        let id = params["run_id"].as_str().unwrap_or_default();
        if method == "agent.workflow_cancel" {
            lock(&self.cancel_requests).push(params.clone());
            if let Some(error) = lock(&self.cancel_error).clone() {
                return Err(error);
            }
            if lock(&self.legacy).contains(node) && params.get("slot").is_none() {
                return Err(json!({"code": -32602, "message": "Missing required 'slot'"}));
            }
        }
        let run = || {
            let known = lock(&self.taken)
                .values()
                .flatten()
                .any(|run| params["run_id"] == **run);
            known.then_some(())
        };
        Ok(match method {
            "agent.budget_list" => json!({"budget": {"cpu_millis": 1000},
                "used": {"cpu_millis": if lock(&self.full).contains(&node.to_string()) { 1000 } else { 0 }}}),
            "agent.workflow_submit" => {
                if let Some(error) = lock(&self.submit_error).clone() {
                    return Err(error);
                }
                let id = format!("{node}-1");
                let key = key.or(below).expect("a key");
                lock(&self.taken).insert(of(key), vec![id.clone()]);
                json!({ "run_id": id })
            }
            "agent.workflow_list" => {
                let key = params["request_key"].as_str().expect("request_key");
                let found = lock(&self.taken).get(&of(key)).cloned().unwrap_or_default();
                json!({"workflows": found.iter().map(|id| json!({ "run_id": id })).collect::<Vec<_>>(),
                    "unreadable": *lock(&self.unreadable)})
            }
            "agent.workflow_get" | "agent.workflow_cancel" | "agent.workflow_delete"
                if lock(&self.gone).iter().any(|gone| gone == id) =>
            {
                return Err(json!({"code": -32023, "message": "no such run",
                    "data": {"reason": "run_not_found"}}));
            }
            "agent.workflow_get" if run().is_some() && params["report"] == true => {
                json!({"report": {"key": "k", "state": "finished", "ended": true,
                    "slots": {"a": {"state": "failed"}}}})
            }
            "agent.workflow_get" if run().is_some() => {
                lock(&self.viewed).push(id.into());
                let jobs = lock(&self.jobs)
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| json!([{"id": "task", "slots": [{"id": "task"}]}]));
                json!({"workflow": {"state": "running", "name": node, "jobs": jobs}})
            }
            "agent.workflow_delete" if key.is_some() => {
                let used = lock(&self.taken).contains_key(&of(key.unwrap_or_default()));
                let code = if used { -32063 } else { -32023 };
                return Err(
                    json!({"code": code, "message": "no", "data": {"reason": "run_not_found"}}),
                );
            }
            "agent.workflow_delete"
                if lock(&self.open).iter().any(|id| params["run_id"] == **id) =>
            {
                return Err(json!({"code": -32023, "message": "it has not finished",
                    "data": {"reason": "run_open"}}));
            }
            "agent.workflow_delete"
                if params["run_id"] == "ended" || self.was_cancelled(params) =>
            {
                json!({ "deleted": [params["run_id"]] })
            }
            "agent.workflow_delete" if run().is_some() => {
                return Err(json!({"code": -32602, "message": "its processes are still ending"}));
            }
            "agent.workflow_cancel"
                if lock(&self.stuck).iter().any(|id| params["run_id"] == **id) =>
            {
                return Err(json!({"code": -32000, "message": "busy"}));
            }
            "agent.workflow_cancel"
                if run().is_some()
                    && (params["slot"] == "ended" || params["run_id"] == "ended") =>
            {
                return Err(json!({"code": -32023, "message": "it ended",
                    "data": {"reason": "slot_state"}}));
            }
            "agent.workflow_cancel" if run().is_some() && lock(&self.legacy).contains(node) => {
                return self.cancel_legacy(id, params);
            }
            "agent.workflow_cancel"
                if run().is_some() && (params["slot"] == "task" || params["slot"].is_null()) =>
            {
                lock(&self.cancels).push(params.clone());
                lock(&self.open).retain(|id| params["run_id"] != **id);
                json!({})
            }
            "agent.workflow_fill" if run().is_some() => {
                lock(&self.fills).push(params.clone());
                json!({})
            }
            "agent.task_run" if lock(&self.stopping).contains(&node.to_string()) => {
                json!({"running": false, "state": "stopping"})
            }
            "agent.task_run" => json!({ "running": true }),
            "system.info" => json!({"instance_id": format!("on-{node}"), "network_labels": []}),
            _ => return Err(json!({"code": -32602, "message": format!("no {method} here")})),
        })
    }

    fn legacy_run(&self, key: &str, id: &str, jobs: Value) {
        lock(&self.legacy).insert("l".into());
        lock(&self.taken)
            .entry(("l".into(), key.into()))
            .or_default()
            .push(id.into());
        lock(&self.jobs).insert(id.into(), jobs);
        if id != "ended" {
            lock(&self.open).push(id.into());
        }
    }

    fn cancel_legacy(&self, id: &str, params: &Value) -> Result<Value, Value> {
        let jobs = lock(&self.jobs);
        let jobs = jobs[id].as_array().unwrap();
        fn slots(job: &Value) -> &[Value] {
            job["slots"].as_array().unwrap()
        }
        let refused = |reason: &str| json!({"code": -32023, "data": {"reason": reason}});
        let Some((job, slot)) = jobs.iter().find_map(|job| {
            slots(job)
                .iter()
                .find(|s| s["id"] == params["slot"])
                .map(|s| (job, s))
        }) else {
            return Err(refused("slot_not_found"));
        };
        if job["state"] == "pending" {
            return Err(refused("job_not_open"));
        }
        let mut cancelled = lock(&self.cancels);
        let received = |c: &Value, s: &Value| c["run_id"] == id && c["slot"] == s["id"];
        if slot["work"]["kind"] == "given" || cancelled.iter().any(|c| received(c, slot)) {
            return Err(refused("slot_state"));
        }
        cancelled.push(params.clone());
        if jobs
            .iter()
            .flat_map(slots)
            .all(|s| s["work"]["kind"] == "given" || cancelled.iter().any(|c| received(c, s)))
        {
            lock(&self.open).retain(|run| run != id);
        }
        Ok(json!({}))
    }

    /// 그 실행의 취소를 받았는가.
    fn was_cancelled(&self, params: &Value) -> bool {
        let cancels = lock(&self.cancels);
        cancels.iter().any(|c| c["run_id"] == params["run_id"])
    }

    pub(super) fn asked(&self, node: &str, method: &str) -> Vec<Option<String>> {
        lock(&self.asked)
            .iter()
            .filter(|(at, what, _)| at == node && what == method)
            .map(|(_, _, key)| key.clone())
            .collect()
    }
}

pub(super) fn needs(labels: &[&str], cpu_millis: u32) -> Needs {
    Needs {
        tasks: vec![TaskNeeds {
            labels: labels.iter().map(|label| (*label).to_string()).collect(),
            cpu_millis,
            now: true,
            ..Default::default()
        }],
    }
}

pub(super) fn ready(master: &NetworkNodes, needs: &Needs) -> Vec<String> {
    let choice = master.choose(needs, false).expect("a choice");
    let mut ids: Vec<String> = choice.ready.into_iter().map(|one| one.device_id).collect();
    ids.sort();
    ids
}

/// 마스터 → 허브 → leaf. leaf에만 라벨이 있다.
fn labelled_chain(net: &Arc<Net>) -> NetworkNodes {
    let master = net.add_with("m", NetworkRole::Master, &["h"], fast());
    let hub = net.add_with("h", NetworkRole::Hub, &["l"], fast());
    let leaf = net.add_with(
        "l",
        NetworkRole::Leaf,
        &[],
        NetworkSettings {
            labels: vec!["os.far".into()],
            ..fast()
        },
    );
    for node in [&master, &hub, &leaf] {
        node.start_polling();
    }
    assert_eq!(configure(&master)["state"], "completed");
    eventually("the master is in its own list", || {
        lock(&net.selves).contains(&"m".to_string())
    });
    master
}

/// 실행 기록이 남지 않는 프로그램은 고르지 않고, 그 전에 고른 제출도 받지 않는다. 맡은 키로도 적지 않는다.
#[test]
fn a_node_that_takes_no_work_is_neither_chosen_nor_given_a_workflow() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    let leaf = net.node("l");
    leaf.take_no_work("its store does not survive a restart".into());
    master.take_no_work("its store does not survive a restart".into());
    let choice = master.choose(&needs(&["os.far"], 500), false).unwrap();
    assert!(choice.ready.is_empty(), "{choice:?}");
    assert!(choice.notes[0].contains("does not survive"), "{choice:?}");
    for (id, node) in [("l", &leaf), ("m", &master)] {
        let sent = master.submit(id, "k", &json!({}));
        assert!(matches!(sent, Err(Failure::NotSent(_))), "{id}: {sent:?}");
        assert_eq!(programs.asked(id, "agent.workflow_submit"), []);
        let entrusted = tasty_network_nodes::WorkflowReports::entrusted(node);
        assert_eq!(entrusted, Ok(vec![]), "{id}");
    }
    // 허브는 받는다.
    assert_eq!(master.submit("h", "k", &json!({})), Ok(Submitted::Accepted));
}

/// 임시 거부는 가능 여부의 답만 바꾼다. 허브는 켜져 있어도 아래로 넘기고, 끄면 구성을 다시 하지 않아도 후보다.
#[test]
fn a_node_that_declines_new_work_is_not_chosen_until_it_is_turned_off() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let _programs = Programs::install(&net);
    let (hub, leaf) = (net.node("h"), net.node("l"));
    let all = needs(&[], 500);
    assert_eq!(ready(&master, &all), ["h", "l", "m"]);

    for node in [&hub, &master] {
        node.decline_new(true);
        node.settle_decline_new();
    }
    assert_eq!(ready(&master, &all), ["l"]);
    leaf.decline_new(true);
    // 그 머신뿐이어도 실패가 아니라 까닭이 있는 기다림이다.
    let choice = master.choose(&needs(&["os.far"], 500), false).unwrap();
    assert!(choice.ready.is_empty(), "{choice:?}");
    assert!(
        choice.notes[0].contains("takes no new network work"),
        "{choice:?}"
    );
    leaf.decline_new(false);
    assert_eq!(ready(&master, &all), ["l"]);

    // 이탈한 뒤 다시 구성돼도 켜진 채이고, 다시 시작하면 꺼져 있다.
    leaf.decline_new(true);
    leaf.leave().expect("left");
    eventually("the leaf is a member again", || {
        configure(&master)["state"] == "completed"
            && leaf.membership().expect("read")["membership"].is_object()
    });
    assert!(leaf.declines_new());
    assert_eq!(ready(&master, &all), Vec::<String>::new());
    drop(leaf);
    assert!(!net.restart("l").declines_new());
}

/// 앞의 러너가 아직 멈추는 중이라는 답은 켜진 것이 아니다.
#[test]
fn a_runner_that_is_still_stopping_was_not_started() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    lock(&programs.stopping).push("l".into());
    let not_started = master.start_runner("l");
    assert!(
        matches!(&not_started, Err(Failure::NoAnswer(why)) if why.contains("stopping")),
        "{not_started:?}"
    );
    lock(&programs.stopping).clear();
    assert_eq!(master.start_runner("l"), Ok(()));
}

#[test]
fn a_workflow_reaches_the_leaf_below_a_hub_by_its_key_alone() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    let choice = master.choose(&needs(&["os.far"], 500), false).unwrap();
    assert_eq!(choice.ready.len(), 1, "{choice:?}");
    // 마스터의 목록에 없는 노드는 그 노드를 지정한 허브의 이름으로 보인다.
    assert_eq!(choice.ready[0].name, "to-l");
    let node = choice.ready[0].device_id.as_str();
    assert_eq!(node, "l");

    assert_eq!(master.instance(node), Ok(Some("on-l".into())));
    assert_eq!(master.start_runner(node), Ok(()));
    assert_eq!(master.find(node, "k"), Ok(Found::Absent));
    assert_eq!(master.read(node, "k"), Ok(None));
    assert_eq!(master.settled(node, "k"), Ok(true));
    let sent = master.submit(node, "k", &json!({"workflow": {}}));
    assert_eq!(sent, Ok(Submitted::Accepted));
    assert_eq!(
        programs.asked("l", "agent.workflow_submit"),
        [Some("k".into())]
    );
    assert_eq!(master.find(node, "k"), Ok(Found::Here));
    let view = master.read(node, "k").unwrap().expect("a view");
    assert_eq!(view["workflow"]["name"], "l");
    assert_eq!(master.settled(node, "k"), Ok(false));
    assert_eq!(master.cancel(node, "k", Stop::Run), Ok(()));
    assert_eq!(programs.asked("l", "agent.workflow_cancel").len(), 1);
    let stopped = json!({"run_id": "l-1", "cause": "stopped"});
    assert_eq!(*lock(&programs.cancels), [stopped]);
    // 이미 제출된 키는 차지하지 못한다.
    assert_eq!(master.hold_key(node, "k"), Ok(false));
    assert_eq!(master.hold_key(node, "other"), Ok(true));
    // 허브는 넘기기만 했다.
    assert_eq!(programs.asked("h", "agent.workflow_submit").len(), 0);
}

#[test]
fn a_cancelled_task_reaches_only_the_slots_run_by_an_older_node() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    programs.legacy_run(
        "k",
        "one",
        json!([
            {"slots": [{"id": "outside", "work": {"kind": "given"}},
                       {"id": "build", "work": {"kind": "task"}}]},
            {"slots": [{"id": "check", "work": {"kind": "task"}}]}
        ]),
    );
    assert_eq!(master.cancel("l", "k", Stop::Cancelled), Ok(()));
    assert_eq!(
        *lock(&programs.cancel_requests),
        [
            json!({"run_id": "one", "cause": "stopped"}),
            json!({"run_id": "one", "slot": "build", "cause": "stopped"}),
            json!({"run_id": "one", "slot": "check", "cause": "stopped"}),
        ]
    );
    assert_eq!(master.settled("l", "k"), Ok(true));
}

fn tasks(ids: &[&str]) -> Value {
    let slots: Vec<_> = ids
        .iter()
        .map(|id| json!({"id": id, "work": {"kind": "task"}}))
        .collect();
    json!([{"slots": slots}])
}

#[test]
fn a_stop_for_replacement_never_becomes_a_slot_cancel() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    programs.legacy_run("k", "one", tasks(&["build"]));
    assert_eq!(
        master.cancel("l", "k", Stop::Run),
        Err(Failure::Answered {
            code: -32602,
            message: "Missing required 'slot'".into(),
            data: None,
        })
    );
    assert_eq!(
        *lock(&programs.cancel_requests),
        [json!({"run_id": "one", "cause": "stopped"})]
    );
    assert!(lock(&programs.viewed).is_empty());
    assert_eq!(master.settled("l", "k"), Ok(false));
}

#[test]
fn other_cancel_failures_never_trigger_slot_requests() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    programs.legacy_run("k", "one", tasks(&["build"]));
    let missing = "Missing required 'slot'";
    let relay = |sent: bool| {
        json!({"code": -32602, "message": missing,
        "data": {"relay": {"at": "h", "sent": sent}}})
    };
    for error in [
        json!({"code": -32000, "message": missing}),
        json!({"code": -32602, "message": "Missing required 'run_id'"}),
        json!({"code": -32023, "message": missing, "data": {"reason": "job_not_open"}}),
        json!({"message": missing}),
        relay(true),
        relay(false),
    ] {
        *lock(&programs.cancel_error) = Some(error.clone());
        let failure = master.cancel("l", "k", Stop::Cancelled).unwrap_err();
        match error.pointer("/data/relay/sent") {
            Some(sent) if sent == false => assert!(matches!(failure, Failure::NotSent(_))),
            Some(_) => assert!(matches!(failure, Failure::NoAnswer(_))),
            None if error["code"].is_null() => assert!(matches!(failure, Failure::NoAnswer(_))),
            None => {
                assert!(matches!(failure, Failure::Answered { code, .. } if error["code"] == code))
            }
        }
        assert_eq!(
            std::mem::take(&mut *lock(&programs.cancel_requests)),
            [json!({"run_id": "one", "cause": "stopped"})]
        );
    }
    net.swap("l", Peer::Down);
    assert!(matches!(
        master.cancel("l", "k", Stop::Cancelled),
        Err(Failure::NotSent(_))
    ));
    assert!(lock(&programs.viewed).is_empty());
    assert!(lock(&programs.cancel_requests).is_empty());
}

#[test]
fn a_timeout_or_a_changed_profile_does_not_cancel_another_slot() {
    for timeout in [true, false] {
        let net = Net::new();
        let master = labelled_chain(&net);
        let _other = net.add_with("z", NetworkRole::Leaf, &[], fast());
        let programs = Programs::install(&net);
        programs.legacy_run("k", "one", tasks(&["build"]));
        let answer = lock(&net.program).clone().unwrap();
        let weak = Arc::downgrade(&net);
        *lock(&net.program) = Some(Arc::new(move |node, method, params, key| {
            let result = answer(node, method, params, key);
            let net = weak.upgrade().unwrap();
            if timeout && method == "agent.workflow_list" {
                // 목록을 받은 뒤 전체 취소의 답이 시한을 넘긴다.
                net.swap("l", Peer::Fails(Arc::new(|| RequestError::TimedOut)));
            } else if !timeout && method == "agent.workflow_get" {
                // 자리를 읽은 직후 같은 프로필이 다른 기기를 가리킨다.
                net.repoint("h", "l", "z");
            }
            result
        }));
        let failure = master.cancel("l", "k", Stop::Cancelled).unwrap_err();
        if timeout {
            assert!(matches!(failure, Failure::NoAnswer(_)), "{failure:?}");
            assert!(lock(&programs.viewed).is_empty());
        } else {
            assert!(matches!(failure, Failure::NotSent(_)), "{failure:?}");
            assert_eq!(*lock(&programs.viewed), ["one"]);
            assert_eq!(programs.asked("z", "agent.workflow_cancel"), []);
        }
        assert!(lock(&programs.cancels).is_empty());
    }
}

#[test]
fn each_older_run_is_cancelled_by_its_own_slots_and_key() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    programs.legacy_run("k", "ended", tasks(&["old"]));
    programs.legacy_run("k", "one", tasks(&["build"]));
    programs.legacy_run("k", "two", tasks(&["test"]));
    programs.legacy_run("other", "three", tasks(&["build"]));
    assert_eq!(master.cancel("l", "k", Stop::Cancelled), Ok(()));
    assert_eq!(*lock(&programs.viewed), ["ended", "one", "two"]);
    assert_eq!(
        *lock(&programs.cancels),
        [
            json!({"run_id": "one", "slot": "build", "cause": "stopped"}),
            json!({"run_id": "two", "slot": "test", "cause": "stopped"}),
        ]
    );
    assert_eq!(master.settled("l", "k"), Ok(true));
    assert_eq!(master.settled("l", "other"), Ok(false));
    assert!(
        lock(&programs.cancel_requests)
            .iter()
            .all(|p| p["run_id"] != "three")
    );
}

#[test]
fn a_pending_job_blocks_cleanup_but_not_the_other_cancels() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    programs.legacy_run("k", "gone", tasks(&["gone"]));
    lock(&programs.gone).push("gone".into());
    assert_eq!(master.cancel("l", "k", Stop::Cancelled), Ok(()));
    assert_eq!(master.settled("l", "k"), Ok(true));

    programs.legacy_run(
        "k",
        "one",
        json!([
            {"state": "pending", "slots": [{"id": "later", "work": {"kind": "task"}}]},
            {"state": "active", "slots": [{"id": "now", "work": {"kind": "task"}}]}
        ]),
    );
    programs.legacy_run("k", "two", tasks(&["next"]));
    let failure = master.cancel("l", "k", Stop::Cancelled).unwrap_err();
    assert!(
        matches!(failure, Failure::Answered { code: -32023, data: Some(data), .. }
        if data["reason"] == "job_not_open")
    );
    assert_eq!(
        *lock(&programs.cancels),
        [
            json!({"run_id": "one", "slot": "now", "cause": "stopped"}),
            json!({"run_id": "two", "slot": "next", "cause": "stopped"}),
        ]
    );
    assert_eq!(master.settled("l", "k"), Ok(false));

    lock(&programs.jobs).get_mut("one").unwrap()[0]["state"] = json!("active");
    lock(&programs.unreadable).push("unknown".into());
    assert!(matches!(
        master.cancel("l", "k", Stop::Cancelled),
        Err(Failure::NoAnswer(_))
    ));
    assert!(matches!(
        master.settled("l", "k"),
        Err(Failure::NoAnswer(_))
    ));
    assert_eq!(lock(&programs.cancels).len(), 3);
    assert_eq!(lock(&programs.cancels)[2]["slot"], "later");
    lock(&programs.unreadable).clear();
    assert_eq!(master.settled("l", "k"), Ok(true));
}

#[test]
fn cancelling_one_slot_on_an_older_node_leaves_its_neighbour_running() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    programs.legacy_run("k", "one", tasks(&["first", "second"]));
    assert_eq!(master.cancel_slot("l", "k", "first"), Ok(()));
    let first = json!({"run_id": "one", "slot": "first"});
    assert_eq!(*lock(&programs.cancel_requests), [first]);
    assert_eq!(master.settled("l", "k"), Ok(false));
}

/// 같은 키의 실행이 여럿이면 모두 멈춘다. 이미 끝난 것은 거절이 아니다.
#[test]
fn a_cancel_by_key_stops_every_run_of_the_key() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    assert_eq!(master.cancel("l", "k", Stop::Run), Ok(()));
    let of = ("l".to_string(), "k".to_string());
    let same_key = ["ended", "l-1", "l-2"].map(str::to_string).to_vec();
    lock(&programs.taken).insert(of, same_key);
    assert_eq!(master.cancel("l", "k", Stop::Run), Ok(()));
    let stopped = |id: &str| json!({"run_id": id, "cause": "stopped"});
    assert_eq!(*lock(&programs.cancels), [stopped("l-1"), stopped("l-2")]);
}

/// 나중 실행이 끝났어도 같은 키의 앞선 실행이 열려 있으면 정리된 것이 아니다. 취소하면 끝난 실행은 그대로 두고
/// 열린 것만 멈춘다.
#[test]
fn a_key_is_settled_only_when_every_run_of_it_is() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    let of = ("l".to_string(), "k".to_string());
    let same_key = ["l-1", "ended"].map(str::to_string).to_vec();
    lock(&programs.taken).insert(of, same_key);
    lock(&programs.open).push("l-1".into());
    assert_eq!(master.settled("l", "k"), Ok(false));
    assert_eq!(master.cancel("l", "k", Stop::Run), Ok(()));
    let stopped = json!({"run_id": "l-1", "cause": "stopped"});
    assert_eq!(*lock(&programs.cancels), [stopped]);
    assert_eq!(master.settled("l", "k"), Ok(true));
}

/// 같은 키의 것일 수 있는 기록을 읽지 못하면, 읽은 실행은 멈추되 모두 멈췄다거나 정리됐다고 하지 않는다.
#[test]
fn a_record_that_cannot_be_read_keeps_the_key_from_being_settled() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    let of = ("l".to_string(), "k".to_string());
    lock(&programs.taken).insert(of, vec!["l-1".into()]);
    lock(&programs.open).push("l-1".into());
    lock(&programs.unreadable).push("l-0".into());
    // 열린 것이 있으면 정리되지 않은 것이 분명하다.
    assert_eq!(master.settled("l", "k"), Ok(false));
    let unread =
        |failure: &Failure| matches!(failure, Failure::NoAnswer(why) if why.contains("l-0"));
    let cancelled = master.cancel("l", "k", Stop::Run);
    assert!(cancelled.as_ref().is_err_and(unread), "{cancelled:?}");
    let stopped = json!({"run_id": "l-1", "cause": "stopped"});
    assert_eq!(*lock(&programs.cancels), [stopped]);
    let settled = master.settled("l", "k");
    assert!(settled.as_ref().is_err_and(unread), "{settled:?}");
}

/// 조회한 뒤 지워진 실행은 멈춘 것으로 센다. 나머지를 멈추지 못한 까닭은 가려지지 않는다.
#[test]
fn a_run_deleted_after_it_was_listed_does_not_hide_what_was_not_stopped() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    lock(&programs.gone).push("gone".into());
    lock(&programs.stuck).push("stuck".into());
    let list = |runs: &[&str]| {
        let of = ("l".to_string(), "k".to_string());
        let runs = runs.iter().map(|id| (*id).to_string()).collect();
        lock(&programs.taken).insert(of, runs);
        lock(&programs.cancels).clear();
    };
    let stopped = [json!({"run_id": "l-1", "cause": "stopped"})];

    list(&["gone", "l-1"]);
    assert_eq!(master.cancel("l", "k", Stop::Run), Ok(()));
    assert_eq!(*lock(&programs.cancels), stopped);

    list(&["gone", "stuck", "l-1"]);
    let failed = master.cancel("l", "k", Stop::Run);
    let busy = |failure: &Failure| matches!(failure, Failure::Answered { code: -32000, .. });
    assert!(failed.as_ref().is_err_and(busy), "{failed:?}");
    assert_eq!(*lock(&programs.cancels), stopped);

    list(&["gone", "l-1"]);
    lock(&programs.unreadable).push("l-0".into());
    let failed = master.cancel("l", "k", Stop::Run);
    let unread =
        |failure: &Failure| matches!(failure, Failure::NoAnswer(why) if why.contains("l-0"));
    assert!(failed.as_ref().is_err_and(unread), "{failed:?}");
    assert_eq!(*lock(&programs.cancels), stopped);
}

#[test]
fn the_candidates_are_the_connected_nodes_and_the_master_while_it_is_listed() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    assert_eq!(ready(&master, &needs(&[], 0)), ["h", "l", "m"]);
    lock(&programs.full).push("h".into());
    assert_eq!(ready(&master, &needs(&[], 1)), ["l", "m"]);
    lock(&net.selves).clear();
    assert_eq!(ready(&master, &needs(&[], 1)), ["l"]);
    assert!(master.choose(&needs(&["os.none"], 0), false).is_err());
    // 이 머신에서만 돌 수 있는 일은 이 머신이 목록에 없으면 받을 곳이 없다.
    assert!(master.choose(&needs(&[], 0), true).is_err());
    // 어느 머신의 한도보다도 많이 요구한다.
    assert!(master.choose(&needs(&[], 1001), false).is_err());

    // 네트워크를 나간 노드는 후보가 아니다.
    let leaf = net.node("l");
    leaf.apply(&rejecting("m", &leaf.settings()));
    eventually("the master sees that the leaf left", || {
        state(&master, "l") == "rejected"
    });
    let left = master.submit("l", "k", &json!({}));
    assert!(matches!(left, Err(Failure::NotSent(_))), "{left:?}");
    assert_eq!(programs.asked("l", "agent.workflow_submit").len(), 0);
}

#[test]
fn a_master_that_was_never_configured_gives_work_to_itself_until_it_is_unlisted() {
    let net = Net::new();
    let programs = Programs::install(&net);
    let master = net.add("m", NetworkRole::Master, &[]);
    eventually("the master lists itself", || !lock(&net.selves).is_empty());
    assert_eq!(ready(&master, &needs(&[], 0)), ["m"]);
    assert_eq!(master.submit("m", "k", &json!({})), Ok(Submitted::Accepted));
    assert_eq!(
        programs.asked("m", "agent.workflow_submit"),
        [Some("k".into())]
    );

    // 사용자가 목록에서 뺀 뒤 다시 시작해도 다시 올라가지 않는다.
    let marker = super::stored::file(&net, "m", "self-seeded");
    eventually("the marker is written", || marker.exists());
    lock(&net.selves).clear();
    let master = net.restart("m");
    tasty_utils::time::sleep(Duration::from_millis(300));
    assert!(lock(&net.selves).is_empty());
    assert!(master.choose(&needs(&[], 0), false).is_err());
}

#[test]
fn a_node_that_is_not_a_master_neither_lists_itself_nor_sends_work() {
    let net = Net::new();
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    tasty_utils::time::sleep(Duration::from_millis(200));
    assert!(lock(&net.selves).is_empty());
    assert!(!hub.is_master());
    let sent = hub.submit("l", "k", &json!({}));
    assert!(matches!(sent, Err(Failure::NotSent(_))), "{sent:?}");
}

#[test]
fn a_node_that_cannot_be_reached_took_nothing_and_an_answer_of_the_last_node_is_kept() {
    let net = Net::new();
    let (master, _hub, _leaf) = chain(&net);
    let programs = Programs::install(&net);
    let refused = master.view("l", "unknown");
    assert!(
        matches!(refused, Err(Failure::Answered { code: -32602, .. })),
        "{refused:?}"
    );
    net.swap("l", Peer::Down);
    let sent = master.submit("l", "k", &json!({}));
    assert!(matches!(sent, Err(Failure::NotSent(_))), "{sent:?}");
    net.swap("h", Peer::Down);
    let sent = master.submit("l", "k", &json!({}));
    assert!(matches!(sent, Err(Failure::NotSent(_))), "{sent:?}");
    assert_eq!(programs.asked("l", "agent.workflow_submit").len(), 0);
}

#[test]
fn only_the_node_above_in_the_own_network_may_ask_and_only_the_listed_requests() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["l"]),
            ("l", NetworkRole::Leaf, &[]),
        ],
    );
    let leaf = &nodes[1];
    let programs = Programs::install(&net);
    let relayed = |from: &str, method: &str| {
        let params = json!({"master": "m", "route": [], "method": method,
            "params": {"needs": {"tasks": []}}, "timeout_ms": 1000});
        let answer = leaf.answer(from, RELAY_METHOD, params, &|method, params, key| {
            programs.answer("l", method, &params, key.as_deref())
        });
        answer.map_err(|error| error["code"].as_i64())
    };
    assert_eq!(relayed("m", "network.offer").unwrap()["can"], "now");
    assert_eq!(relayed("x", "network.offer"), Err(Some(-32026)));
    assert_eq!(relayed("x", "agent.budget_list"), Err(Some(-32026)));
    assert_eq!(relayed("m", "surface.close"), Err(Some(-32601)));
    // 넘겨받은 요청으로만 답한다.
    let direct = leaf.answer("m", "network.offer", json!({}), &|_, _, _| Ok(json!({})));
    assert_eq!(direct.unwrap_err()["code"], -32601);
}

/// 새 세션을 여는 task에는 답하는 머신이 자기 세션 몫을 더해 판정한다. 접수가 잡는 양과 같다.
#[test]
fn a_task_that_opens_a_session_is_judged_with_the_share_of_the_machine_asked() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["l"]),
            ("l", NetworkRole::Leaf, &[]),
        ],
    );
    let answer = |budget: &Value, tasks: Value| {
        let params = json!({"master": "m", "route": [], "method": "network.offer",
            "params": {"needs": {"tasks": tasks}}, "timeout_ms": 1000});
        let answer = nodes[1].answer("m", RELAY_METHOD, params, &|method, _, _| {
            assert_eq!(method, "agent.budget_list");
            Ok(budget.clone())
        });
        answer.expect("an offer")["can"].clone()
    };
    let opens = |now: bool| json!([{"now": now, "session": "claude"}]);
    // 이어 쓰는 세션은 종류를 싣지 않는다.
    let goes_on = json!([{"now": true}]);
    let budget = |used: u32, pressure: &str| {
        json!({"budget": {"cpu_millis": 2000}, "used": {"cpu_millis": used, "memory_mib": 0},
            "direct": {"cpu_millis": 0, "memory_mib": 0}, "pressure": pressure,
            "sessions": {"claude": {"cpu_millis": 500, "memory_mib": 1024}}})
    };

    assert_eq!(answer(&budget(1500, "normal"), opens(true)), "now");
    // 메모리 압박으로 보류하는 중이다.
    assert_eq!(answer(&budget(0, "hold"), opens(true)), "busy");
    assert_eq!(answer(&budget(0, "hold"), opens(false)), "now");
    assert_eq!(answer(&budget(0, "hold"), goes_on.clone()), "now");
    // 남은 몫이 세션 몫보다 적다.
    assert_eq!(answer(&budget(1501, "normal"), opens(true)), "busy");
    assert_eq!(answer(&budget(1501, "normal"), opens(false)), "now");
    assert_eq!(answer(&budget(1501, "normal"), goes_on), "now");
    // task가 적은 요구와 세션 몫을 더한 것이 총량을 넘으면 기다려도 받을 수 없다.
    for now in [true, false] {
        let asks = |cpu: u32| json!([{"now": now, "session": "claude", "cpu_millis": cpu}]);
        assert_eq!(answer(&budget(0, "normal"), asks(1500)), "now");
        assert_eq!(answer(&budget(0, "normal"), asks(1501)), "never");
    }

    // 세션 몫을 정하지 않았거나 다른 종류에만 정한 머신은 더할 것이 없다.
    for sessions in [
        Value::Null,
        json!({"codex": {"cpu_millis": 500, "memory_mib": 0}}),
    ] {
        let mut without = budget(2000, "hold");
        without["sessions"] = sessions;
        assert_eq!(answer(&without, opens(true)), "now");
    }
    // 예산이 없는 머신은 세션 몫이 있어도 막지 않는다.
    let mut unlimited = budget(2000, "normal");
    unlimited["budget"] = json!({});
    unlimited
        .as_object_mut()
        .expect("an object")
        .remove("pressure");
    assert_eq!(answer(&unlimited, opens(true)), "now");
}

/// 함께 맡긴 task에 밖의 끝난 모양을 채우고 그 가운데 하나를 취소한다. 허브를 거쳐 맡은 머신에만 닿는다.
#[test]
fn the_tasks_placed_together_are_filled_and_cancelled_on_their_machine() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let programs = Programs::install(&net);
    let outcome =
        |bytes: usize| json!({"state": "succeeded", "output": {"value": "x".repeat(bytes)}});
    let absent = master.fill("l", "k", &json!({"x": outcome(1)}));
    assert!(matches!(absent, Err(Failure::NotSent(_))), "{absent:?}");
    let absent = master.cancel_slot("l", "k", "task");
    assert!(matches!(absent, Err(Failure::NotSent(_))), "{absent:?}");
    assert_eq!(master.read_report("l", "k"), Ok(None));
    assert_eq!(master.submit("l", "k", &json!({})), Ok(Submitted::Accepted));
    let report = master.read_report("l", "k").unwrap().expect("a report");
    assert!(report.ended);
    assert_eq!(
        report.slots,
        [("a".to_string(), json!({"state": "failed"}))].into()
    );

    let small = json!({"x": outcome(1)});
    assert_eq!(master.fill("l", "k", &small), Ok(()));
    assert_eq!(master.fill("l", "k", &small), Ok(()));
    let sent = json!({"run_id": "l-1", "inputs": small});
    assert_eq!(*lock(&programs.fills), [sent.clone(), sent]);
    // 요청 하나의 상한까지 찬 값도 출력을 빼지 않고 전한다.
    let limit = usize::try_from(REPORT_BYTES).unwrap();
    let empty = json!({"big": outcome(0)}).to_string().len();
    let full = json!({"big": outcome(limit - empty)});
    assert_eq!(master.fill("l", "k", &full), Ok(()));
    assert_eq!(lock(&programs.fills)[2]["inputs"], full);

    assert_eq!(master.cancel_slot("l", "k", "task"), Ok(()));
    // 멈춤이 아니라 그 자리의 취소다.
    let asked = json!({"run_id": "l-1", "slot": "task"});
    assert_eq!(*lock(&programs.cancels), [asked]);
    assert_eq!(master.cancel_slot("l", "k", "ended"), Ok(()));
    let unknown = master.cancel_slot("l", "k", "none");
    assert!(
        matches!(unknown, Err(Failure::Answered { .. })),
        "{unknown:?}"
    );
    assert_eq!(programs.asked("h", "agent.workflow_fill"), []);
}

/// 어느 머신에도 없는 라벨만 미리 안다. 아는 머신이 없으면 없다고 하지 않는다.
#[test]
fn only_labels_no_known_machine_has_are_impossible() {
    let net = Net::new();
    let master = labelled_chain(&net);
    let _programs = Programs::install(&net);
    assert_eq!(master.possible(&needs(&["os.far"], 99_999)), Ok(()));
    let refused = master.possible(&needs(&["os.none"], 0));
    assert!(refused.is_err_and(|why| why.contains("os.none")));
    let lonely = Net::new().add("m", NetworkRole::Master, &[]);
    assert_eq!(lonely.possible(&needs(&["os.none"], 0)), Ok(()));
}
