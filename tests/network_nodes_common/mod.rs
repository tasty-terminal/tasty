//! 네트워크 노드 통합 시험이 함께 쓰는 도우미: 머신 목록 올리기, 구성 실행, 그래프 읽기.
// 이유: 시험 바이너리마다 이 모듈의 일부만 쓴다.
#![allow(dead_code)]

pub mod placed;
pub mod restartable;

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

use crate::common::TastyInstance;

/// 시험이 띄운 호스트 하나. 시험 내내 도는 호스트와 다시 시작할 수 있는 호스트를 같은 도우미로 다룬다.
pub trait Node {
    fn call(&self, method: &str, params: Value) -> Value;
    /// 데이터 홈(`TASTY_HOME`).
    fn data_home(&self) -> std::path::PathBuf;
    /// 사용자 홈. 알려진 데이터 루트(`~/.tasty-debug`)가 이 아래에 있다.
    fn home(&self) -> std::path::PathBuf;
    fn ipc_port(&self) -> u16;
    /// 이 호스트가 게시한 연결 레코드의 경로.
    fn record(&self) -> std::path::PathBuf;
}

impl Node for TastyInstance {
    fn call(&self, method: &str, params: Value) -> Value {
        TastyInstance::call(self, method, params)
    }

    fn data_home(&self) -> std::path::PathBuf {
        self.tasty_home()
    }

    fn home(&self) -> std::path::PathBuf {
        self.user_home().to_path_buf()
    }

    fn ipc_port(&self) -> u16 {
        self.port()
    }

    fn record(&self) -> std::path::PathBuf {
        self.connection_record_path()
    }
}

pub fn device_id(instance: &impl Node) -> String {
    instance.call("system.info", json!({}))["device_id"]
        .as_str()
        .expect("system.info device_id")
        .to_string()
}

/// `central` 의 데이터 홈에 `node` 를 가리키는 프로필과 머신 목록을 쓴다.
pub fn register(central: &impl Node, node_port: u16, record: &std::path::Path, name: &str) {
    let home = central.data_home();
    publish(central, record);
    std::fs::write(
        home.join_local("remote-profiles.toml"),
        format!(
            "version = 1\n\n[[profile]]\nname = \"{name}\"\nkind = \"tasty-attach\"\n\n\
             [profile.fields]\nhost = \"127.0.0.1:{node_port}\"\nport_mode = \"auto\"\nremote_tasty = \"tasty\"\n"
        ),
    )
    .expect("profile");
    let machine: tasty_machines::Machine =
        serde_json::from_value(json!({ "profile": name })).expect("machine");
    // 마스터가 된 호스트는 자기 자신을 이 목록에 올린다. 그 항목은 남긴다.
    tasty_machines::Machines::edit(&home.join_local("machines.json"), |list| {
        let others: Vec<String> = list
            .iter()
            .filter(|(_, listed)| !listed.this_machine)
            .map(|(listed, _)| listed.to_string())
            .collect();
        for other in others {
            list.remove(&other);
        }
        list.add(name, machine)
    })
    .expect("list");
}

/// [`register`]와 같은데, 이미 있는 프로필과 머신을 남기고 더한다.
pub fn register_beside(central: &impl Node, node_port: u16, record: &std::path::Path, name: &str) {
    let home = central.data_home();
    let profiles = home.join_local("remote-profiles.toml");
    let list = home.join_local("machines.json");
    let kept = std::fs::read_to_string(&profiles).expect("profiles");
    let before = tasty_machines::Machines::load_from(&list).expect("list");
    register(central, node_port, record, name);
    let added = std::fs::read_to_string(&profiles).expect("profiles");
    let added = added.split_once("[[profile]]").expect("a profile").1;
    std::fs::write(&profiles, format!("{kept}\n[[profile]]{added}")).expect("profiles");
    tasty_machines::Machines::edit(&list, |list| {
        for (other, machine) in before.iter().filter(|(_, listed)| !listed.this_machine) {
            list.add(other, machine.clone())?;
        }
        Ok::<_, tasty_machines::RegistryError>(())
    })
    .expect("list");
}

/// `central` 이 loopback 프로필로 접속할 때 읽는 연결 레코드를 그 노드의 것으로 바꾼다.
pub fn publish(central: &impl Node, record: &std::path::Path) {
    let _published = tasty_ipc::connection_record::read_record(record)
        .unwrap()
        .publish(&tasty_ipc::connection_record::record_path_for(
            &central.home().join_local(".tasty-debug/tasty.port"),
        ))
        .unwrap();
}

/// 이 빌드의 CLI 를 그 호스트의 데이터 폴더에서 실행하고 표준 출력을 돌려준다.
pub fn cli(instance: &impl Node, args: &[&str]) -> String {
    let (stdout, stderr) = cli_with_notes(instance, args);
    assert_eq!(stderr, "", "{args:?}");
    stdout
}

/// [`cli`]와 같고, 결과와 따로 표준 오류에 쓴 글도 돌려준다.
pub fn cli_with_notes(instance: &impl Node, args: &[&str]) -> (String, String) {
    let record = instance.record().display().to_string();
    let port_file = record.strip_suffix(".record-v2").expect("record path");
    let output = std::process::Command::new(crate::common::spawn_diag::instance_bin())
        .args(["--port-file", port_file])
        .args(args)
        .env("HOME", instance.home())
        .env("TASTY_HOME", instance.data_home())
        .env_remove("TASTY_SURFACE_ID")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run the CLI");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {stderr}");
    let stdout = String::from_utf8(output.stdout).expect("CLI output");
    (stdout, stderr.into_owned())
}

/// 구성을 시작하고 끝난 상태를 읽는다.
pub fn configure(master: &impl Node, params: Value) -> Value {
    follow(master, &master.call("network.configure", params))
}

/// 시작한 구성이나 라벨 재조회가 끝난 상태를 읽는다.
pub fn follow(master: &impl Node, started: &Value) -> Value {
    assert_eq!(started["state"], "running", "{started}");
    let config_id = started["config_id"]
        .as_str()
        .expect("config_id")
        .to_string();
    let mut last = Value::Null;
    let ended = tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(60),
        Duration::from_millis(50),
        |_| {
            last = master.call(
                "network.configure_status",
                json!({ "config_id": config_id }),
            );
            last["state"] != "running"
        },
    );
    assert!(ended, "the configure did not end: {last}");
    assert_eq!(last["config_id"], config_id.as_str());
    last
}

pub fn node<'a>(graph: &'a Value, id: &str) -> &'a Value {
    graph["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["device_id"] == id)
        .unwrap_or_else(|| panic!("no node {id} in {graph}"))
}

pub fn refusal(instance: &TastyInstance, method: &str, params: Value) -> (i64, String) {
    let response = instance.call_raw(method, params);
    let error = &response["error"];
    (
        error["code"]
            .as_i64()
            .unwrap_or_else(|| panic!("no error: {response}")),
        error["data"]["reason"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

/// 마스터 → 허브 → leaf 를 잇는다. 허브와 leaf 의 기기 ID 를 돌려준다.
pub fn chain(master: &impl Node, hub: &impl Node, leaf: &impl Node) -> (String, String) {
    hub.call("network.role_set", json!({"role": "hub"}));
    register(master, hub.ipc_port(), &hub.record(), "hub-a");
    register(hub, leaf.ipc_port(), &leaf.record(), "leaf-a");
    (device_id(hub), device_id(leaf))
}
