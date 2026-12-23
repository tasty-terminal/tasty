//! task 실행 하나의 보기. 화면, 다른 머신으로 보내는 사본, IPC 응답, CLI 가 함께 쓰는 모양이다.
//!
//! 회차 토큰과 입력 값은 어디에도 싣지 않는다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tasty_agent::budget::{TaskWait, task_waits};
use tasty_agent::task::UnconfirmedAttempt;
use tasty_agent::task::contract::TypedResult;
use tasty_agent::task::input_wait::{InputWait, WaitClosed, answer_command};
use tasty_agent::task::placed;
use tasty_agent::task::postprocess::PostprocessPhase;
use tasty_agent::task::report::project_task;
use tasty_agent::task::task_run::RunDefinition;
use tasty_agent::task::timing::Activity;
use tasty_agent::task_def::{Refusal, TaskDefError, files};
use tasty_agent::{ReducerStrategy, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::MemoryStorage;

use crate::TaskService;

/// 실행을 맡긴 머신.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedOn {
    pub machine: String,
    /// 네트워크를 거쳐 맡겼을 때만 있다. 머신 목록에서 직접 고른 머신은 이름만 적는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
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
    /// `run`·`custom`·`reduce`·`wait_barrier`·`agent`·`human_input`.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tail: Option<String>,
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
    /// 맡은 머신에서 확인하지 못해 실패로 적은 앞 회차. 오래된 것부터다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed: Vec<UnconfirmedAttempt>,
}

impl TaskRunCard {
    fn new(task: Task, budget_wait: Option<TaskWait>) -> Self {
        let attempt = task.attempt.as_ref();
        let agent = attempt.and_then(|a| a.agent.as_ref());
        let running = task.state == TaskState::Running;
        let input_wait = attempt
            .filter(|_| running)
            .and_then(|a| a.input_wait.clone());
        let unsuccessful = matches!(task.state, TaskState::Failed { .. } | TaskState::Cancelled);
        TaskRunCard {
            command_kind: command_kind(&task.command).to_string(),
            command_text: command_text(&task.command, task.barrier_name()),
            activity: task.activity(),
            attempt: attempt.map(|a| a.number),
            attempt_id: attempt.map(|a| a.id.clone()),
            exit_code: task.typed_result.as_ref().and_then(|r| r.raw.exit_code),
            error_tail: error_tail(&task),
            output_tail: task.typed_result.as_ref().and_then(output_tail),
            provider: match &task.command {
                TaskCommand::Agent { provider, .. } => Some(provider.clone()),
                _ => None,
            },
            surface_id: agent.map(|a| a.surface_id),
            awaiting_input_since: agent
                .filter(|_| running)
                .and_then(|a| a.awaiting_input_since),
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
        self
    }
}

/// 저장된 task 정의의 판 하나의 보기. 아직 실행을 요청하지 않은 task 를 보일 때 쓴다. 이름과 명령을 적는
/// 규칙은 [`TaskRunCard`] 와 같다. 다만 다른 머신에 맡기는 정의도 원래 명령을 보인다.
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
    let TaskCommand::Custom { ipc_method, .. } = &task.command else {
        return None;
    };
    if ipc_method != placed::RUN_METHOD {
        return None;
    }
    let ended = task.typed_result.as_ref();
    let accepted = ended
        .and_then(|result| result.raw.accepted.as_ref())
        .or(task.accepted.as_ref())?;
    let status = accepted.response.as_ref()?;
    let text = |key: &str| Some(status.get(key)?.as_str()?.to_string());
    Some(PlacedOn {
        machine: text("machine")?,
        device_id: text("device_id"),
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

/// 프로세스가 남긴 stdout·stderr 의 끝부분. 그런 글이 없으면 출력 값이다.
fn output_tail(result: &TypedResult) -> Option<String> {
    let stream = |key: &str| {
        let text = result.raw.execution.as_ref()?.get(key)?.get("text")?;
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
    if !texts.is_empty() {
        return Some(texts.concat());
    }
    result.has_output.then(|| {
        let wire = result.output.to_wire();
        serde_json::to_string_pretty(&wire).unwrap_or_else(|_| wire.to_string())
    })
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
        Ok(self.cards(mem, found, now_ms))
    }

    /// 이 호스트의 실행 전부.
    pub fn read_all(
        &self,
        mem: &mut dyn MemoryStorage,
        now_ms: u64,
    ) -> tasty_agent::Result<BTreeMap<String, TaskRunCard>> {
        let found = TaskStore::read_runs(&*mem)?;
        Ok(self.cards(mem, found, now_ms))
    }

    fn cards(
        &self,
        mem: &mut dyn MemoryStorage,
        found: Vec<Task>,
        now_ms: u64,
    ) -> BTreeMap<String, TaskRunCard> {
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
                (task.id.clone(), TaskRunCard::new(task, wait))
            })
            .collect()
    }

    /// 실행 하나의 report. `attempt` 는 회차 하나만 고른다. 그런 실행이 없으면 없다.
    pub fn report(
        &self,
        mem: &mut dyn MemoryStorage,
        task_run: &str,
        attempt: Option<u32>,
        include_raw: bool,
        now_ms: u64,
    ) -> tasty_agent::Result<Option<serde_json::Value>> {
        let Some((task, _)) = TaskStore::locate(&*mem, &task_run.to_string())? else {
            return Ok(None);
        };
        let store = TaskStore::new(mem, tasty_memory::HOST_OWNER);
        let blocks = store.report_blocks(&task)?;
        let sealed = store.sealed_autos(&task)?;
        Ok(Some(project_task(
            &task,
            &blocks,
            &sealed,
            attempt,
            include_raw,
            now_ms,
        )))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasty_agent::TaskResult;
    use tasty_agent::task::contract::{AcceptedResponse, finalize_result};

    use super::*;
    use crate::test_runs::run_of;

    const SECRET: &str = "hush-4711";

    fn card(content: serde_json::Value) -> TaskRunCard {
        tasty_test_support::namespace_owners::publish_fixture();
        let run = run_of("tr-card", content);
        assert_eq!(run.run.refused, None);
        TaskRunCard::new(run, None)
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
        let here = TaskRunCard::new(run, None);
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
            device_id: Some("d1".into()),
        });
        let mut run = place(status);
        let shown = TaskRunCard::new(run.clone(), None);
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
        assert_eq!(TaskRunCard::new(run, None).placed_on, expected);

        let listed = place(json!({"state": "running", "machine": "box", "run_id": "r1"}));
        let listed = TaskRunCard::new(listed, None).placed_on.unwrap();
        assert_eq!((listed.machine.as_str(), listed.device_id), ("box", None));
        let waiting = place(json!({"state": "waiting", "reason": "none is free"}));
        assert_eq!(TaskRunCard::new(waiting, None).placed_on, None);
        // 이 머신이 부르는 다른 메서드의 접수 응답은 머신 이름으로 읽지 않는다.
        let mut here = run_of(
            "tr-here",
            json!({"command": {"kind": "custom", "ipc_method": "plugin.go", "params": {}}}),
        );
        here.accepted = Some(AcceptedResponse::capture(&json!({"machine": "leaf-a"})));
        assert_eq!(TaskRunCard::new(here, None).placed_on, None);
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
