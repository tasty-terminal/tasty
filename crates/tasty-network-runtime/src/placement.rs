//! 마스터가 네트워크의 머신에 workflow를 맡기는 길([`WorkflowNodes`])과, 가능 여부(`network.offer`)에 답하기.
//!
//! 후보는 그래프에서 "연결됨"인 노드와, 머신 목록에 올라 있을 때의 이 머신이다. 다른 노드로 가는 요청은
//! 흐름을 따라 `network.relay`로 보내고, 이 머신으로 가는 요청은 이 프로그램의 일반 요청으로 넣는다. 두
//! 길에서 맡은 머신이 하는 일은 같다.

use std::collections::BTreeMap;
use std::time::Duration;

use rand::Rng as _;
use serde::Deserialize as _;
use serde_json::{Value, json};
use tasty_agent::budget::{Amount, RunnerDemand};
use tasty_ipc::protocol::ERR_IDEMPOTENCY_KEY_CONFLICT;
use tasty_network_nodes::intake::DECLINES_NEW;
use tasty_network_nodes::offer::{Can, PoolView, judge};
use tasty_network_nodes::placement::{Candidate, Choice, Failure, Found, Stop, Submitted};
use tasty_network_nodes::weight::order;
use tasty_network_nodes::{
    HOLDS_METHOD, Needs, Node, NodeState, OFFER_METHOD, Offer, Report, Weight, WorkflowNodes,
};
use tasty_settings::NetworkRole;
use tasty_utils::local_path::LocalPathExt as _;

use crate::channels::CallError;
use crate::host::HostError;
use crate::membership::describe;
use crate::relay::HostCall;
use crate::results::SUBMIT_METHOD;
use crate::{ERR_NETWORK_REFUSED, NetworkNodes};

/// 가능 여부의 답을 기다리는 시간.
pub(crate) const OFFER_WAIT: Duration = Duration::from_secs(10);
/// 그 밖의 요청 하나의 답을 기다리는 시간.
const REQUEST_WAIT: Duration = Duration::from_secs(30);
/// 이 머신을 머신 목록에 한 번 올렸다는 표지.
const SEEDED_FILE: &str = "self-seeded";
const INVALID_PARAMS: i64 = -32602;
/// 실행 전체의 취소를 받지 않는 판의 답.
const SLOT_REQUIRED: &str = "Missing required 'slot'";
const INTERNAL_ERROR: i64 = -32603;
const NOT_CONNECTED: &str = "that node is not a connected node of the stored graph";
/// workflow 요청을 받지 않았다. 까닭은 `data.reason`에 있다.
const WORKFLOW_REFUSED: i64 = -32023;

const NO_RUN: &str = "the machine has no workflow for that request yet";

fn requires_slot(failure: &Failure) -> bool {
    matches!(failure, Failure::Answered { code: INVALID_PARAMS, message, .. }
        if message == SLOT_REQUIRED)
}

/// 후보 하나와 그 노드가 적은 라벨.
struct Listed {
    candidate: Candidate,
    labels: Vec<String>,
    here: bool,
}

/// 노드의 머신 이름. 마스터(`me`)의 목록에 있는 이름이 먼저고, 없으면 그 노드를 지정한 허브의 이름이다.
pub(crate) fn machine_name<'a>(node: &'a Node, me: &str) -> Option<&'a str> {
    let named = node.names.iter().find(|name| name.hub == me);
    named
        .or(node.names.first())
        .map(|name| name.machine.as_str())
}

/// 요청 채널이 낸 오류 객체가 뜻하는 실패.
fn answered(error: &Value) -> Failure {
    let why = || error["message"].as_str().unwrap_or_default().to_string();
    // 넘기는 노드가 낸 실패는 그 노드가 아래로 보냈는지를 싣는다.
    if let Some(relay) = error.pointer("/data/relay") {
        let why = format!("{} (at {})", why(), relay["at"].as_str().unwrap_or("?"));
        return if relay["sent"] == true {
            Failure::NoAnswer(why)
        } else {
            Failure::NotSent(why)
        };
    }
    match error["code"].as_i64() {
        // 네트워크의 요청으로 받지 않았다. 실린 요청은 실행되지 않았다.
        Some(code) if code == i64::from(ERR_NETWORK_REFUSED) => Failure::NotSent(why()),
        Some(code) => Failure::Answered {
            code,
            message: why(),
            data: error.get("data").cloned(),
        },
        // 요청 채널 자신의 오류다(답이 한 프레임을 넘은 것). 요청은 처리됐을 수 있다.
        None => Failure::NoAnswer(error.to_string()),
    }
}

fn failed(error: CallError) -> Failure {
    match error {
        CallError::Remote(error) => answered(&error),
        CallError::NoProfile | CallError::NotSent(_) => Failure::NotSent(describe(&error)),
        CallError::NoAnswer(_) | CallError::TooLarge => Failure::NoAnswer(describe(&error)),
    }
}

/// 새 세션을 여는 task의 요구를, 이 머신이 접수할 때 잡는 양([`RunnerDemand::held`])으로 바꾼다. `budget`은 이
/// 머신의 예산 조회다.
fn add_session_shares(needs: &mut Needs, budget: &Value) -> Result<(), Value> {
    for task in &mut needs.tasks {
        // 몫을 정하지 않은 종류의 세션은 아무것도 차지하지 않는다.
        let share = task
            .session
            .take()
            .and_then(|kind| budget["sessions"].get(kind));
        let Some(share) = share else {
            continue;
        };
        let session = Amount::deserialize(share).map_err(|error| {
            json!({ "code": INTERNAL_ERROR, "message": format!("Invalid session share: {error}") })
        })?;
        let demand = RunnerDemand {
            amount: Amount {
                cpu_millis: task.cpu_millis,
                memory_mib: task.memory_mib,
            },
            session,
            ..Default::default()
        };
        let held = demand.held();
        (task.cpu_millis, task.memory_mib) = (held.cpu_millis, held.memory_mib);
    }
    Ok(())
}

fn unexpected(method: &str) -> Failure {
    Failure::NoAnswer(format!("{method} answered an unexpected shape"))
}

impl NetworkNodes {
    /// 가능 여부에 답한다. 이 머신의 예산과 자원 풀을 조회해 판정할 뿐이고 자원을 잡지 않는다.
    pub(crate) fn answer_offer(&self, params: &Value, host: HostCall<'_>) -> Result<Value, Value> {
        let mut needs: Needs = serde_json::from_value(params["needs"].clone()).map_err(
            |error| json!({ "code": INVALID_PARAMS, "message": format!("Invalid needs: {error}") }),
        )?;
        let declined = match self.takes_work() {
            Err(refusal) => Some(refusal.message),
            Ok(()) => self.declines_new().then(|| DECLINES_NEW.to_string()),
        };
        if let Some(why) = declined {
            return Ok(json!(Offer {
                can: Can::Busy,
                why: Some(why),
                values: BTreeMap::new(),
            }));
        }
        let budget = host("agent.budget_list", json!({}), None)?;
        add_session_shares(&mut needs, &budget)?;
        let mut pools = BTreeMap::new();
        for name in needs.pools() {
            let view = match host("agent.pool_list", json!({ "pool": name }), None) {
                Ok(listed) => listed["pools"].get(0).cloned().map_or_else(
                    || PoolView::Missing("it is not defined".into()),
                    PoolView::Shown,
                ),
                Err(error) => {
                    let why = error["message"].as_str().unwrap_or_default().to_string();
                    if error["code"] == INVALID_PARAMS {
                        PoolView::Missing(why)
                    } else {
                        PoolView::Unread(why)
                    }
                }
            };
            pools.insert(name.to_string(), view);
        }
        Ok(json!(judge(&needs, &budget, &pools)))
    }

    /// 후보 전부. 그래프를 아직 읽지 못했으면 그 까닭이다.
    fn candidates(&self) -> Result<Vec<Listed>, String> {
        let me = self.seen_device_id().map_err(|refusal| refusal.message)?;
        let graph = self.shown_graph().map_err(|refusal| refusal.message)?;
        let mut listed = Vec::new();
        if let Some(name) = self.inner.below.this_machine()? {
            listed.push(Listed {
                candidate: Candidate {
                    device_id: me.clone(),
                    name,
                },
                labels: self.settings().labels,
                here: true,
            });
        }
        for node in graph.iter().flat_map(|graph| &graph.nodes) {
            let Some(device_id) = node.device_id.as_ref().filter(|id| **id != me) else {
                continue;
            };
            if node.state != NodeState::Connected {
                continue;
            }
            let name = machine_name(node, &me).unwrap_or(device_id);
            listed.push(Listed {
                candidate: Candidate {
                    device_id: device_id.clone(),
                    name: name.to_string(),
                },
                labels: node.labels.clone(),
                here: false,
            });
        }
        Ok(listed)
    }

    /// 그 노드가 `method`를 자기 요청으로 처리하게 한다.
    pub(crate) fn ask(
        &self,
        node: &str,
        method: &str,
        params: Value,
        key: Option<&str>,
        wait: Duration,
    ) -> Result<Value, Failure> {
        crate::view::off_main("a request to another machine");
        if !self.is_master() {
            return Err(Failure::NotSent("this Tasty is not a master".into()));
        }
        let me = self
            .seen_device_id()
            .map_err(|refusal| Failure::NotSent(refusal.message))?;
        if node == me {
            return self.ask_here(&me, method, params, key, wait);
        }
        let route = self
            .shown_graph()
            .map_err(|refusal| Failure::NotSent(refusal.message))?
            .and_then(|graph| graph.route_to(node))
            .ok_or_else(|| Failure::NotSent(NOT_CONNECTED.into()))?;
        self.send_down(&me, &route, method, params, key, wait)
            .map_err(failed)
    }

    fn ask_here(
        &self,
        me: &str,
        method: &str,
        params: Value,
        key: Option<&str>,
        wait: Duration,
    ) -> Result<Value, Failure> {
        if method == OFFER_METHOD {
            let here = |method: &str, params: Value, key: Option<String>| {
                self.host()
                    .call(method, params, key.as_deref(), wait)
                    .map_err(|error| match error {
                        HostError::Answered(error) => error,
                        HostError::NoAnswer(why) => json!({ "message": why }),
                    })
            };
            return self
                .answer_offer(&params, &here)
                .map_err(|error| answered(&error));
        }
        let taking = match key.filter(|_| method == SUBMIT_METHOD) {
            Some(key) => Some(
                self.takes_work()
                    .and_then(|()| self.take_on(key, me))
                    .map_err(|refusal| Failure::NotSent(refusal.message))?,
            ),
            None => None,
        };
        let answer = self.host().call(method, params, key, wait);
        if let Some(taking) = taking {
            taking.answered(answer.as_ref().ok());
        }
        answer.map_err(|error| match error {
            HostError::Answered(error) => answered(&error),
            HostError::NoAnswer(why) => Failure::NoAnswer(why),
        })
    }

    pub(crate) fn offer(&self, node: &str, needs: &Needs) -> Result<Offer, Failure> {
        let answer = self.ask(
            node,
            OFFER_METHOD,
            json!({ "needs": needs }),
            None,
            OFFER_WAIT,
        )?;
        serde_json::from_value(answer).map_err(|_| unexpected(OFFER_METHOD))
    }

    /// `node`부터 이 마스터 바로 아래까지, 항목이 올라오는 차례의 노드. 자기 자신에게 맡긴 것은 거치는 노드가
    /// 없다.
    pub(crate) fn way_up(&self, node: &str) -> Result<Vec<String>, Failure> {
        let not_sent = |refusal: crate::Refusal| Failure::NotSent(refusal.message);
        if node == self.seen_device_id().map_err(not_sent)? {
            return Ok(Vec::new());
        }
        let mut route = self
            .shown_graph()
            .map_err(not_sent)?
            .and_then(|graph| graph.route_to(node))
            .ok_or_else(|| Failure::NotSent(NOT_CONNECTED.into()))?;
        route.reverse();
        Ok(route)
    }

    /// 그 노드의 "위로 올릴 목록"에 그 키의 항목이 남아 있는가.
    pub(crate) fn held_at(&self, node: &str, key: &str) -> Result<bool, Failure> {
        let params = json!({ "key": key });
        let answer = self.ask(node, HOLDS_METHOD, params, None, REQUEST_WAIT)?;
        answer["held"]
            .as_bool()
            .ok_or_else(|| unexpected(HOLDS_METHOD))
    }

    /// 그 키로 접수한 workflow의 id. 없으면 읽지 못한 기록이 있는지를 함께 준다.
    fn listed(&self, node: &str, key: &str) -> Result<Result<String, Option<String>>, Failure> {
        let (runs, unread) = self.all_listed(node, key)?;
        Ok(runs.into_iter().next().ok_or(unread))
    }

    /// 그 키로 접수한 workflow의 id 전부와, 읽지 못한 기록이 있으면 그 설명.
    fn all_listed(&self, node: &str, key: &str) -> Result<(Vec<String>, Option<String>), Failure> {
        let method = "agent.workflow_list";
        let list = self.ask(
            node,
            method,
            json!({"request_key": key}),
            None,
            REQUEST_WAIT,
        )?;
        let runs = list["workflows"]
            .as_array()
            .ok_or_else(|| unexpected(method))?;
        let ids: Option<Vec<String>> = runs
            .iter()
            .map(|run| run["run_id"].as_str().map(str::to_string))
            .collect();
        let unread = list["unreadable"]
            .as_array()
            .and_then(|records| records.first())
            .map(|record| format!("a workflow record on the machine cannot be read: {record}"));
        Ok((ids.ok_or_else(|| unexpected(method))?, unread))
    }

    /// 취소를 보낸다. 가리킨 자리나 실행이 이미 끝났으면 취소한 것으로 본다.
    fn send_cancel(&self, node: &str, params: Value) -> Result<(), Failure> {
        match self.ask(node, "agent.workflow_cancel", params, None, REQUEST_WAIT) {
            Err(Failure::Answered {
                code: WORKFLOW_REFUSED,
                data: Some(data),
                ..
            }) if data["reason"] == "slot_state" => Ok(()),
            answer => answer.map(drop),
        }
    }

    /// 같은 키에 실행이 여럿일 수 있으므로 전체 취소를 거절한 실행의 자리만 읽고 취소한다.
    fn cancel_each_slot(&self, node: &str, id: &str) -> Result<(), Failure> {
        let view = self.view(node, id)?;
        let malformed = || unexpected("agent.workflow_get");
        let jobs = view["workflow"]["jobs"].as_array().ok_or_else(malformed)?;
        let mut failed = None;
        for job in jobs {
            for slot in job["slots"].as_array().ok_or_else(malformed)? {
                if slot["work"]["kind"].as_str().ok_or_else(malformed)? == "given" {
                    continue;
                }
                let slot = slot["id"].as_str().ok_or_else(malformed)?;
                let params = json!({"run_id": id, "slot": slot, "cause": "stopped"});
                if let Err(error) = self.send_cancel(node, params) {
                    failed.get_or_insert(error);
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// [`Self::listed`]와 같고, 읽지 못한 기록이 있으면 모르는 것으로 본다.
    pub(crate) fn known(&self, node: &str, key: &str) -> Result<Option<String>, Failure> {
        match self.listed(node, key)? {
            Ok(id) => Ok(Some(id)),
            Err(None) => Ok(None),
            Err(Some(unread)) => Err(Failure::NoAnswer(unread)),
        }
    }

    pub(crate) fn view(&self, node: &str, id: &str) -> Result<Value, Failure> {
        let params = json!({ "run_id": id });
        self.ask(node, "agent.workflow_get", params, None, REQUEST_WAIT)
    }

    /// 실행 삭제의 미리보기. 아무것도 지우지 않는다.
    fn preview_delete(&self, node: &str, run: &str, key: Option<&str>) -> Result<(), Failure> {
        let params = json!({"run_id": run, "dry_run": true});
        self.ask(node, "agent.workflow_delete", params, key, REQUEST_WAIT)
            .map(drop)
    }

    /// 조회에 나온 실행 하나가 끝나고 그 프로세스까지 정리됐는가. 그 사이 지워졌으면 참이다.
    fn run_settled(&self, node: &str, run: &str) -> Result<bool, Failure> {
        match self.preview_delete(node, run, None) {
            Ok(()) => Ok(true),
            // 방금 찾은 실행이므로 인자 오류는 정리 중이라는 거절이다.
            Err(Failure::Answered {
                code: INVALID_PARAMS,
                ..
            }) => Ok(false),
            Err(Failure::Answered {
                code: WORKFLOW_REFUSED,
                data: Some(data),
                ..
            }) if data["reason"] == "run_not_found" => Ok(true),
            Err(Failure::Answered {
                code: WORKFLOW_REFUSED,
                data: Some(data),
                ..
            }) if data["reason"] == "run_open" => Ok(false),
            Err(failure) => Err(failure),
        }
    }

    /// 마스터이면 이 머신을 머신 목록에 한 번 올린다. 표지가 있으면 다시 올리지 않는다. 그래서 사용자가
    /// 목록에서 뺀 것이 그대로 남는다.
    pub(crate) fn list_this_machine_later(&self) {
        if !self.is_master() {
            return;
        }
        let service = self.clone();
        let spawned = std::thread::Builder::new()
            .name("network-self".into())
            .spawn(move || {
                if let Err(error) = service.list_this_machine_once() {
                    tracing::warn!(%error, "this machine was not added to the machine list; it takes no network work until it is listed");
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "the thread that lists this machine did not start");
        }
    }

    /// 다른 스레드가 올리는 중이면 끝날 때까지 기다린다.
    fn list_this_machine_once(&self) -> Result<(), String> {
        let dir = self.dir().map_err(|refusal| refusal.message)?;
        let marker = dir.join_local(SEEDED_FILE);
        let _held = crate::view::lock_io(&self.inner.seeding);
        if marker.try_exists().map_err(|error| error.to_string())? {
            return Ok(());
        }
        self.inner.below.list_this_machine()?;
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&marker, b""))
            .map_err(|error| format!("{}: {error}", marker.display()))
    }
}

fn no_labels(needs: &Needs) -> String {
    format!("no connected machine has the labels {:?}", needs.labels())
}

/// 후보마다의 답을 맡겨 볼 순서로 바꾼다.
fn rank(
    offers: Vec<(Candidate, Result<Offer, Failure>)>,
    weight: Option<&Weight>,
    draw: &mut dyn FnMut(usize) -> usize,
) -> Result<Choice, String> {
    let asked = offers.len();
    let (mut ready, mut weights) = (Vec::new(), Vec::new());
    let (mut notes, mut never) = (Vec::new(), 0);
    for (candidate, offer) in offers {
        let name = &candidate.name;
        match offer {
            Ok(offer) if offer.can == Can::Now => {
                weights.push(weight.and_then(|weight| weight.of(&offer.values)));
                ready.push(candidate);
            }
            Ok(offer) => {
                never += usize::from(offer.can == Can::Never);
                notes.push(format!("{name}: {}", offer.why.unwrap_or_default()));
            }
            Err(failure) => notes.push(format!("{name}: {failure}")),
        }
    }
    if never == asked {
        return Err(format!(
            "no machine can take what the workflow needs: {}",
            notes.join("; ")
        ));
    }
    let order = order(&weights, draw);
    let ready = order.into_iter().map(|at| ready[at].clone()).collect();
    Ok(Choice { ready, notes })
}

impl WorkflowNodes for NetworkNodes {
    fn fill(&self, node: &str, key: &str, inputs: &Value) -> Result<(), Failure> {
        let id = self
            .known(node, key)?
            .ok_or_else(|| Failure::NotSent(NO_RUN.into()))?;
        let params = json!({ "run_id": id, "inputs": inputs });
        self.ask(node, "agent.workflow_fill", params, None, REQUEST_WAIT)
            .map(drop)
    }

    fn answer_slot(
        &self,
        node: &str,
        key: &str,
        slot: &str,
        answer: &Value,
    ) -> Result<Value, Failure> {
        let id = self
            .known(node, key)?
            .ok_or_else(|| Failure::NotSent(NO_RUN.into()))?;
        let mut params = answer.clone();
        params["run_id"] = json!(id);
        params["slot"] = json!(slot);
        self.ask(node, "agent.workflow_answer", params, None, REQUEST_WAIT)
    }

    fn cancel_slot(&self, node: &str, key: &str, slot: &str) -> Result<(), Failure> {
        let id = self
            .known(node, key)?
            .ok_or_else(|| Failure::NotSent(NO_RUN.into()))?;
        self.send_cancel(node, json!({ "run_id": id, "slot": slot }))
    }

    fn possible(&self, needs: &Needs) -> Result<(), String> {
        // 읽지 못했거나 아직 아무 머신도 모르면 없다고 하지 않는다.
        let known = self.candidates().unwrap_or_default();
        if known.is_empty() || known.iter().any(|one| needs.labels_fit(&one.labels)) {
            return Ok(());
        }
        Err(no_labels(needs))
    }

    fn is_master(&self) -> bool {
        self.settings().role == NetworkRole::Master
    }

    fn is_here(&self, node: &str) -> bool {
        self.known_device_id().as_deref() == Some(node)
    }

    fn choose(&self, needs: &Needs, only_here: bool) -> Result<Choice, String> {
        crate::view::off_main("a request to other machines");
        // 켠 직후에는 이 머신이 아직 목록에 없을 수 있다. 올린 뒤에 후보를 읽는다. 앞서 올리지 못했으면
        // 여기서 다시 해 본다.
        let listing = if self.is_master() {
            self.list_this_machine_once()
        } else {
            Ok(())
        };
        let all = match self.candidates() {
            Ok(all) => all,
            // 시작할 때의 파일 읽기가 끝나지 않았거나 목록을 읽지 못했다. 다시 고르면 풀릴 수 있다.
            Err(why) => {
                return Ok(Choice {
                    notes: vec![why],
                    ..Choice::default()
                });
            }
        };
        // 목록에 올리지 못한 이 머신이 없어서 후보가 없는 것이면 다음에 고를 때 풀릴 수 있다.
        let unlisted = listing
            .err()
            .filter(|_| all.iter().all(|listed| !listed.here))
            .map(|why| Choice {
                notes: vec![format!(
                    "this machine could not be added to its machine list: {why}"
                )],
                ..Choice::default()
            });
        if all.is_empty() {
            if let Some(unlisted) = unlisted {
                return Ok(unlisted);
            }
            return Err(
                "the network has no machine to take work: no node is connected and this machine is \
                 not in its machine list (tasty tool machine add --this)"
                    .to_string(),
            );
        }
        let fitting: Vec<Candidate> = all
            .into_iter()
            .filter(|listed| needs.labels_fit(&listed.labels) && (listed.here || !only_here))
            .map(|listed| listed.candidate)
            .collect();
        if fitting.is_empty() {
            if let Some(unlisted) = unlisted.filter(|_| only_here) {
                return Ok(unlisted);
            }
            let labels = needs.labels();
            return Err(if only_here {
                format!(
                    "the work stays on this machine, and this machine is not in its machine list or \
                     lacks one of the labels {labels:?}"
                )
            } else {
                no_labels(needs)
            });
        }
        // 한 노드가 답하지 않는 동안 다른 노드의 답을 미루지 않는다.
        let offers = std::thread::scope(|scope| {
            let asked: Vec<_> = fitting
                .into_iter()
                .map(|candidate| {
                    let ask = scope.spawn({
                        let device_id = candidate.device_id.clone();
                        move || self.offer(&device_id, needs)
                    });
                    (candidate, ask)
                })
                .collect();
            asked
                .into_iter()
                .map(|(candidate, ask)| {
                    let offer = ask.join().unwrap_or_else(|_| {
                        Err(Failure::NoAnswer("the thread that asked it ended".into()))
                    });
                    (candidate, offer)
                })
                .collect()
        });
        // 설정은 읽을 때 검사하므로 해석되지 않는 식은 남아 있지 않다.
        let weight = self
            .settings()
            .placement_weight
            .and_then(|text| Weight::parse(&text).ok());
        rank(offers, weight.as_ref(), &mut |n| {
            rand::rng().random_range(0..n)
        })
    }

    fn submit(&self, node: &str, key: &str, workflow: &Value) -> Result<Submitted, Failure> {
        let method = SUBMIT_METHOD;
        let answer = self.ask(node, method, workflow.clone(), Some(key), REQUEST_WAIT)?;
        if answer["admission"] == "busy" {
            return Ok(Submitted::Busy);
        }
        if answer["run_id"].is_string() {
            Ok(Submitted::Accepted)
        } else {
            Err(unexpected(method))
        }
    }

    fn find(&self, node: &str, key: &str) -> Result<Found, Failure> {
        Ok(match self.listed(node, key)? {
            Ok(_) => Found::Here,
            Err(None) => Found::Absent,
            Err(Some(unread)) => Found::Unreadable(unread),
        })
    }

    fn read(&self, node: &str, key: &str) -> Result<Option<Value>, Failure> {
        self.known(node, key)?
            .map(|id| self.view(node, &id))
            .transpose()
    }

    fn read_report(&self, node: &str, key: &str) -> Result<Option<Report>, Failure> {
        let method = "agent.workflow_get";
        let Some(id) = self.known(node, key)? else {
            return Ok(None);
        };
        let params = json!({ "run_id": id, "report": true });
        let mut answer = self.ask(node, method, params, None, REQUEST_WAIT)?;
        serde_json::from_value(answer["report"].take())
            .map(Some)
            .map_err(|_| unexpected(method))
    }

    fn cancel(&self, node: &str, key: &str, why: Stop) -> Result<(), Failure> {
        let (runs, unread) = self.all_listed(node, key)?;
        // 같은 키의 실행이 여럿일 수 있다. 하나가 거절돼도 나머지는 멈춘다.
        let mut failed = None;
        for id in runs {
            // cause를 읽지 않는 판은 자리 취소를 사용자 취소로 기록하므로 재배치에는 쓰지 않는다.
            let params = json!({ "run_id": id, "cause": "stopped" });
            let result = match self.send_cancel(node, params) {
                Err(error) if why == Stop::Cancelled && requires_slot(&error) => {
                    self.cancel_each_slot(node, &id)
                }
                result => result,
            };
            match result {
                // 목록을 읽은 뒤 지워진 실행에는 멈출 것이 없다. [`Self::run_settled`]도 정리된 것으로 센다.
                Err(Failure::Answered {
                    code: WORKFLOW_REFUSED,
                    data: Some(data),
                    ..
                }) if data["reason"] == "run_not_found" => {}
                Err(failure) => {
                    failed.get_or_insert(failure);
                }
                Ok(()) => {}
            }
        }
        // 읽지 못한 기록도 이 키의 실행일 수 있다. 그것은 멈추지 못했다.
        failed.or(unread.map(Failure::NoAnswer)).map_or(Ok(()), Err)
    }

    fn settled(&self, node: &str, key: &str) -> Result<bool, Failure> {
        let (runs, unread) = self.all_listed(node, key)?;
        // 같은 키의 실행이 여럿일 수 있다. 하나를 확인하지 못해도 나머지에 남은 것이 있으면 정리되지 않은 것이다.
        let mut failed = None;
        for id in runs {
            match self.run_settled(node, &id) {
                Ok(true) => {}
                Ok(false) => return Ok(false),
                Err(failure) => {
                    failed.get_or_insert(failure);
                }
            }
        }
        // 읽지 못한 기록도 이 키의 실행일 수 있다. 그것이 정리됐는지는 모른다.
        failed
            .or(unread.map(Failure::NoAnswer))
            .map_or(Ok(true), Err)
    }

    fn hold_key(&self, node: &str, key: &str) -> Result<bool, Failure> {
        // 있을 수 없는 실행의 미리보기로 키를 쓴다. 뒤늦게 닿는 제출은 같은 키의 다른 요청이라 거절된다.
        match self.preview_delete(node, "withdrawn", Some(key)) {
            Err(Failure::Answered { code, .. })
                if code == i64::from(ERR_IDEMPOTENCY_KEY_CONFLICT) =>
            {
                Ok(false)
            }
            Err(Failure::Answered {
                code: WORKFLOW_REFUSED,
                ..
            }) => Ok(true),
            Ok(()) => Err(unexpected("agent.workflow_delete")),
            Err(failure) => Err(failure),
        }
    }

    fn instance(&self, node: &str) -> Result<Option<String>, Failure> {
        let info = self.ask(node, "system.info", json!({}), None, REQUEST_WAIT)?;
        Ok(info["instance_id"].as_str().map(str::to_string))
    }

    fn start_runner(&self, node: &str) -> Result<(), Failure> {
        let params = json!({"action": "start"});
        let status = self.ask(node, "agent.task_run", params, None, REQUEST_WAIT)?;
        match status.get("running") {
            None | Some(Value::Bool(true)) => Ok(()),
            // 앞의 러너가 아직 멈추는 중이면 오류 없이 이렇게 답한다.
            Some(_) => Err(Failure::NoAnswer(format!(
                "the runner did not start, its state is {}",
                status["state"]
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 후보의 이름과, 그 후보의 답(판정과 쓰는 CPU).
    type Answered<'a> = (&'a str, Result<(Can, f64), Failure>);

    fn offers(all: &[Answered<'_>]) -> Vec<(Candidate, Result<Offer, Failure>)> {
        all.iter()
            .map(|(name, offer)| {
                let candidate = Candidate {
                    device_id: format!("id-{name}"),
                    name: (*name).to_string(),
                };
                let offer = offer.clone().map(|(can, cpu)| Offer {
                    can,
                    why: (can != Can::Now).then(|| "full".to_string()),
                    values: [("cpu.value".to_string(), cpu)].into(),
                });
                (candidate, offer)
            })
            .collect()
    }

    fn names(choice: &Choice) -> Vec<&str> {
        choice.ready.iter().map(|one| one.name.as_str()).collect()
    }

    #[test]
    fn the_machines_that_can_take_it_now_are_ordered_by_weight_or_drawn() {
        let all = || {
            offers(&[
                ("a", Ok((Can::Now, 3.0))),
                ("b", Ok((Can::Busy, 0.0))),
                ("c", Ok((Can::Now, 1.0))),
                ("d", Err(Failure::NoAnswer("late".into()))),
            ])
        };
        let weight = Weight::parse("0 - {cpu.value}").unwrap();
        let weighed = rank(all(), Some(&weight), &mut |_| 0).unwrap();
        assert_eq!(names(&weighed), ["c", "a"]);
        assert_eq!(weighed.notes, ["b: full", "d: no answer: late"]);
        assert_eq!(names(&rank(all(), None, &mut |_| 0).unwrap()), ["a", "c"]);
        assert_eq!(
            names(&rank(all(), None, &mut |n| n - 1).unwrap()),
            ["c", "a"]
        );
    }

    #[test]
    fn it_fails_only_when_no_machine_can_ever_take_it() {
        let with = |other| {
            let all = offers(&[("a", Ok((Can::Never, 0.0))), ("b", other)]);
            rank(all, None, &mut |_| 0)
        };
        assert!(with(Ok((Can::Never, 0.0))).is_err());
        assert!(with(Ok((Can::Busy, 0.0))).is_ok());
        assert!(with(Err(Failure::NotSent("down".into()))).is_ok());
    }

    #[test]
    fn a_failure_on_the_way_is_not_the_answer_of_the_last_node() {
        let relayed = |sent: bool| {
            answered(&json!({"code": -32026, "message": "stopped",
                "data": {"reason": "x", "relay": {"at": "h", "next": "l", "sent": sent}}}))
        };
        assert_eq!(relayed(false), Failure::NotSent("stopped (at h)".into()));
        assert_eq!(relayed(true), Failure::NoAnswer("stopped (at h)".into()));
        let not_member = json!({"code": -32026, "message": "no", "data": {"reason": "not_member"}});
        assert_eq!(answered(&not_member), Failure::NotSent("no".into()));
        assert_eq!(
            answered(&json!({"code": -32062, "message": "queue"})),
            Failure::Answered {
                code: -32062,
                message: "queue".into(),
                data: None
            }
        );
        let too_large = json!({"code": "net.response_too_large"});
        assert!(matches!(answered(&too_large), Failure::NoAnswer(_)));
    }
}
