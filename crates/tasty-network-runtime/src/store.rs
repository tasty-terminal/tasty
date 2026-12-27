//! 그래프와 기기 ID 기록, 소속의 저장 위치와 파일 읽기·쓰기, 저장된 그래프 보이기.

use std::io;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tasty_network_nodes::{ConfigRecord, Graph, Membership, Outcome, Peers};
use tasty_settings::{NetworkRole, NetworkSettings};

use crate::{NetworkNodes, Refusal};

/// 데이터 폴더 아래에서 네트워크 노드의 파일을 두는 폴더.
pub(crate) const DIR: &str = "network";
/// 흐름에 쓰는 그래프.
pub(crate) const GRAPH_FILE: &str = "graph.json";
/// 마지막으로 실패한 구성의 지도.
pub(crate) const FAILED_GRAPH_FILE: &str = "graph-failed.json";
/// 프로필마다 마지막으로 확인한 기기 ID.
pub(crate) const PEERS_FILE: &str = "peers.json";
/// 이 머신의 소속.
pub(crate) const MEMBERSHIP_FILE: &str = "membership.json";

/// 전하지 못한 해제의 기록.
pub(crate) const UNDELIVERED_FILE: &str = "undelivered-release.json";
/// 이 노드의 "위로 올릴 목록".
pub(crate) const OUTBOX_FILE: &str = "outbox.json";
/// 마스터의 받은 항목 목록.
pub(crate) const INBOX_FILE: &str = "inbox.json";
/// 넘긴 workflow의 질의에 받은 답을 항목마다 두는 폴더.
pub(crate) const ANSWERS_DIR: &str = "answers";

/// JSON 파일을 읽는다. 파일이 없으면 `None`이고, 읽었는데 그 모양이 아니면 오류다.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    crate::view::off_main("a read of a network state file");
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// 폴더를 만들고 임시 파일로 쓴 뒤 바꿔 넣는다.
fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    crate::view::off_main("a write of a network state file");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    bytes.push(b'\n');
    tasty_utils::file_replace::replace(path, &bytes)
}

/// 위 방향의 목록. 파일이 없으면 빈 목록이다.
pub(crate) fn load_kept<T: DeserializeOwned + Default>(path: &Path) -> io::Result<T> {
    read_json(path).map(Option::unwrap_or_default)
}

/// 위 방향의 목록을 쓴다. 이 쓰기가 끝난 뒤에 `ack`가 나가므로 내용을 디스크에 내린 뒤 바꿔 넣는다.
pub(crate) fn save_kept(path: &Path, value: &impl Serialize) -> io::Result<()> {
    crate::view::off_main("a write of a network state file");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let options = tasty_utils::file_replace::Options {
        sync: true,
        ..Default::default()
    };
    tasty_utils::file_replace::replace_with(path, &bytes, options)
}

/// 저장된 그래프. 파일이 없으면 `None`이다.
pub(crate) fn load_graph(path: &Path) -> io::Result<Option<Graph>> {
    read_json(path)
}

pub(crate) fn save_graph(path: &Path, graph: &Graph) -> io::Result<()> {
    write_json(path, graph)
}

/// 기기 ID 기록. 파일이 없으면 빈 기록이다.
pub(crate) fn load_peers(path: &Path) -> io::Result<Peers> {
    read_json(path).map(Option::unwrap_or_default)
}

pub(crate) fn save_peers(path: &Path, peers: &Peers) -> io::Result<()> {
    write_json(path, peers)
}

/// 저장된 소속. 파일이 없으면 `None`이다.
pub(crate) fn load_membership(path: &Path) -> io::Result<Option<Membership>> {
    read_json(path)
}

pub(crate) fn save_membership(path: &Path, membership: &Membership) -> io::Result<()> {
    write_json(path, membership)
}

pub(crate) fn remove_membership(path: &Path) -> io::Result<()> {
    remove_json(path)
}

/// 상태 파일을 지운다. 파일이 없으면 할 일이 없다.
pub(crate) fn remove_json(path: &Path) -> io::Result<()> {
    crate::view::off_main("a removal of a network state file");
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub(crate) fn now_ms() -> u64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system())
        .map_or(0, |ms| u64::try_from(ms).unwrap_or(u64::MAX))
}

/// 그래프에 적는 구성 기록. 결과는 취합이 정한다.
pub(crate) fn record(
    config_id: String,
    settings: &NetworkSettings,
    timeout_ms: u64,
    max_response_bytes: u64,
    configured_at_ms: u64,
) -> ConfigRecord {
    ConfigRecord {
        config_id,
        configured_at_ms,
        max_depth: settings.max_depth,
        exclude: settings.exclude.clone(),
        timeout_ms,
        max_response_bytes,
        outcome: Outcome::Completed,
    }
}

impl NetworkNodes {
    /// 저장된 그래프(메모리의 사본)에 주기 통신의 지금 상태(`poll`, 노드마다 `reach`)를 붙인 것. `failed`면 마지막으로 실패한 구성의 지도다. 구성을 한 번도 하지 않은 마스터의
    /// 그래프에는 마스터 자신만 있고 `config`가 없다.
    pub fn show(&self, failed: bool) -> Result<Value, Refusal> {
        if self.settings().role != NetworkRole::Master {
            return Err(Refusal::new(
                "not_master",
                "only a master keeps the network graph; this Tasty's role is not master",
            ));
        }
        let stored = self.seen(|view| {
            if failed {
                view.failed_graph.clone()
            } else {
                view.graph.clone()
            }
        })?;
        match stored {
            Some(graph) if failed => Ok(json!(*graph)),
            Some(graph) => Ok(self.with_polling(&graph)),
            None if failed => Ok(Value::Null),
            None => {
                let master = self.self_info(self.seen_device_id()?);
                let alone = tasty_network_nodes::merge(
                    record(String::new(), &self.settings(), 0, 0, 0),
                    &master,
                    &[],
                    now_ms(),
                );
                let mut shown = self.with_polling(&alone);
                shown["config"] = Value::Null;
                Ok(shown)
            }
        }
    }

    /// 그래프에 하위별 주기 통신의 상태(`poll`)와 노드마다 닿는지(`reach`)를 붙인다.
    fn with_polling(&self, graph: &Graph) -> Value {
        let mut shown = json!(graph);
        shown["poll"] = self.poll_view();
        let nodes = shown["nodes"].as_array_mut().into_iter().flatten();
        for (node, reach) in nodes.zip(self.reach_view(graph)) {
            node["reach"] = reach;
        }
        shown
    }
}
