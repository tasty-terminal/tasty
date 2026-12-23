//! headless 호스트의 workflow workspace. 모든 task 가 도는 workspace 하나를 시작할 때 정한다.
//!
//! 어느 workspace 인지는 호스트 저장소의 기록(`tasty.workflow.workspace`)에 적힌 id 로 알아본다. 그
//! workspace 가 복원돼 있으면 그대로 쓰고, 기록이 없거나 그 workspace 가 없으면(처음 시작, 레이아웃
//! 복원을 끈 시작) 새로 만들어 id 를 적는다. 만들기가 실패하면 workflow workspace 가 없어 거절된 제출이
//! 있을 때 한 번 더 만든다([`Recreation`]).

use std::sync::mpsc;

use tasty_ipc::protocol::JsonRpcResponse;
use tasty_task_runtime::workflow_workspace::Recreation;

use crate::app::App;
use crate::runtime::engine::engine_session::EngineSession;

use crate::app::display::guards::WORKFLOW_WORKSPACE_NAME as NAME;

/// 만들기를 요청한 뒤 응답을 기다리는 상태.
pub(super) struct WorkflowWorkspace {
    creating: Option<mpsc::Receiver<JsonRpcResponse>>,
    recreation: Recreation,
}

fn is_open(session: &EngineSession, id: u32) -> bool {
    session
        .core_state
        .workspaces()
        .iter()
        .any(|workspace| workspace.id == id)
}

/// 기록된 workflow workspace id 를 저장된 구성을 복원하기 전에 알린다. 복원이 그 workspace 의 터미널을
/// 알아보고 시작 명령을 보내지 않는다. 그 workspace 가 실제로 복원됐는지는 [`begin`] 이 본다.
pub(super) fn recall(app: &App, session: &EngineSession) {
    match app
        .services
        .tasks
        .recorded_workflow_workspace(&session.task_scope)
    {
        Ok(Some(id)) => app.services.tasks.set_workflow_workspace(id),
        Ok(None) => {}
        Err(error) => {
            tracing::error!(%error, "the workflow workspace record was not read");
        }
    }
}

/// [`recall`] 이 알린 workspace 가 살아 있으면 그것을 쓰고, 아니면 만들기를 요청한다.
pub(super) fn begin(app: &mut App, session: &EngineSession) -> WorkflowWorkspace {
    let tasks = &app.services.tasks;
    let mut workspace = WorkflowWorkspace {
        creating: None,
        recreation: Recreation::default(),
    };
    if tasks
        .workflow_workspace()
        .is_some_and(|id| is_open(session, id))
    {
        return workspace;
    }
    tasks.clear_workflow_workspace();
    workspace.request(app);
    workspace
}

impl WorkflowWorkspace {
    /// 새 workspace 를 만드는 요청을 넣는다. 그 첫 터미널에는 사용자의 시작 명령을 보내지 않는다.
    fn request(&mut self, app: &mut App) {
        let (reply, creating) = mpsc::sync_channel(1);
        let request = tasty_ipc::protocol::JsonRpcRequest {
            caller_agent_id: None,
            response_timeout_ms: None,
            idempotency_key: None,
            session_token: None,
            jsonrpc: "2.0".into(),
            id: Some(serde_json::json!("workflow-workspace")),
            method: "workspace.create".into(),
            params: serde_json::json!({ "name": NAME }),
        };
        let admitted = app
            .journal
            .admit_workflow_workspace(&crate::ipc::server::IpcCommand::new(request, reply));
        if admitted {
            self.creating = Some(creating);
        } else {
            tracing::error!("the workflow workspace was not requested");
            self.recreation.failed();
        }
    }

    /// 만들기의 응답이 왔으면 그 workspace 를 workflow workspace 로 정하고 id 를 기록한다. 정해 둔
    /// workspace 가 없어졌으면(안의 마지막 surface 가 닫혔다) 새로 만든다.
    pub(super) fn poll(
        &mut self,
        app: &mut App,
        engine: &crate::runtime::engine::engine_access::EngineMut<'_>,
    ) {
        let scope: &tasty_task_runtime::TaskScope = engine.task_scope;
        let Some(creating) = self.creating.as_ref() else {
            let is_open = |id| {
                engine
                    .workspaces()
                    .iter()
                    .any(|workspace| workspace.id == id)
            };
            if self.recreation.wants_creation(&app.services.tasks, is_open)
                && !app.journal.is_halted()
            {
                self.request(app);
            }
            return;
        };
        let response = match creating.try_recv() {
            Ok(response) => response,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                tracing::error!("the workflow workspace request was dropped");
                self.creating = None;
                self.recreation.failed();
                return;
            }
        };
        self.creating = None;
        let created = response
            .result
            .as_ref()
            .and_then(|result| result.get("id"))
            .and_then(serde_json::Value::as_u64)
            .and_then(|id| u32::try_from(id).ok());
        match created {
            Some(id) => {
                self.recreation.created();
                app.services.tasks.adopt_workflow_workspace(scope, id);
            }
            None => {
                self.recreation.failed();
                tracing::error!(
                    error = ?response.error,
                    "the workflow workspace was not created"
                );
            }
        }
    }
}
