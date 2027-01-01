//! 여러 노드를 한 프로세스 안에서 이어 구성을 돌려 본다. 노드마다 서비스 하나와 데이터 폴더 하나를 두고,
//! 요청 채널 대신 상대 서비스의 응답 함수를 바로 부른다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_ipc::remote_link::{ReadFailure, RequestError};
use tasty_network_nodes::{
    CONFIGURE_METHOD, DEFAULT_MAX_RESPONSE_BYTES, MIN_MAX_RESPONSE_BYTES, PULL_METHOD, RELAY_METHOD,
};
use tasty_settings::{NetworkRole, NetworkSettings};
use tasty_utils::local_path::LocalPathExt as _;

use crate::results::SUBMIT_METHOD;
use crate::service::lock;
use crate::{Below, Channel, Target};
use crate::{Host, NetworkNodes};

struct SimHost {
    net: Arc<Net>,
    id: String,
    home: PathBuf,
}

impl Host for SimHost {
    fn device_id(&self) -> Result<String, String> {
        Ok(self.id.clone())
    }

    fn data_home(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }

    fn version(&self) -> String {
        "1.0.0".to_string()
    }

    fn call(
        &self,
        method: &str,
        params: Value,
        key: Option<&str>,
        _wait: Duration,
    ) -> Result<Value, crate::HostError> {
        self.net
            .answer_as_program(&self.id, method, &params, key)
            .map_err(crate::HostError::Answered)
    }

    fn reach_changed(&self, change: &crate::ReachChange) {
        lock(&self.net.reach).push(change.clone());
    }
}

/// 프로필 하나가 가리키는 상대.
#[derive(Clone)]
enum Peer {
    Node(NetworkNodes),
    /// 답하기 전에 이만큼 기다리는 노드.
    Slow(NetworkNodes, Duration),
    /// 요청 채널은 열리지만 구성 요청을 모르는 옛 판.
    Old,
    /// 접속되지 않는다.
    Down,
    /// 접속이 이만큼 걸린 뒤에 실패한다.
    SlowToFail(Duration),
    /// 접속이 이만큼 걸린 뒤에 성공한다.
    SlowToOpen(NetworkNodes, Duration),
    /// 요청 채널은 열리지만 요청마다 이 실패를 낸다.
    Fails(Arc<dyn Fn() -> RequestError + Send + Sync>),
    /// 이 메서드의 요청만 닿지 않는 노드.
    Without(NetworkNodes, &'static str),
}

/// 구성 요청에 답한 직후에 부르는 함수. 인자는 답한 노드의 기기 ID다.
type AfterConfigure = Box<dyn Fn(&str) + Send>;
/// 답을 잃을 때 부르는 함수.
type OnLost = Box<dyn FnOnce() + Send>;
/// 노드의 프로그램이 일반 요청에 하는 답: 노드, 메서드, 인자, 멱등 키.
type Program = Arc<dyn Fn(&str, &str, &Value, Option<&str>) -> Result<Value, Value> + Send + Sync>;

#[derive(Default)]
struct Net {
    peers: Mutex<BTreeMap<String, Peer>>,
    /// 노드마다의 머신 목록(가리키는 노드의 기기 ID).
    lists: Mutex<BTreeMap<String, Vec<String>>>,
    /// 프로필마다 구성 요청을 받은 횟수.
    asked: Mutex<BTreeMap<String, u32>>,
    /// 마지막 한 칸에 실려 온 구성 적용의 식별자.
    applies: Mutex<BTreeMap<String, Vec<String>>>,
    /// 프로필마다 넘기는 요청(`network.relay`)을 받은 횟수.
    relayed: Mutex<BTreeMap<String, u32>>,
    /// 노드마다, 마지막으로 온 주기 통신이 상태만 달라는 것이었는가.
    status_only: Mutex<BTreeMap<String, bool>>,
    /// 노드마다, 상태만 달라는 주기 통신에 마지막으로 성공으로 한 답.
    status_answers: Mutex<BTreeMap<String, Value>>,
    /// 노드마다 다시 시작한 횟수. 그 전에 연 채널은 끊긴다.
    restarts: Mutex<BTreeMap<String, u32>>,
    homes: Mutex<BTreeMap<String, tempfile::TempDir>>,
    /// 머신 목록을 읽지 못하는 노드.
    unreadable: Mutex<Vec<String>>,
    /// 고친 프로필: `(프로필을 가진 노드, 프로필)` → 지금 가리키는 노드. 없으면 프로필 이름의 노드다.
    points: Mutex<BTreeMap<(String, String), String>>,
    after_configure: Mutex<Option<AfterConfigure>>,
    program: Mutex<Option<Program>>,
    /// 자기 자신을 머신 목록에 올린 노드.
    selves: Mutex<Vec<String>>,
    /// 자기 자신을 올리는 일이 걸리는 시간이나, 실패하는 까닭.
    listing: Mutex<Option<Result<Duration, String>>>,
    /// 다음에 넘기는 요청의 답을 한 번 잃을 상대. 상대는 요청을 처리하고, 답 전에 채널이 끊긴다.
    lost: Mutex<BTreeMap<String, OnLost>>,
    /// 노드들이 알린 닿음의 변화.
    reach: Mutex<Vec<crate::ReachChange>>,
    /// 넘겨받은 제출에 답하지 않는 노드. 여기서 빼면 기다리던 제출은 시한을 넘긴 것이 된다.
    undecided: Mutex<BTreeSet<String>>,
    /// 노드마다 답하지 않은 제출의 수.
    unanswered: Mutex<BTreeMap<String, u32>>,
    /// `(여는 노드, 상대)`마다 연 채널의 수.
    opened: Mutex<BTreeMap<(String, String), u32>>,
}

struct SimBelow {
    net: Arc<Net>,
    me: String,
}

impl Below for SimBelow {
    fn targets(&self) -> Result<Vec<Target>, String> {
        if lock(&self.net.unreadable).contains(&self.me) {
            return Err("the machine list is unreadable".to_string());
        }
        let list = lock(&self.net.lists)
            .get(&self.me)
            .cloned()
            .unwrap_or_default();
        Ok(list
            .iter()
            .map(|id| Target {
                machine: format!("to-{id}"),
                profile: id.clone(),
            })
            .collect())
    }

    fn this_machine(&self) -> Result<Option<String>, String> {
        let listed = lock(&self.net.selves).contains(&self.me);
        Ok(listed.then(|| "myself".to_string()))
    }

    fn list_this_machine(&self) -> Result<(), String> {
        let listing = lock(&self.net.listing).clone();
        if let Some(wait) = listing {
            tasty_utils::time::sleep(wait?);
        }
        let mut selves = lock(&self.net.selves);
        if !selves.contains(&self.me) {
            selves.push(self.me.clone());
        }
        Ok(())
    }

    fn open(&self, profile: &str) -> Result<Box<dyn Channel>, String> {
        let to = self.net.pointed(&self.me, profile);
        let profile = profile.to_string();
        *lock(&self.net.opened)
            .entry((self.me.clone(), to.clone()))
            .or_default() += 1;
        // 상대보다 먼저 읽는다. 그사이에 상대가 바뀌면(`swap`) 이 채널은 끊긴 것이 된다.
        let restarts = self.net.restarts(&to);
        let peer = lock(&self.net.peers).get(&to).cloned();
        match peer {
            None | Some(Peer::Down) => Err("the machine is down".to_string()),
            Some(Peer::SlowToFail(wait)) => {
                tasty_utils::time::sleep(wait);
                Err("the connection timed out".to_string())
            }
            Some(Peer::SlowToOpen(node, wait)) => {
                tasty_utils::time::sleep(wait);
                Ok(Box::new(SimChannel {
                    net: Arc::clone(&self.net),
                    from: self.me.clone(),
                    restarts,
                    to,
                    profile,
                    peer: Peer::Node(node),
                }))
            }
            Some(peer) => Ok(Box::new(SimChannel {
                net: Arc::clone(&self.net),
                from: self.me.clone(),
                restarts,
                to,
                profile,
                peer,
            })),
        }
    }
}

struct SimChannel {
    net: Arc<Net>,
    from: String,
    to: String,
    /// 이 채널을 연 프로필.
    profile: String,
    /// 채널을 열 때 상대가 다시 시작한 횟수.
    restarts: u32,
    peer: Peer,
}

impl SimChannel {
    /// 상대 노드가 요청 채널로 받은 것처럼 답하게 한다.
    fn ask(&self, node: &NetworkNodes, method: &str, params: Value) -> Result<Value, RequestError> {
        let labels = node.settings().labels;
        let answer = node.answer(&self.from, method, params, &|method, params, key| {
            if lock(&self.net.program).is_none() {
                assert_eq!(method, "system.info");
                return Ok(json!({ "network_labels": labels }));
            }
            let key = key.as_deref();
            self.net.answer_as_program(&self.to, method, &params, key)
        });
        if method == CONFIGURE_METHOD
            && let Some(after) = lock(&self.net.after_configure).as_ref()
        {
            after(&self.to);
        }
        answer.map_err(RequestError::Remote)
    }
}

impl Channel for SimChannel {
    fn device_id(&self) -> String {
        self.to.clone()
    }

    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, RequestError> {
        if self.net.restarts(&self.to) != self.restarts {
            return Err(RequestError::Io(std::io::ErrorKind::BrokenPipe.into()));
        }
        let status_only = method == PULL_METHOD && params["status_only"] == true;
        if method == PULL_METHOD {
            lock(&self.net.status_only).insert(self.to.clone(), status_only);
        }
        if method == RELAY_METHOD
            && params["method"] == tasty_network_nodes::APPLY_METHOD
            && params["route"] == json!([])
        {
            let config = params["params"]["config_id"].as_str().expect("config id");
            lock(&self.net.applies)
                .entry(self.to.clone())
                .or_default()
                .push(config.into());
            if matches!(
                &self.peer,
                Peer::Without(_, tasty_network_nodes::APPLY_METHOD)
            ) {
                return Err(RequestError::TimedOut);
            }
        }
        let counted = match method {
            CONFIGURE_METHOD => Some(&self.net.asked),
            RELAY_METHOD => Some(&self.net.relayed),
            _ => None,
        };
        if let Some(counted) = counted {
            *lock(counted).entry(self.to.clone()).or_default() += 1;
        }
        let lost = (method == RELAY_METHOD)
            .then(|| lock(&self.net.lost).remove(&self.to))
            .flatten();
        if let (Some(lost), Peer::Node(node)) = (lost, &self.peer) {
            // 처리는 끝났고 그 결과만 돌아오지 않는다.
            drop(self.ask(node, method, params));
            lost();
            return Err(RequestError::Closed(ReadFailure::PeerClosed));
        }
        if method == RELAY_METHOD
            && params["method"] == SUBMIT_METHOD
            && params["route"] == json!([])
            && self.net.leaves_undecided(&self.to, timeout)
        {
            return Err(RequestError::TimedOut);
        }
        let answer = match &self.peer {
            Peer::Node(node) | Peer::SlowToOpen(node, _) => self.ask(node, method, params),
            Peer::Fails(failure) => Err(failure()),
            Peer::Without(_, blocked) if *blocked == method => {
                Err(RequestError::Io(std::io::ErrorKind::BrokenPipe.into()))
            }
            Peer::Without(node, _) => self.ask(node, method, params),
            Peer::Slow(node, wait) => {
                if *wait >= timeout {
                    tasty_utils::time::sleep(timeout);
                    return Err(RequestError::TimedOut);
                }
                tasty_utils::time::sleep(*wait);
                self.ask(node, method, params)
            }
            Peer::Old => Err(RequestError::Remote(
                json!({"code": -32601, "message": "Method not found"}),
            )),
            Peer::Down | Peer::SlowToFail(_) => Err(RequestError::Protocol("down")),
        };
        if status_only && let Ok(answer) = &answer {
            lock(&self.net.status_answers).insert(self.to.clone(), answer.clone());
        }
        answer
    }

    fn stale(&self) -> bool {
        self.net.pointed(&self.from, &self.profile) != self.to
    }
}

impl Net {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// 노드를 더한다. `list`는 그 노드의 머신 목록(가리키는 노드의 기기 ID)이다.
    fn add(self: &Arc<Self>, id: &str, role: NetworkRole, list: &[&str]) -> NetworkNodes {
        self.add_with(id, role, list, NetworkSettings::default())
    }

    fn add_with(
        self: &Arc<Self>,
        id: &str,
        role: NetworkRole,
        list: &[&str],
        settings: NetworkSettings,
    ) -> NetworkNodes {
        let home = tempfile::tempdir().expect("home");
        lock(&self.homes).insert(id.to_string(), home);
        lock(&self.lists).insert(
            id.to_string(),
            list.iter().map(|id| (*id).to_string()).collect(),
        );
        self.start(id, &NetworkSettings { role, ..settings })
    }

    /// 그 노드의 데이터 폴더로 서비스를 새로 띄운다.
    fn start(self: &Arc<Self>, id: &str, settings: &NetworkSettings) -> NetworkNodes {
        let home = lock(&self.homes)
            .get(id)
            .map(|home| home.path().to_path_buf())
            .expect("home");
        let node = NetworkNodes::new(
            SimHost {
                net: Arc::clone(self),
                id: id.to_string(),
                home,
            },
            Arc::new(SimBelow {
                net: Arc::clone(self),
                me: id.to_string(),
            }),
        );
        node.wait_loaded();
        // 전하지 못한 해제를 시험이 기다릴 수 있는 간격으로 다시 보낸다.
        node.set_release_retry(Duration::from_millis(200));
        node.apply(settings);
        lock(&self.peers).insert(id.to_string(), Peer::Node(node.clone()));
        node
    }

    /// 노드를 다시 시작한다. 데이터 폴더는 그대로고, 그 노드로 열려 있던 채널은 끊긴다.
    fn restart(self: &Arc<Self>, id: &str) -> NetworkNodes {
        let old = self.node(id);
        old.stop_polling();
        let settings = old.settings();
        // 새 서비스가 뜨기 전에 다시 여는 채널이 옛 서비스에 닿지 않게 한다.
        self.swap(id, Peer::Down);
        self.start(id, &settings)
    }

    /// `from`의 프로필이 지금 가리키는 노드.
    fn pointed(&self, from: &str, profile: &str) -> String {
        lock(&self.points)
            .get(&(from.to_string(), profile.to_string()))
            .cloned()
            .unwrap_or_else(|| profile.to_string())
    }

    /// `from`이 `was`를 가리키던 프로필을 `now`를 가리키게 고친다. 머신 목록의 이름은 그대로다.
    fn repoint(&self, from: &str, was: &str, now: &str) {
        lock(&self.points).insert((from.to_string(), was.to_string()), now.to_string());
    }

    fn restarts(&self, id: &str) -> u32 {
        lock(&self.restarts).get(id).copied().unwrap_or(0)
    }

    /// 노드의 머신 목록을 바꾼다.
    fn relist(&self, id: &str, list: &[&str]) {
        lock(&self.lists).insert(
            id.to_string(),
            list.iter().map(|id| (*id).to_string()).collect(),
        );
    }

    /// 그 노드가 접수를 정하지 못하는 동안 제출을 붙잡는다. 붙잡았으면 `true`다.
    fn leaves_undecided(&self, id: &str, timeout: Duration) -> bool {
        let undecided = || lock(&self.undecided).contains(id);
        if !undecided() {
            return false;
        }
        *lock(&self.unanswered).entry(id.to_string()).or_default() += 1;
        let until = Instant::now() + timeout;
        while undecided() && Instant::now() < until {
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
        true
    }

    fn opened(&self, from: &str, to: &str) -> u32 {
        let of = (from.to_string(), to.to_string());
        lock(&self.opened).get(&of).copied().unwrap_or(0)
    }

    fn relayed(&self, id: &str) -> u32 {
        lock(&self.relayed).get(id).copied().unwrap_or(0)
    }

    /// 프로필이 가리키는 상대를 바꾸고, 그 노드로 열려 있던 채널을 끊는다.
    fn swap(&self, id: &str, peer: Peer) {
        // 상대를 먼저 바꾼다. 횟수를 먼저 올리면 그사이에 연 채널이 끊기지 않은 채 앞의 상대에 닿는다.
        self.set(id, peer);
        *lock(&self.restarts).entry(id.to_string()).or_default() += 1;
    }

    fn set(&self, id: &str, peer: Peer) {
        lock(&self.peers).insert(id.to_string(), peer);
    }

    fn node(&self, id: &str) -> NetworkNodes {
        match lock(&self.peers).get(id) {
            Some(
                Peer::Node(node)
                | Peer::Slow(node, _)
                | Peer::SlowToOpen(node, _)
                | Peer::Without(node, _),
            ) => node.clone(),
            _ => panic!("no node {id}"),
        }
    }

    fn answer_as_program(
        &self,
        id: &str,
        method: &str,
        params: &Value,
        key: Option<&str>,
    ) -> Result<Value, Value> {
        let program = lock(&self.program).clone().expect("a program");
        program(id, method, params, key)
    }

    /// 그 노드에 마지막으로 온 주기 통신이 상태만 달라는 것이었는가.
    fn pulled_for_status_only(&self, id: &str) -> bool {
        lock(&self.status_only).get(id).copied().unwrap_or(false)
    }

    /// 그 노드가 상태만 달라는 주기 통신에 마지막으로 성공으로 한 답.
    fn answered_for_status_only(&self, id: &str) -> Option<Value> {
        lock(&self.status_answers).get(id).cloned()
    }

    fn asked(&self, id: &str) -> u32 {
        lock(&self.asked).get(id).copied().unwrap_or(0)
    }
}

/// 구성을 시작하고 끝난 상태를 읽는다.
fn configure_with(master: &NetworkNodes, timeout_ms: u64, max_response_bytes: u64) -> Value {
    master
        .start_configure(timeout_ms, max_response_bytes, None)
        .expect("started");
    ended(master)
}

/// 돌고 있는 구성이나 라벨 재조회가 끝난 상태를 읽는다.
fn ended(master: &NetworkNodes) -> Value {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let status = master.configure_status(None).expect("status");
        if status["state"] != "running" {
            return status;
        }
        assert!(Instant::now() < until, "the configure did not end");
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
}

fn configure(master: &NetworkNodes) -> Value {
    configure_with(master, 10_000, DEFAULT_MAX_RESPONSE_BYTES)
}

fn node<'a>(graph: &'a Value, id: &str) -> &'a Value {
    graph["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["device_id"] == id)
        .unwrap_or_else(|| panic!("no node {id} in {graph}"))
}

fn link<'a>(graph: &'a Value, from: &str, to: &str) -> &'a Value {
    graph["links"]
        .as_array()
        .expect("links")
        .iter()
        .find(|link| link["from"] == from && link["machine"] == format!("to-{to}"))
        .unwrap_or_else(|| panic!("no link {from} -> {to} in {graph}"))
}

fn ids(graph: &Value) -> Vec<String> {
    let mut ids: Vec<String> = graph["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|node| node["device_id"].as_str().unwrap_or("?").to_string())
        .collect();
    ids.sort();
    ids
}

#[test]
fn a_hub_sends_the_request_on_and_the_leaf_lands_two_hops_down() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["l"]);
    // leaf의 머신 목록은 쓰이지 않는다.
    net.add("l", NetworkRole::Leaf, &["x"]);
    net.add("x", NetworkRole::Leaf, &[]);

    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(ids(&graph), ["h", "l", "m"]);
    assert_eq!(graph["links"].as_array().map(Vec::len), Some(2));
    assert_eq!(node(&graph, "h")["depth"], 1);
    assert_eq!(node(&graph, "l")["depth"], 2);
    assert_eq!(node(&graph, "l")["parent"], "h");
    assert_eq!(node(&graph, "l")["state"], "connected");
    assert_eq!(link(&graph, "h", "l")["result"], "reached");
    assert_eq!(net.asked("x"), 0);
}

#[test]
fn a_node_below_two_hubs_and_the_master_takes_the_shortest_path() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["a", "b", "far"]);
    net.add("a", NetworkRole::Hub, &["x", "b"]);
    net.add("b", NetworkRole::Hub, &["x", "far"]);
    net.add("x", NetworkRole::Leaf, &[]);
    net.add("far", NetworkRole::Leaf, &[]);

    assert_eq!(configure(&master)["state"], "completed");
    let graph = master.show(false).expect("graph");
    // 길이가 같은 두 길(a, b)에서는 부모의 기기 ID가 작은 쪽이다.
    assert_eq!(node(&graph, "x")["depth"], 2);
    assert_eq!(node(&graph, "x")["parent"], "a");
    // 마스터가 직접 닿는 노드는 허브 아래로도 닿지만 짧은 길에 놓인다.
    assert_eq!(node(&graph, "far")["depth"], 1);
    assert_eq!(node(&graph, "far")["parent"], "m");
    assert_eq!(node(&graph, "b")["depth"], 1);
    // 발견한 연결선은 흐름이 아니어도 모두 남는다. a → b 아래로도 한 번 더 내려간다.
    for (from, to) in [("a", "x"), ("b", "x"), ("a", "b"), ("b", "far")] {
        assert_eq!(
            link(&graph, from, to)["result"],
            "reached",
            "{from} -> {to}"
        );
    }
}

#[test]
fn a_cycle_stops_at_the_node_the_request_already_passed() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["a"]);
    net.add("a", NetworkRole::Hub, &["b", "m"]);
    net.add("b", NetworkRole::Hub, &["a"]);

    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(ids(&graph), ["a", "b", "m"]);
    assert_eq!(link(&graph, "b", "a")["result"], "already_visited");
    // 마스터가 자기 자신으로 돌아오는 길도 같은 규칙으로 멈추고 다른 마스터로 치지 않는다.
    assert_eq!(link(&graph, "a", "m")["result"], "already_visited");
    assert_eq!(node(&graph, "m")["state"], "connected");
    assert_eq!(node(&graph, "b")["parent"], "a");
}

#[test]
fn another_master_fails_the_configure_and_excluding_it_makes_it_pass() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["o", "l"]);
    net.add("o", NetworkRole::Master, &["deep"]);
    net.add("l", NetworkRole::Leaf, &[]);
    net.add("deep", NetworkRole::Leaf, &[]);

    let ended = configure(&master);
    assert_eq!(ended["state"], "failed", "{ended}");
    assert_eq!(ended["reason"], "another master is in the configured range");
    // 흐름에 쓰는 그래프는 그대로다(구성한 적이 없어 마스터 혼자다). 실패한 지도에 거기까지의 길이 있다.
    assert_eq!(master.show(false).expect("graph")["config"], Value::Null);
    let map = master.show(true).expect("failed map");
    assert_eq!(link(&map, "m", "h")["result"], "reached");
    assert_eq!(link(&map, "h", "o")["result"], "other_master");
    assert_eq!(node(&map, "o")["state"], "other_master");
    assert_eq!(net.asked("deep"), 0);
    assert_eq!(net.asked("o"), 1);

    // 제외 목록은 마스터의 설정에만 있고 요청에 실려 허브까지 간다. 허브의 기록에 그 기기 ID가 있으므로
    // 허브는 접속하지 않는다.
    master.apply(&NetworkSettings {
        role: NetworkRole::Master,
        exclude: vec!["o".into()],
        ..Default::default()
    });
    let ended = configure(&master);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(link(&graph, "h", "o")["result"], "excluded");
    assert_eq!(node(&graph, "o")["state"], "excluded");
    assert_eq!(node(&graph, "l")["state"], "connected");
    assert_eq!(graph["config"]["exclude"], json!(["o"]));
    assert_eq!(net.asked("o"), 1);
}

#[test]
fn a_machine_excluded_without_a_record_is_not_asked_after_the_handshake() {
    let net = Net::new();
    let master = net.add_with(
        "m",
        NetworkRole::Master,
        &["h"],
        NetworkSettings {
            exclude: vec!["l".into()],
            ..Default::default()
        },
    );
    net.add("h", NetworkRole::Hub, &["l"]);
    net.add("l", NetworkRole::Hub, &["under"]);
    net.add("under", NetworkRole::Leaf, &[]);

    assert_eq!(configure(&master)["state"], "completed");
    let graph = master.show(false).expect("graph");
    assert_eq!(link(&graph, "h", "l")["result"], "excluded");
    assert_eq!(link(&graph, "h", "l")["to"], "l");
    assert_eq!(ids(&graph), ["h", "l", "m"]);
    assert_eq!((net.asked("l"), net.asked("under")), (0, 0));
}

#[test]
fn max_depth_cuts_the_machines_past_it_out_of_the_graph() {
    let net = Net::new();
    let depth = |max_depth| NetworkSettings {
        max_depth,
        ..Default::default()
    };
    let master = net.add_with("m", NetworkRole::Master, &["h"], depth(1));
    net.add("h", NetworkRole::Hub, &["h2"]);
    net.add("h2", NetworkRole::Hub, &["l"]);
    net.add("l", NetworkRole::Leaf, &[]);

    assert_eq!(configure(&master)["state"], "completed");
    let graph = master.show(false).expect("graph");
    // 상한 밖의 머신은 노드로도 연결선으로도 없다. 끝에 있는 노드가 허브라는 것은 보인다.
    assert_eq!(ids(&graph), ["h", "m"]);
    assert_eq!(graph["links"].as_array().map(Vec::len), Some(1));
    assert_eq!(node(&graph, "h")["role"], "hub");
    assert_eq!(graph["config"]["max_depth"], 1);
    assert_eq!(net.asked("h2"), 0);

    master.apply(&NetworkSettings {
        role: NetworkRole::Master,
        ..depth(2)
    });
    assert_eq!(configure(&master)["state"], "completed");
    let graph = master.show(false).expect("graph");
    assert_eq!(ids(&graph), ["h", "h2", "m"]);
    assert_eq!(node(&graph, "h2")["depth"], 2);
    assert_eq!(net.asked("l"), 0);

    master.apply(&NetworkSettings {
        role: NetworkRole::Master,
        ..depth(3)
    });
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(node(&master.show(false).expect("graph"), "l")["depth"], 3);
}

#[test]
fn a_leaf_that_misses_the_timeout_is_no_response_and_its_sibling_stays() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["fast", "slow"]);
    net.add("fast", NetworkRole::Leaf, &[]);
    let slow = net.add("slow", NetworkRole::Leaf, &[]);
    net.set("slow", Peer::Slow(slow, Duration::from_secs(20)));

    let ended = configure_with(&master, 1_000, DEFAULT_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    // 허브는 하위에 자기 시한보다 작은 값을 주므로 허브의 응답은 마스터의 시한 안에 온다. 넘기면 허브가
    // no_response가 되므로, 경과 시간을 재지 않고 허브가 connected이고 slow만 no_response인 것으로 판정한다.
    assert_eq!(node(&graph, "h")["state"], "connected");
    assert_eq!(node(&graph, "fast")["state"], "connected");
    assert_eq!(link(&graph, "h", "slow")["result"], "no_response");
    assert_eq!(node(&graph, "slow")["state"], "no_response");
    assert_eq!(graph["config"]["timeout_ms"], 1_000);
}

#[test]
fn a_hub_that_misses_the_masters_timeout_is_no_response_with_its_device_id() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h", "l"]);
    let hub = net.add("h", NetworkRole::Hub, &[]);
    net.set("h", Peer::Slow(hub, Duration::from_secs(20)));
    net.add("l", NetworkRole::Leaf, &[]);

    let ended = configure_with(&master, 1_000, DEFAULT_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    assert_eq!(link(&graph, "m", "h")["result"], "no_response");
    assert_eq!(link(&graph, "m", "h")["to"], "h");
    assert_eq!(node(&graph, "h")["state"], "no_response");
    assert_eq!(node(&graph, "l")["state"], "connected");
}

#[test]
fn a_peer_that_does_not_know_the_request_is_an_old_version() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["old"]);
    net.set("old", Peer::Old);

    assert_eq!(configure(&master)["state"], "completed");
    let graph = master.show(false).expect("graph");
    assert_eq!(link(&graph, "h", "old")["result"], "old_version");
    assert_eq!(node(&graph, "old")["state"], "old_version");
    assert_eq!(node(&graph, "old")["role"], Value::Null);
    assert_eq!(net.asked("old"), 1);
}

#[test]
fn a_machine_that_is_down_keeps_its_recorded_device_id_or_has_none() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["seen", "never"]);
    net.add("seen", NetworkRole::Leaf, &[]);
    net.set("never", Peer::Down);

    assert_eq!(configure(&master)["state"], "completed");
    net.set("seen", Peer::Down);
    assert_eq!(configure(&master)["state"], "completed");
    let graph = master.show(false).expect("graph");
    assert_eq!(link(&graph, "h", "seen")["result"], "unreachable");
    assert_eq!(node(&graph, "seen")["state"], "unreachable");
    let unknown = graph["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["device_id"].is_null())
        .expect("the unidentified node");
    assert_eq!(unknown["state"], "unreachable_unidentified");
    assert_eq!(
        unknown["names"],
        json!([{"hub": "h", "machine": "to-never"}])
    );
}

fn heavy(labels: usize) -> NetworkSettings {
    NetworkSettings {
        labels: (0..labels).map(|n| format!("{n:064}")).collect(),
        ..Default::default()
    }
}

#[test]
fn answers_that_together_pass_the_limit_fail_the_configure_and_keep_the_graph() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["a", "b", "c"]);
    for id in ["a", "b", "c"] {
        // 라벨 400개는 약 27 KiB다. 하나는 64 KiB에 들고 셋은 넘는다.
        net.add_with(id, NetworkRole::Leaf, &[], heavy(400));
    }
    assert_eq!(configure(&master)["state"], "completed");

    let ended = configure_with(&master, 10_000, MIN_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "failed", "{ended}");
    assert_eq!(
        ended["reason"],
        "a configure answer exceeded the size limit"
    );
    let map = master.show(true).expect("failed map");
    assert_eq!(link(&map, "m", "h")["result"], "too_large");
    assert_eq!(node(&map, "h")["state"], "too_large");
    assert_eq!(map["config"]["max_response_bytes"], MIN_MAX_RESPONSE_BYTES);
    // 허브의 연결선 셋은 모두 실리고, 아래 응답은 드는 만큼만 실렸다.
    let with_labels = ["a", "b", "c"]
        .iter()
        .filter(|id| {
            node(&map, id)["labels"]
                .as_array()
                .is_some_and(|l| !l.is_empty())
        })
        .count();
    assert!((1..3).contains(&with_labels), "{with_labels}");
    // 흐름에 쓰는 그래프는 앞에 성공한 것 그대로다.
    let graph = master.show(false).expect("graph");
    assert_eq!(
        graph["config"]["max_response_bytes"],
        DEFAULT_MAX_RESPONSE_BYTES
    );
    assert_eq!(node(&graph, "c")["state"], "connected");
}

#[test]
fn links_alone_that_pass_the_limit_fail_the_configure() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    // 꺼진 머신 1000개의 연결선만으로 64 KiB를 넘는다.
    let down: Vec<String> = (0..1000).map(|n| format!("down-{n:04}")).collect();
    let list: Vec<&str> = down.iter().map(String::as_str).collect();
    net.add("h", NetworkRole::Hub, &list);

    let ended = configure_with(&master, 10_000, MIN_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "failed", "{ended}");
    let map = master.show(true).expect("failed map");
    assert_eq!(link(&map, "m", "h")["result"], "too_large");
    let kept = map["links"].as_array().expect("links").len();
    assert!((2..1001).contains(&kept), "{kept}");
}

#[test]
fn the_failure_mark_of_a_hub_below_a_hub_reaches_the_master() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h1", "l"]);
    // 위 허브의 라벨이 커서, 아래 허브의 실패 응답을 실으면 위 허브의 응답도 제한을 넘는다.
    net.add_with("h1", NetworkRole::Hub, &["h2"], heavy(400));
    net.add("h2", NetworkRole::Hub, &["a", "b", "c"]);
    for id in ["a", "b", "c"] {
        net.add_with(id, NetworkRole::Leaf, &[], heavy(400));
    }
    net.add("l", NetworkRole::Leaf, &[]);

    let ended = configure_with(&master, 10_000, MIN_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "failed", "{ended}");
    let map = master.show(true).expect("failed map");
    assert_eq!(link(&map, "h1", "h2")["result"], "too_large");
    // 위 허브도 같은 순서로 실패 응답을 만든다: 자기 노드 정보와 연결선은 남는다.
    assert_eq!(link(&map, "m", "h1")["result"], "too_large");
    assert_eq!(
        node(&map, "h1")["labels"].as_array().map(Vec::len),
        Some(400)
    );
    assert_eq!(link(&map, "m", "l")["result"], "reached");
}

#[test]
fn a_size_limit_outside_the_range_is_refused_by_the_master_and_by_the_receiver() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["l"]);
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    for bytes in [
        0,
        MIN_MAX_RESPONSE_BYTES - 1,
        DEFAULT_MAX_RESPONSE_BYTES + 1,
    ] {
        assert_eq!(
            master
                .start_configure(10_000, bytes, None)
                .expect_err("refused")
                .reason,
            "bad_max_response",
            "{bytes}"
        );
        let error = leaf
            .answer_configure(
                "m",
                json!({"config_id": "c", "master": "m", "path": ["m"], "depth": 0,
                       "remaining_ms": 1000, "max_response_bytes": bytes}),
            )
            .expect_err("refused");
        assert_eq!(error["code"], -32602, "{bytes}: {error}");
    }
    assert_eq!(net.asked("l"), 0);
}

#[test]
fn a_hub_keeps_its_own_record_of_the_device_ids_it_saw() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    net.add("l", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");
    let read = |node: &NetworkNodes| -> Value {
        let path = node.dir().expect("dir").join_local("peers.json");
        serde_json::from_slice(&std::fs::read(path).expect("peers")).expect("json")
    };
    assert!(read(&master).to_string().contains("\"h\""));
    assert!(read(&hub).to_string().contains("\"l\""));
    assert!(!read(&master).to_string().contains("\"l\""));
    // 허브는 그래프를 갖지 않는다.
    assert_eq!(
        net.node("h").show(false).expect_err("refused").reason,
        "not_master"
    );
}

#[test]
fn a_machine_whose_connection_is_not_made_in_time_is_unreachable_not_no_response() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    net.add("h", NetworkRole::Hub, &["gone", "quiet"]);
    // 접속이 시한보다 오래 걸리는 머신과, 접속은 되지만 답이 시한보다 늦는 머신.
    net.set("gone", Peer::SlowToFail(Duration::from_secs(20)));
    let quiet = net.add("quiet", NetworkRole::Leaf, &[]);
    net.set("quiet", Peer::Slow(quiet, Duration::from_secs(20)));

    let ended = configure_with(&master, 1_000, DEFAULT_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "completed", "{ended}");
    let graph = master.show(false).expect("graph");
    let gone = link(&graph, "h", "gone");
    assert_eq!(gone["result"], "unreachable");
    assert_eq!(gone["detail"], "no connection within the configure timeout");
    assert_eq!(gone["to"], Value::Null);
    let quiet = link(&graph, "h", "quiet");
    assert_eq!(quiet["result"], "no_response");
    assert_eq!(quiet["to"], "quiet");
    assert_eq!(node(&graph, "quiet")["state"], "no_response");
    assert_eq!(net.asked("gone"), 0);
}

#[test]
fn a_role_change_during_a_configure_does_not_reach_the_stored_graph() {
    let net = Net::new();
    let master = net.add_with(
        "m",
        NetworkRole::Master,
        &["l"],
        NetworkSettings {
            labels: vec!["at.start".into()],
            ..Default::default()
        },
    );
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    net.set("l", Peer::Slow(leaf, Duration::from_millis(300)));

    master
        .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, None)
        .expect("started");
    // 구성이 도는 동안 역할과 라벨을 바꾼다.
    master.apply(&NetworkSettings {
        role: NetworkRole::Leaf,
        labels: vec!["changed".into()],
        ..Default::default()
    });
    let until = Instant::now() + Duration::from_secs(30);
    let ended = loop {
        let status = master.configure_status(None).expect("status");
        if status["state"] != "running" {
            break status;
        }
        assert!(Instant::now() < until, "the configure did not end");
        tasty_utils::time::sleep(Duration::from_millis(5));
    };
    assert_eq!(ended["state"], "completed", "{ended}");
    // 지금은 마스터가 아니라 `show`가 거절하므로 저장된 파일을 읽는다.
    let path = master.dir().expect("dir").join_local("graph.json");
    let graph =
        serde_json::to_value(crate::store::load_graph(&path).expect("graph")).expect("json");
    let root = node(&graph, "m");
    assert_eq!(root["role"], "master");
    assert_eq!(root["labels"], json!(["at.start"]));
    assert_eq!(root["depth"], 0);
    assert_eq!(node(&graph, "l")["parent"], "m");
}

#[path = "sim_membership_tests.rs"]
mod membership;

#[path = "sim_poll_tests.rs"]
mod poll;

#[path = "sim_reach_tests.rs"]
mod reach;
#[path = "sim_rejoin_tests.rs"]
mod rejoin;

#[path = "sim_carried_tests.rs"]
mod carried;

#[path = "sim_main_thread_tests.rs"]
mod main_thread;

#[path = "sim_leave_tests.rs"]
mod leave;

#[path = "sim_release_tests.rs"]
mod release;

#[path = "sim_device_tests.rs"]
mod device;

#[path = "sim_stored_tests.rs"]
mod stored;

#[path = "sim_profile_tests.rs"]
mod profile;

#[path = "sim_placement_tests.rs"]
mod placement;

#[path = "sim_lanes_tests.rs"]
mod lanes;

#[path = "sim_handover_tests.rs"]
mod handover;

#[path = "sim_results_tests.rs"]
mod results;

#[test]
fn a_connection_that_opens_after_the_timeout_gets_no_configure_request() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    net.add("l", NetworkRole::Leaf, &[]);
    net.set("h", Peer::SlowToOpen(hub, Duration::from_millis(1_500)));

    let ended = configure_with(&master, 1_000, DEFAULT_MAX_RESPONSE_BYTES);
    assert_eq!(ended["state"], "completed", "{ended}");
    // 접속이 끝난 뒤까지 기다린다. 늦게 열린 채널로는 요청이 나가지 않는다.
    tasty_utils::time::sleep(Duration::from_millis(900));
    assert_eq!((net.asked("h"), net.asked("l")), (0, 0));
    let graph = master.show(false).expect("graph");
    assert_eq!(link(&graph, "m", "h")["result"], "unreachable", "{graph}");
}

#[test]
fn a_hub_that_gets_a_request_with_no_time_left_answers_for_itself_only() {
    let net = Net::new();
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    net.add("l", NetworkRole::Leaf, &[]);
    let answer = hub
        .answer_configure(
            "m",
            json!({"config_id": "c", "master": "m", "path": ["m"], "depth": 3,
                   "remaining_ms": 0, "max_response_bytes": DEFAULT_MAX_RESPONSE_BYTES}),
        )
        .expect("answered");
    assert_eq!(answer["node"]["device_id"], "h", "{answer}");
    // 연결선이 없는 답은 `links`를 싣지 않는다.
    assert!(answer.get("links").is_none(), "{answer}");
    assert_eq!(net.asked("l"), 0);
}

#[path = "sim_submit_tests.rs"]
mod submit;

#[path = "sim_replies_tests.rs"]
mod replies;

#[path = "sim_verdicts_tests.rs"]
mod verdicts;

#[path = "sim_stops_tests.rs"]
mod stops;

#[path = "sim_left_results_tests.rs"]
mod left_results;

#[path = "sim_handed_tests.rs"]
mod handed;

#[path = "sim_budget_tests.rs"]
mod budget;
