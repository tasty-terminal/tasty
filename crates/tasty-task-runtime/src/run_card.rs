//! task 실행 하나의 보기. 화면, 다른 머신으로 보내는 사본, IPC 응답, CLI 가 함께 쓰는 모양이다.
//!
//! 회차 토큰과 입력 값은 어디에도 싣지 않는다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_agent::budget::{TaskWait, task_waits};
use tasty_agent::task::UnconfirmedAttempt;
use tasty_agent::task::contract::RUN_EXIT_CODE;
use tasty_agent::task::input_wait::{InputWait, WaitClosed, answer_command};
use tasty_agent::task::placed::{self, RemoteTask};
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::task::report::project_task;
use tasty_agent::task::task_run::RunDefinition;
use tasty_agent::task::timing::Activity;
use tasty_agent::task_def::{Refusal, TaskDefError, files};
use tasty_agent::{ReducerStrategy, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::MemoryStorage;
use tasty_network_nodes::results::STREAMS;

use crate::TaskService;
use crate::reason::streams_in;
use crate::runner_host::store_keys::read_slots;

/// 실행을 맡긴 네트워크의 머신.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedOn {
    pub machine: String,
    pub device_id: String,
}

/// 한 머신에 함께 맡긴 task 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TogetherTask {
    pub command_kind: String,
    pub command_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_wait: Option<InputWait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting_input_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_tail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dropped: Option<u64>,
}

impl TogetherTask {
    /// `seen` 은 맡은 머신이 올린 그 task 의 상태다.
    fn new(task: &RemoteTask, seen: Option<&Value>) -> Self {
        let code = seen.and_then(|seen| seen["exit_code"].as_i64());
        let why = seen.and_then(|seen| seen["error"]["message"].as_str());
        Self {
            command_kind: command_kind(&task.command).to_string(),
            command_text: command_text(&task.command, None),
            surface_id: None,
            input_wait: None,
            answer_command: None,
            awaiting_input_since: None,
            provider: match &task.command {
                TaskCommand::Agent { provider, .. } => Some(provider.clone()),
                _ => None,
            },
            exit_code: code.and_then(|code| code.try_into().ok()),
            error_tail: why.filter(|why| !why.is_empty()).map(str::to_string),
            output_tail: seen.and_then(|seen| output_tail(&seen[STREAMS])),
            output_dropped: seen.and_then(|seen| output_dropped(&seen[STREAMS])),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskRunCard {
    pub run_id: String,
    pub task_id: String,
    pub task_version: String,
    /// 이 실행이 도는 workspace.
    pub workspace_id: u32,
    pub name: String,
    pub state: TaskState,
    /// `run`·`custom`·`reduce`·`wait_barrier`·`agent`·`human_input`. 다른 머신에 맡긴 task 는 거기서 도는 명령의
    /// 것이다. 여럿을 함께 맡긴 실행은 [`Self::together`] 에 task 마다 있다.
    pub command_kind: String,
    /// 사람이 읽는 명령. 다른 머신으로 보낼 때는 [`Self::for_remote`] 가 줄인 것으로 바뀐다.
    pub command_text: String,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// 지금 회차의 순번(1부터)과 id. 아직 시작하지 않았으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    pub activity: Activity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_tail: Option<String>,
    /// 프로세스가 남긴 stdout·stderr 의 끝부분. 다른 머신에서 돈 것은 실패했을 때만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tail: Option<String>,
    /// 잘려서 [`Self::output_tail`] 에 없는 앞부분의 바이트 수. 두 스트림의 합이다. 크기 상한 때문에 끝부분까지
    /// 비웠으면 이것만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_dropped: Option<u64>,
    /// 확정된 출력 값의 글. 종료 코드가 곧 출력이면 [`Self::exit_code`] 에만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// agent task 의 provider 와 지금 회차의 세션.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<u32>,
    /// 세션 자체가 사람의 입력을 기다리기 시작한 시각.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting_input_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postprocess: Option<PostprocessPhase>,
    /// 열려 있는 입력 대기와 거기에 답하는 명령 한 줄.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_wait: Option<InputWait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_command: Option<String>,
    /// 마지막 대기가 닫힌 까닭. 실패·취소로 끝난 실행만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_closed: Option<WaitClosed>,
    /// 예산 게이트가 미룬 까닭.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_wait: Option<TaskWait>,
    /// 지금 회차를 맡긴 머신. 이 머신이 돌리는 실행과 아직 머신을 고르지 못한 실행에는 없다. 제출의 답을
    /// 기다리는 동안에는 제출을 보낸 머신이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed_on: Option<PlacedOn>,
    /// 한 머신에 함께 맡긴 task. workflow 의 자리 id 로 찾는다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub together: BTreeMap<String, TogetherTask>,
    /// 맡은 머신에서 확인하지 못해 실패로 적은 앞 회차. 오래된 것부터다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed: Vec<UnconfirmedAttempt>,
}

impl TaskRunCard {
    /// `slots` 는 함께 맡긴 task 마다 맡은 머신이 올린 상태다.
    fn new(task: Task, budget_wait: Option<TaskWait>, slots: &BTreeMap<String, Value>) -> Self {
        let sole = placed::sole_task(&task.command);
        let command = sole.as_ref().map_or(&task.command, |sole| &sole.command);
        let attempt = task.attempt.as_ref();
        let agent = attempt.and_then(|a| a.agent.as_ref());
        let running = attempt.filter(|_| task.state == TaskState::Running);
        let input_wait = running.and_then(|a| a.question_wait().cloned());
        let sole_wait = sole
            .as_ref()
            .and_then(|one| running?.remote_waits.get(&one.id));
        let unsuccessful = matches!(task.state, TaskState::Failed { .. } | TaskState::Cancelled);
        TaskRunCard {
            command_kind: command_kind(command).to_string(),
            command_text: command_text(command, task.barrier_name()),
            activity: task.activity(),
            attempt: attempt.map(|a| a.number),
            attempt_id: attempt.map(|a| a.id.clone()),
            exit_code: task.typed_result.as_ref().and_then(|r| r.raw.exit_code),
            error_tail: error_tail(&task),
            output_tail: raw_execution(&task).and_then(output_tail),
            output_dropped: raw_execution(&task).and_then(output_dropped),
            output: output_text(&task, sole.as_ref()),
            together: together(&task, slots),
            provider: match command {
                TaskCommand::Agent { provider, .. } => Some(provider.clone()),
                _ => None,
            },
            surface_id: agent
                .map(|a| a.surface_id)
                .or_else(|| sole_wait?.surface_id),
            awaiting_input_since: running.and_then(|a| a.provider_since()),
            postprocess: attempt
                .and_then(|a| a.postprocess.as_ref())
                .map(|p| p.phase),
            answer_command: input_wait.as_ref().map(|wait| answer_command(&task, wait)),
            input_wait,
            wait_closed: attempt
                .filter(|_| unsuccessful)
                .and_then(|a| a.input_waits_closed.last())
                .map(|closed| closed.closed),
            budget_wait: budget_wait.filter(|_| task.state == TaskState::Ready),
            placed_on: placed_on(&task),
            unconfirmed: task.unconfirmed,
            task_id: task.run.task_id,
            task_version: task.run.version,
            run_id: task.id,
            workspace_id: task.workspace_id,
            name: task.name,
            state: task.state,
            created_at: task.created_at,
            started_at: task.started_at,
            finished_at: task.finished_at,
        }
    }

    /// 다른 머신으로 보낼 사본. 명령의 인자를 뺀다. agent 지시문과 custom 의 params 는 처음부터 싣지
    /// 않는다. 맡긴 머신의 이름과 기기 ID 는 사용자가 적은 명령이나 입력이 아니므로 그대로 보낸다.
    pub fn for_remote(mut self) -> Self {
        self.command_text = remote_text(&self.command_kind, self.command_text);
        for task in self.together.values_mut() {
            let text = std::mem::take(&mut task.command_text);
            task.command_text = remote_text(&task.command_kind, text);
        }
        self
    }

    /// 이 보기에 실린 출력의 끝부분. 함께 맡긴 task 의 것도 있다.
    pub fn outputs(&mut self) -> impl Iterator<Item = ShownOutput<'_>> {
        let own = (&mut self.output_tail, &mut self.output_dropped);
        let each = self.together.values_mut();
        let each = each.map(|one| (&mut one.output_tail, &mut one.output_dropped));
        std::iter::once(own)
            .chain(each)
            .filter(|(tail, _)| tail.is_some())
            .map(|(tail, dropped)| ShownOutput { tail, dropped })
    }
}

/// 보기에 실린 출력의 끝부분 하나.
pub struct ShownOutput<'a> {
    tail: &'a mut Option<String>,
    dropped: &'a mut Option<u64>,
}

impl ShownOutput<'_> {
    /// 직렬화한 크기(바이트).
    pub fn bytes(&self) -> usize {
        field_bytes("output_tail", self.tail) + field_bytes("output_dropped", self.dropped)
    }

    /// 끝부분을 비우고 그 글의 바이트 수를 잘린 양에 더한다.
    pub fn empty(&mut self) {
        let lost = self.tail.take().map_or(0, |tail| tail.len() as u64);
        *self.dropped = Some(self.dropped.unwrap_or(0) + lost);
    }
}

/// 객체의 칸 `"name":value,` 의 크기. 값이 없으면 칸도 없다.
fn field_bytes(name: &str, value: &Option<impl Serialize>) -> usize {
    value.as_ref().map_or(0, |value| {
        let value = serde_json::to_vec(value).map_or(0, |bytes| bytes.len());
        // 이름의 따옴표 둘과 콜론, 쉼표.
        name.len() + 4 + value
    })
}

/// 저장된 task 정의의 판 하나의 보기. 아직 실행을 요청하지 않은 task 를 보일 때 쓴다. 이름과 명령을 적는
/// 규칙은 [`TaskRunCard`] 와 같다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDefCard {
    /// 정의에 이름이 없으면 task id.
    pub name: String,
    pub command_kind: String,
    pub command_text: String,
}

impl TaskDefCard {
    /// `definitions` 폴더에 저장된 판을 읽는다. 파일을 읽으므로 화면 스레드와 memory 요청의 본문에서 부르지
    /// 않는다. 판의 내용은 바뀌지 않으므로 읽은 값은 두고 써도 된다.
    pub fn read(definitions: &Path, task_id: &str, version: &str) -> Result<Self, TaskDefError> {
        let stored = files::find(definitions, task_id, Some(version))?;
        let found =
            RunDefinition::read(&files::read(&stored)?).map_err(|why| TaskDefError::Invalid {
                reason: Refusal::Detail(why.message),
                location: why.location.unwrap_or_default(),
            })?;
        let barrier = match &found.command {
            TaskCommand::WaitBarrier { name } => name.as_deref(),
            _ => None,
        };
        Ok(Self {
            command_kind: command_kind(&found.command).to_string(),
            command_text: command_text(&found.command, barrier),
            name: found.name.unwrap_or_else(|| task_id.to_string()),
        })
    }

    /// 다른 머신으로 보낼 사본. 가리는 것은 [`TaskRunCard::for_remote`] 와 같다.
    pub fn for_remote(mut self) -> Self {
        self.command_text = remote_text(&self.command_kind, self.command_text);
        self
    }
}

/// 다른 머신으로 보낼 명령 글. 합친 글이라 프로그램 이름의 빈칸과 인자를 가르는 빈칸을 구별하지 못한다. 첫
/// 단어만 남기면 어느 쪽이든 인자는 나가지 않는다.
/// barrier 의 이름은 실행 입력에서 올 수 있어 싣지 않는다.
fn remote_text(command_kind: &str, text: String) -> String {
    match command_kind {
        RUN_KIND => text
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string(),
        BARRIER_KIND => "barrier".to_string(),
        _ => text,
    }
}

const RUN_KIND: &str = "run";
const BARRIER_KIND: &str = "wait_barrier";

fn command_kind(command: &TaskCommand) -> &'static str {
    match command {
        TaskCommand::Run { .. } => RUN_KIND,
        TaskCommand::Custom { .. } => "custom",
        TaskCommand::Reduce { .. } => "reduce",
        TaskCommand::WaitBarrier { .. } => BARRIER_KIND,
        TaskCommand::Agent { .. } => "agent",
        TaskCommand::HumanInput { .. } => "human_input",
    }
}

fn command_text(command: &TaskCommand, barrier: Option<&str>) -> String {
    match command {
        TaskCommand::Run { command, .. } => command.join(" "),
        TaskCommand::Custom { ipc_method, .. } => format!("ipc: {ipc_method}"),
        TaskCommand::Reduce { strategy } => format!("reduce: {}", strategy_name(strategy)),
        // 입력에서 이름을 받는 barrier 는 해석 전이면 이름이 없다.
        TaskCommand::WaitBarrier { .. } => {
            format!("barrier: {}", barrier.unwrap_or("-"))
        }
        TaskCommand::Agent { provider, .. } => format!("agent: {provider}"),
        // 기다리는 내용은 `input_wait` 에 있다.
        TaskCommand::HumanInput { .. } => String::new(),
    }
}

/// custom reducer 의 명령 줄은 인자가 섞이므로 적지 않는다.
fn strategy_name(strategy: &ReducerStrategy) -> &'static str {
    match strategy {
        ReducerStrategy::All => "all",
        ReducerStrategy::FirstSuccess => "first_success",
        ReducerStrategy::MergeJson => "merge_json",
        ReducerStrategy::ConcatText => "concat_text",
        ReducerStrategy::Custom { .. } => "custom",
    }
}

/// 접수 응답에 적힌 맡긴 머신. 끝난 실행의 접수 응답은 결과의 raw 에 있다.
fn placed_on(task: &Task) -> Option<PlacedOn> {
    placed::params_of(&task.command)?;
    let ended = task.typed_result.as_ref();
    let accepted = ended
        .and_then(|result| result.raw.accepted.as_ref())
        .or(task.accepted.as_ref())?;
    let status = accepted.response.as_ref()?;
    let text = |key: &str| Some(status.get(key)?.as_str()?.to_string());
    Some(PlacedOn {
        machine: text("machine")?,
        device_id: text("device_id")?,
    })
}

/// 실패 사유. 상태에 실린 글이 먼저고, 없으면 결과의 오류다.
fn error_tail(task: &Task) -> Option<String> {
    if let TaskState::Failed { error } = &task.state
        && !error.is_empty()
    {
        return Some(error.clone());
    }
    task.typed_result
        .as_ref()
        .and_then(|r| r.error.as_ref())
        .map(|e| e.message.clone())
        .filter(|message| !message.is_empty())
}

fn together(task: &Task, slots: &BTreeMap<String, Value>) -> BTreeMap<String, TogetherTask> {
    let params = placed::params_of(&task.command).filter(|params| placed::is_bundle(params));
    let tasks = params.map(placed::remote_tasks).unwrap_or_default();
    let shown = |remote: RemoteTask| {
        let mut seen = TogetherTask::new(&remote, slots.get(&remote.id));
        if let Some(question) = task
            .attempt
            .as_ref()
            .and_then(|a| a.remote_waits.get(&remote.id))
        {
            seen.surface_id = question.surface_id;
            seen.input_wait = question.wait.clone();
            seen.answer_command = question.wait.as_ref().map(|w| answer_command(task, w));
            seen.awaiting_input_since = question.provider_since;
        }
        (remote.id, seen)
    };
    tasks.into_iter().map(shown).collect()
}

/// 확정된 출력 값의 글. `sole` 은 혼자 맡긴 task 다. 함께 맡긴 task 의 출력은 이 실행의 출력이 아니다.
fn output_text(task: &Task, sole: Option<&RemoteTask>) -> Option<String> {
    let result = task.typed_result.as_ref().filter(|r| r.has_output)?;
    let is_exit_code = match sole {
        Some(sole) => sole.returns_exit_code,
        None => {
            placed::params_of(&task.command).is_some()
                || result.provenance.output_source == RUN_EXIT_CODE
        }
    };
    (!is_exit_code).then(|| {
        let wire = result.output.to_wire();
        serde_json::to_string_pretty(&wire).unwrap_or_else(|_| wire.to_string())
    })
}

/// 프로세스가 남긴 출력이 있을 수 있는 실행 결과.
fn raw_execution(task: &Task) -> Option<&Value> {
    let result = task.typed_result.as_ref()?;
    let execution = result.raw.execution.as_ref()?;
    (!placed::returns_a_value(task)).then_some(execution)
}

/// 프로세스가 남긴 `{stdout, stderr}` 의 끝부분.
fn output_tail(execution: &Value) -> Option<String> {
    let stream = |key: &str| {
        let text = execution.get(key)?.get("text")?;
        text.as_str().filter(|text| !text.is_empty())
    };
    let texts: Vec<&str> = [stream("stdout"), stream("stderr")]
        .into_iter()
        .flatten()
        .collect();
    if let [out, err] = texts[..]
        && !out.ends_with('\n')
    {
        return Some(format!("{out}\n{err}"));
    }
    (!texts.is_empty()).then(|| texts.concat())
}

/// `{stdout, stderr}` 에서 잘린 바이트 수의 합. 잘린 것이 없으면 없다.
fn output_dropped(execution: &Value) -> Option<u64> {
    let streams =
        ["stdout", "stderr"].map(|key| execution.get(key)?.get("dropped_bytes")?.as_u64());
    let sum: u64 = streams.into_iter().flatten().sum();
    (sum > 0).then_some(sum)
}

/// 보기를 읽는 도구. memory 요청의 본문 안에서 부르며, 같은 요청에서 읽은 다른 기록과 한 시점의 것이다.
#[derive(Clone)]
pub struct CardReader {
    pub(crate) tasks: TaskService,
}

impl CardReader {
    /// `ids` 의 실행. 지워졌거나 없는 id 는 결과에 없다.
    pub fn read(
        &self,
        mem: &mut dyn MemoryStorage,
        ids: &BTreeSet<String>,
        now_ms: u64,
    ) -> tasty_agent::Result<BTreeMap<String, TaskRunCard>> {
        let mut found = Vec::new();
        for id in ids {
            found.extend(TaskStore::locate(&*mem, id)?.map(|(task, _)| task));
        }
        self.cards(mem, found, now_ms)
    }

    /// 이 호스트의 실행 전부. 기록 전체를 읽으므로 전부를 답하는 요청 때만 부른다.
    pub fn read_all(
        &self,
        mem: &mut dyn MemoryStorage,
        now_ms: u64,
    ) -> tasty_agent::Result<BTreeMap<String, TaskRunCard>> {
        let found = TaskStore::read_runs(&*mem)?;
        self.cards(mem, found, now_ms)
    }

    fn cards(
        &self,
        mem: &mut dyn MemoryStorage,
        found: Vec<Task>,
        now_ms: u64,
    ) -> tasty_agent::Result<BTreeMap<String, TaskRunCard>> {
        let mut waits = BTreeMap::new();
        if found.iter().any(|task| task.state == TaskState::Ready)
            && let Some(view) = self.tasks.budget_runtime.ledger_view(mem, now_ms)
        {
            let workspaces: BTreeSet<u32> = found.iter().map(|task| task.workspace_id).collect();
            for workspace in workspaces {
                for wait in task_waits(&view, workspace) {
                    waits.insert(wait.task_id.clone(), wait);
                }
            }
        }
        found
            .into_iter()
            .map(|task| {
                let wait = waits.remove(&task.id);
                let slots = reported(mem, &task)?;
                Ok((task.id.clone(), TaskRunCard::new(task, wait, &slots)))
            })
            .collect()
    }

    /// 실행 하나의 report. `attempt` 는 회차 하나만 고른다. 그런 실행이 없으면 없다. 여럿을 함께 맡긴 실행의 지금
    /// 회차는 자리 `slot` 의 명령과 끝난 모양으로 보인다.
    pub fn report(
        &self,
        mem: &mut dyn MemoryStorage,
        task_run: &str,
        slot: &str,
        attempt: Option<u32>,
        include_raw: bool,
        now_ms: u64,
    ) -> tasty_agent::Result<Option<serde_json::Value>> {
        let Some((task, _)) = TaskStore::locate(&*mem, &task_run.to_string())? else {
            return Ok(None);
        };
        let slots = reported(mem, &task)?;
        let store = TaskStore::new(mem, tasty_memory::HOST_OWNER);
        let blocks = store.report_blocks(&task)?;
        let sealed = store.sealed_autos(&task)?;
        let mut report = project_task(&task, &blocks, &sealed, attempt, include_raw, now_ms);
        let now = task.attempt.as_ref().map(|a| a.number);
        let closed = sealed.iter().any(|(number, _)| Some(*number) == now);
        if !closed
            && (attempt.is_none() || attempt == now)
            && let Some(one) = together(&task, &slots).remove(slot)
        {
            show_one(&mut report["auto"], one, slots.get(slot), include_raw);
        }
        Ok(Some(report))
    }
}

/// 함께 맡긴 task 마다 맡은 머신이 지금 회차에 올린 상태. 다른 실행에는 없다.
fn reported(mem: &dyn MemoryStorage, task: &Task) -> tasty_agent::Result<BTreeMap<String, Value>> {
    if !placed::params_of(&task.command).is_some_and(placed::is_bundle) {
        return Ok(BTreeMap::new());
    }
    let attempt = task.attempt.as_ref().map(|a| a.id.as_str());
    Ok(read_slots(mem, &task.id, attempt)?)
}

/// 함께 맡긴 실행의 자동 항목(`auto`)을 그 가운데 `one` 의 것으로 바꾼다. `seen` 은 맡은 머신이 올린 상태다.
fn show_one(auto: &mut Value, one: TogetherTask, seen: Option<&Value>, include_raw: bool) {
    let Some(auto) = auto.as_object_mut() else {
        return;
    };
    auto.remove("ipc_method");
    if one.command_kind == RUN_KIND {
        auto.insert("exit_code".into(), one.exit_code.into());
    }
    auto.insert("kind".into(), one.command_kind.into());
    let Some(seen) = seen else {
        return;
    };
    if include_raw && let Some(streams) = streams_in(&seen[STREAMS]) {
        auto.insert("raw".into(), streams);
    }
    match (seen["state"].as_str(), one.error_tail) {
        (Some("failed"), why) => {
            let error = why.unwrap_or_default();
            auto.insert(
                "state".into(),
                serde_json::json!({"kind": "failed", "error": error}),
            );
        }
        (Some(ended @ ("succeeded" | "cancelled")), _) => {
            auto.insert("state".into(), serde_json::json!({"kind": ended}));
        }
        _ => {}
    }
    if let Some(error) = seen["error"].as_object() {
        let part = |key: &str| error.get(key).cloned().unwrap_or_default();
        auto.insert(
            "failure".into(),
            serde_json::json!({"stage": part("stage"), "location": part("location"),
                "message": part("message")}),
        );
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasty_agent::TaskResult;
    use tasty_agent::task::contract::{AcceptedResponse, FailureCode, finalize_result};

    use super::*;
    use crate::test_runs::run_of;

    const SECRET: &str = "hush-4711";

    fn card(content: serde_json::Value) -> TaskRunCard {
        tasty_test_support::namespace_owners::publish_fixture();
        let run = run_of("tr-card", content);
        assert_eq!(run.run.refused, None);
        TaskRunCard::new(run, None, &BTreeMap::new())
    }

    #[test]
    fn the_copy_for_another_machine_carries_no_instruction_argument_or_params() {
        let cases = [
            (
                json!({"command": {"kind": "run", "command": ["deploy", "--token", SECRET]}}),
                "deploy",
            ),
            (
                json!({"command": {"kind": "custom", "ipc_method": "plugin.go",
                    "params": {"token": SECRET}}}),
                "ipc: plugin.go",
            ),
            (
                json!({"command": {"kind": "agent", "provider": "claude",
                    "session": {"kind": "new"}, "instruction": SECRET}}),
                "agent: claude",
            ),
        ];
        for (content, text) in cases {
            let copy = card(content).for_remote();
            assert_eq!(copy.command_text, text);
            let sent = serde_json::to_string(&copy).unwrap();
            assert!(!sent.contains(SECRET), "{sent}");
        }
        // 입력에서 이름을 받은 barrier. 입력을 해석한 뒤에는 snapshot 에 이름이 있다.
        let mut run = run_of(
            "tr-card",
            json!({"command": {"kind": "wait_barrier"},
            "input_schema": {"type": "object", "fields": {"gate": {"type": "string"}}},
            "input_mapping": {"barrier": "/gate"}}),
        );
        run.input_snapshot = Some(tasty_agent::task::binding::InputSnapshot {
            resolved_at: 1,
            value: tasty_agent::task::types::TypedValue::Null,
            execution: tasty_agent::task::binding::ResolvedExecution {
                barrier: Some(SECRET.into()),
                ..Default::default()
            },
            failure: None,
        });
        let here = TaskRunCard::new(run, None, &BTreeMap::new());
        assert_eq!(here.command_text, format!("barrier: {SECRET}"));
        let copy = here.for_remote();
        assert_eq!(copy.command_text, "barrier");
        assert!(!serde_json::to_string(&copy).unwrap().contains(SECRET));
        // 대조: 이 머신의 보기에는 명령 전체가 있다.
        let here = card(json!({"command": {"kind": "run", "command": ["deploy", SECRET]}}));
        assert_eq!(here.command_text, format!("deploy {SECRET}"));
    }

    #[test]
    fn a_run_given_to_another_machine_names_it_while_it_runs_and_after_it_ends() {
        tasty_test_support::namespace_owners::publish_fixture();
        let place = |status: serde_json::Value| {
            let content = json!({"command": {"kind": "custom",
                "ipc_method": placed::RUN_METHOD, "params": {}}});
            let mut run = run_of("tr-card", content);
            assert_eq!(run.run.refused, None);
            run.accepted = Some(AcceptedResponse::capture(&status));
            run
        };
        let status = json!({"state": "running", "machine": "leaf-a", "device_id": "d1",
            "request_key": SECRET, "accepted": true});
        let expected = Some(PlacedOn {
            machine: "leaf-a".into(),
            device_id: "d1".into(),
        });
        let mut run = place(status);
        let shown = TaskRunCard::new(run.clone(), None, &BTreeMap::new());
        assert_eq!(shown.placed_on, expected);
        // 다른 머신으로 보내는 사본에도 있고, 제출의 요청 키는 어디에도 없다.
        let sent = shown.for_remote();
        assert_eq!(sent.placed_on, expected);
        assert!(!serde_json::to_string(&sent).unwrap().contains(SECRET));

        // 결과를 확정하면 접수 응답은 결과의 raw 로 옮겨 간다.
        let ended = TaskResult {
            exit_code: None,
            output: Some(json!(0)),
            error: None,
        };
        run.typed_result = Some(finalize_result(&run, &ended));
        run.accepted = None;
        assert_eq!(
            TaskRunCard::new(run, None, &BTreeMap::new()).placed_on,
            expected
        );

        let waiting = place(json!({"state": "waiting", "reason": "none is free"}));
        assert_eq!(
            TaskRunCard::new(waiting, None, &BTreeMap::new()).placed_on,
            None
        );
        // 이 머신이 부르는 다른 메서드의 접수 응답은 머신 이름으로 읽지 않는다.
        let mut here = run_of(
            "tr-here",
            json!({"command": {"kind": "custom", "ipc_method": "plugin.go", "params": {}}}),
        );
        here.accepted = Some(AcceptedResponse::capture(&json!({"machine": "leaf-a"})));
        assert_eq!(
            TaskRunCard::new(here, None, &BTreeMap::new()).placed_on,
            None
        );
    }

    fn command(word: &str) -> Value {
        json!({"kind": "run", "command": [word, SECRET]})
    }

    /// 맡긴 실행은 맡은 머신에서 도는 명령을 보이고, 종료 코드뿐인 출력을 표준 출력처럼 보이지 않는다.
    #[test]
    fn a_placed_run_shows_the_command_that_runs_there() {
        for (post, output) in [(None, None), (Some(json!({"command": ["x"]})), Some("0"))] {
            let mut task = json!({"command": command("deploy")});
            if let Some(post) = post {
                task["postprocess"] = post;
            }
            let params = json!({"definition": {"jobs": [{"graph": {"tasks": [
                {"id": placed::REMOTE_TASK, "task": task}]}}]}});
            let mut run = run_of(
                "tr-card",
                json!({"command": {"kind": "custom",
                    "ipc_method": placed::RUN_METHOD, "params": params}}),
            );
            let ended = TaskResult {
                exit_code: Some(0),
                output: Some(json!(0)),
                error: None,
            };
            run.typed_result = Some(finalize_result(&run, &ended));
            let card = TaskRunCard::new(run, None, &BTreeMap::new());
            assert_eq!(card.command_kind, "run");
            assert_eq!(card.command_text, format!("deploy {SECRET}"));
            assert_eq!((card.exit_code, &card.output_tail), (Some(0), &None));
            assert_eq!(card.output.as_deref(), output);
            assert_eq!(card.for_remote().command_text, "deploy");
        }
    }

    /// 성공한 실행의 출력 값은 모양이 `{stdout, stderr}` 여도 표준 출력이 아니다.
    #[test]
    fn a_placed_run_that_succeeded_does_not_show_its_value_as_streams() {
        let params = json!({"definition": {"jobs": [{"graph": {"tasks": [
            {"id": placed::REMOTE_TASK, "task": {"command": command("deploy"),
                "postprocess": {"command": ["x"]}}}]}}]}});
        let mut run = run_of(
            "tr-card",
            json!({"command": {"kind": "custom",
                "ipc_method": placed::RUN_METHOD, "params": params}}),
        );
        let value = json!({"stdout": {"text": "declared", "dropped_bytes": 7}});
        let ended = TaskResult {
            exit_code: Some(0),
            output: Some(value.clone()),
            error: None,
        };
        run.typed_result = Some(finalize_result(&run, &ended));
        run.result = Some(ended);
        let report = project_task(&run, &[], &[], None, true, 0);
        let none = json!({"stdout": null, "stderr": null});
        assert_eq!(report["auto"]["raw"], none);
        assert_eq!(report["auto"]["output"], value);
        let card = TaskRunCard::new(run, None, &BTreeMap::new());
        assert_eq!((card.output_tail, card.output_dropped), (None, None));
        let shown: Value = serde_json::from_str(&card.output.unwrap()).unwrap();
        assert_eq!(shown, value);
    }

    /// 실패한 명령의 출력은 이스케이프가 많아 custom 응답의 상한을 넘어도 온전히 보인다.
    #[test]
    fn a_placed_run_that_failed_shows_what_it_printed() {
        let params = json!({"definition": {"jobs": [{"graph": {"tasks": [
            {"id": placed::REMOTE_TASK, "task": {"command": command("deploy")}}]}}]}});
        let mut run = run_of(
            "tr-card",
            json!({"command": {"kind": "custom",
                "ipc_method": placed::RUN_METHOD, "params": params}}),
        );
        let text = "\u{1b}".repeat(64 * 1024);
        let stream = json!({"text": text, "truncated": true, "dropped_bytes": 9});
        let ended = TaskResult {
            exit_code: Some(3),
            output: Some(json!({"stdout": stream, "stderr": stream,
                "failure": {"stage": "postprocess", "code": "timed_out", "location": "/a"}})),
            error: Some("Run exited with code 3".into()),
        };
        run.typed_result = Some(finalize_result(&run, &ended));
        let failure = run.typed_result.as_ref().unwrap().error.clone().unwrap();
        assert_eq!(failure.code, Some(FailureCode::TimedOut));
        let report = project_task(&run, &[], &[], None, true, 0);
        let raw = json!({"stdout": stream, "stderr": stream});
        assert_eq!(report["auto"]["raw"], raw);
        assert_eq!(report["auto"]["failure"]["stage"], "postprocess");
        assert_eq!(report["auto"]["failure"]["location"], "/a");
        let card = TaskRunCard::new(run, None, &BTreeMap::new());
        assert_eq!(card.output_tail, Some(format!("{text}\n{text}")));
        assert_eq!(card.output_dropped, Some(18));
        assert_eq!(card.error_tail.as_deref(), Some("Run exited with code 3"));
        assert_eq!(card.output, None);
    }

    #[test]
    fn self_placed_questions_keep_the_session_on_the_matching_card() {
        let agent = json!({"command":{"kind":"agent","provider":"claude",
            "session":{"kind":"new"},"instruction":"review"}});
        let mut params = json!({"definition":{"jobs":[{"graph":{"tasks":[
            {"id":placed::REMOTE_TASK,"task":agent}
        ]}}]}});
        let make = |params: &Value| {
            let mut run = run_of(
                "tr-card",
                json!({"command":{"kind":"custom","ipc_method":placed::RUN_METHOD,"params":params}}),
            );
            run.state = TaskState::Running;
            let mut attempt = tasty_agent::task::attempt::next_attempt(&run, 10);
            attempt.remote_waits = serde_json::from_value(json!({
                "task":{"provider_since":12,"surface_id":7}
            }))
            .unwrap();
            run.attempt = Some(attempt);
            TaskRunCard::new(run, None, &BTreeMap::new())
        };
        assert_eq!(make(&params).surface_id, Some(7));
        params["inputs"] = json!({});
        params["definition"]["jobs"][0]["graph"]["tasks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"b","task":agent}));
        let bundle = serde_json::to_value(make(&params)).unwrap();
        assert!(bundle.get("surface_id").is_none());
        assert_eq!(bundle["together"]["task"]["surface_id"], 7);
        assert!(bundle["together"]["b"].get("surface_id").is_none());
    }

    #[test]
    fn a_run_of_several_placed_tasks_shows_each_of_them() {
        let params = json!({"inputs": {}, "definition": {"jobs": [{"graph": {"tasks": [
            {"id": "x", "given": {}},
            {"id": "a", "task": {"command": command("make")}},
            {"id": "b", "task": {"command": command("check")}}]}}]}});
        let run = run_of(
            "tr-card",
            json!({"command": {"kind": "custom",
                "ipc_method": placed::RUN_METHOD, "params": params}}),
        );
        let slots = BTreeMap::from([(
            "b".to_string(),
            json!({"state": "failed", "exit_code": 3,
                "error": {"stage": "execution", "message": "Run exited with code 3"},
                STREAMS: {"stdout": {"text": "out", "dropped_bytes": 0},
                    "stderr": {"text": "err", "dropped_bytes": 7}}}),
        )]);
        let mut run = run;
        run.state = TaskState::Running;
        let mut attempt = tasty_agent::task::attempt::next_attempt(&run, 10);
        attempt.remote_waits = serde_json::from_value(json!({
            "a":{"wait":{"wait_id":"1:a/1.1","source":"declared","prompt":"ship?","opened_at":11}}
        }))
        .unwrap();
        run.attempt = Some(attempt);
        let card = TaskRunCard::new(run, None, &slots);
        assert_eq!(
            card.together["a"].input_wait.as_ref().unwrap().prompt,
            "ship?"
        );
        assert!(
            card.together["a"]
                .answer_command
                .as_deref()
                .unwrap()
                .contains("--id tr-card --wait-id 1:a/1.1")
        );
        assert!(card.together["b"].input_wait.is_none());
        let shown = |id: &str| {
            let one = &card.together[id];
            (
                one.command_text.clone(),
                one.exit_code,
                one.error_tail.clone(),
            )
        };
        assert_eq!(card.together.len(), 2);
        assert_eq!(shown("a"), (format!("make {SECRET}"), None, None));
        let why = Some("Run exited with code 3".to_string());
        assert_eq!(shown("b"), (format!("check {SECRET}"), Some(3), why));
        assert_eq!(card.together["a"].output_tail, None);
        assert_eq!(card.together["b"].output_tail.as_deref(), Some("out\nerr"));
        assert_eq!(card.together["b"].output_dropped, Some(7));
        let sent = card.for_remote();
        assert_eq!(sent.together["a"].command_text, "make");
        assert!(!serde_json::to_string(&sent).unwrap().contains(SECRET));
    }

    #[test]
    fn a_stored_definition_reads_like_the_run_made_from_it() {
        let folder = tempfile::tempdir().unwrap();
        for content in [
            json!({"name": "ship", "command": {"kind": "run", "command": ["deploy", SECRET]}}),
            json!({"command": {"kind": "custom", "ipc_method": "plugin.go",
                "params": {"token": SECRET}}}),
            json!({"command": {"kind": "agent", "provider": "claude",
                "session": {"kind": "new"}, "instruction": SECRET}}),
            json!({"command": {"kind": "wait_barrier", "name": "gate"}}),
            json!({"command": {"kind": "reduce", "strategy": {"kind": "all"}}}),
        ] {
            let stored = files::save(folder.path(), None, &content).unwrap();
            let def = TaskDefCard::read(folder.path(), &stored.id, &stored.version).unwrap();
            let run = card(content.clone());
            assert_eq!(def.command_kind, run.command_kind);
            assert_eq!(def.command_text, run.command_text);
            let name = content["name"].as_str().unwrap_or(&stored.id);
            assert_eq!(def.name, name);
            let sent = def.for_remote();
            assert_eq!(sent.command_text, run.for_remote().command_text);
            assert!(!serde_json::to_string(&sent).unwrap().contains(SECRET));
        }
    }

    #[test]
    fn a_definition_card_is_of_the_version_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let save = |word: &str| {
            let content = json!({"command": {"kind": "run", "command": [word]}});
            files::save(folder.path(), Some("build"), &content).unwrap()
        };
        let (old, new) = (save("old"), save("new"));
        let text = |version: &str| {
            TaskDefCard::read(folder.path(), "build", version).map(|card| card.command_text)
        };
        assert_eq!(text(&old.version).unwrap(), "old");
        assert_eq!(text(&new.version).unwrap(), "new");
        let missing = "0".repeat(old.version.len());
        assert!(matches!(text(&missing), Err(TaskDefError::NotFound(_))));
    }
}
