//! 구성이 수립된 뒤 마스터가 내려보내는 해제와 구성 적용. 대상과 순서는 `tasty_network_nodes::plan`이
//! 정하고 여기서는 흐름을 따라 보낸다. 해제는 허브들이 앞 구성의 하위 채널을 쥐고 있을 때 먼저 보낸다.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_network_nodes::plan::{self, ApplyStep, ReleaseStep};
use tasty_network_nodes::{APPLY_METHOD, Gone, Graph, update};

use crate::NetworkNodes;
use crate::channels::CallError;
use crate::membership::describe;
use crate::relay::{failed_on_the_way, reason_of};
use crate::release::{Passed, outcome_of};
use crate::stops::Releasing;

/// 해제나 구성 적용 하나의 답을 기다리는 시간.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

impl NetworkNodes {
    /// 그래프가 `graph`로 바뀐 구성을 노드들에 내려보낸다. `releases`는 앞 그래프에서 빠지는 노드의
    /// 해제고, `steps`는 "연결됨" 노드 모두에 보낼 구성 적용이다. 둘 다 `graph`에 내려보내는 중으로 적혀
    /// 저장돼 있다. 돌려주는 그래프에는 노드마다 적용한 `config_id`가 적혀 있고, 구성 적용을 거절한 노드는
    /// "다른 네트워크 소속"이나 "거부함"으로 고쳐져 있고, 전하지도 적어 두지도 못한 해제만 내려보내는
    /// 중으로 남아 있다. 둘째 값은 노드마다의 결과다. `releasing`은 해제를 하나 보낼 때마다 그만큼 푼다.
    pub(crate) fn establish(
        &self,
        dir: &Path,
        releases: &[ReleaseStep],
        releasing: Releasing,
        mut graph: Graph,
        steps: Vec<ApplyStep>,
    ) -> (Graph, Value) {
        let Some(master) = graph.master().map(str::to_string) else {
            return (graph, json!({ "released": [], "applied": [] }));
        };
        let mut released = Vec::new();
        for step in releases {
            let (result, lost) = self.release_step(&master, step);
            released.push(result);
            releasing.tried(&step.device_id);
            if !lost {
                // 전했거나 이 노드나 길 위의 노드가 적어 둔 해제만 그래프에서 비운다.
                graph.releasing.retain(|left| {
                    !(left.target == step.device_id && left.config_id == step.config_id)
                });
            }
        }
        drop(releasing);
        self.hold(&graph.flow_children(&master));
        let (graph, applied) = self.apply_rounds(dir, &master, graph, steps);
        (graph, json!({ "released": released, "applied": applied }))
    }

    /// 해제 하나를 앞 그래프의 흐름으로 보낸다. 길 위의 노드들은 소속이 있든 없든 넘기고, 다음 노드에
    /// 닿지 못한 쪽이 적어 두고 다시 보낸다. 첫 노드에 닿지 못하면 마스터가 적어 둔다. 둘째 값은 전하지도
    /// 적어 두지도 못했는가다.
    fn release_step(&self, master: &str, step: &ReleaseStep) -> (Value, bool) {
        let Some(route) = &step.route else {
            return (
                json!({ "device_id": step.device_id, "result": "undelivered", "detail": "the node had no flow" }),
                false,
            );
        };
        match self.pass_release(master, &step.config_id, route, STEP_TIMEOUT) {
            Passed::Answered(answer) => {
                let (result, detail) = outcome_of(&answer);
                (
                    json!({ "device_id": step.device_id, "result": result, "detail": detail }),
                    false,
                )
            }
            Passed::Kept(why) => (
                json!({ "device_id": step.device_id, "result": "kept", "detail": { "at": master, "why": why } }),
                false,
            ),
            Passed::Lost(why) => (
                json!({ "device_id": step.device_id, "result": "undelivered", "detail": why }),
                true,
            ),
            Passed::NoRoute(why) => (
                json!({ "device_id": step.device_id, "result": "undelivered", "detail": why }),
                false,
            ),
        }
    }

    /// 구성 적용을 내려보낸다. 거절한 노드가 나오면 그 노드를 고쳐 흐름을 다시 계산하고, 자리가 바뀐
    /// 노드에 새 `config_id`로 다시 보낸다. 다시 보낼 것은 보내기 전에 그래프에 적어 저장한다. 돌려주는
    /// 그래프에는 닿지 않은 적용만 `unreached`에 남는다. 둘째 값은 노드마다의 결과다.
    pub(crate) fn apply_rounds(
        &self,
        dir: &Path,
        master: &str,
        mut graph: Graph,
        mut steps: Vec<ApplyStep>,
    ) -> (Graph, Vec<Value>) {
        let mut applied = Vec::new();
        // 한 번 돌 때마다 거절한 노드가 하나 이상 흐름에서 빠지므로 노드 수만큼만 돈다.
        for _ in 0..=graph.nodes.len() {
            let (refused, skipped) = self.apply_round(master, &steps, &mut graph, &mut applied);
            if refused.is_empty() {
                break;
            }
            let before = graph.clone();
            let mut again = skipped;
            // 거절한 노드는 이미 이 네트워크에 속해 있지 않고, 그 아래도 해제를 받는다.
            let mut left = BTreeSet::new();
            for (device_id, _) in &refused {
                left.insert(device_id.clone());
                left.extend(graph.flow_below(device_id));
            }
            if let Err(refusal) = self.mark_left(&left) {
                tracing::warn!(
                    reason = refusal.reason,
                    "{}; runs on nodes that refused the apply are not marked as left",
                    refusal.message
                );
            }
            for (device_id, rejected) in &refused {
                if *rejected {
                    let (next, lost) = update::departed(&graph, device_id, Gone::Rejected, &[]);
                    graph = next;
                    again.extend(lost);
                } else {
                    graph = update::marked_other_network(&graph, device_id);
                }
            }
            // 그래프를 다시 계산해 내려보내는 구성 적용은 새 config_id를 쓴다.
            let config_id = crate::master::new_config_id();
            self.hold(&graph.flow_children(master));
            steps = plan::applies_after_change(&before, &graph, &config_id, &again);
            plan::carry_unreached(&before, &mut graph);
            graph.applying = plan::applying_of(&steps);
            if let Err(error) = self.keep_graph(dir, crate::store::GRAPH_FILE, &graph) {
                tracing::warn!(%error, "the flow computed again after a refusal was not saved");
            }
        }
        graph.applying.clear();
        (graph, applied)
    }

    /// 구성 적용을 차례로 보낸다. 거절한 노드(거부해서 거절했으면 참)와, 거절한 노드를 거쳐야 해서 보내지
    /// 않은 노드를 돌려준다.
    fn apply_round(
        &self,
        master: &str,
        steps: &[ApplyStep],
        graph: &mut Graph,
        applied: &mut Vec<Value>,
    ) -> (Vec<(String, bool)>, BTreeSet<String>) {
        let mut refused: Vec<(String, bool)> = Vec::new();
        let mut skipped = BTreeSet::new();
        for step in steps {
            // 재시도만 applying에 적지 않는다. 이탈을 알았으면 그 노드의 차례에서 건너뛴다.
            if graph.applying.is_empty() && !self.retry_ready(step) {
                continue;
            }
            if step
                .route
                .iter()
                .any(|on_route| refused.iter().any(|(id, _)| id == on_route))
            {
                skipped.insert(step.device_id.clone());
                continue;
            }
            let sent = self.send_down(
                master,
                &step.route,
                APPLY_METHOD,
                json!(step.request),
                None,
                STEP_TIMEOUT,
            );
            let result = match sent {
                Ok(_) => {
                    plan::reached(graph, &step.device_id);
                    update::set_applied(graph, &step.device_id, &step.request.config_id);
                    // 다시 편입한 노드에 보내려던 옛 해제는 더 보내지 않는다.
                    self.applied_again(master, &step.device_id, &step.request.config_id);
                    json!({ "device_id": step.device_id, "result": "applied", "config_id": step.request.config_id })
                }
                Err(CallError::Remote(error))
                    if !failed_on_the_way(&error) && reason_of(&error) == Some("other_network") =>
                {
                    refused.push((step.device_id.clone(), false));
                    json!({ "device_id": step.device_id, "result": "other_network" })
                }
                Err(CallError::Remote(error))
                    if !failed_on_the_way(&error) && reason_of(&error) == Some("rejected") =>
                {
                    refused.push((step.device_id.clone(), true));
                    json!({ "device_id": step.device_id, "result": "rejected" })
                }
                Err(error) => {
                    plan::note_unreached(graph, &step.device_id, &step.request.config_id);
                    tracing::warn!(device_id = %step.device_id, ?error, "an apply did not reach the node");
                    json!({ "device_id": step.device_id, "result": "failed", "detail": describe(&error) })
                }
            };
            applied.push(result);
        }
        (refused, skipped)
    }
}
