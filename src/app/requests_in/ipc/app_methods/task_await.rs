//! agent.task_await를 호스트의 작업 범위에서 기다린다.

use crate::app::App;
use crate::ipc::server::{IpcCommand, send_response};

impl App {
    /// task 는 id 만으로 찾고 완료 통지는 호스트에 하나인 허브로 온다. 지정한 workspace 가 어느 창에
    /// 있는지, 지금 있는지는 보지 않는다.
    pub(super) fn ipc_dispatch_task_await(&mut self, cmd: &IpcCommand) {
        let rpc_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        if self.engines().all().next().is_none() {
            send_response(
                &cmd.response_tx,
                crate::app::services::no_application_state(rpc_id),
            );
            return;
        }
        crate::ipc::handler::agent::task::spawn_task_await(
            self.services
                .tasks
                .awaiter(&self.services.tasks.host_scope()),
            rpc_id,
            cmd.request.params.clone(),
            &cmd.response_tx,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use tasty_agent::task::{OnFailure, TaskCommand, TaskCreateOpts};

    /// workspace 를 주지 않아도 id 로 찾아 기다리고, 그 workspace 를 가진 engine 이 없어도 완료가 닿는다.
    #[test]
    fn a_task_is_awaited_by_its_id_alone() {
        let core = crate::adapters::ipc::handler::cli_entry_tests::test_core();
        let scope = core.tasks.host_scope();
        let opts = TaskCreateOpts {
            created_by_surface: None,
            workspace_id: 2,
            name: "t".to_string(),
            command: TaskCommand::Run {
                command: vec!["true".into()],
                cwd: None,
            },
            depends_on: Vec::new(),
            on_failure: OnFailure::default(),
            metadata: serde_json::Value::Null,
            now_ms: 1,
        };
        let task_id = core
            .tasks
            .task_create(&scope, opts, false)
            .expect("task_create")
            .id;

        let awaiter = core.tasks.awaiter(&scope);
        let params = json!({ "id": task_id, "timeout_ms": 3_000 });
        let waiting = std::thread::spawn(move || {
            crate::ipc::handler::agent::task::await_task_blocking(&awaiter, json!(1), &params)
        });
        // 대기자가 등록된 뒤 완료되도록 기다린다. 등록 전에 완료돼도 조회가 종결 상태를 본다.
        tasty_utils::time::sleep(Duration::from_millis(200));
        core.tasks
            .task_cancel(&scope, 2, &task_id, 2)
            .expect("cancel");

        let resp = waiting.join().expect("await thread");
        let result = resp.result.expect("success response");
        assert_eq!(result["outcome"], "terminal", "{result}");
        assert_eq!(result["state"], "cancelled");
    }

    #[test]
    fn an_unknown_task_id_is_not_found() {
        let core = crate::adapters::ipc::handler::cli_entry_tests::test_core();
        let awaiter = core.tasks.awaiter(&core.tasks.host_scope());
        let resp = crate::ipc::handler::agent::task::await_task_blocking(
            &awaiter,
            json!(1),
            &json!({ "id": "t-none", "timeout_ms": 10 }),
        );
        assert_eq!(
            resp.result.expect("success response")["outcome"],
            "not_found"
        );
    }
}
