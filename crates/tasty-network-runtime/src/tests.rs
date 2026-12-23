use std::path::PathBuf;

use serde_json::{Value, json};
use tasty_settings::{NetworkRole, NetworkSettings};
use tasty_utils::local_path::LocalPathExt as _;

use std::sync::Arc;

use crate::{Below, Channel, Host, NetworkNodes, Target};

/// 시험에서 쓰는 이 기기의 ID.
const ME: &str = "me";
const VERSION: &str = "9.9.9";

struct TestHost {
    home: PathBuf,
}

impl Host for TestHost {
    fn device_id(&self) -> Result<String, String> {
        Ok(ME.to_string())
    }

    fn data_home(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }

    fn version(&self) -> String {
        VERSION.to_string()
    }

    fn call(
        &self,
        method: &str,
        _params: Value,
        _key: Option<&str>,
        _wait: std::time::Duration,
    ) -> Result<Value, crate::HostError> {
        Err(crate::HostError::NoAnswer(format!(
            "{method} is not answered here"
        )))
    }
}

/// 머신 목록이 빈 머신.
struct NoMachines;

impl Below for NoMachines {
    fn targets(&self) -> Result<Vec<Target>, String> {
        Ok(Vec::new())
    }

    fn this_machine(&self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn list_this_machine(&self) -> Result<(), String> {
        Ok(())
    }

    fn open(&self, profile: &str) -> Result<Box<dyn Channel>, String> {
        Err(format!("no machine {profile}"))
    }
}

fn service(role: NetworkRole, labels: &[&str]) -> (NetworkNodes, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("dir");
    let service = NetworkNodes::new(
        TestHost {
            home: dir.path().to_path_buf(),
        },
        Arc::new(NoMachines),
    );
    service.wait_loaded();
    service.apply(&NetworkSettings {
        role,
        labels: labels.iter().map(|label| (*label).to_string()).collect(),
        ..Default::default()
    });
    (service, dir)
}

fn request(master: &str, path: &[&str]) -> Value {
    json!({"config_id": "c1", "master": master, "path": path, "depth": 4,
           "exclude": [], "remaining_ms": 5000, "max_response_bytes": 1_048_576})
}

#[test]
fn a_leaf_answers_with_its_role_version_and_labels() {
    let (service, _dir) = service(NetworkRole::Leaf, &["os.linux"]);
    let answer = service
        .answer_configure("sender", request("master", &["master", "sender"]))
        .expect("answer");
    assert_eq!(
        answer,
        json!({"node": {"device_id": ME, "role": "leaf",
                        "version": VERSION, "labels": ["os.linux"]}})
    );
}

#[test]
fn a_hub_does_not_send_the_request_on_and_reports_no_links() {
    let (service, _dir) = service(NetworkRole::Hub, &[]);
    let answer = service
        .answer_configure("m", request("m", &["m"]))
        .expect("answer");
    assert_eq!(answer["node"]["role"], "hub");
    assert_eq!(answer.get("links"), None);
}

#[test]
fn the_path_must_start_at_the_master_and_end_at_the_sender() {
    let (service, _dir) = service(NetworkRole::Leaf, &[]);
    for (sender, params) in [
        ("other", request("m", &["m"])),
        ("m", request("m", &[])),
        ("s", request("m", &["x", "s"])),
        ("m", json!({"config_id": "c1"})),
    ] {
        let error = service
            .answer_configure(sender, params.clone())
            .expect_err("refused");
        assert_eq!(error["code"], -32602, "{params}: {error}");
    }
}

#[test]
fn a_node_on_the_path_and_another_master_stop_with_the_reason() {
    let (hub, _dir) = service(NetworkRole::Hub, &["a"]);
    let visited = hub
        .answer_configure("s", request("m", &["m", ME, "s"]))
        .expect("answer");
    assert_eq!(
        visited,
        json!({"node": {"device_id": ME, "role": "hub", "stop": "already_visited"}})
    );

    let (master, _dir) = service(NetworkRole::Master, &["a"]);
    let other = master
        .answer_configure("m", request("m", &["m"]))
        .expect("answer");
    assert_eq!(
        other,
        json!({"node": {"device_id": ME, "role": "master", "stop": "other_master"}})
    );
    // 자기가 시작한 구성이 돌아온 것은 다른 마스터가 아니라 이미 지나온 노드다.
    let back = master
        .answer_configure("s", request(ME, &[ME, "s"]))
        .expect("answer");
    assert_eq!(back["node"]["stop"], "already_visited");
}

#[test]
fn only_a_master_starts_a_configure_or_shows_the_graph() {
    for role in [NetworkRole::Leaf, NetworkRole::Hub] {
        let (service, _dir) = service(role, &[]);
        assert_eq!(
            service
                .start_configure(10_000, 1_048_576, None)
                .expect_err("refused")
                .reason,
            "not_master"
        );
        assert_eq!(
            service.show(false).expect_err("refused").reason,
            "not_master"
        );
        assert_eq!(
            service.configure_status(None).expect_err("refused").reason,
            "unknown_config"
        );
    }
}

#[test]
fn a_master_that_never_configured_shows_only_itself() {
    let (service, _dir) = service(NetworkRole::Master, &["big"]);
    let graph = service.show(false).expect("graph");
    assert_eq!(graph["config"], Value::Null);
    assert_eq!(graph["links"], json!([]));
    assert_eq!(graph["nodes"].as_array().map(Vec::len), Some(1));
    let node = &graph["nodes"][0];
    assert_eq!(node["device_id"], ME);
    assert_eq!(node["role"], "master");
    assert_eq!(node["state"], "connected");
    assert_eq!(node["depth"], 0);
    assert_eq!(node["labels"], json!(["big"]));
    assert_eq!(service.show(true).expect("failed map"), Value::Null);
}

#[test]
fn settings_that_fail_validation_fall_back_to_the_defaults() {
    let (service, _dir) = service(NetworkRole::Master, &[]);
    service.apply(&NetworkSettings {
        role: NetworkRole::Master,
        labels: vec!["Not A Label".into()],
        ..Default::default()
    });
    assert_eq!(service.settings(), NetworkSettings::default());
}

#[test]
fn the_files_live_under_network_in_the_data_home() {
    let (service, dir) = service(NetworkRole::Master, &[]);
    assert_eq!(
        service.dir().expect("dir"),
        dir.path().join_local("network")
    );
}

struct NoKeyHost;

impl Host for NoKeyHost {
    fn device_id(&self) -> Result<String, String> {
        Err("the device key is unreadable".into())
    }

    fn data_home(&self) -> Option<PathBuf> {
        None
    }

    fn version(&self) -> String {
        VERSION.to_string()
    }

    fn call(
        &self,
        method: &str,
        _params: Value,
        _key: Option<&str>,
        _wait: std::time::Duration,
    ) -> Result<Value, crate::HostError> {
        Err(crate::HostError::NoAnswer(format!(
            "{method} is not answered here"
        )))
    }
}

#[test]
fn a_host_without_a_device_key_refuses_with_the_reason() {
    let service = NetworkNodes::new(NoKeyHost, Arc::new(NoMachines));
    service.wait_loaded();
    let error = service
        .answer_configure("m", request("m", &["m"]))
        .expect_err("refused");
    assert_eq!(error["code"], crate::ERR_NETWORK_REFUSED);
    assert_eq!(error["data"]["reason"], "no_device_key");

    service.apply(&NetworkSettings {
        role: NetworkRole::Master,
        ..Default::default()
    });
    assert_eq!(
        service
            .start_configure(10_000, 1_048_576, None)
            .expect_err("refused")
            .reason,
        "no_device_key"
    );
}

#[test]
fn the_stored_files_roundtrip_and_a_missing_file_is_empty() {
    use crate::store::{load_graph, load_peers, save_graph, save_peers};
    let dir = tempfile::tempdir().expect("dir");
    let graph_path = dir.path().join_local("network").join_local("graph.json");
    let peers_path = dir.path().join_local("network").join_local("peers.json");
    assert_eq!(load_graph(&graph_path).expect("no graph"), None);
    assert_eq!(load_peers(&peers_path).expect("no peers").get("p"), None);

    let (service, _home) = service(NetworkRole::Master, &["big"]);
    let shown = service.show(false).expect("graph");
    let graph: tasty_network_nodes::Graph =
        serde_json::from_value(json!({"config": {"config_id": "c", "configured_at_ms": 1,
            "max_depth": 7, "exclude": [], "timeout_ms": 1, "max_response_bytes": 1,
            "outcome": {"state": "completed"}}, "nodes": shown["nodes"], "links": []}))
        .expect("graph");
    save_graph(&graph_path, &graph).expect("saved");
    assert_eq!(load_graph(&graph_path).expect("graph"), Some(graph));
    let mut peers = tasty_network_nodes::Peers::default();
    peers.record("p", "aa");
    save_peers(&peers_path, &peers).expect("saved");
    assert_eq!(load_peers(&peers_path).expect("peers").get("p"), Some("aa"));

    std::fs::write(&graph_path, b"{").expect("write");
    std::fs::write(&peers_path, b"not json").expect("write");
    assert!(load_graph(&graph_path).is_err());
    assert_eq!(
        load_peers(&peers_path).expect_err("not the record").kind(),
        std::io::ErrorKind::InvalidData
    );
}
