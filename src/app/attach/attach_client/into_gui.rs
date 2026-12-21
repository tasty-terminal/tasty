//! GUI의 attach 요청은 큐에 넣고 대상의 신원은 인증된 handshake에서 판정한다.
use crate::adapters::ipc::handler::remote::attach;
use crate::app::App;
use crate::ipc::server::{IpcCommand, send_response};
use std::sync::mpsc::SyncSender;
use tasty_ipc::protocol::JsonRpcResponse;

/// 응답을 돌려줄 곳. 외부 IPC와 플러그인 호출이 같은 판정을 거친다.
enum Reply {
    Ipc(SyncSender<JsonRpcResponse>),
    Plugin(Box<tasty_host_plugin::manager::PendingPluginCall>),
}

struct IntoGuiCheck {
    method: String,
    params: serde_json::Value,
    port: u16,
    workspace: u32,
    /// 대상 포트의 연결 레코드 파일(`record` 인자).
    record: Option<std::path::PathBuf>,
    /// 결과 조회를 허용할 호출자([`crate::request_runs::reader_of`]).
    owner: Option<String>,
}

impl App {
    pub(in crate::app) fn ipc_dispatch_attach_into_gui(
        &mut self,
        cmd: &IpcCommand,
        caller: &crate::ipc::caller::CallerContext,
    ) {
        let rpc_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let owner = crate::request_runs::reader_of(caller);
        self.start_into_gui_check(
            Reply::Ipc(cmd.response_tx.clone()),
            rpc_id,
            &cmd.request.method,
            &cmd.request.params,
            owner,
        );
    }

    /// 플러그인 호출의 `attach.into_gui`. 게이트를 통과한 뒤 외부 IPC와 같은 판정을 거친다.
    pub(crate) fn plugin_dispatch_attach_into_gui(
        &mut self,
        call: &tasty_host_plugin::manager::PendingPluginCall,
    ) {
        self.start_into_gui_check(
            Reply::Plugin(Box::new(call.clone())),
            serde_json::Value::from(call.call_id),
            &call.method,
            &call.params,
            Some(call.plugin_id.clone()),
        );
    }

    fn start_into_gui_check(
        &mut self,
        reply: Reply,
        rpc_id: serde_json::Value,
        method: &str,
        params: &serde_json::Value,
        owner: Option<String>,
    ) {
        let (port, workspace) = match attach::into_gui_target(&rpc_id, params) {
            Ok(target) => target,
            Err(response) => {
                self.deliver_into_gui(reply, response);
                return;
            }
        };
        let record = match attach::into_gui_record(&rpc_id, params) {
            Ok(record) => record,
            Err(response) => {
                self.deliver_into_gui(reply, response);
                return;
            }
        };
        let check = IntoGuiCheck {
            method: method.to_owned(),
            params: params.clone(),
            port,
            workspace,
            record,
            owner,
        };
        let response = if let Some(run) = self.queue_into_gui(&check) {
            let mut response = attach::into_gui_queued(rpc_id, port, workspace);
            if let Some(result) = response.result.as_mut() {
                result["run"] = serde_json::json!(run);
            }
            response
        } else {
            crate::app::services::no_application_state(rpc_id)
        };
        self.deliver_into_gui(reply, response);
    }

    fn deliver_into_gui(&mut self, reply: Reply, response: JsonRpcResponse) {
        match reply {
            Reply::Ipc(tx) => send_response(&tx, response),
            Reply::Plugin(call) => {
                // 원래 오류 코드를 보존해야 인자 오류가 일반 서버 오류로 바뀌지 않는다.
                let (result, error, code) = match response.error {
                    Some(err) => (None, Some(err.message), Some(err.code)),
                    None => (response.result, None, None),
                };
                if let Some(mgr) = self.plugin_manager.as_mut() {
                    mgr.send_plugin_call_result(&call, result, error, code);
                }
            }
        }
    }

    /// engine 처리기가 하던 것처럼 요청을 받은 창, 없으면 첫 parked engine의 큐에 넣는다.
    /// 넣었으면 결과를 조회할 run을 돌려준다.
    fn queue_into_gui(&mut self, check: &IntoGuiCheck) -> Option<u64> {
        let target = self
            .find_request_owner(&check.method, &check.params)
            .ok()
            .flatten()
            .or(self.view.focused_view_id);
        let run = crate::request_runs::begin(
            "attach.into_gui",
            check.owner.clone(),
            serde_json::json!({ "port": check.port, "remote_workspace": check.workspace }),
        );
        let request = (check.port, check.workspace, run, check.record.clone());
        if let Some(id) = target
            && let Some((_, engine)) = self.engines_mut().window_pair(id)
        {
            engine.remote.client.pending_gui_attach.push(request);
            return Some(run);
        }
        if let Some((_, engine)) = self.engines_mut().first_parked_session() {
            engine.remote.client.pending_gui_attach.push(request);
            return Some(run);
        }
        crate::request_runs::forget(run);
        None
    }
}
