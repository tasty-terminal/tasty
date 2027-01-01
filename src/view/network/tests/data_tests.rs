use super::*;
use serde_json::json;

fn shown() -> Value {
    json!({"config":null, "nodes":[
        {"device_id":"m","state":"connected","depth":0,"role":"master","labels":[],"names":[],"reach":null},
        {"device_id":"x","state":"connected","depth":2,"parent":"h","role":"leaf","labels":["fast"],
            "names":[{"hub":"h","machine":"one"},{"hub":"b","machine":"other"}],
            "reach":{"reachable":false,"behind":"h","reason":"down","failing_since_ms":7}},
        {"state":"unreachable_unidentified","labels":[],"names":[{"hub":"b","machine":"one"}]}
    ],"links":[
        {"from":"h","to":"x","machine":"one","result":"reached"},
        {"from":"b","to":"x","machine":"other","result":"already_visited"},
        {"from":"b","machine":"one","result":"unreachable","detail":"timeout"}
    ]})
}

#[test]
fn reach_is_optional_and_paths_do_not_duplicate_a_device() {
    let mut raw = shown();
    let (g, map) = graph_of(raw.clone(), |n| n.to_string()).unwrap();
    assert_eq!((g.at.clone(), g.config_id.clone()), (None, None));
    assert_eq!(machines(&g).len(), 3);
    assert_eq!(g.nodes[1].names.len(), 2);
    assert_eq!(g.nodes[1].role, Some(NetworkRole::Leaf));
    assert_eq!(node_key(&g.nodes[2]), "?b/one");
    assert_eq!(g.links[1].result, LinkResult::AlreadyVisited);
    assert_eq!(link_target(&g.links[2]), "?b/one");
    assert_eq!(map.len(), 1);
    assert_eq!(judge(&g.nodes[1], Some(&map)).kind, ReachKind::Blocked);
    assert_eq!(map["x"].as_ref().unwrap().since.as_deref(), Some("7"));
    raw["nodes"][1]["reach"] = Value::Null;
    let (g, map) = graph_of(raw, |_| unreachable!()).unwrap();
    assert!(map.is_empty());
    assert_eq!(judge(&g.nodes[1], Some(&map)).kind, ReachKind::Unknown);
}

#[test]
fn only_a_matching_failed_map_belongs_to_the_last_run() {
    let mut current = shown();
    current["config"] = json!({"config_id":"valid","configured_at_ms":20});
    let mut failed = shown();
    failed["config"] = json!({"config_id":"try","configured_at_ms":10,"outcome":{"state":"failed","reason":"size"}});
    let stamp = |ms: u64| ms.to_string();
    assert!(attempt_of(&current, &failed, &Value::Null, stamp).is_none());
    failed["config"]["configured_at_ms"] = json!(30);
    let mut snap = Snapshot::empty(Role::Master);
    snap.load(Ok(current.clone()), failed.clone(), Value::Null, vec![]);
    assert_eq!(snap.graph.config_id.as_deref(), Some("valid"));
    let attempt = snap.attempt.unwrap();
    assert_eq!(attempt.graph.unwrap().config_id.as_deref(), Some("try"));
    let run = json!({"state":"failed","config_id":"new","reason":"unreadable"});
    let a = attempt_of(&current, &failed, &run, stamp).unwrap();
    assert_eq!(a.reason, "unreadable");
    assert!(a.graph.is_none());
}

fn attempt_after_failed_label_refresh(failed: &Value) -> Option<FailedAttempt> {
    let current = json!({"config":{"config_id":"valid","configured_at_ms":20}});
    let run = json!({
        "config_id":"refresh", "state":"failed", "reason":"1 of 2 nodes gave no labels",
        "nodes":[{"device_id":"h","error":"timeout"},{"device_id":"x","labels":["fast"]}]
    });
    attempt_of(&current, failed, &run, |ms| ms.to_string())
}

fn failed_map(at_ms: u64) -> Value {
    let mut failed = shown();
    failed["config"] = json!({
        "config_id":"try", "configured_at_ms":at_ms, "outcome":{"state":"failed","reason":"size"}
    });
    failed
}

#[test]
fn failed_label_refresh_without_a_newer_map_shows_no_attempt() {
    assert!(attempt_after_failed_label_refresh(&Value::Null).is_none());
    assert!(attempt_after_failed_label_refresh(&failed_map(10)).is_none());
}

#[test]
fn failed_label_refresh_preserves_a_newer_failed_map() {
    let attempt = attempt_after_failed_label_refresh(&failed_map(30)).unwrap();
    assert_eq!(attempt.id, "try");
    assert_eq!(attempt.reason, "size");
    assert_eq!(attempt.graph.unwrap().config_id.as_deref(), Some("try"));
}

#[test]
fn budget_refresh_and_failure_keep_the_time_of_the_last_success() {
    let read = |status| {
        budget(
            BudgetSeen {
                device_id: "m".into(),
                status,
                last: Some(BudgetReading {
                    at_ms: 42,
                    budget: tasty_agent::budget::Budget {
                        cpu_millis: Some(8000),
                        memory_mib: Some(16384),
                    },
                    used: tasty_agent::budget::Amount {
                        cpu_millis: 2000,
                        memory_mib: 4096,
                    },
                    direct: tasty_agent::budget::Amount {
                        cpu_millis: 1000,
                        memory_mib: 2048,
                    },
                }),
            },
            |ms| ms.to_string(),
        )
        .1
    };
    let BudgetRead::Ready(v) = read(BudgetStatus::Read) else {
        panic!("ready")
    };
    assert_eq!(axis_use(Resource::Cpu, v.cpu).amount, "3 / 8");
    assert_eq!(axis_use(Resource::Memory, v.memory).amount, "6 / 16");
    assert_eq!(v.at, "42");
    assert_eq!(
        read(BudgetStatus::Reading),
        BudgetRead::Loading(Some(v.clone()))
    );
    assert_eq!(
        read(BudgetStatus::Failed {
            reason: "down".into(),
            at_ms: 99
        }),
        BudgetRead::Failed {
            reason: "down".into(),
            previous: Some(v)
        }
    );
}

#[test]
fn loading_and_read_failure_have_distinct_screens() {
    let read = |reason| {
        let mut snap = Snapshot::empty(Role::Master);
        snap.load(
            Err(Refusal {
                reason,
                message: "cannot read".into(),
            }),
            Value::Null,
            Value::Null,
            vec![],
        );
        snap.read
    };
    assert_eq!(read("state_loading"), NetworkRead::Loading);
    assert_eq!(read("unreadable"), NetworkRead::Error("cannot read".into()));
}
