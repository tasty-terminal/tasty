//! 저장된 task 정의를 입력 값과 함께 실행해 달라는 요청을 받는 창구.
//!
//! 요청은 뜻 없는 키를 함께 낸다. 같은 키의 요청은 실행 하나라서, 답을 잃은 쪽이 다시 물어도 두 번 돌지
//! 않는다. 누가 왜 요청했는지는 받지 않고 적지 않는다.
//!
//! 오류([`Unanswered`])는 지금 답하지 못한다는 뜻뿐이다. 정의가 없거나 틀려서 실행할 수 없으면 실행을
//! 만들고 그 까닭으로 실패시킨다. 함수는 파일과 저장소를 기다리므로 메인 루프가 아닌 스레드에서 부른다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tasty_agent::pool::HeldRef;
use tasty_agent::task::agent::{closes_session, session_value};
use tasty_agent::task::contract::{FailureCode, FailureStage, TaskContract, TaskFailure};
use tasty_agent::task::task_run::{ElementOrigin, RunDefinition, RunOrigin, new_run};
use tasty_agent::task::types::TypeSchema;
use tasty_agent::task::{Completion, placed};
use tasty_agent::task_def::{TaskDefError, files};
use tasty_agent::{AgentError, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};
use tasty_network_nodes::results::{STREAMS, split_slots};
use tasty_network_nodes::upward::REPORT_BYTES;

use crate::pool::{MovedAll, NotReleased, Owner, PoolManager};
use crate::runner_host::network::{Whereabouts, whereabouts};
use crate::{TaskScope, TaskService};

/// 지금 답하지 못한다. 같은 물음을 다시 해도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unanswered(pub String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<AgentError> for Unanswered {
    fn from(e: AgentError) -> Self {
        Self(e.to_string())
    }
}

/// 실행 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRequest {
    pub key: String,
    pub task_id: String,
    pub version: String,
    /// 요소 타입 필드를 뺀 입력.
    pub input: Value,
    pub elements: BTreeMap<String, ElementOrigin>,
    /// 성공해도 풀에 돌려주지 않을 요소 필드.
    pub keep: Vec<String>,
    /// 이 머신에서 돌린다. 아니면 머신을 골라 맡길 수 있다.
    pub here: bool,
}

/// 함께 맡길 task 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct BundleTask {
    pub task_id: String,
    pub version: String,
    /// 요소가 아니라 그 내용을 값으로 받는 입력 필드.
    pub values: BTreeSet<String>,
    /// 새로 요소를 받을 풀.
    pub pools: BTreeSet<String>,
    /// 세션을 이어받을 수 있는 앞 자리.
    pub sessions: BTreeSet<String>,
    /// 맡기자마자 돈다.
    pub opens: bool,
    /// 이미 끝나 돌지 않는다.
    pub ended: bool,
}

/// 여러 task 를 한 머신에 맡겨 달라는 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct BundleRequest {
    pub key: String,
    /// 맡은 머신에 낼 정의. 자리의 task 는 [`Self::tasks`] 의 내용으로 바뀐다.
    pub definition: Value,
    /// 자리 id 마다의 task.
    pub tasks: BTreeMap<String, BundleTask>,
    pub inputs: Value,
    /// 이 머신의 실행이 쥐고 그 문서만 입력에 더할 요소. 이름은 그 입력의 이름이다.
    pub elements: BTreeMap<String, ElementOrigin>,
    /// 앞서 맡긴 적이 있어, 터미널이 준 요소는 이미 풀로 돌아갔다.
    pub again: bool,
}

/// 정의의 입력·출력 타입.
#[derive(Debug, Clone, PartialEq)]
pub struct DefinitionTypes {
    pub input: TypeSchema,
    pub output: TypeSchema,
    pub session: Option<TypeSchema>,
}

/// 실행의 지금 상태와 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct RunStatus {
    pub state: TaskState,
    pub attempt_id: Option<String>,
    /// 확정된 출력. unit 출력은 `Some(null)` 이고 int64 는 JSON 숫자다.
    pub output: Option<Value>,
    pub session: Option<Value>,
    pub error: Option<TaskFailure>,
    pub exit_code: Option<i32>,
    /// 네트워크의 머신에 맡긴 실행이면 맡은 머신이 마지막으로 올린 자리마다의 상태.
    pub slots: BTreeMap<String, Value>,
}

/// 풀 요소를 실행에 앞서 확보하지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoldRefused {
    /// 터미널이 쥔 요소가 아니다(없거나, 비었거나, 다른 쪽이 쥐었다).
    NotHeld { pool: String, id: String },
    /// 지금 답하지 못한다.
    Unanswered(String),
}

/// 바로 받을 수 있을 때만 받기로 한 실행(`metadata.workflow_admission: "try"`)의 접수 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// 러너가 아직 판정하지 않았다.
    Pending,
    /// 자원을 받았거나 이미 끝났다. 그런 표지가 없는 실행도 이것이다.
    Admitted,
    /// 자원이 없어 시작하지 않고 실패로 끝냈다.
    Busy { reason: String },
}

/// 요청 창구.
#[derive(Clone)]
pub struct TaskRunDesk {
    tasks: TaskService,
    scope: TaskScope,
    definitions: PathBuf,
    /// 실행마다 마지막으로 전했거나 전하는 중인 값.
    fills: Arc<Mutex<BTreeMap<String, Fill>>>,
}

/// 맡긴 실행에 채우는 값의 이름. 한 이름의 값은 실행이 끝날 때까지 바뀌지 않는다.
#[derive(Default)]
struct Fill {
    /// 맡은 머신에서의 요청 키. 새 회차마다 다르다.
    key: String,
    /// 맡은 머신이 받았다.
    arrived: BTreeSet<String>,
    /// 스레드가 전하는 중이다.
    sending: BTreeSet<String>,
}

static FILLS_POISONED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system()).unwrap_or(0) as u64
}

/// 정의의 폴더를 읽을 수 있는가. 없는 폴더는 정의가 없는 것이고, 읽지 못한 것은 답하지 못하는 것이다.
fn readable(folder: &Path) -> Result<(), Unanswered> {
    match std::fs::read_dir(folder) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Unanswered(format!("{}: {e}", folder.display()))),
    }
}

fn refused(message: impl Into<String>, location: &str) -> TaskFailure {
    TaskFailure {
        location: Some(location.to_string()),
        ..TaskFailure::new(FailureStage::Input, message)
    }
}

fn read_checked(content: &Value) -> Result<RunDefinition, TaskFailure> {
    let definition = RunDefinition::read(content)?;
    crate::runner_host::check_pool_requests(&definition.metadata)
        .map_err(|why| refused(why, "/metadata"))?;
    Ok(definition)
}

/// 이 머신의 러너가 돌릴 내용. `here` 가 아니면 `run` 과 `agent` 는 배치를 맡기는 실행으로 바꾼다.
fn runnable(
    content: &Value,
    origin: &mut RunOrigin,
    here: bool,
) -> Result<RunDefinition, TaskFailure> {
    let definition = read_checked(content)?;
    match placed::rewrite(content, origin, here)? {
        Some(placed) => RunDefinition::read_runnable(&placed),
        None => Ok(definition),
    }
}

impl TaskRunDesk {
    /// `definitions` 는 task 정의가 저장된 폴더다.
    pub fn new(tasks: TaskService, definitions: PathBuf) -> Self {
        let scope = tasks.host_scope();
        Self {
            tasks,
            scope,
            definitions,
            fills: Arc::default(),
        }
    }

    /// 내용을 저장하고 그 task id 를 돌려준다. 같은 내용이면 같은 id 다.
    pub fn save(&self, content: &Value) -> Result<String, TaskDefError> {
        files::save(&self.definitions, None, content).map(|stored| stored.id)
    }

    /// task 의 지금 판. 그런 task 가 없으면 없다.
    pub fn current_version(&self, task_id: &str) -> Result<Option<String>, Unanswered> {
        match files::find(&self.definitions, task_id, None) {
            Ok(stored) => Ok(Some(stored.version)),
            Err(TaskDefError::BadId(_)) => Ok(None),
            Err(TaskDefError::NotFound(_)) => {
                self.definition_folder_readable(task_id).map(|()| None)
            }
            Err(e) => Err(Unanswered(e.to_string())),
        }
    }

    fn definition_folder_readable(&self, task_id: &str) -> Result<(), Unanswered> {
        use tasty_utils::local_path::LocalPathExt as _;
        readable(&self.definitions)?;
        readable(&self.definitions.join_local(task_id))
    }

    /// 저장된 판의 내용. 안쪽 오류는 기다려도 낫지 않는 것(없음, 바뀐 파일)이다.
    pub fn content(
        &self,
        task_id: &str,
        version: &str,
    ) -> Result<Result<Value, TaskFailure>, Unanswered> {
        let read = files::find(&self.definitions, task_id, Some(version))
            .and_then(|stored| files::read(&stored));
        match read {
            Ok(content) => Ok(Ok(content)),
            Err(TaskDefError::Io(e)) => Err(Unanswered(e)),
            Err(TaskDefError::NotFound(_)) => {
                self.definition_folder_readable(task_id)?;
                let why = format!("task {task_id}@{version} is not stored");
                Ok(Err(refused(why, "")))
            }
            Err(e) => Ok(Err(refused(e.to_string(), ""))),
        }
    }

    pub fn types(&self, task_id: &str, version: &str) -> Result<DefinitionTypes, Unanswered> {
        let definition = self
            .content(task_id, version)?
            .and_then(|content| RunDefinition::read_runnable(&content))
            .map_err(|why| Unanswered(why.message))?;
        let contract: &TaskContract = &definition.contract;
        Ok(DefinitionTypes {
            input: contract.input_schema(),
            output: contract.output_schema(&definition.command),
            session: definition.session(),
        })
    }

    fn read<R: Send + 'static>(
        &self,
        body: impl Fn(&TaskStore<'_>) -> tasty_agent::Result<R> + Send + Sync + 'static,
    ) -> Result<R, Unanswered> {
        self.tasks
            .with_memory(move |mem: &mut dyn MemoryStorage| body(&TaskStore::new(mem, HOST_OWNER)))
            .map_err(Unanswered::from)
    }

    /// 그 키로 만든 실행. 만든 적이 없을 때만 없다.
    pub fn find(&self, key: &str) -> Result<Option<String>, Unanswered> {
        let key = key.to_string();
        self.read(move |store| store.run_by_key(&key))
    }

    /// 실행을 요청하고 그 id 를 받는다. 같은 키로 만든 실행이 있으면 그것을 돌려준다.
    pub fn request(&self, request: RunRequest) -> Result<String, Unanswered> {
        if let Some(existing) = self.requested(&request.key)? {
            return Ok(existing);
        }
        let workspace_id = self.workspace()?;
        let content = self.content(&request.task_id, &request.version)?;
        let mut origin = RunOrigin {
            key: request.key,
            task_id: request.task_id,
            version: request.version,
            input: request.input,
            elements: request.elements,
            keep: request.keep,
            refused: None,
            retried: false,
            reopened: 0,
        };
        let definition = content.and_then(|content| runnable(&content, &mut origin, request.here));
        self.create(workspace_id, origin, definition)
    }

    /// 여러 task 를 한 머신에 맡기는 실행을 요청하고 그 id 를 받는다. [`Self::request`] 와 같은 규칙이다.
    pub fn entrust(&self, request: BundleRequest) -> Result<String, Unanswered> {
        if let Some(existing) = self.requested(&request.key)? {
            return Ok(existing);
        }
        let workspace_id = self.workspace()?;
        // 실행 하나가 가리키는 task 는 하나라 첫 자리의 것을 적는다.
        let first = request.tasks.values().next();
        let (task_id, version) = first
            .map(|task| (task.task_id.clone(), task.version.clone()))
            .ok_or_else(|| Unanswered("a placed definition has no tasks".into()))?;
        let definition = self.bundled(&request)?;
        let origin = RunOrigin {
            key: request.key,
            task_id,
            version,
            input: match request.elements.is_empty() {
                true => Value::Null,
                false => serde_json::json!({}),
            },
            elements: request.elements,
            keep: Vec::new(),
            refused: None,
            retried: request.again,
            reopened: 0,
        };
        self.create(workspace_id, origin, definition)
    }

    /// 맡길 정의의 task 를 내용으로 채운다. 안쪽 오류는 기다려도 낫지 않는 것이다.
    fn bundled(
        &self,
        request: &BundleRequest,
    ) -> Result<Result<RunDefinition, TaskFailure>, Unanswered> {
        let mut tasks = BTreeMap::new();
        for (slot, task) in &request.tasks {
            let content = self.content(&task.task_id, &task.version)?;
            let checked = content.and_then(|content| read_checked(&content).map(|_| content));
            let content = match checked {
                Ok(content) => content,
                Err(why) => {
                    let message = format!("task {slot}: {}", why.message);
                    return Ok(Err(TaskFailure { message, ..why }));
                }
            };
            let task = placed::BundleTask {
                content,
                values: task.values.clone(),
                pools: task.pools.clone(),
                sessions: task.sessions.clone(),
                opens: task.opens,
                ended: task.ended,
            };
            tasks.insert(slot.clone(), task);
        }
        let elements = request.elements.keys().cloned().collect();
        let (definition, inputs) = (request.definition.clone(), request.inputs.clone());
        let content = placed::bundle(definition, &tasks, inputs, &elements);
        Ok(content.and_then(|content| RunDefinition::read_runnable(&content)))
    }

    /// 함께 돌릴 task 들을 맡을 수 있는 머신이 네트워크에 있는가. `Err` 는 없는 까닭이다. 기다리지 않는다.
    pub fn possible(&self, contents: &[Value]) -> Result<(), String> {
        let Some(network) = self.tasks.network() else {
            return Ok(());
        };
        let read = |content: &Value| {
            let needs = placed::needs(content, &BTreeSet::new(), false).map_err(|e| e.message)?;
            crate::runner_host::network::nodes::needs(&needs)
        };
        let tasks = contents.iter().map(read).collect::<Result<_, _>>()?;
        network
            .nodes
            .possible(&tasty_network_nodes::Needs { tasks })
    }

    /// 그 키로 이미 만든 실행.
    fn requested(&self, key: &str) -> Result<Option<String>, Unanswered> {
        let Some(existing) = self.find(key)? else {
            return Ok(None);
        };
        // 앞 요청이 기록만 남기고 답을 잃었을 수 있다. 러너가 그 실행을 돌리고 있게 한다.
        self.start(self.run(&existing)?.workspace_id);
        Ok(Some(existing))
    }

    fn workspace(&self) -> Result<u32, Unanswered> {
        self.tasks
            .workflow_workspace_for_submission()
            .ok_or_else(|| Unanswered("the workflow workspace is not ready".into()))
    }

    fn create(
        &self,
        workspace_id: u32,
        origin: RunOrigin,
        definition: Result<RunDefinition, TaskFailure>,
    ) -> Result<String, Unanswered> {
        // 앞의 조회와 이 쓰기 사이에 같은 키가 들어왔어도 저장소가 한 묶음 안에서 다시 본다.
        let id = self.tasks.transact({
            let scope = self.scope.clone();
            move |tx| {
                tx.task_run_create(&scope, |limit| {
                    new_run(
                        workspace_id,
                        origin.clone(),
                        definition.clone(),
                        now_ms(),
                        limit,
                    )
                })
            }
        })?;
        self.start(workspace_id);
        Ok(id)
    }

    fn start(&self, workspace_id: u32) {
        self.tasks.ensure_runner(&self.scope, workspace_id);
        self.scope.waker_hub().wake_runner(workspace_id);
    }

    fn run(&self, task_run: &str) -> Result<Task, Unanswered> {
        let id = task_run.to_string();
        self.tasks
            .with_memory(move |mem| TaskStore::locate(&*mem, &id))?
            .map(|(task, _)| task)
            .ok_or_else(|| Unanswered(format!("no task run {task_run}")))
    }

    pub fn status(&self, task_run: &str) -> Result<RunStatus, Unanswered> {
        let id = task_run.to_string();
        // 회차와 자리마다의 상태는 함께 바뀌므로 한 번에 읽는다.
        let found = self
            .tasks
            .with_memory(move |mem| -> tasty_agent::Result<_> {
                let Some((task, _)) = TaskStore::locate(&*mem, &id)? else {
                    return Ok(None);
                };
                let attempt = task.attempt.as_ref().map(|a| a.id.as_str());
                let mut slots = crate::runner_host::store_keys::read_slots(&*mem, &id, attempt)?;
                // 실패한 명령의 출력은 실행의 보기에만 있다. 엔진의 기록에는 넣지 않는다.
                for slot in slots.values_mut().filter_map(Value::as_object_mut) {
                    slot.remove(STREAMS);
                }
                Ok(Some((task, slots)))
            })?;
        let (task, slots) = found.ok_or_else(|| Unanswered(format!("no task run {task_run}")))?;
        // 끝나면 닫는 세션은 다른 실행이 쓸 수 없다.
        let session = (!closes_session(&task))
            .then(|| session_value(&task))
            .flatten();
        let typed = task.typed_result.as_ref();
        let error = typed
            .and_then(|r| r.error.clone())
            .or_else(|| match &task.state {
                TaskState::Failed { error } => {
                    Some(TaskFailure::new(FailureStage::Execution, error.clone()))
                }
                TaskState::Unknown {
                    reason: Some(reason),
                } => Some(TaskFailure::new(FailureStage::Execution, reason.clone())),
                _ => None,
            });
        Ok(RunStatus {
            attempt_id: task.attempt.as_ref().map(|a| a.id.clone()),
            output: typed
                .filter(|r| r.has_output && task.state == TaskState::Succeeded)
                .map(|r| r.output.to_internal()),
            session,
            exit_code: typed.and_then(|r| r.raw.exit_code).filter(|_| {
                matches!(task.command, TaskCommand::Run { .. })
                    || placed::params_of(&task.command).is_some()
            }),
            error,
            slots,
            state: task.state,
        })
    }

    /// 네트워크의 머신에 맡긴 실행의 입력에 아직 없던 값을 더 채운다. 맡은 머신에는 따로 띄운 스레드가 전하고 여기서는
    /// 기다리지 않는다. 전하기 전에는 오류이고, 전하고 나면 [`crate::RunWatcher::progressed`] 로 알린다. 그 뒤에 같은
    /// 값으로 다시 부르면 성공이다. 맡긴 실행의 새 회차에는 다시 전한다.
    ///
    /// 요청 하나에 다 들지 않으면 나눠 보낸다. 일부만 닿았으면 다음에 부를 때 나머지만 보낸다.
    pub fn fill(&self, task_run: &str, inputs: &Value) -> Result<(), Unanswered> {
        let (node, key) = self.placed_at(task_run)?;
        let network = self.network()?.clone();
        let being_sent = || {
            let why = format!("the inputs of task run {task_run} are being sent");
            Err(Unanswered(why))
        };
        let inputs = inputs.as_object().into_iter().flatten();
        let mut left: BTreeMap<String, Value> = inputs
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        {
            let mut fills = self.fills();
            let fill = fills.entry(task_run.to_string()).or_default();
            if fill.key != key {
                *fill = Fill {
                    key: key.clone(),
                    ..Fill::default()
                };
            }
            left.retain(|name, _| !fill.arrived.contains(name));
            if left.is_empty() {
                if fill.sending.is_empty() {
                    fills.remove(task_run);
                }
                return Ok(());
            }
            // 앞의 것이 아직 가는 중이어도 새 값을 보낸다. 맡은 쪽은 이미 받은 값을 그대로 둔다.
            left.retain(|name, _| !fill.sending.contains(name));
            if left.is_empty() {
                return being_sent();
            }
            fill.sending.extend(left.keys().cloned());
        }
        let names: Vec<String> = left.keys().cloned().collect();
        let (own, id, of) = (self.clone(), task_run.to_string(), key.clone());
        let spawned = std::thread::Builder::new()
            .name("machine-fill".into())
            .spawn(move || own.send_inputs(&network, &node, &of, &id, left));
        if let Err(error) = spawned {
            self.not_sending(task_run, &key, &names);
            return Err(Unanswered(format!("machine fill thread: {error}")));
        }
        being_sent()
    }

    /// 값을 요청에 드는 만큼씩 차례로 전한다. 하나라도 닿지 않으면 거기서 그만두고, 닿지 않은 것은 다음에 부를 때
    /// 다시 보낸다.
    fn send_inputs(
        &self,
        network: &crate::runner_host::Network,
        node: &str,
        key: &str,
        id: &str,
        values: BTreeMap<String, Value>,
    ) {
        let mut left: Vec<String> = values.keys().cloned().collect();
        for part in split_slots(values, REPORT_BYTES) {
            if let Err(why) = network.nodes.fill(node, key, &json!(part)) {
                tracing::debug!("the inputs of task run {id} were not sent: {why}");
                self.not_sending(id, key, &left);
                return;
            }
            left.retain(|name| !part.contains_key(name));
            let mut fills = self.fills();
            // 새 회차가 열렸으면 그 회차에 처음부터 다시 전한다.
            let Some(fill) = fills.get_mut(id).filter(|fill| fill.key == key) else {
                return;
            };
            for name in part.into_keys() {
                fill.sending.remove(&name);
                fill.arrived.insert(name);
            }
        }
        self.scope.waker_hub().progressed(id);
    }

    fn not_sending(&self, id: &str, key: &str, names: &[String]) {
        if let Some(fill) = self.fills().get_mut(id).filter(|fill| fill.key == key) {
            fill.sending.retain(|name| !names.contains(name));
        }
    }

    fn fills(&self) -> MutexGuard<'_, BTreeMap<String, Fill>> {
        tasty_utils::poison::recover_mutex(self.fills.lock(), "machine fills", &FILLS_POISONED)
    }

    fn network(&self) -> Result<&crate::runner_host::Network, Unanswered> {
        self.tasks
            .network()
            .ok_or_else(|| Unanswered("this Tasty runs without network nodes".into()))
    }

    /// 맡긴 실행을 접수한 머신의 기기 ID 와 요청 키.
    fn placed_at(&self, task_run: &str) -> Result<(String, String), Unanswered> {
        let id = task_run.to_string();
        let handle = self
            .tasks
            .with_memory(move |mem| crate::runner_host::store_keys::read_handle(&*mem, 0, &id))?;
        match handle.map_or(Whereabouts::Nowhere, |handle| whereabouts(&handle)) {
            Whereabouts::At { node, key } => Ok((node, key)),
            Whereabouts::Unsure { machine } => Err(Unanswered(format!(
                "it is not known yet whether machine {machine} took task run {task_run}"
            ))),
            Whereabouts::Nowhere => Err(Unanswered(format!(
                "no machine has task run {task_run} now"
            ))),
        }
    }

    /// 네트워크의 머신에 맡긴 실행의 자리 하나를 그 머신에서 취소한다. 머신의 답을 기다린다.
    pub fn cancel_slot(&self, task_run: &str, slot: &str) -> Result<(), Unanswered> {
        let (node, key) = self.placed_at(task_run)?;
        let cancelled = self.network()?.nodes.cancel_slot(&node, &key, slot);
        cancelled.map_err(|why| {
            Unanswered(format!(
                "task {slot} could not be cancelled where it runs: {why}"
            ))
        })
    }

    /// 네트워크의 머신에 맡기는 실행을 아직 어느 머신에도 보내지 않았으면 취소한다. 참이면 앞으로도 보내지 않는다.
    /// 보낼 곳은 끝나지 않은 실행에만 적으므로([`crate::runner_host::network`]) 같은 단위에서 보면 어긋나지 않는다.
    pub fn cancel_unplaced(&self, task_run: &str) -> Result<bool, Unanswered> {
        let (id, scope) = (task_run.to_string(), self.scope.clone());
        let cancelled = self.tasks.transact(move |tx| {
            let Some((task, _)) = tx.task_get_with_revision(&scope, &id)? else {
                return Err(AgentError::TaskNotFound(id.clone()));
            };
            let waiting = !task.state.is_terminal() && tx.sent_nowhere(&id)?;
            if waiting {
                tx.task_cancel(&scope, &id, now_ms())?;
            }
            Ok(waiting)
        })?;
        Ok(cancelled)
    }

    /// 이미 끝난 실행이면 아무 일도 하지 않는다.
    pub fn cancel(&self, task_run: &str) -> Result<(), Unanswered> {
        let task = self.run(task_run)?;
        if task.state.is_terminal() {
            return Ok(());
        }
        match self.tasks.task_cancel(&self.scope, &task.id, now_ms()) {
            Ok(_) | Err(AgentError::AlreadyTerminal(_)) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// 성공하지 못하고 끝났거나 결과를 알 수 없는 실행에 새 회차를 연다. 이미 열려 있는 실행과 성공한
    /// 실행은 그대로 둔다. 답을 잃고 다시 부른 쪽이 끝난 일을 한 번 더 돌리지 않는다.
    pub fn retry(&self, task_run: &str) -> Result<(), Unanswered> {
        let task = self.run(task_run)?;
        let ws = task.workspace_id;
        match self.tasks.task_retry(&self.scope, &task.id, now_ms()) {
            Ok(_) => {
                self.start(ws);
                Ok(())
            }
            Err(AgentError::InvalidTransition { .. }) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// 성공한 실행이 `field` 로 쥐고 있는 요소를 풀에 돌려준다. 배정 표에 적힌 뒤에만 성공이다. 적지 못했거나
    /// 다른 실행이 넘겨받는 중이면 오류이고, 다시 부르면 된다. 이미 돌려줬거나 다른 실행이 넘겨받았으면 아무
    /// 일도 하지 않는다. 성공하지 못하고 끝난 실행의 요소는 러너가 프로세스의 종료를 확인하고 돌려주므로 여기서
    /// 건드리지 않는다.
    pub fn release(&self, task_run: &str, field: &str) -> Result<(), Unanswered> {
        let task = self.run(task_run)?;
        if !task.state.is_terminal() {
            return Err(Unanswered(format!("task run {task_run} has not ended")));
        }
        if task.state != TaskState::Succeeded {
            return Ok(());
        }
        let pools = self.readable_pools()?;
        let ws = task.workspace_id;
        let owner = Owner::task(ws, task_run, field);
        for held in pools.held_by_tasks(Some((ws, task_run))) {
            if held.slot != field {
                continue;
            }
            match pools.release_saved(&held.pool, &held.element.id, &owner) {
                Ok(()) => {}
                Err(NotReleased::NotHeld) => {
                    tracing::debug!(task_run, field, "the element left this task run meanwhile");
                }
                Err(NotReleased::NotSaved) => {
                    return Err(Unanswered(format!(
                        "the return of element '{}' of pool '{}' is not recorded yet",
                        held.element.id, held.pool
                    )));
                }
            }
        }
        Ok(())
    }

    /// 터미널이 쥔 요소들을 `holder` 의 이름으로 옮긴다. 하나라도 옮기지 못하면 모두 되돌린다. 옮긴
    /// 요소는 [`ElementOrigin::Held`] 로 요청한 실행이 받아 간다. `holder` 는 뜻 없는 이름이고 배정 표에
    /// 저장된다.
    pub fn hold(&self, holder: &str, elements: &[HeldRef]) -> Result<(), HoldRefused> {
        if let Some(fault) = self.tasks.pools().store_fault() {
            return Err(HoldRefused::Unanswered(fault));
        }
        match self.tasks.pools().hold(holder, elements) {
            MovedAll::Done => Ok(()),
            MovedAll::NotHeld(at) => Err(HoldRefused::NotHeld {
                pool: elements[at].pool.clone(),
                id: elements[at].id.clone(),
            }),
            MovedAll::NotSaved => Err(HoldRefused::Unanswered(
                "the pool assignment record was not written".into(),
            )),
        }
    }

    /// 확보한 것을 쓰지 않게 됐다. 아직 받아 가지 않은 요소를 원래 쥐던 터미널에 돌려준다.
    pub fn undo_hold(&self, holder: &str) {
        self.tasks.pools().undo_hold(holder);
    }

    /// `holder` 의 이름으로 남은 요소를 풀에 돌려준다. 없으면 아무 일도 하지 않는다.
    pub fn end_hold(&self, holder: &str) -> Result<(), Unanswered> {
        self.readable_pools()?.end_hold(holder).map_err(|_| {
            Unanswered(format!(
                "the return of the elements held by '{holder}' is not recorded yet"
            ))
        })
    }

    /// 확보한 채 남은 이름 전부.
    pub fn holders(&self) -> Result<Vec<String>, Unanswered> {
        self.readable_pools().map(PoolManager::holders)
    }

    /// 배정 표를 읽은 풀 관리자. 읽지 못했으면 누가 무엇을 쥐었는지 답하지 못한다.
    fn readable_pools(&self) -> Result<&PoolManager, Unanswered> {
        let pools = self.tasks.pools();
        match pools.store_fault() {
            Some(fault) => Err(Unanswered(fault)),
            None => Ok(pools),
        }
    }

    pub fn admission(&self, task_run: &str) -> Result<Admission, Unanswered> {
        self.recorded_admission(task_run)?
            .ok_or_else(|| Unanswered(format!("no task run {task_run}")))
    }

    /// [`Self::admission`] 과 같다. 실행의 기록이 없으면 없다.
    pub fn recorded_admission(&self, task_run: &str) -> Result<Option<Admission>, Unanswered> {
        let id = task_run.to_string();
        let read = self
            .tasks
            .with_memory(move |mem| -> tasty_agent::Result<_> {
                let started = crate::runner_host::has_stored_handle(&*mem, &id);
                Ok(TaskStore::locate(&*mem, &id)?.map(|(task, _)| (task, started)))
            })?;
        let Some((task, started)) = read else {
            return Ok(None);
        };
        if !placed::wants_immediate_admission(&task.metadata) {
            return Ok(Some(Admission::Admitted));
        }
        Ok(Some(match &task.state {
            TaskState::Ready => Admission::Pending,
            // 자원을 받지 못한 회차도 실패로 끝나기 전에 잠깐 이 상태를 지난다. handle 은 시작한 회차에만 있다.
            TaskState::Running if !started => Admission::Pending,
            TaskState::Failed { error }
                if FailureCode::parse_message(error) == Some(FailureCode::AdmissionBusy) =>
            {
                Admission::Busy {
                    reason: error.clone(),
                }
            }
            _ => Admission::Admitted,
        }))
    }

    /// 러너가 아직 시작하지 않은 실행을 취소한다. 참이면 이 실행은 명령을 띄운 적이 없고 앞으로도 띄우지 않는다.
    /// 시작하는 중이거나 시작했거나 끝난 실행이면 그대로 두고 거짓이다. 러너는 시작한다고 표시한 뒤에 상태를
    /// 읽으므로, 표시가 없는 것을 본 그 단위에서 취소하면 러너가 취소를 놓치지 않는다.
    ///
    /// 바로 받을 수 있을 때만 받기로 한 실행은 받지 못한 것(`admission_busy`)으로 끝낸다. workflow 는 그것을 보고
    /// 뒤 자리를 열지 않는다.
    pub fn cancel_unstarted(&self, task_run: &str) -> Result<bool, Unanswered> {
        let (id, scope) = (task_run.to_string(), self.scope.clone());
        let hub = self.scope.waker_hub().clone();
        let cancelled = self.tasks.transact(move |tx| {
            let Some((task, _)) = tx.task_get_with_revision(&scope, &id)? else {
                return Err(AgentError::TaskNotFound(id.clone()));
            };
            let waiting = task.state == TaskState::Ready
                && !hub.is_starting(task.workspace_id, &id)
                && !tx.has_stored_handle(&id);
            if waiting && placed::wants_immediate_admission(&task.metadata) {
                let why = "the request was withdrawn before the task started";
                let error = FailureCode::AdmissionBusy.message(why);
                tx.task_set_state(&scope, &id, TaskState::Running, now_ms())?;
                tx.task_complete(&scope, &id, Completion::failed(None, error), now_ms())?;
            } else if waiting {
                tx.task_cancel(&scope, &id, now_ms())?;
            }
            Ok(waiting)
        })?;
        Ok(cancelled)
    }

    /// 러너가 켜져 있는가. 꺼져 있으면 아직 시작하지 않은 실행은 정해지지 않는다.
    pub fn runner_on(&self) -> bool {
        self.tasks.host_runner_on()
    }

    /// 실행이 끝났고 띄운 프로세스와 쥔 요소의 정리도 끝났는가. 없는 실행이면 참이다.
    pub fn settled(&self, task_run: &str) -> Result<bool, Unanswered> {
        let held = self.readable_pools()?.held_by_tasks(None);
        if held.iter().any(|held| held.task_id == task_run) {
            return Ok(false);
        }
        let id = task_run.to_string();
        let hub = self.scope.waker_hub().clone();
        let settled = self
            .tasks
            .with_memory(move |mem| -> tasty_agent::Result<bool> {
                if crate::runner_host::has_stored_handle(&*mem, &id) {
                    return Ok(false);
                }
                Ok(match TaskStore::locate(&*mem, &id)? {
                    None => true,
                    Some((task, _)) => {
                        task.state.is_terminal() && !hub.is_starting(task.workspace_id, &id)
                    }
                })
            })?;
        Ok(settled)
    }

    /// 실행이 띄운 프로세스의 종료가 확인됐는가. [`Self::settled`] 와 달리 쥔 요소는 보지 않는다. 없는 실행이면
    /// 참이다.
    pub fn processes_ended(&self, task_run: &str) -> Result<bool, Unanswered> {
        let id = task_run.to_string();
        let hub = self.scope.waker_hub().clone();
        let ended = self
            .tasks
            .with_memory(move |mem| -> tasty_agent::Result<bool> {
                let Some((task, _)) = TaskStore::locate(&*mem, &id)? else {
                    return Ok(true);
                };
                Ok(!hub.is_starting(task.workspace_id, &id)
                    && !crate::runner_host::has_stored_handle(&*mem, &id))
            })?;
        Ok(ended)
    }

    /// 끝난 실행의 기록을 지운다. 요소나 handle 을 쥔 실행이면 답하지 못한다. 없는 실행이면 아무 일도
    /// 하지 않는다.
    pub fn delete(&self, task_run: &str) -> Result<(), Unanswered> {
        let pools = self.readable_pools()?;
        if pools
            .held_by_tasks(None)
            .iter()
            .any(|held| held.task_id == task_run)
        {
            return Err(Unanswered(format!(
                "task run {task_run} still holds a pool element"
            )));
        }
        let id = task_run.to_string();
        let hub = self.scope.waker_hub().clone();
        self.tasks
            .with_memory(move |mem| -> tasty_agent::Result<Result<(), Unanswered>> {
                let Some((task, _)) = TaskStore::locate(&*mem, &id)? else {
                    return Ok(Ok(()));
                };
                if !task.state.is_terminal() {
                    return Ok(Err(Unanswered(format!("task run {id} has not ended"))));
                }
                let ws = task.workspace_id;
                if hub.is_starting(ws, &id) || crate::runner_host::has_stored_handle(&*mem, &id) {
                    return Ok(Err(Unanswered(format!(
                        "the processes of task run {id} have not been confirmed ended"
                    ))));
                }
                TaskStore::new(&mut *mem, HOST_OWNER).delete(ws, &id)?;
                crate::runner_host::evict_task_side_keys_in(mem, ws, &id);
                Ok(Ok(()))
            })?
    }
}

#[cfg(test)]
#[path = "tests/task_runs_tests.rs"]
mod tests;
