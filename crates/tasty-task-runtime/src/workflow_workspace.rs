//! 호스트의 workflow workspace 를 가리키는 기록. 모든 task 는 그 workspace 에서 돈다.
//!
//! engine 하나가 workspace 여러 개를 가진 호스트는 어느 workspace 가 workflow workspace 인지를 이
//! 기록의 id 로 알아본다. 이름으로 찾지 않으므로 이름을 바꿔도 같은 workspace 다.

use tasty_memory::{HOST_OWNER, MemoryValue, PutOpts, Scope};

use crate::runner_host::RunnerContext;
use crate::{TaskScope, TaskService};

/// workflow workspace 의 id 를 적는 키. 저장 범위는 호스트 전체다.
pub const WORKFLOW_WORKSPACE_KEY: &str = "tasty.workflow.workspace";

fn read(ctx: &RunnerContext) -> Result<Option<u32>, String> {
    ctx.with_memory(|mem| {
        let entry = mem
            .get(&Scope::Global, WORKFLOW_WORKSPACE_KEY)
            .map_err(|error| error.to_string())?;
        Ok(entry.and_then(|entry| match entry.value {
            MemoryValue::Json(value) => value.as_u64().and_then(|id| u32::try_from(id).ok()),
            _ => None,
        }))
    })
}

fn write(ctx: &RunnerContext, workspace_id: u32) -> Result<(), String> {
    ctx.with_memory(move |mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            WORKFLOW_WORKSPACE_KEY,
            &MemoryValue::Json(serde_json::json!(workspace_id)),
            &PutOpts::default(),
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
    })
}

impl TaskService {
    /// 기록된 workflow workspace id. 기록이 없거나 수가 아니면 없다. 저장소 응답을 별도 스레드에서
    /// 기다리므로 부팅 단계에서만 부른다.
    pub fn recorded_workflow_workspace(&self, scope: &TaskScope) -> Result<Option<u32>, String> {
        let ctx = self.runner_context(scope);
        std::thread::scope(|s| {
            std::thread::Builder::new()
                .name("workflow-workspace-read".into())
                .spawn_scoped(s, || read(&ctx))
                .map_err(|error| error.to_string())?
                .join()
                .map_err(|_| "the workflow workspace record read panicked".to_string())?
        })
    }

    /// workflow workspace 를 정하고 그 id 를 기록한다. 기록은 별도 스레드가 쓰고 이 함수는 기다리지
    /// 않는다. 쓰지 못하면 다음 시작 때 새 workspace 가 만들어진다.
    pub fn adopt_workflow_workspace(&self, scope: &TaskScope, workspace_id: u32) {
        self.set_workflow_workspace(workspace_id);
        let ctx = self.runner_context(scope);
        let spawned = std::thread::Builder::new()
            .name("workflow-workspace-write".into())
            .spawn(move || {
                if let Err(error) = write(&ctx, workspace_id) {
                    tracing::error!(%error, workspace_id, "the workflow workspace record was not written");
                }
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "the workflow workspace record thread was not started");
        }
    }
}

/// 없어진 workflow workspace 를 다시 만드는 규칙. engine 하나가 workspace 여러 개를 가진 호스트가 쓴다.
///
/// 없어진 것을 처음 보면 바로 만든다. 만들기가 한 번 실패한 뒤에는 되풀이하지 않고, workflow workspace 가
/// 없어 거절된 제출이 있을 때마다 한 번 더 만든다. 없는 동안의 제출은 닫힌 id 를 쓰지 않는다.
#[derive(Debug, Default)]
pub struct Recreation {
    failed: bool,
}

impl Recreation {
    /// 지금 만들기를 요청해야 하는가. `is_open` 은 그 id 의 workspace 가 살아 있는지 답한다. 정해 둔
    /// workspace 가 없어졌으면 그 id 를 지운다.
    pub fn wants_creation(&mut self, tasks: &TaskService, is_open: impl Fn(u32) -> bool) -> bool {
        if let Some(id) = tasks.workflow_workspace() {
            if is_open(id) {
                return false;
            }
            tasks.clear_workflow_workspace();
        }
        let asked = tasks.take_workflow_workspace_wanted();
        !self.failed || asked
    }

    /// 만들기를 요청하지 못했거나 요청이 거절됐다.
    pub fn failed(&mut self) {
        self.failed = true;
    }

    /// 만들었다.
    pub fn created(&mut self) {
        self.failed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::Recreation;
    use crate::TaskService;
    use std::sync::{Arc, Mutex, OnceLock};

    fn service() -> TaskService {
        let mem: Arc<Mutex<dyn tasty_memory::MemoryStorage>> = Arc::new(Mutex::new(
            tasty_memory::MemoryStore::open_in_memory().expect("store"),
        ));
        TaskService::new(
            tasty_memory::writer::MemoryAccess::inline(mem),
            Arc::new(OnceLock::new()),
            Arc::new(crate::completion::fixture::Resolver::default()),
        )
    }

    #[test]
    fn a_live_workflow_workspace_is_kept() {
        let tasks = service();
        tasks.set_workflow_workspace(7);
        let mut recreation = Recreation::default();

        assert!(!recreation.wants_creation(&tasks, |id| id == 7));
        assert_eq!(tasks.workflow_workspace(), Some(7));
    }

    /// 없어진 workspace 의 id 는 남지 않는다. 다시 만들어질 때까지 제출은 workspace 를 얻지 못한다.
    #[test]
    fn a_closed_workflow_workspace_is_forgotten_and_recreated_at_once() {
        let tasks = service();
        tasks.set_workflow_workspace(7);
        let mut recreation = Recreation::default();

        assert!(recreation.wants_creation(&tasks, |_| false));
        assert_eq!(tasks.workflow_workspace(), None);
        assert_eq!(tasks.workflow_workspace_for_submission(), None);
    }

    /// 한 번 실패한 만들기는 되풀이하지 않는다. 거절된 제출이 있으면 그때마다 한 번 더 만든다.
    #[test]
    fn a_failed_creation_is_tried_again_once_per_refused_submission() {
        let tasks = service();
        let mut recreation = Recreation::default();
        assert!(recreation.wants_creation(&tasks, |_| false));
        recreation.failed();

        assert!(!recreation.wants_creation(&tasks, |_| false));
        assert_eq!(tasks.workflow_workspace_for_submission(), None);
        assert!(recreation.wants_creation(&tasks, |_| false));
        recreation.failed();
        assert!(!recreation.wants_creation(&tasks, |_| false));

        assert_eq!(tasks.workflow_workspace_for_submission(), None);
        assert!(recreation.wants_creation(&tasks, |_| false));
        recreation.created();
        tasks.set_workflow_workspace(9);
        assert!(!recreation.wants_creation(&tasks, |id| id == 9));
        assert_eq!(tasks.workflow_workspace_for_submission(), Some(9));
    }
}
