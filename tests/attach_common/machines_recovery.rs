//! 다른 머신에 맡긴 task 의 이어받기와 중복 방지. 취소는 `machines_withdraw` 가 본다.
//!
//! 맡은 머신에서 도는 스크립트는 시작할 때 `runs` 에 한 줄을 적고, `go` 가 생길 때까지 `beat` 에 계속
//! 적는다. `runs` 의 줄 수가 실제로 실행된 횟수이고, `beat` 가 늘지 않으면 실행이 멈춘 것이다.

// 이유: 거는 쪽이 먼저 닫은 접속의 쓰기 실패를 무시하는 곳이 제품 코드의 오류 처리 목록에 섞이지 않게 한다.
#![allow(clippy::let_underscore_must_use)]

use super::*;
use common::spawn_diag::{self, ChildReaper, StderrCapture};
use common::{SharedHome, TastyInstance};
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tasty_ipc::connection_record::{ConnectionRecord, read_record, record_path_for};
use tasty_utils::local_path::LocalPathExt as _;

pub(crate) const SUBMIT: &str = "agent.workflow_submit";
pub(crate) const VIEW: &str = "agent.workflow_get";
const WAIT: Duration = Duration::from_secs(60);

pub(crate) fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + WAIT,
            Duration::from_millis(100),
            |_| holds()
        ),
        "not within {WAIT:?}: {what}"
    );
}

/// 같은 홈으로 다시 시작할 수 있는 호스트. GUI 빌드는 workspace 를 복원한다. headless 빌드는 복원하지
/// 않아, 다시 시작하면 그 workspace 의 실행을 조회하거나 다룰 수 없다.
pub(crate) struct Host {
    home: SharedHome,
    running: Option<(ChildReaper, StderrCapture)>,
    port: u16,
}

impl Host {
    pub(crate) fn start() -> Self {
        let home = SharedHome::new();
        let config = home.tasty_home().join_local("config.toml");
        let text = std::fs::read_to_string(&config).expect("config");
        std::fs::write(
            &config,
            text.replace("restore_layout = false", "restore_layout = true"),
        )
        .expect("config");
        let mut host = Self {
            home,
            running: None,
            port: 0,
        };
        host.boot();
        host
    }

    fn boot(&mut self) {
        let port_file = self.home.tasty_home().join_local("tasty.port");
        if port_file.exists() {
            std::fs::remove_file(&port_file).expect("old port file");
        }
        let child = spawn_diag::spawn_child(self.home.host_command()).expect("host");
        let mut child = ChildReaper::new(child);
        let stderr = StderrCapture::start(child.child().stderr.take(), 80);
        self.running = Some((child, stderr));
        let mut port = None;
        eventually("the host answers", || {
            port = self.home.published_port();
            port.is_some_and(|port| {
                common::exchange(port, "workspace.list", &json!({}), WAIT).is_ok()
            })
        });
        self.port = port.expect("port");
    }

    /// 정리할 틈을 주지 않고 끝낸다. 같은 홈으로 [`Self::boot`] 할 수 있다.
    pub(crate) fn crash(&mut self) {
        if let Some((child, mut stderr)) = self.running.take() {
            drop(child);
            stderr.join();
        }
    }

    pub(crate) fn call(&self, method: &str, params: Value) -> Value {
        let answer = common::exchange(self.port, method, &params, WAIT).expect(method);
        assert!(answer["error"].is_null(), "{method}: {answer}");
        answer["result"].clone()
    }

    fn record(&self) -> ConnectionRecord {
        read_record(&record_path_for(
            &self.home.tasty_home().join_local("tasty.port"),
        ))
        .expect("host record")
    }

    /// 사용자 홈. 데이터 홈(`.tasty`)의 부모다.
    fn user_home(&self) -> PathBuf {
        self.home.tasty_home().parent().expect("root").to_path_buf()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.crash();
    }
}

/// 중계가 한 메서드의 다음 요청 하나에 하는 일.
pub(crate) enum Meddle {
    /// 전달하지 않고 이 오류로 답한다.
    Refuse(Value),
    /// 전달하고, 온 답 대신 이 오류로 답한다.
    Replace(Value),
    /// 전달하지 않고 이 결과로 답한다.
    #[cfg(feature = "gui")]
    Answer(Value),
    /// 그대로 전달한다. 뒤의 요청에 할 일을 정할 때 앞의 요청을 건너뛰게 한다.
    #[cfg(feature = "gui")]
    Pass,
    /// 전달하고 답을 버린다.
    Lose,
    /// [`Self::Lose`] 뒤로 접속도 끊는다.
    LoseAndCut,
    /// 전달하지 않고 쥔 채 답 없이 접속을 끝낸다. 나중에 [`Relay::deliver`] 로 전달한다.
    Hold,
    /// 전달하지 않고, 거는 쪽이 접속을 닫을 때까지 답을 기다리게 한다.
    #[cfg(feature = "gui")]
    Stall,
}

#[derive(Default)]
struct Plans {
    /// 메서드마다 앞에서부터 하나씩 쓴다.
    next: Vec<(String, Meddle)>,
    /// 꺼냈지만 아직 효과를 내지 않은 일의 수.
    underway: usize,
}

#[derive(Default)]
struct RelayState {
    target: AtomicU16,
    plans: Mutex<Plans>,
    /// 지나간 요청의 메서드.
    seen: Mutex<Vec<String>>,
    held: Mutex<Option<String>>,
    cut: AtomicBool,
    /// 끊긴 동안 거절한 접속의 수.
    refused: AtomicUsize,
}

/// 맡기는 머신과 맡은 머신 사이의 중계. 요청을 붙잡거나 답을 바꾸거나 접속을 끊을 수 있다.
pub(crate) struct Relay {
    pub(crate) port: u16,
    state: Arc<RelayState>,
}

impl Relay {
    pub(crate) fn to(target: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("relay");
        let port = listener.local_addr().expect("addr").port();
        let state = Arc::new(RelayState::default());
        state.target.store(target, Ordering::SeqCst);
        let shared = state.clone();
        std::thread::spawn(move || {
            for client in listener.incoming().map_while(Result::ok) {
                let state = shared.clone();
                std::thread::spawn(move || state.serve(&client));
            }
        });
        Self { port, state }
    }

    /// 이 메서드의 다음 요청 하나에 할 일을 더한다.
    pub(crate) fn plan(&self, method: &str, meddle: Meddle) {
        let mut plans = self.state.plans.lock().expect("plans");
        plans.next.push((method.to_string(), meddle));
    }

    /// 예정한 일이 모두 효과까지 끝났는가. 참이면 그 뒤에 중계가 예정한 일로 접속을 끊거나 답을 버리지 않는다.
    pub(crate) fn spent(&self) -> bool {
        let plans = self.state.plans.lock().expect("plans");
        plans.next.is_empty() && plans.underway == 0
    }

    pub(crate) fn seen(&self, method: &str) -> usize {
        let seen = self.state.seen.lock().expect("seen");
        seen.iter().filter(|m| *m == method).count()
    }

    /// 쥐고 있던 요청을 이제 전달하고 그 답을 돌려준다.
    pub(crate) fn deliver(&self) -> Value {
        let request = self.state.held.lock().expect("held").take().expect("held");
        let answer = forward(&request, self.state.target.load(Ordering::SeqCst)).expect("answer");
        serde_json::from_str(&answer).expect("json")
    }

    pub(crate) fn set_cut(&self, cut: bool) {
        self.state.cut.store(cut, Ordering::SeqCst);
    }

    pub(crate) fn refused(&self) -> usize {
        self.state.refused.load(Ordering::SeqCst)
    }
}

impl RelayState {
    fn serve(&self, client: &TcpStream) {
        if self.cut.load(Ordering::SeqCst) {
            self.refused.fetch_add(1, Ordering::SeqCst);
            return;
        }
        let mut request = String::new();
        if BufReader::new(client).read_line(&mut request).is_err() {
            return;
        }
        let Some(method) = serde_json::from_str::<Value>(&request)
            .ok()
            .and_then(|v| v["method"].as_str().map(str::to_string))
        else {
            return;
        };
        let planned = {
            let mut plans = self.plans.lock().expect("plans");
            let at = plans.next.iter().position(|(name, _)| *name == method);
            plans.underway += usize::from(at.is_some());
            at.map(|at| plans.next.remove(at).1)
        };
        let underway = planned.is_some();
        let (mut cuts, mut holds) = (false, false);
        self.seen.lock().expect("seen").push(method);
        let target = self.target.load(Ordering::SeqCst);
        let error = |error: Value| format!("{}\n", json!({"jsonrpc":"2.0","id":1,"error":error}));
        let answer = match planned {
            None => forward(&request, target),
            #[cfg(feature = "gui")]
            Some(Meddle::Pass) => forward(&request, target),
            Some(Meddle::Refuse(with)) => Some(error(with)),
            #[cfg(feature = "gui")]
            Some(Meddle::Answer(result)) => Some(format!(
                "{}\n",
                json!({"jsonrpc":"2.0","id":1,"result":result})
            )),
            Some(Meddle::Replace(with)) => forward(&request, target).map(|_| error(with)),
            Some(Meddle::Lose) => forward(&request, target).and(None),
            Some(Meddle::LoseAndCut) => {
                cuts = true;
                forward(&request, target).and(None)
            }
            Some(Meddle::Hold) => {
                holds = true;
                None
            }
            #[cfg(feature = "gui")]
            Some(Meddle::Stall) => {
                // 답하지 않는 것이 효과라 기다리기 시작할 때 끝난 것으로 센다.
                self.plans.lock().expect("plans").underway -= 1;
                let mut rest = String::new();
                // 이유: 거는 쪽이 닫으면 끝난다. 끊긴 방식은 시험과 관계없다.
                let _ = BufReader::new(client).read_line(&mut rest);
                return;
            }
        };
        // 효과를 내고 세는 동안 잠근다. 거는 쪽이 그 효과를 본 뒤에 부른 `spent` 는 센 뒤의 값을 읽는다.
        let mut plans = self.plans.lock().expect("plans");
        if cuts {
            self.cut.store(true, Ordering::SeqCst);
        }
        if holds {
            *self.held.lock().expect("held") = Some(request);
        }
        let mut client = client;
        if let Some(answer) = answer {
            // 거는 쪽이 먼저 닫았으면 전할 곳이 없다.
            let _ = client.write_all(answer.as_bytes());
        }
        // 이유: 이미 닫힌 접속이면 할 일이 없다.
        let _ = client.shutdown(Shutdown::Both);
        plans.underway -= usize::from(underway);
    }
}

/// 요청 한 줄을 전달하고 응답 한 줄을 받는다.
fn forward(request: &str, target: u16) -> Option<String> {
    let mut server = TcpStream::connect(("127.0.0.1", target)).ok()?;
    server.write_all(request.as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(&server).read_line(&mut answer).ok()?;
    (!answer.is_empty()).then_some(answer)
}

/// 맡기는 머신이 `port` 로 걸 때 쓸 레코드를 `slot`(알려진 데이터 홈 이름)에 게시한다.
fn publish(user_home: &Path, slot: &str, mut record: ConnectionRecord, port: u16) {
    record.port = port;
    let _published = record
        .publish(&record_path_for(
            &user_home.join_local(slot).join_local("tasty.port"),
        ))
        .expect("record");
}

/// 맡기는 머신의 프로필과 머신 목록을 쓴다.
fn enroll(tasty_home: &Path, machines: &[(&str, u16)]) {
    let mut profiles = "version = 1\n".to_string();
    let mut list = tasty_machines::Machines::default();
    for (name, port) in machines {
        profiles.push_str(&format!(
            "\n[[profile]]\nname = \"{name}\"\nkind = \"tasty-attach\"\n\n[profile.fields]\n\
             host = \"127.0.0.1:{port}\"\nport_mode = \"auto\"\nremote_tasty = \"tasty\"\n"
        ));
        let machine = tasty_machines::Machine {
            profile: (*name).to_string(),
            this_machine: false,
            labels: Vec::new(),
        };
        list.add(name, machine).expect("machine");
    }
    std::fs::write(tasty_home.join_local("remote-profiles.toml"), profiles).expect("profiles");
    list.save_to(&tasty_home.join_local("machines.json"))
        .expect("machines");
}

pub(crate) fn node_record(node: &TastyInstance) -> ConnectionRecord {
    read_record(&node.connection_record_path()).expect("node record")
}

/// 맡긴 task 가 맡긴 머신에서 쥐는 semaphore.
const PERMIT: &str = "placed-one";

/// 맡긴 스크립트가 쓰는 폴더.
pub(crate) struct Work(pub(crate) tempfile::TempDir);

impl Work {
    pub(crate) fn new() -> Self {
        Self(tempfile::tempdir().expect("work"))
    }

    pub(crate) fn definition(&self, ws: u64) -> Value {
        let dir = self.0.path().to_str().expect("utf-8");
        // 시험이 중간에 끝나도 스크립트가 남지 않도록 반복에 상한(약 4분)을 둔다.
        let script = "echo run >> \"$0/runs\"; for i in $(seq 1 2400); do \
                      [ -e \"$0/go\" ] && exit 0; echo beat >> \"$0/beat\"; sleep 0.1; done; exit 1";
        json!({
            "contract_version":2,
            "jobs":[{"id":"main",
                "graph":{"tasks":[{
                    "id":"build","placement":"network",
                    "metadata":{"resources":{"cpu":"1"},
                        "semaphore":{"name":PERMIT}},
                    "on_failure":{"kind":"fallback","task":"instead"},
                    "command":{"workspace_id":ws,"kind":"run",
                        "command":["sh","-c",script,dir]}},
                    {"id":"instead",
                    "command":{"workspace_id":ws,"kind":"run",
                        "command":["sh","-c","echo fallback >> \"$0/fallback\"",dir]}}]},
                "result":{"out":{"from_task":"build"}}}]})
    }

    /// 실패했을 때만 도는 대체 task 가 돌았는가.
    pub(crate) fn fell_back(&self) -> bool {
        self.0.path().join_local("fallback").exists()
    }

    pub(crate) fn runs(&self) -> usize {
        std::fs::read_to_string(self.0.path().join_local("runs"))
            .map_or(0, |text| text.lines().count())
    }

    pub(crate) fn beat(&self) -> u64 {
        std::fs::metadata(self.0.path().join_local("beat")).map_or(0, |m| m.len())
    }

    pub(crate) fn started(&self) {
        eventually("the script runs", || self.runs() > 0 && self.beat() > 0);
    }

    /// 스크립트가 지금도 적고 있는지 본다.
    #[cfg(feature = "gui")]
    fn stays_running(&self) {
        let before = self.beat();
        eventually("the script keeps running", || self.beat() > before);
    }

    pub(crate) fn release(&self) {
        std::fs::write(self.0.path().join_local("go"), "").expect("go");
    }

    /// 스크립트가 멈출 때까지 기다린다. 0.1초마다 적으므로 1초 동안 늘지 않으면 멈춘 것이다.
    pub(crate) fn stopped(&self) {
        assert!(self.beat() > 0, "the script never ran");
        eventually("the script stops", || {
            let before = self.beat();
            tasty_utils::time::sleep(Duration::from_secs(1));
            self.beat() == before
        });
    }
}

pub(crate) type Call<'a> = &'a dyn Fn(&str, Value) -> Value;

pub(crate) fn start_runner(call: Call<'_>, ws: u64) {
    call(
        "agent.task_run",
        json!({"workspace_id":ws,"action":"start"}),
    );
}

/// 실행을 제출하고 workflow id 와 저장된 task id 를 돌려준다.
pub(crate) fn submit(call: Call<'_>, ws: u64, work: &Work) -> (String, String) {
    submit_definition(call, ws, &work.definition(ws))
}

pub(crate) fn submit_definition(call: Call<'_>, ws: u64, definition: &Value) -> (String, String) {
    call(
        "agent.semaphore_create",
        json!({"workspace_id":ws,"name":PERMIT,"permits":1}),
    );
    start_runner(call, ws);
    let submitted = call(SUBMIT, json!({"workspace_id":ws,"workflow":definition}));
    let run = submitted["run_id"].as_str().expect("run id");
    (format!("w:{run}"), format!("{run}.build"))
}

fn job_when_finished(call: Call<'_>, ws: u64, workflow: &str) -> Value {
    let mut last = Value::Null;
    let finished = tasty_utils::test_wait::holds_by_every(
        Instant::now() + WAIT,
        Duration::from_millis(100),
        |_| {
            last = call(
                "agent.workflow_get",
                json!({"workspace_id":ws,"id":workflow,"format":"json"}),
            );
            last["run"]["state"] == "finished"
        },
    );
    assert!(finished, "the run did not finish within {WAIT:?}: {last}");
    last["run"]["jobs"][0].clone()
}

/// 맡긴 실행의 자리가 기록될 때까지 기다린다.
pub(crate) fn recorded_as_running(call: Call<'_>, ws: u64, task: &str) {
    eventually("the placement is recorded", || {
        let task = call("agent.task_get", json!({"workspace_id":ws,"id":task}));
        task["accepted"]["response"]["state"] == "running"
    });
}

/// 맡기는 머신에서 task 의 semaphore 를 쥔 회차의 수.
pub(crate) fn permits_held(call: Call<'_>, ws: u64) -> usize {
    let list = call("agent.semaphore_list", json!({"workspace_id":ws}));
    let rows = list["semaphores"].as_array().expect("semaphores");
    rows.iter()
        .filter(|row| row["name"] == PERMIT)
        .map(|row| row["holders"].as_array().map_or(0, Vec::len))
        .sum()
}

pub(crate) fn task_state(call: Call<'_>, ws: u64, task: &str) -> Value {
    let task = call("agent.task_get", json!({"workspace_id":ws,"id":task}));
    task["state"]["kind"].clone()
}

/// 맡은 머신이 접수한 실행의 수.
pub(crate) fn accepted_runs(call: Call<'_>) -> Value {
    call("agent.workflow_list", json!({}))["total"].clone()
}

/// 재시작하는 맡기는 머신. 중계를 거쳐 닿는 머신 하나를 등록한다.
pub(crate) fn restartable_central(node: &TastyInstance, relay: &Relay) -> (Host, u64) {
    let central = Host::start();
    let record = node_record(node);
    publish(&central.user_home(), ".tasty-debug", record, relay.port);
    enroll(&central.home.tasty_home(), &[("node-a", relay.port)]);
    let ws = central.call("workspace.create", json!({"name":"workflow"}))["id"]
        .as_u64()
        .expect("workspace id");
    (central, ws)
}

/// 맡기는 머신. 중계를 거쳐 닿는 머신 하나를 등록한다.
pub(crate) fn central_behind(relay: &Relay, record: ConnectionRecord) -> (TastyInstance, u64) {
    let central = TastyInstance::spawn();
    publish(central.user_home(), ".tasty-debug", record, relay.port);
    enroll(&central.tasty_home(), &[("node-a", relay.port)]);
    let ws = central.create_workspace("workflow").id;
    (central, ws)
}

#[cfg(feature = "gui")]
pub(crate) fn restart(central: &mut Host, ws: u64) {
    central.crash();
    central.boot();
    eventually("the workspace is restored", || {
        central
            .call("workspace.list", json!({}))
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == ws))
    });
}

/// 맡긴 쪽이 꺼졌다 다시 떠도 맡긴 실행을 이어 기다리고, 그 결과를 받는다.
#[cfg(feature = "gui")]
#[test]
fn a_restarted_host_resumes_the_run_it_placed() {
    let node = TastyInstance::spawn();
    let (mut central, ws) = restartable_central(&node, &Relay::to(node.port()));
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);

    restart(&mut central, ws);
    assert_eq!(task_state(&|m, p| central.call(m, p), ws, &task), "running");
    assert_eq!(permits_held(&|m, p| central.call(m, p), ws), 1);
    start_runner(&|m, p| central.call(m, p), ws);
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!work.fell_back());
    assert_eq!(work.runs(), 1);
    assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 1);
}

/// 제출은 닿았는데 응답을 잃으면, 받았을 수 있는 그 머신에서 실행을 찾는다. 다른 머신이 비어 있어도
/// 거기에 또 맡기지 않는다.
#[test]
fn a_lost_answer_does_not_run_the_task_on_a_second_machine() {
    let (first, second) = (TastyInstance::spawn(), TastyInstance::spawn());
    // 한도가 없는 쪽이 남는 비율이 커서 먼저 고른다.
    second.call("agent.budget_set", json!({"cpu":"2"}));
    let relay = Relay::to(first.port());
    relay.plan(SUBMIT, Meddle::Lose);
    let (central, ws) = central_behind(&relay, node_record(&first));
    let record = node_record(&second);
    publish(central.user_home(), ".tasty", record, second.port());
    enroll(
        &central.tasty_home(),
        &[("node-a", relay.port), ("node-b", second.port())],
    );
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!work.fell_back());
    assert!(relay.spent(), "no answer was lost");
    assert_eq!(work.runs(), 1);
    assert_eq!(accepted_runs(&|m, p| first.call(m, p)), 1);
    assert_eq!(accepted_runs(&|m, p| second.call(m, p)), 0);
}

/// 응답을 잃은 뒤 맡은 머신이 다시 시작해도 같은 task 를 또 실행하지 않는다.
#[test]
fn a_lost_answer_does_not_run_the_task_again_after_the_machine_restarts() {
    let mut node = Host::start();
    let relay = Relay::to(node.port);
    relay.plan(SUBMIT, Meddle::LoseAndCut);
    let (central, ws) = central_behind(&relay, node.record());
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    eventually("the answer is lost and the link is cut", || relay.spent());

    // 스크립트는 호스트와 따로 계속 돈다. 이어받기를 확인하기 전에 끝내면, 맡긴 쪽이 `running` 을 적기 전에
    // task 가 끝날 수 있다.
    node.crash();
    node.boot();
    relay.state.target.store(node.port, Ordering::SeqCst);
    publish(
        central.user_home(),
        ".tasty-debug",
        node.record(),
        relay.port,
    );
    relay.set_cut(false);

    if cfg!(feature = "gui") {
        // 접수한 실행을 찾아 이어 기다린다.
        recorded_as_running(&|m, p| central.call(m, p), ws, &task);
        assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 1);
    } else {
        // 맡은 머신에서 그 실행을 조회할 수 없다. 실행했을 수 있으므로 실패가 아니라 결과 불명이고,
        // 실패했을 때의 대체 task 를 시작하지 않는다.
        eventually("the outcome is unknown", || {
            task_state(&|m, p| central.call(m, p), ws, &task) == "unknown"
        });
        assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 0);
        eventually("the permit is returned", || {
            permits_held(&|m, p| central.call(m, p), ws) == 0
        });
    }
    assert_eq!(work.runs(), 1);
    assert!(!work.fell_back());
    work.release();
}

/// 지금부터 만든 task 가 끝날 때까지 기다린다. 그 앞의 조회에서 러너가 저장한 것은 그때 남아 있다.
#[cfg(feature = "gui")]
fn runner_completes_a_round(call: Call<'_>, ws: u64) {
    let task = call(
        "agent.task_create",
        json!({"workspace_id":ws,"name":"round",
            "command":{"kind":"run","workspace_id":ws,"command":["true"]}}),
    );
    let id = task["id"].as_str().expect("task id").to_string();
    eventually("a later task succeeds", || {
        task_state(call, ws, &id) == "succeeded"
    });
}

/// 다시 시작한 직후 또 꺼져도 처음에 맡긴 실행을 이어받는다. 그 사이 더 여유 있는 머신이 생겨도 또
/// 맡기지 않는다.
#[cfg(feature = "gui")]
#[test]
fn a_second_restart_after_the_first_poll_resumes_the_same_run() {
    let node = TastyInstance::spawn();
    node.call("agent.budget_set", json!({"cpu":"2"}));
    let relay = Relay::to(node.port());
    let (mut central, ws) = restartable_central(&node, &relay);
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);

    // 한도가 없는 이 머신이 이제 먼저 고를 후보다. 맡긴 곳을 잊으면 여기서 또 실행한다.
    let machines = central.home.tasty_home().join_local("machines.json");
    let mut list = tasty_machines::Machines::load_from(&machines).expect("machines");
    let here = tasty_machines::Machine {
        profile: String::new(),
        this_machine: true,
        labels: Vec::new(),
    };
    list.add("here", here).expect("machine");
    list.save_to(&machines).expect("machines");
    for last in [false, true] {
        restart(&mut central, ws);
        if !last {
            // 첫 조회의 답이 오기 전에 또 꺼진다. 그때까지 저장된 것은 복원한 자리의 첫 상태다.
            relay.plan(VIEW, Meddle::Stall);
        }
        let looked = relay.seen(VIEW);
        start_runner(&|m, p| central.call(m, p), ws);
        eventually("the restored run is watched again", || {
            relay.seen(VIEW) > looked
        });
        runner_completes_a_round(&|m, p| central.call(m, p), ws);
    }
    assert!(relay.spent(), "the first look was answered");
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!work.fell_back());
    assert_eq!(work.runs(), 1);
    assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 1);
}

/// 맡은 머신이 자리가 없다고 답한 뒤 맡긴 쪽이 다시 시작했다. 자리가 나면 다음 제출이 바로 접수된다. 앞의
/// 키로 다시 내면 자리가 났어도 맡은 머신이 보관한 거절이 돌아온다.
#[cfg(feature = "gui")]
#[test]
fn a_restart_after_a_busy_answer_submits_under_a_new_key() {
    let node = TastyInstance::spawn();
    node.call("agent.budget_set", json!({"cpu":"1"}));
    let taken = node.call(
        "agent.budget_reserve",
        json!({"cpu":"1","holder":"elsewhere","ttl_ms":600_000}),
    );
    let relay = Relay::to(node.port());
    // 맡긴 쪽이 여유가 있다고 본 뒤 자리가 찬 것과 같다.
    relay.plan(
        "agent.budget_list",
        Meddle::Answer(json!({"limits":{},"used":{}})),
    );
    let (mut central, ws) = restartable_central(&node, &relay);
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    eventually("the machine answers busy", || {
        let task = central.call("agent.task_get", json!({"workspace_id":ws,"id":task}));
        relay.seen(SUBMIT) == 1 && task["accepted"]["response"]["state"] == "waiting"
    });

    restart(&mut central, ws);
    node.call("agent.budget_release", json!({"id":taken["id"]}));
    start_runner(&|m, p| central.call(m, p), ws);
    work.started();
    assert_eq!(relay.seen(SUBMIT), 2, "the kept refusal was answered again");
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(work.runs(), 1);
}

/// 접수가 확인된 실행을 기다리는 동안 맡은 머신이 다시 시작해도 그 실행의 끝을 안다. 다시 시작한 머신의
/// runner 는 저절로 켜지지 않고, 그 머신은 앞 호스트가 띄운 프로세스의 종료 코드를 받을 수 없어 결과 불명으로
/// 끝낸다. 맡긴 쪽도 결과 불명으로 끝내고, 그 머신의 실행을 정리한 뒤 점유를 돌려준다.
#[cfg(feature = "gui")]
#[test]
fn a_machine_restarted_while_it_runs_the_task_ends_it_unknown() {
    let mut node = Host::start();
    let relay = Relay::to(node.port);
    let (central, ws) = central_behind(&relay, node.record());
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);

    node.crash();
    node.boot();
    relay.state.target.store(node.port, Ordering::SeqCst);
    publish(
        central.user_home(),
        ".tasty-debug",
        node.record(),
        relay.port,
    );
    work.stays_running();
    assert_eq!(task_state(&|m, p| central.call(m, p), ws, &task), "running");
    assert_eq!(permits_held(&|m, p| central.call(m, p), ws), 1);
    work.release();

    eventually("the outcome is unknown", || {
        task_state(&|m, p| central.call(m, p), ws, &task) == "unknown"
    });
    eventually("the permit is returned", || {
        permits_held(&|m, p| central.call(m, p), ws) == 0
    });
    assert!(!work.fell_back());
    assert_eq!(work.runs(), 1);
    assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 1);
}

fn queue_full() -> Value {
    json!({"code":-32065,"message":"the command queue is full"})
}

fn unstored_or_not() -> Value {
    json!({"code":-32603,
        "message":"memory writer ended before the request finished; it may have been stored",
        "data":{"storage_failure":"other","outcome":"unknown"}})
}

/// 디스크가 찬 머신이 제출에 실제로 내는 답. 같은 파일을 그 답을 만드는 쪽의 시험이 확인한다.
pub(crate) fn unstored() -> Value {
    serde_json::from_str(include_str!("unstored_submission.json")).expect("json")
}

/// 제출이 아직 처리 중일 수 있다는 답.
fn still_running() -> Value {
    json!({"code":-32061,"message":"the request may still be running"})
}

/// 맡은 머신이 지금은 받지 못한다고 답하거나 결과를 모른다고 답해도 실행을 계속 기다린다.
#[test]
fn a_passing_error_from_the_machine_does_not_fail_the_task() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    // 접수한 제출의 답을 잃은 뒤, 실행을 찾는 조회와 runner 시작이 한 번씩 거절된다.
    relay.plan(SUBMIT, Meddle::Lose);
    relay.plan("agent.workflow_list", Meddle::Refuse(queue_full()));
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    for error in [queue_full(), unstored_or_not()] {
        relay.plan(VIEW, Meddle::Refuse(error));
    }
    eventually("the machine refused every planned request", || {
        relay.spent()
    });
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!work.fell_back());
    assert_eq!(work.runs(), 1);
}

/// 접수했는지 모른다는 답을 거절로 읽지 않는다.
#[test]
fn an_unknown_outcome_of_the_submission_does_not_fail_or_repeat_the_task() {
    the_run_behind_an_error_is_taken_over(still_running());
}

/// 저장했는지 모른다는 답을 받은 제출이 실제로는 저장됐으면 그 실행을 이어 기다린다.
#[test]
fn a_submission_stored_in_spite_of_a_storage_failure_does_not_run_twice() {
    the_run_behind_an_error_is_taken_over(unstored_or_not());
}

fn the_run_behind_an_error_is_taken_over(error: Value) {
    let (first, second) = (TastyInstance::spawn(), TastyInstance::spawn());
    second.call("agent.budget_set", json!({"cpu":"2"}));
    let relay = Relay::to(first.port());
    relay.plan(SUBMIT, Meddle::Replace(error));
    let (central, ws) = central_behind(&relay, node_record(&first));
    let record = node_record(&second);
    publish(central.user_home(), ".tasty", record, second.port());
    enroll(
        &central.tasty_home(),
        &[("node-a", relay.port), ("node-b", second.port())],
    );
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!work.fell_back());
    assert_eq!(work.runs(), 1);
    assert_eq!(accepted_runs(&|m, p| first.call(m, p)), 1);
    assert_eq!(accepted_runs(&|m, p| second.call(m, p)), 0);
}

/// 맡은 머신이 제출을 저장하지 못했으면 남은 실행이 없는 것을 조회로 확인하고 다른 머신에 맡긴다.
#[test]
fn a_submission_the_machine_could_not_store_goes_to_another_machine() {
    let (first, second) = (TastyInstance::spawn(), TastyInstance::spawn());
    second.call("agent.budget_set", json!({"cpu":"2"}));
    let relay = Relay::to(first.port());
    relay.plan(SUBMIT, Meddle::Refuse(unstored()));
    let (central, ws) = central_behind(&relay, node_record(&first));
    let record = node_record(&second);
    publish(central.user_home(), ".tasty", record, second.port());
    enroll(
        &central.tasty_home(),
        &[("node-a", relay.port), ("node-b", second.port())],
    );
    let work = Work::new();
    let (workflow, _) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!work.fell_back());
    assert_eq!(work.runs(), 1);
    assert!(relay.spent(), "the first machine was not asked");
    assert_eq!(relay.seen(SUBMIT), 1);
    assert_eq!(accepted_runs(&|m, p| second.call(m, p)), 1);
}

pub(crate) fn already_ran() -> Value {
    json!({"code":-32064,"message":"the request did run, but its response was not kept"})
}

pub(crate) fn key_taken() -> Value {
    json!({"code":-32063,"message":"the key was already used for a different request"})
}

/// 이미 실행됐고 답이 없다는 제출은 조회로 찾아 이어 기다린다.
#[test]
fn a_submission_that_already_ran_is_found_by_its_key() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    relay.plan(SUBMIT, Meddle::Replace(already_ran()));
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(work.runs(), 1);
    assert_eq!(relay.seen(SUBMIT), 1);
}

/// 이미 실행됐다는 제출의 실행이 조회에 없으면 다시 맡기지 않고 결과 불명으로 끝낸다.
#[test]
fn a_submission_that_already_ran_is_not_sent_again_when_its_run_is_not_listed() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    relay.plan(SUBMIT, Meddle::Refuse(still_running()));
    relay.plan(SUBMIT, Meddle::Refuse(already_ran()));
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    eventually("the outcome is unknown", || {
        task_state(&|m, p| central.call(m, p), ws, &task) == "unknown"
    });
    eventually("the permit is returned", || {
        permits_held(&|m, p| central.call(m, p), ws) == 0
    });
    assert_eq!(relay.seen(SUBMIT), 2);
    assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 0);
    assert_eq!(work.runs(), 0);
    assert!(!work.fell_back());
}

/// 새로 고른 자리에서 다른 요청이 키를 쓰고 있으면, 그 키의 실행이 없는 것을 본 뒤 새 키로 맡긴다.
#[test]
fn a_taken_key_is_replaced_when_no_run_has_it() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    relay.plan(SUBMIT, Meddle::Refuse(key_taken()));
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let (workflow, _) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(work.runs(), 1);
    assert_eq!(relay.seen("agent.workflow_list"), 1);
    assert_eq!(relay.seen(SUBMIT), 2);
}

/// 실행이나 workspace 가 없다는 답은, 맡기는 쪽이 부재로 읽는 문구로 온다.
#[test]
fn a_machine_names_an_absent_run_and_an_absent_workspace() {
    use tasty_agent::task::workflow::placed::says_absent;
    let node = TastyInstance::spawn();
    let ws = node.create_workspace("remote").id;
    for (ws, id) in [(ws, "w:w-1-000999"), (999_999, "w:w-1-000999")] {
        let params = json!({"workspace_id":ws,"id":id,"format":"json"});
        let answer = common::exchange(node.port(), VIEW, &params, WAIT).expect(VIEW);
        assert_eq!(answer["error"]["code"], -32602, "{answer}");
        let message = answer["error"]["message"].as_str().expect("message");
        assert!(says_absent(message), "{message}");
    }
}

/// 다시 맡긴 뒤에 처음 제출이 뒤늦게 닿아도 한 번만 실행된다.
#[test]
fn a_submission_that_arrives_after_its_repeat_does_not_run_again() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    relay.plan(SUBMIT, Meddle::Hold);
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let (workflow, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    let late = relay.deliver();
    assert!(late["error"].is_null(), "{late}");
    assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 1, "{late}");
    work.release();

    let job = job_when_finished(&|m, p| central.call(m, p), ws, &workflow);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert!(!work.fell_back());
    assert_eq!(work.runs(), 1);
}
