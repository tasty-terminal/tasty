//! 구성이 수립된 뒤 마스터가 내려보내는 해제와 구성 적용. 대상과 순서는 `tasty_network_nodes::plan`이
//! 정하고 여기서는 흐름을 따라 보낸다. 해제는 허브들이 앞 구성의 하위 채널을 쥐고 있을 때 먼저 보낸다.

use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_network_nodes::plan::{self, ApplyStep};
use tasty_network_nodes::{APPLY_METHOD, Graph, RELEASE_METHOD, ReleaseRequest, update};

use crate::NetworkNodes;
use crate::channels::CallError;
use crate::membership::describe;
use crate::relay::{failed_on_the_way, reason_of};

/// 해제나 구성 적용 하나의 답을 기다리는 시간.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

impl NetworkNodes {
    /// 앞 그래프(`prev`)에서 `graph`로 바뀐 구성을 노드들에 내려보낸다. 돌려주는 그래프에는 노드마다
    /// 적용한 `config_id`가 적혀 있고, 구성 적용을 거절한 노드는 "다른 네트워크 소속"으로 고쳐져 있다.
    /// 둘째 값은 노드마다의 결과다.
    pub(crate) fn establish(&self, prev: Option<&Graph>, mut graph: Graph) -> (Graph, Value) {
        let Some(master) = graph.master().map(str::to_string) else {
            return (graph, json!({ "released": [], "applied": [] }));
        };
        let released: Vec<Value> = prev
            .map(|prev| plan::releases(prev, &graph))
            .unwrap_or_default()
            .into_iter()
            .map(|step| {
                let Some(route) = &step.route else {
                    return json!({ "device_id": step.device_id, "result": "undelivered", "detail": "the node had no flow" });
                };
                let params = json!(ReleaseRequest {
                    master: master.clone(),
                    config_id: step.config_id.clone(),
                });
                match self.send_down(&master, route, RELEASE_METHOD, params, STEP_TIMEOUT) {
                    Ok(answer) if answer["released"] == true => {
                        json!({ "device_id": step.device_id, "result": "released" })
                    }
                    Ok(answer) => {
                        json!({ "device_id": step.device_id, "result": "not_released", "detail": answer["reason"] })
                    }
                    Err(error) => {
                        tracing::warn!(device_id = %step.device_id, ?error, "a release did not reach the node");
                        json!({ "device_id": step.device_id, "result": "undelivered", "detail": describe(&error) })
                    }
                }
            })
            .collect();

        self.hold(&graph.flow_children(&master));
        let mut applied = Vec::new();
        let mut config_id = graph.config.config_id.clone();
        let mut steps = plan::applies(&graph, &config_id);
        // 한 번 돌 때마다 거절한 노드가 하나 이상 "다른 네트워크 소속"이 되므로 노드 수만큼만 돈다.
        for _ in 0..=graph.nodes.len() {
            let (refused, skipped) = self.apply_round(&master, &steps, &mut graph, &mut applied);
            if refused.is_empty() {
                break;
            }
            let before = graph.clone();
            for device_id in &refused {
                graph = update::marked_other_network(&graph, device_id);
            }
            // 그래프를 다시 계산해 내려보내는 구성 적용은 새 config_id를 쓴다.
            config_id = crate::master::new_config_id();
            self.hold(&graph.flow_children(&master));
            steps = plan::applies_after_change(&before, &graph, &config_id, &skipped);
        }
        (graph, json!({ "released": released, "applied": applied }))
    }

    /// 구성 적용을 차례로 보낸다. 거절한 노드와, 거절한 노드를 거쳐야 해서 보내지 않은 노드를 돌려준다.
    fn apply_round(
        &self,
        master: &str,
        steps: &[ApplyStep],
        graph: &mut Graph,
        applied: &mut Vec<Value>,
    ) -> (Vec<String>, BTreeSet<String>) {
        let mut refused: Vec<String> = Vec::new();
        let mut skipped = BTreeSet::new();
        for step in steps {
            if step.route.iter().any(|on_route| refused.contains(on_route)) {
                skipped.insert(step.device_id.clone());
                continue;
            }
            let sent = self.send_down(
                master,
                &step.route,
                APPLY_METHOD,
                json!(step.request),
                STEP_TIMEOUT,
            );
            let result = match sent {
                Ok(_) => {
                    update::set_applied(graph, &step.device_id, &step.request.config_id);
                    json!({ "device_id": step.device_id, "result": "applied", "config_id": step.request.config_id })
                }
                Err(CallError::Remote(error))
                    if !failed_on_the_way(&error) && reason_of(&error) == Some("other_network") =>
                {
                    refused.push(step.device_id.clone());
                    json!({ "device_id": step.device_id, "result": "other_network" })
                }
                Err(error) => {
                    tracing::warn!(device_id = %step.device_id, ?error, "an apply did not reach the node");
                    json!({ "device_id": step.device_id, "result": "failed", "detail": describe(&error) })
                }
            };
            applied.push(result);
        }
        (refused, skipped)
    }
}
