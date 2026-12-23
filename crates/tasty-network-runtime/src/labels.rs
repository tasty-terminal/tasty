//! 마스터의 라벨 재조회. "연결됨" 노드에 `system.info`를 흐름을 따라 넘겨 라벨을 다시 묻고 그래프에 적는다.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_network_nodes::{Graph, NodeState, update};
use tasty_settings::NetworkRole;
use tasty_utils::local_path::LocalPathExt as _;

use crate::membership::describe;
use crate::store::{GRAPH_FILE, load_graph, now_ms};
use crate::{NetworkNodes, Refusal};

/// 노드 하나의 답을 기다리는 시간.
const ASK_TIMEOUT: Duration = Duration::from_secs(10);

impl NetworkNodes {
    /// 라벨 재조회를 시작한다. 마스터만 받는다. `node`를 주면 그 노드만, 아니면 "연결됨" 노드 전부에
    /// 묻는다. 답은 진행 상태이고, 끝난 상태는 구성의 진행 상태를 묻는 요청으로 읽는다.
    pub fn start_labels_refresh(&self, node: Option<&str>) -> Result<Value, Refusal> {
        if self.settings().role != NetworkRole::Master {
            return Err(Refusal::new(
                "not_master",
                "only a master asks the nodes for their labels; this Tasty's role is not master",
            ));
        }
        let dir = self.dir()?;
        let master = self.seen_device_id()?;
        let graph = self.shown_graph()?;
        let asked: Vec<(String, Vec<String>)> = match (node, &graph) {
            (Some(device_id), graph) => {
                let route = graph
                    .as_ref()
                    .and_then(|graph| graph.route_to(device_id))
                    .ok_or_else(|| {
                        Refusal::new(
                            "bad_node",
                            "that node is not a connected node of the stored graph",
                        )
                    })?;
                vec![(device_id.to_string(), route)]
            }
            (None, None) => Vec::new(),
            (None, Some(graph)) => connected(graph),
        };
        self.start_job(crate::master::new_config_id(), move |service, id| {
            service.refresh_labels(&dir, &master, &asked, id)
        })
    }

    fn refresh_labels(
        &self,
        dir: &Path,
        master: &str,
        asked: &[(String, Vec<String>)],
        id: &str,
    ) -> Value {
        let mut read: Vec<(String, Vec<String>)> = Vec::new();
        let mut nodes = Vec::new();
        for (device_id, route) in asked {
            let answer = self
                .send_down(master, route, "system.info", json!({}), None, ASK_TIMEOUT)
                .map_err(|error| describe(&error))
                .and_then(|info| labels_of(&info));
            match answer {
                Ok(labels) => {
                    nodes.push(json!({ "device_id": device_id, "labels": labels }));
                    read.push((device_id.clone(), labels));
                }
                Err(error) => nodes.push(json!({ "device_id": device_id, "error": error })),
            }
        }
        let failed = asked.len() - read.len();
        let saved = if read.is_empty() {
            Ok(())
        } else {
            self.write_labels(dir, read)
        };
        let reason = match (&saved, failed) {
            (Err(error), _) => Some(error.clone()),
            (Ok(()), 0) => None,
            (Ok(()), failed) => Some(format!("{failed} of {} nodes gave no labels", asked.len())),
        };
        json!({
            "config_id": id,
            "state": if reason.is_none() { "completed" } else { "failed" },
            "reason": reason,
            "nodes": nodes,
        })
    }

    /// 읽은 라벨을 저장된 그래프에 적는다. 묻는 동안 그래프에서 빠진 노드는 건너뛴다.
    fn write_labels(&self, dir: &Path, read: Vec<(String, Vec<String>)>) -> Result<(), String> {
        let path = dir.join_local(GRAPH_FILE);
        let describe = |error: std::io::Error| format!("{}: {error}", path.display());
        // 그래프를 읽어 고쳐 쓰는 다른 일과 겹치지 않게 한다.
        let _work = crate::view::lock_io(&self.inner.graph_work);
        let Some(mut graph) = load_graph(&path).map_err(describe)? else {
            return Ok(());
        };
        let now = now_ms();
        for (device_id, labels) in read {
            update::set_labels(&mut graph, &device_id, labels, now);
        }
        self.keep_graph(dir, GRAPH_FILE, &graph)
    }
}

fn connected(graph: &Graph) -> Vec<(String, Vec<String>)> {
    graph
        .nodes
        .iter()
        .filter(|node| node.state == NodeState::Connected)
        .filter_map(|node| {
            let device_id = node.device_id.clone()?;
            let route = graph.route_to(&device_id)?;
            Some((device_id, route))
        })
        .collect()
}

fn labels_of(info: &Value) -> Result<Vec<String>, String> {
    info.get("network_labels")
        .and_then(Value::as_array)
        .and_then(|labels| {
            labels
                .iter()
                .map(|label| label.as_str().map(str::to_string))
                .collect()
        })
        .ok_or_else(|| "the answer carries no labels".to_string())
}
