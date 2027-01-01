//! 마스터의 구성 실행. 자기 머신 목록의 머신 전부에 동시에 구성 요청을 보내고, 응답이 모두 돌아오거나
//! 시한이 지나면 그때까지 모인 응답을 한 번에 합쳐 그래프를 저장한다. 한 노드의 아래만 다시 구성할 때는
//! 그 노드에 구성 요청을 흐름을 따라 넘긴다. 구성이 성공하면 해제와 구성 적용을 내려보낸다(`establish`).

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_network_nodes::{
    CONFIGURE_METHOD, ConfigRecord, ConfigureRequest, ConfigureResponse, Graph, LinkReport,
    LinkResult, MAX_MAX_RESPONSE_BYTES, MIN_MAX_RESPONSE_BYTES, NodeInfo, Outcome, Undelivered,
    forward, plan, update,
};
use tasty_settings::{NetworkRole, NetworkSettings};
use tasty_utils::local_path::LocalPathExt as _;

use crate::fanout::Deadlines;
use crate::membership::describe;
use crate::service::{Run, lock};
use crate::store::{FAILED_GRAPH_FILE, GRAPH_FILE, now_ms, record, save_graph};
use crate::{NetworkNodes, Refusal};

/// 응답 대기 시한으로 받는 범위(밀리초).
pub const TIMEOUT_MS_RANGE: (u64, u64) = (1_000, 600_000);
/// 구성 응답 하나의 크기 제한으로 받는 범위(바이트).
pub const MAX_RESPONSE_BYTES_RANGE: (u64, u64) = (MIN_MAX_RESPONSE_BYTES, MAX_MAX_RESPONSE_BYTES);

pub(crate) fn new_config_id() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 8];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 아래만 다시 구성할 노드.
struct Under {
    device_id: String,
    /// 그 노드의 흐름상 상위와, 상위의 목록에서의 그 노드의 머신 이름.
    parent: String,
    machine: String,
    /// 마스터 다음 노드부터 그 노드까지의 흐름.
    route: Vec<String>,
    depth: u32,
}

/// 구성 한 번에 쓰는 값.
struct Plan {
    config_id: String,
    settings: NetworkSettings,
    /// 시작할 때의 마스터 자신의 정보. 구성 도중에 역할이나 라벨이 바뀌어도 그래프에는 이 값이 남는다.
    master: NodeInfo,
    dir: std::path::PathBuf,
    timeout_ms: u64,
    max_response_bytes: u64,
    /// 구성 스레드가 일을 시작할 때 저장돼 있던 그래프.
    prev: Option<Graph>,
    /// 아래만 다시 구성할 노드의 기기 ID.
    under: Option<String>,
}

impl NetworkNodes {
    /// 제외 목록을 바꿔도 되는가. 제외 목록은 마스터의 것이라 마스터가 아니면 거절한다.
    pub fn exclude_change_allowed(&self) -> Result<(), Refusal> {
        if self.settings().role == NetworkRole::Master {
            return Ok(());
        }
        Err(Refusal::new(
            "not_master",
            "only a master keeps an exclude list; this Tasty's role is not master",
        ))
    }

    /// 구성을 시작한다. 마스터만 받고, 돌고 있는 구성이 있으면 받지 않는다. 답은 진행 상태다.
    /// `max_response_bytes`는 구성 응답 하나의 크기 제한이고 [`MAX_RESPONSE_BYTES_RANGE`] 안이어야 한다.
    /// `under`를 주면 그 기기 ID의 노드 아래만 다시 구성한다. 저장된 그래프의 "연결됨" 노드여야 한다.
    pub fn start_configure(
        &self,
        timeout_ms: u64,
        max_response_bytes: u64,
        under: Option<&str>,
    ) -> Result<Value, Refusal> {
        let settings = self.settings();
        if settings.role != NetworkRole::Master {
            return Err(Refusal::new(
                "not_master",
                "only a master configures the network; this Tasty's role is not master",
            ));
        }
        let (lo, hi) = MAX_RESPONSE_BYTES_RANGE;
        if !(lo..=hi).contains(&max_response_bytes) {
            return Err(Refusal::new(
                "bad_max_response",
                format!("the answer size limit must be from {lo} to {hi} bytes"),
            ));
        }
        let master = self.info_with(&settings, self.seen_device_id()?);
        let dir = self.dir()?;
        // 저장된 그래프는 메모리의 사본에서 읽는다. 이 호출은 주 스레드에서 오므로 파일을 읽지 않는다.
        let prev = self.shown_graph()?.map(|graph| Graph::clone(&graph));
        let under = under
            .map(|device_id| {
                prev.as_ref()
                    .and_then(|graph| under_of(graph, device_id))
                    .ok_or_else(|| {
                        Refusal::new(
                            "bad_under",
                            "a partial configure starts at a connected node of the stored graph",
                        )
                    })
            })
            .transpose()?;
        let mut plan = Plan {
            master,
            dir,
            config_id: new_config_id(),
            settings,
            timeout_ms,
            max_response_bytes,
            prev: None,
            under: under.map(|under| under.device_id),
        };
        // 머신 목록은 구성 스레드가 읽는다. 읽지 못하면 그 구성이 실패로 끝난다.
        self.start_job(plan.config_id.clone(), move |service, _| {
            // 그래프를 읽어 고쳐 쓰는 일은 하나씩 한다. 구성 명령 없이 알게 된 변화를 적는 일이 끝난 뒤의
            // 그래프에서 시작한다.
            let _work = crate::view::lock_io(&service.inner.graph_work);
            plan.prev = match service.shown_graph() {
                Ok(graph) => graph.map(|graph| Graph::clone(&graph)),
                Err(refusal) => return not_run(&plan, &refusal.message, Instant::now()),
            };
            let Some(device_id) = &plan.under else {
                return service.run_configure(&plan);
            };
            let under = plan
                .prev
                .as_ref()
                .and_then(|graph| under_of(graph, device_id));
            match under {
                Some(under) => service.run_under(&plan, &under),
                None => not_run(
                    &plan,
                    "the node is no longer a connected node of the stored graph",
                    Instant::now(),
                ),
            }
        })
    }

    /// 구성이나 라벨 재조회를 따로 띄운 스레드에서 돌린다. 한 번에 하나만 돈다. `job`의 답이 끝난 상태다.
    pub(crate) fn start_job(
        &self,
        id: String,
        job: impl FnOnce(&Self, &str) -> Value + Send + 'static,
    ) -> Result<Value, Refusal> {
        {
            let mut run = lock(&self.inner.run);
            if let Some(Run::Running { config_id }) = run.as_ref() {
                return Err(Refusal::new(
                    "configure_running",
                    format!("configure {config_id} is still running"),
                ));
            }
            *run = Some(Run::Running {
                config_id: id.clone(),
            });
        }
        let (service, config_id) = (self.clone(), id.clone());
        let spawned = std::thread::Builder::new()
            .name("network-configure".into())
            .spawn(move || {
                let summary = job(&service, &config_id);
                *lock(&service.inner.run) = Some(Run::Finished { config_id, summary });
            });
        if let Err(error) = spawned {
            *lock(&self.inner.run) = None;
            return Err(Refusal::new(
                "configure_not_started",
                format!("the configure thread could not start: {error}"),
            ));
        }
        Ok(json!({ "config_id": id, "state": "running" }))
    }

    /// 구성의 진행 상태. `config_id`를 주면 그 구성이어야 한다.
    pub fn configure_status(&self, config_id: Option<&str>) -> Result<Value, Refusal> {
        let run = lock(&self.inner.run).clone();
        let known = |id: &str| config_id.is_none_or(|asked| asked == id);
        match run {
            Some(Run::Running { config_id }) if known(&config_id) => {
                Ok(json!({ "config_id": config_id, "state": "running" }))
            }
            Some(Run::Finished { config_id, summary }) if known(&config_id) => Ok(summary),
            _ => Err(Refusal::new(
                "unknown_config",
                "no configure with that ID ran in this process",
            )),
        }
    }

    fn config_of(plan: &Plan) -> ConfigRecord {
        record(
            plan.config_id.clone(),
            &plan.settings,
            plan.timeout_ms,
            plan.max_response_bytes,
            now_ms(),
        )
    }

    /// 구성 한 번. 끝난 상태(구성의 진행 상태를 묻는 요청의 답)를 돌려준다.
    fn run_configure(&self, plan: &Plan) -> Value {
        let started = Instant::now();
        let deadline = started + Duration::from_millis(plan.timeout_ms);
        // 마스터에 직접 붙은 노드의 depth가 1이다. 그 노드가 더 내려갈 수 있는 칸 수를 보낸다.
        let request = ConfigureRequest {
            config_id: plan.config_id.clone(),
            master: plan.master.device_id.clone(),
            path: vec![plan.master.device_id.clone()],
            depth: plan.settings.max_depth.saturating_sub(1),
            exclude: plan.settings.exclude.clone(),
            remaining_ms: plan.timeout_ms,
            max_response_bytes: plan.max_response_bytes,
            only: None,
        };
        let deadlines = Deadlines {
            answer: deadline,
            collect: deadline,
        };
        let config = Self::config_of(plan);
        let now = config.configured_at_ms;
        let reports = match self.send_to_all(&plan.dir, &request, deadlines, None) {
            Ok(reports) => reports,
            Err(refusal) => return not_run(plan, &refusal.message, started),
        };
        // 실패한 구성의 지도에는 이번에 모은 것만 담는다.
        let alone = tasty_network_nodes::merge(config.clone(), &plan.master, &reports, now);
        let graph = if alone.config.outcome == Outcome::Completed {
            update::reconfigured(plan.prev.as_ref(), config, &plan.master, &reports, now)
        } else {
            alone
        };
        self.settle(plan, graph, started)
    }

    /// 한 노드의 아래만 다시 구성한다. 그 노드에 구성 요청을 흐름을 따라 넘기고, 돌아온 응답으로 그 노드
    /// 아래를 바꾼다. 요청이 그 노드에 닿지 못했으면 그래프를 바꾸지 않는다.
    fn run_under(&self, plan: &Plan, under: &Under) -> Value {
        let started = Instant::now();
        let Some(prev) = &plan.prev else {
            return not_run(plan, "no graph is stored", started);
        };
        let master = &plan.master.device_id;
        let mut path = vec![master.clone()];
        path.extend(under.route.iter().take(under.route.len() - 1).cloned());
        let request = ConfigureRequest {
            config_id: plan.config_id.clone(),
            master: master.clone(),
            path,
            // 전체 구성과 같은 기준이다: 그 노드가 더 내려갈 수 있는 칸 수.
            depth: plan.settings.max_depth.saturating_sub(under.depth),
            exclude: plan.settings.exclude.clone(),
            remaining_ms: plan.timeout_ms - forward::margin_ms(plan.timeout_ms),
            max_response_bytes: plan.max_response_bytes,
            only: None,
        };
        let answer = self.send_down(
            master,
            &under.route,
            CONFIGURE_METHOD,
            json!(request),
            None,
            Duration::from_millis(plan.timeout_ms),
        );
        let response = match answer {
            Ok(answer) => match serde_json::from_value::<ConfigureResponse>(answer) {
                Ok(response) => response,
                Err(error) => {
                    let reason = format!("the answer is not a configure answer: {error}");
                    return not_run(plan, &reason, started);
                }
            },
            Err(error) => {
                let reason = format!(
                    "the configure request did not get an answer ({})",
                    describe(&error)
                );
                return not_run(plan, &reason, started);
            }
        };
        let link = LinkReport {
            machine: under.machine.clone(),
            result: LinkResult::of_answer(&response),
            to: Some(under.device_id.clone()),
            detail: None,
            response: Some(response),
        };
        let config = Self::config_of(plan);
        let now = config.configured_at_ms;
        let graph = update::reconfigured_under(prev, config, &under.parent, &link, now);
        self.settle(plan, graph, started)
    }

    /// 그래프를 저장하고 주 스레드가 읽는 사본으로 내보낸다.
    pub(crate) fn keep_graph(&self, dir: &Path, file: &str, graph: &Graph) -> Result<(), String> {
        let path = dir.join_local(file);
        save_graph(&path, graph).map_err(|error| {
            let error = format!("{}: {error}", path.display());
            tracing::warn!(%error, "the network graph was not saved");
            error
        })?;
        if file == GRAPH_FILE {
            self.retain_retries(graph);
        }
        let kept = Ok(Some(std::sync::Arc::new(graph.clone())));
        self.publish(|view| {
            if file == FAILED_GRAPH_FILE {
                view.failed_graph = kept;
            } else {
                view.graph = kept;
            }
        });
        Ok(())
    }

    /// 만든 그래프를 저장하고, 성공한 구성이면 해제와 구성 적용을 내려보낸다. 실패한 구성은 지도만 따로
    /// 남기고 흐름에 쓰는 그래프를 바꾸지 않는다.
    fn settle(&self, plan: &Plan, graph: Graph, started: Instant) -> Value {
        if graph.config.outcome != Outcome::Completed {
            let saved = self.keep_graph(&plan.dir, FAILED_GRAPH_FILE, &graph);
            return summary(&graph, &saved, None, started);
        }
        let config_id = graph.config.config_id.clone();
        let (graph, saved, membership) =
            self.settle_flow(&plan.dir, plan.prev.as_ref(), graph, &config_id);
        summary(&graph, &saved, Some(membership), started)
    }

    /// 흐름에 쓰는 그래프를 `graph`로 바꾸고 해제와 구성 적용을 내려보낸다. 흐름과 내려보낼 해제, 내려보낼
    /// 구성 적용(노드와 `config_id`)을 한 파일에 먼저 저장한다. 내려보내는 도중에 꺼져도 다시 켠 마스터가
    /// 새 흐름을 알고, 내려보내지 못한 해제를 마저 전하고, 구성 적용을 같은 `config_id`로 마저
    /// 내려보낸다. 답은 고친 그래프, 저장 결과, 노드마다의 결과다.
    pub(crate) fn settle_flow(
        &self,
        dir: &Path,
        prev: Option<&Graph>,
        mut graph: Graph,
        config_id: &str,
    ) -> (Graph, Result<(), String>, Value) {
        // 앞 그래프에 내려보내다 만 구성 적용이 있으면 먼저 마저 보낸다. 해제에 싣는 `config_id`는 노드가
        // 실제로 가진 소속의 것이어야 한다.
        let finished = prev
            .filter(|prev| !prev.applying.is_empty())
            .map(|prev| self.finish_applies(dir, prev.clone()));
        let prev = finished.as_ref().or(prev);
        let mut releases = prev
            .map(|prev| plan::releases(prev, &graph))
            .unwrap_or_default();
        // 해제를 받은 허브의 아래에 있던 노드도 전파된 해제를 받아 맡은 것을 멈춘다.
        // 자기 앞으로 가는 해제가 있으면 그것으로 벗고, 없으면 해제를 받는 가장 가까운 허브가 전파한 것으로 벗는다.
        let own = |step: &plan::ReleaseStep| (step.device_id.clone(), step.device_id.clone());
        let mut by: std::collections::BTreeMap<String, String> = releases.iter().map(own).collect();
        for (step, prev) in releases
            .iter()
            .flat_map(|step| prev.map(|prev| (step, prev)))
        {
            for id in prev.flow_below(&step.device_id) {
                by.entry(id).or_insert_with(|| step.device_id.clone());
            }
        }
        let left: std::collections::BTreeSet<String> = by.keys().cloned().collect();
        // 앞에서 전하지도 적어 두지도 못한 해제를 함께 보낸다.
        for left in prev
            .map(|prev| prev.releasing.as_slice())
            .unwrap_or_default()
        {
            if !releases
                .iter()
                .any(|step| step.device_id == left.target && step.config_id == left.config_id)
            {
                releases.push(plan::ReleaseStep {
                    device_id: left.target.clone(),
                    config_id: left.config_id.clone(),
                    route: Some(left.route.clone()),
                });
            }
        }
        let master = graph.master().map(str::to_string).unwrap_or_default();
        graph.releasing = releases
            .iter()
            .filter_map(|step| Undelivered::new(&master, &step.config_id, step.route.as_ref()?))
            .collect();
        let steps = plan::applies(&graph, config_id);
        graph.applying = plan::applying_of(&steps);
        // 표시를 본 스레드가 해제보다 먼저 취소를 보내지 않게, 표시하기 전에 둔다.
        let releasing = self.releasing(by);
        if let Err(refusal) = self.mark_left(&left) {
            return (graph, Err(refusal.message), Value::Null);
        }
        #[cfg(test)]
        crate::seam::reach(self, "left_marked");
        if let Err(error) = self.keep_graph(dir, GRAPH_FILE, &graph) {
            return (graph, Err(error), Value::Null);
        }
        // 새 그래프를 저장하기 전에 고른 머신에 그사이 맡긴 것도 멈춰야 한다. 적지 못했어도 저장한 그래프의 해제는
        // 보낸다. 그 머신으로 가는 흐름이 이미 없어, 보내지 않으면 앞에 적은 회차도 멈출 길이 없다.
        let marked = self.mark_left(&left).map_err(|refusal| refusal.message);
        let (graph, membership) = self.establish(dir, &releases, releasing, graph, steps);
        let saved = self.keep_graph(dir, GRAPH_FILE, &graph);
        let saved = marked.and(saved);
        self.refresh_polling();
        (graph, saved, membership)
    }

    /// 그래프에 내려보내는 중으로 적혀 있는 구성 적용을 적어 둔 `config_id` 그대로 마저 내려보내고
    /// 저장한다. 내려보내다 꺼진 마스터가 다시 켜졌을 때 한다.
    pub(crate) fn finish_applies(&self, dir: &Path, graph: Graph) -> Graph {
        let Some(master) = graph.master().map(str::to_string) else {
            return graph;
        };
        let steps = plan::applies_left(&graph);
        tracing::info!(
            left = steps.len(),
            "sending the applies that were left when this master stopped"
        );
        self.hold(&graph.flow_children(&master));
        let (graph, applied) = self.apply_rounds(dir, &master, graph, steps);
        tracing::info!(applied = %json!(applied), "sent the applies that were left");
        if let Err(error) = self.keep_graph(dir, GRAPH_FILE, &graph) {
            tracing::warn!(%error, "the graph was not saved after the applies that were left");
        }
        graph
    }
}

/// 저장된 그래프에서 아래만 다시 구성할 노드를 찾는다. "연결됨"이고 마스터가 아닌 노드여야 한다.
fn under_of(graph: &Graph, device_id: &str) -> Option<Under> {
    let node = graph.node(device_id)?;
    let route = graph.route_to(device_id)?;
    let parent = node.parent.clone()?;
    let machine = graph
        .links
        .iter()
        .find(|edge| {
            edge.from == parent
                && edge.to.as_deref() == Some(device_id)
                && edge.result == LinkResult::Reached
        })?
        .machine
        .clone();
    Some(Under {
        device_id: device_id.to_string(),
        parent,
        machine,
        route,
        depth: node.depth?,
    })
}

/// 구성 요청이 나가지 못했거나 답을 얻지 못해 그래프를 바꾸지 않고 끝난 구성의 상태.
fn not_run(plan: &Plan, reason: &str, started: Instant) -> Value {
    json!({
        "config_id": plan.config_id,
        "state": "failed",
        "reason": reason,
        "elapsed_ms": elapsed_ms(started),
        "nodes": 0,
        "links": [],
    })
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn summary(
    graph: &Graph,
    saved: &Result<(), String>,
    membership: Option<Value>,
    started: Instant,
) -> Value {
    let membership = membership.filter(|membership| !membership.is_null());
    let (state, reason) = match (&graph.config.outcome, saved) {
        (_, Err(error)) => ("failed", Some(format!("the graph was not saved: {error}"))),
        (Outcome::Completed, Ok(())) => ("completed", None),
        (Outcome::Failed { reason }, Ok(())) => ("failed", Some(reason.clone())),
    };
    json!({
        "config_id": graph.config.config_id,
        "state": state,
        "reason": reason,
        "elapsed_ms": elapsed_ms(started),
        "nodes": graph.nodes.len(),
        "links": graph.links,
        "membership": membership,
    })
}
