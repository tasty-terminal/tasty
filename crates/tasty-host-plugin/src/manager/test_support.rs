//! 본체 시험이 dispatch 전체를 지나는 namespace 전달을 잴 수 있도록 여는 도구.
//! 프로세스 없이 prefix를 소유하는 stub 플러그인을 붙이고, 그 stub이 받은 요청과
//! 대기 항목의 원 요청 번호(`origin`)를 읽는다. 호출자 stub 플러그인으로 플러그인 사이 호출도 흉내 낸다.

use std::path::PathBuf;

use tasty_ipc::server::RequestSeq;

use super::{PendingPluginCall, PluginManager};
use crate::process::{EventFeed, PluginProcess, RequestTap};

/// stub 플러그인이 받은 요청을 읽는 수신단. 놓으면 stub으로 가는 송신이 끊긴다.
pub struct NamespaceStub {
    plugin_id: String,
    tap: RequestTap,
}

impl NamespaceStub {
    /// 지금까지 받은 요청을 꺼내 (호스트 req_id, `ipc.invoke` 의 메서드 이름) 으로 돌려준다.
    pub fn drain_invokes(&self) -> Vec<(u64, String)> {
        let mut out = Vec::new();
        while let Ok(req) = self.tap.try_recv() {
            let method = req
                .params
                .get("method")
                .and_then(|m| m.as_str())
                .unwrap_or_default()
                .to_string();
            out.push((req.id, method));
        }
        out
    }

    /// 지금까지 받은 `ipc.invoke` 를 꺼내 (호스트 req_id, invoke params 전체) 로 돌려준다.
    pub fn drain_invoke_params(&self) -> Vec<(u64, serde_json::Value)> {
        let mut out = Vec::new();
        while let Ok(req) = self.tap.try_recv() {
            out.push((req.id, req.params));
        }
        out
    }

    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }
}

/// 호출자 stub 플러그인이 받은 요청을 읽는 수신단. 놓으면 stub으로 가는 송신이 끊긴다.
pub struct CallerStub {
    plugin_id: String,
    tap: RequestTap,
}

impl CallerStub {
    /// 지금까지 받은 요청을 꺼내 (메서드 이름, params) 로 돌려준다. 회신은 `ipc.result` 다.
    pub fn drain_requests(&self) -> Vec<(String, serde_json::Value)> {
        std::iter::from_fn(|| self.next_request())
            .map(|req| (req.method, req.params))
            .collect()
    }

    /// 원래 wire 요청 한 건. 포화로 누락된 요청 수까지 검사할 때 쓴다.
    pub fn next_request(&self) -> Option<tasty_plugin_protocol::PluginRequest> {
        self.tap.try_recv().ok()
    }

    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }
}

/// 호출자 stub 플러그인이 이벤트 채널로 보내는 host call.
pub struct CallerFeed(EventFeed);

impl CallerFeed {
    /// 호출 하나를 채널에 넣는다. 매니저가 이벤트를 수거해야 대기열에 들어간다.
    pub fn call(&self, call_id: u64, method: &str, params: serde_json::Value) {
        self.0.send(crate::protocol::PluginEvent::IpcCall {
            call_id,
            method: method.to_string(),
            params,
        });
    }
}

impl PluginManager {
    /// 디스크를 읽지 않고 설치 목록을 정한다. 기여 목록 조회를 시험할 때 쓴다.
    pub fn install_packages_for_test(&mut self, packages: Vec<crate::PluginPackage>) {
        self.set_packages_for_tests(packages);
    }

    /// 자동 재시작의 기동이 `failures`번 실패해 `due`에 재시도를 기다리는 상태를 만든다.
    pub fn await_respawn_retry_for_test(
        &mut self,
        plugin_id: &str,
        failures: usize,
        due: std::time::Instant,
    ) {
        self.respawn_streaks.insert(
            plugin_id.to_string(),
            super::respawn::RespawnStreak {
                failures,
                due: Some(due),
            },
        );
        self.sync_respawn_timer();
    }

    /// 자동 재시작의 연속 실패 수와 다음 재시도 시각. 기록이 없으면 None이다.
    pub fn respawn_retry_for_test(
        &self,
        plugin_id: &str,
    ) -> Option<(usize, Option<std::time::Instant>)> {
        self.respawn_streaks
            .get(plugin_id)
            .map(|s| (s.failures, s.due))
    }

    /// `prefix` namespace를 소유하는 연결된 stub 플러그인을 붙인다. 설치 목록은 이 하나로 바뀐다.
    pub fn attach_namespace_stub_for_test(
        &mut self,
        plugin_id: &str,
        prefix: &str,
    ) -> NamespaceStub {
        let manifest: tasty_plugin_manifest::Manifest = toml::from_str(&format!(
            r#"
manifest_version = 1
id = "{plugin_id}"
name = "Namespace Stub"
version = "0.0.1"
api_version = "1.0"

[entry]
type = "process"
command = "echo"
args = []

[[contributes.ipc_namespace]]
prefix = "{prefix}"
"#
        ))
        .expect("stub manifest should parse");
        self.set_packages_for_tests(vec![crate::PluginPackage {
            dir: PathBuf::from("/nonexistent/namespace_stub"),
            manifest,
        }]);
        let (process, tap) = PluginProcess::stub_with_request_rx(plugin_id);
        self.processes.insert(plugin_id.to_string(), process);
        NamespaceStub {
            plugin_id: plugin_id.to_string(),
            tap,
        }
    }

    /// `pkg` 를 띄운 것처럼 연결된 호출자 stub 을 붙이고 그 기동 기록을 쌓는다. 설치 목록은 바꾸지 않는다.
    /// 호스트 시험이 기동 기록 꺼내기와 맞춤을 잴 때 쓴다.
    pub fn start_caller_stub_for_test(&mut self, pkg: &crate::PluginPackage) -> CallerStub {
        self.record_start(pkg);
        self.attach_caller_stub_for_test(&pkg.manifest.id)
    }

    /// 개발용 자동 reload 를 켠다(`TASTY_PLUGIN_AUTO_RELOAD` 를 켠 부팅과 같은 상태). 환경 변수를 바꾸지 않고
    /// 호스트 시험이 자동 reload 의 다시 띄우기를 잴 때 쓴다.
    pub fn enable_auto_reload_for_test(&mut self) {
        self.set_auto_reload_enabled(true, std::time::Instant::now());
    }

    /// 연결된 호출자 stub 플러그인을 붙인다. 설치 목록은 바꾸지 않는다.
    pub fn attach_caller_stub_for_test(&mut self, plugin_id: &str) -> CallerStub {
        let (process, tap) = PluginProcess::stub_with_request_rx(plugin_id);
        self.processes.insert(plugin_id.to_string(), process);
        CallerStub {
            plugin_id: plugin_id.to_string(),
            tap,
        }
    }

    /// 붙인 stub 이 이벤트 `key` 를 선언하고 구독한 것처럼 등록한다. 다른 선언은 지운다.
    pub fn subscribe_stub_for_test(&mut self, plugin_id: &str, key: &str) {
        self.event_bus
            .set_plugin_declarations(plugin_id, vec![key.to_string()], vec![]);
        self.event_bus
            .subscribe_plugin(plugin_id, 1, key.to_string())
            .expect("a declared subscription");
    }

    /// 호출을 이벤트 채널로 보내는 호출자 stub 플러그인을 붙인다.
    pub fn attach_calling_stub_for_test(&mut self, plugin_id: &str) -> (CallerStub, CallerFeed) {
        let (process, tap, feed) = PluginProcess::stub_with_event_tx(plugin_id);
        self.processes.insert(plugin_id.to_string(), process);
        let stub = CallerStub {
            plugin_id: plugin_id.to_string(),
            tap,
        };
        (stub, CallerFeed(feed))
    }

    /// 요청 큐를 `capacity` 개만 받는 호출자 stub 을 붙인다. 회신 큐 포화를 잴 때 쓴다.
    pub fn attach_caller_stub_with_capacity_for_test(
        &mut self,
        plugin_id: &str,
        capacity: usize,
    ) -> CallerStub {
        let (process, tap) = PluginProcess::stub_with_request_rx_capacity(plugin_id, capacity);
        self.processes.insert(plugin_id.to_string(), process);
        CallerStub {
            plugin_id: plugin_id.to_string(),
            tap,
        }
    }

    /// `surface_id` 를 소유한 연결된 stub 플러그인을 붙인다. 요청 큐는 `capacity` 개만 받으므로
    /// 그 surface 로 가는 이벤트의 순서와 큐 포화를 잴 수 있다.
    pub fn attach_surface_owner_stub_for_test(
        &mut self,
        plugin_id: &str,
        surface_id: u32,
        capacity: usize,
    ) -> CallerStub {
        let (process, tap) = PluginProcess::stub_with_request_rx_capacity(plugin_id, capacity);
        self.processes.insert(plugin_id.to_string(), process);
        self.surfaces.insert(
            surface_id,
            super::RemoteSurfaceEntry {
                plugin_id: plugin_id.to_string(),
                handles: crate::host_cmd::SurfaceHandles {
                    display_name: std::sync::Arc::default(),
                    snapshot_cache: std::sync::Arc::default(),
                },
                publication: super::RemotePublication::NeverSent,
                origin: super::reattach::SurfaceOrigin::create(serde_json::json!({})),
            },
        );
        CallerStub {
            plugin_id: plugin_id.to_string(),
            tap,
        }
    }

    /// 편집 결과 회신을 약속한 연결된 stub 플러그인을 붙인다. 놓은 요청 수신단은 버린다.
    pub fn attach_edit_outcome_stub_for_test(&mut self, plugin_id: &str) {
        let (process, _tap) = PluginProcess::stub_with_request_rx(plugin_id);
        self.processes.insert(plugin_id.to_string(), process);
        self.apply_edit_events(vec![plugin_id.to_string()], Vec::new(), &[]);
    }

    /// stub 플러그인의 연결이 끊긴 것처럼 프로세스를 떼고 편집 상태를 정리한다.
    pub fn disconnect_edit_outcome_stub_for_test(&mut self, plugin_id: &str) {
        self.processes.remove(plugin_id);
        self.forget_edit_requests(plugin_id);
    }

    /// stub 플러그인 `plugin_id` 채널에서 편집 회신 하나가 온 것처럼 넣는다.
    pub fn receive_edit_outcome_for_test(
        &mut self,
        plugin_id: &str,
        target: tasty_plugin_protocol::CopyTargetWire,
        edit_id: u64,
        result: tasty_plugin_protocol::EditResultWire,
        copied: Option<&str>,
    ) {
        let item = super::edit_outcome::ReceivedEditOutcome {
            channel: plugin_id.to_string(),
            target,
            edit_id,
            result,
            copied: copied.map(str::to_string),
        };
        self.apply_edit_events(Vec::new(), vec![item], &[]);
    }

    /// 붙인 호출자 stub이 host call 을 보낸 것처럼 호출 하나를 대기열에 넣는다.
    /// 수집한 호출과 같이 현재 process 결속과 그 process 의 지금 단계를 싣는다.
    pub fn queue_plugin_call_for_test(
        &mut self,
        plugin_id: &str,
        call_id: u64,
        method: &str,
        params: serde_json::Value,
    ) {
        let phase = self
            .processes
            .get(plugin_id)
            .expect("호출자 stub을 먼저 붙여야 한다")
            .start_phase();
        self.queue_plugin_call_in_phase_for_test(plugin_id, call_id, method, params, phase);
    }

    /// [`Self::queue_plugin_call_for_test`] 와 같되 호출에 실을 초기화 단계를 정한다.
    pub fn queue_plugin_call_in_phase_for_test(
        &mut self,
        plugin_id: &str,
        call_id: u64,
        method: &str,
        params: serde_json::Value,
        start_phase: crate::start_phase::PluginStartPhase,
    ) {
        let binding = self
            .processes
            .get(plugin_id)
            .expect("호출자 stub을 먼저 붙여야 한다")
            .reply_binding();
        self.pending_plugin_calls.push(PendingPluginCall {
            binding,
            plugin_id: plugin_id.to_string(),
            call_id,
            method: method.to_string(),
            params,
            start_phase,
        });
    }

    /// 붙인 stub 프로세스가 hello 를 보낸 것처럼 단계를 연다. 끝 이벤트 기능을 알릴지 정한다.
    pub fn receive_hello_for_test(&mut self, plugin_id: &str, announces_start_finished: bool) {
        self.processes
            .get(plugin_id)
            .expect("stub을 먼저 붙여야 한다")
            .start_phase_cell()
            .note_hello(announces_start_finished);
    }

    /// 붙인 stub 프로세스가 초기화 끝 이벤트를 보낸 것처럼 단계를 닫는다.
    pub fn receive_start_finished_for_test(&mut self, plugin_id: &str) {
        self.processes
            .get(plugin_id)
            .expect("stub을 먼저 붙여야 한다")
            .start_phase_cell()
            .note_start_finished();
    }

    /// stub 소유자가 req_id 요청에 result 로 답한 것처럼 응답을 처리한다.
    pub fn answer_namespace_stub_for_test(
        &mut self,
        plugin_id: &str,
        req_id: u64,
        result: serde_json::Value,
    ) {
        self.handle_plugin_response(
            plugin_id,
            crate::protocol::PluginResponse {
                id: req_id,
                result: Some(result),
                error: None,
                error_code: None,
            },
        );
    }

    /// `plugin_id` 가 아직 답하지 않은 `popup.open` 모두에 `error` 로 답한 것처럼 응답을 처리한다.
    pub fn fail_popup_opens_for_test(&mut self, plugin_id: &str, error: &str) {
        let mut ids: Vec<u64> = self
            .pending_requests
            .iter()
            .filter(|(_, p)| {
                p.to == plugin_id && matches!(p.kind, super::PendingRequestKind::PopupOpen { .. })
            })
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        for id in ids {
            self.handle_plugin_response(
                plugin_id,
                crate::protocol::PluginResponse {
                    id,
                    result: None,
                    error: Some(error.to_string()),
                    error_code: None,
                },
            );
        }
    }

    /// `plugin_id` 앞 대기 항목의 (호스트 req_id, 원 요청 번호), req_id 순.
    pub fn pending_origins_for_test(&self, plugin_id: &str) -> Vec<(u64, Option<RequestSeq>)> {
        let mut out: Vec<_> = self
            .pending_requests
            .iter()
            .filter(|(_, p)| p.to == plugin_id)
            .map(|(id, p)| (*id, p.origin))
            .collect();
        out.sort_by_key(|(id, _)| *id);
        out
    }

    /// 플러그인이 surface 다시 그리기(`SurfaceInvalidated`)를 요청해 pump가 받은 것처럼 쌓는다.
    pub fn invalidate_surface_for_test(&mut self, surface_id: u32) {
        self.invalidated_surfaces.push(surface_id);
    }

    /// 플러그인이 popup 다시 그리기를 요청해 pump가 받은 것처럼 쌓는다.
    pub fn invalidate_popup_for_test(&mut self, instance_id: u64) {
        self.invalidated_popups.push(instance_id);
    }

    /// 플러그인이 banner 다시 그리기를 요청해 pump가 받은 것처럼 쌓는다.
    pub fn invalidate_banner_for_test(&mut self, instance_id: u64) {
        self.invalidated_banners.push(instance_id);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};

    use tasty_terminal::waker_factory::NoopWakerFactory;

    use crate::manager::PendingPluginCall;

    use super::*;

    const OWNER: &str = "com.example.owner";
    const CALLER: &str = "com.example.caller";

    /// `ownns` 를 소유한 stub과 호출자 stub을 붙인 매니저.
    fn caller_and_owner() -> (PluginManager, NamespaceStub, CallerStub) {
        let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
        let owner = mgr.attach_namespace_stub_for_test(OWNER, "ownns");
        let caller = mgr.attach_caller_stub_for_test(CALLER);
        (mgr, owner, caller)
    }

    fn take_one_call(mgr: &mut PluginManager) -> PendingPluginCall {
        let mut calls = mgr.take_pending_plugin_calls();
        assert_eq!(calls.len(), 1);
        calls.remove(0)
    }

    /// 회신을 큐에 넣은 결과를 돌려준다: 넣음, 큐 포화, 수신단 끊김, 처리 사이에 process 가 바뀜.
    /// 넣지 못한 회신은 어느 큐에도 남지 않는다.
    #[test]
    fn a_reply_reports_whether_it_reached_the_request_queue() {
        use crate::manager::PluginReplyError;
        use crate::process::RequestSendError;
        let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
        let caller = mgr.attach_caller_stub_with_capacity_for_test(CALLER, 1);
        mgr.queue_plugin_call_for_test(CALLER, 7, "settings.initialize_input_rule", json());
        let call = take_one_call(&mut mgr);
        let ok = serde_json::json!({ "changed": true });
        assert!(
            mgr.try_send_plugin_call_result(&call, Some(ok.clone()), None, None)
                .is_ok()
        );
        assert!(matches!(
            mgr.try_send_plugin_call_result(&call, Some(ok.clone()), None, None),
            Err(PluginReplyError::Send(RequestSendError::Full))
        ));
        let sent = caller.drain_requests();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].1["call_id"], 7);

        drop(caller);
        assert!(matches!(
            mgr.try_send_plugin_call_result(&call, Some(ok.clone()), None, None),
            Err(PluginReplyError::Send(RequestSendError::Disconnected))
        ));

        let fresh = mgr.attach_caller_stub_for_test(CALLER);
        assert!(matches!(
            mgr.try_send_plugin_call_result(&call, Some(ok), None, None),
            Err(PluginReplyError::BindingChanged)
        ));
        assert!(fresh.drain_requests().is_empty());
    }

    fn json() -> serde_json::Value {
        serde_json::json!({ "app": "claude", "shift_enter_newline": true })
    }

    /// 다른 플러그인의 namespace 호출은 소유자에 한 번 가고, 소유자의 답이 호출자에
    /// 같은 call_id 의 `ipc.result` 로 돌아온다. 호출자가 실은 params 는 바꾸지 않는다.
    #[test]
    fn a_cross_namespace_call_round_trips_to_the_caller() {
        let (mut mgr, owner, caller) = caller_and_owner();
        let params = serde_json::json!({"_tasty_context": {"provider": "x", "thread_id": "t"}});
        mgr.queue_plugin_call_for_test(CALLER, 41, "ownns.parent", params.clone());
        let call = take_one_call(&mut mgr);
        assert!(mgr.forward_plugin_call_to_other_namespace(&call, false));
        let sent = owner.drain_invoke_params();
        assert_eq!(sent.len(), 1, "소유자에게 한 번만 가야 한다: {sent:?}");
        assert_eq!(sent[0].1["method"], "ownns.parent");
        assert_eq!(sent[0].1["params"], params);
        assert_eq!(sent[0].1["caller_plugin_id"], CALLER);
        assert!(caller.drain_requests().is_empty(), "답 전에는 회신이 없다");

        mgr.answer_namespace_stub_for_test(OWNER, sent[0].0, serde_json::json!({"ok": 1}));
        let replies = caller.drain_requests();
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(replies[0].0, crate::protocol::METHOD_IPC_RESULT);
        assert_eq!(replies[0].1["call_id"], 41);
        assert_eq!(replies[0].1["result"], serde_json::json!({"ok": 1}));
    }

    /// 자기 namespace·소유자 없는 메서드·호스트가 직접 처리하는 메서드는 전달하지 않는다.
    #[test]
    fn calls_the_host_answers_are_not_forwarded() {
        let (mut mgr, owner, caller) = caller_and_owner();
        for (from, method, host_handles) in [
            (OWNER, "ownns.parent", false),
            (CALLER, "workspace.list", false),
            (CALLER, "ownns.parent", true),
        ] {
            mgr.queue_plugin_call_for_test(from, 1, method, serde_json::json!({}));
            let call = take_one_call(&mut mgr);
            assert!(
                !mgr.forward_plugin_call_to_other_namespace(&call, host_handles),
                "{from} {method} host_handles={host_handles}"
            );
        }
        assert!(owner.drain_invoke_params().is_empty());
        assert!(caller.drain_requests().is_empty());
    }

    #[test]
    fn a_forward_reaches_the_stub_with_its_origin() {
        let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
        let stub = mgr.attach_namespace_stub_for_test("com.example.stub", "stubns");
        assert!(mgr.owns_namespace("stubns.run"));
        let seq = RequestSeq::next();
        let (tx, _rx) = mpsc::sync_channel(1);
        mgr.forward_namespace_call(
            "stubns.run",
            serde_json::json!({}),
            None,
            serde_json::json!(1),
            tx,
            Some(seq),
        );
        let sent = stub.drain_invokes();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1, "stubns.run");
        assert_eq!(
            mgr.pending_origins_for_test(stub.plugin_id()),
            [(sent[0].0, Some(seq))]
        );
    }
}
