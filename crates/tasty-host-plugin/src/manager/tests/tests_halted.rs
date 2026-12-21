//! 저널이 중단된 뒤의 이벤트 수거: 호출은 거절하도록 넘기고 버퍼 반환과 연결 끊김만 정리한다.

use std::sync::Arc;

use serde_json::json;
use tasty_plugin_protocol::{PluginEvent, SharedBufferId};
use tasty_terminal::waker_factory::NoopWakerFactory;

use super::{EguiMeshFrame, PluginManager};
use crate::process::{EventFeed, PluginProcess, RequestTap};

const ENDED: &str = "com.example.ended";
const RUNNING: &str = "com.example.running";
const REFUSAL: &str = "the journal is halted";

fn attach(mgr: &mut PluginManager, plugin_id: &str) -> (RequestTap, EventFeed) {
    let (process, tap, feed) = PluginProcess::stub_with_event_tx(plugin_id);
    mgr.processes.insert(plugin_id.to_string(), process);
    (tap, feed)
}

/// 팝업과 배너 선언은 설치된 플러그인만 할 수 있다.
fn package(plugin_id: &str) -> crate::PluginPackage {
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{plugin_id}\"\nname = \"Halted\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        tasty_plugin_manifest::HOST_API_VERSION
    ))
    .expect("manifest parses");
    crate::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/halted"),
        manifest,
    }
}

fn call(call_id: u64) -> PluginEvent {
    PluginEvent::IpcCall {
        call_id,
        method: "surface.list".into(),
        params: json!({}),
    }
}

fn calls(mgr: &mut PluginManager) -> Vec<(String, u64)> {
    mgr.take_pending_plugin_calls()
        .into_iter()
        .map(|call| (call.plugin_id, call.call_id))
        .collect()
}

fn map_buffer(mgr: &mut PluginManager, plugin_id: &str, id: SharedBufferId) {
    let (mapping, _sendable) = tasty_shm::create(4096).expect("shared memory");
    mgr.plugin_buffers
        .entry(plugin_id.to_string())
        .or_default()
        .insert(id, Arc::new(mapping));
}

fn frame(plugin_id: &str) -> EguiMeshFrame {
    EguiMeshFrame {
        plugin_id: plugin_id.to_string(),
        buffer_id: SharedBufferId(1),
        generation: 1,
        frame_seq: 1,
        full_textures: true,
        byte_len: 0,
        ime_cursor: None,
        banner_body_cut: None,
    }
}

#[test]
fn a_buffer_returned_after_the_halt_is_released() {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    let (_tap, feed) = attach(&mut mgr, RUNNING);
    let (returned, kept) = (SharedBufferId(1), SharedBufferId(2));
    map_buffer(&mut mgr, RUNNING, returned);
    map_buffer(&mut mgr, RUNNING, kept);

    feed.send(call(7));
    feed.send(PluginEvent::SharedBufferReleased { id: returned });
    mgr.collect_calls_while_halted(REFUSAL);

    assert!(mgr.plugin_buffer(RUNNING, returned).is_none());
    assert!(mgr.plugin_buffer(RUNNING, kept).is_some());
    assert_eq!(calls(&mut mgr), [(RUNNING.to_string(), 7)]);
}

#[test]
fn a_plugin_that_disconnects_after_the_halt_is_cleaned_up_without_a_restart() {
    use tasty_plugin_protocol::popup_spec::PopupDeclSpec;
    use tasty_plugin_protocol::{BannerDecl, BannerTarget};
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.set_packages_for_tests(vec![package(ENDED), package(RUNNING)]);
    let (ended_tap, ended) = attach(&mut mgr, ENDED);
    let (running_tap, running) = attach(&mut mgr, RUNNING);
    let popup = serde_json::from_value::<PopupDeclSpec>(
        json!({ "scope_kind": "surface", "size": { "width": 360, "height": 150 } }),
    )
    .expect("popup spec")
    .to_decl();
    let banner: BannerDecl =
        serde_json::from_value(json!({"scope_kind": "pane", "ttl_seconds": 3})).expect("banner");
    for plugin in [ENDED, RUNNING] {
        mgr.declare_popup(plugin, "confirm", popup)
            .expect("popup declared");
        mgr.declare_banner(plugin, "notice", banner)
            .expect("banner declared");
    }
    mgr.egui_mesh_frames.insert(5, frame(ENDED));
    mgr.egui_mesh_frames.insert(6, frame(RUNNING));
    while ended_tap.try_recv().is_ok() || running_tap.try_recv().is_ok() {}

    ended.send(call(7));
    drop(ended);
    running.send(call(8));
    mgr.collect_calls_while_halted(REFUSAL);

    let target = BannerTarget::Pane(10);
    assert!(mgr.egui_mesh_frame(5).is_none());
    assert!(mgr.popup_decl(ENDED, "confirm").is_none());
    assert!(mgr.banner_decl(ENDED, "notice", target).is_none());
    assert!(mgr.egui_mesh_frame(6).is_some());
    assert!(mgr.popup_decl(RUNNING, "confirm").is_some());
    assert!(mgr.banner_decl(RUNNING, "notice", target).is_some());
    // 끊긴 플러그인에게는 답할 곳이 없고, 다른 플러그인의 호출은 거절하도록 그대로 남는다.
    assert_eq!(calls(&mut mgr), [(RUNNING.to_string(), 8)]);

    // 정리는 새 요청을 보내거나 프로세스를 다시 띄우지 않으며 한 번만 일어난다.
    assert!(ended_tap.try_recv().is_err() && running_tap.try_recv().is_err());
    assert!(mgr.respawn_retry_for_test(ENDED).is_none());
    assert_eq!(mgr.take_stopped_owners().len(), 1);
    mgr.collect_calls_while_halted(REFUSAL);
    assert!(mgr.take_stopped_owners().is_empty());
}

mod forwarded {
    use std::sync::mpsc;
    use std::time::Instant;

    use super::*;
    use crate::manager::{FinalCaller, PendingRequest, PendingRequestKind, TargetOutcome};
    use crate::process::AnswerFeed;
    use crate::protocol::PluginResponse;
    use tasty_ipc::protocol::JsonRpcResponse;
    use tasty_plugin_manifest::{HookMode, IpcHookDecl};

    const TARGET: &str = "com.example.target";
    const EXT: &str = "com.example.ext";

    fn later() -> Instant {
        Instant::now() + crate::manager::NAMESPACE_CALL_TIMEOUT
    }

    struct Rig {
        mgr: PluginManager,
        caller: RequestTap,
        target: RequestTap,
        ext: RequestTap,
        target_answers: Option<AnswerFeed>,
        ext_answers: AnswerFeed,
        target_events: Option<EventFeed>,
        _events: [EventFeed; 2],
    }

    impl Rig {
        fn new() -> Self {
            let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
            let mut add = |id: &str| {
                let (process, tap, events, answers) = PluginProcess::stub_with_channels(id);
                mgr.processes.insert(id.to_string(), process);
                (tap, events, answers)
            };
            let (caller, caller_events, _caller_answers) = add(RUNNING);
            let (target, target_events, target_answers) = add(TARGET);
            let (ext, ext_events, ext_answers) = add(EXT);
            Self {
                mgr,
                caller,
                target,
                ext,
                target_answers: Some(target_answers),
                ext_answers,
                target_events: Some(target_events),
                _events: [caller_events, ext_events],
            }
        }

        /// 다른 플러그인이 호출해 대상에 전달한 요청.
        fn forward_from_plugin(&mut self, id: u64, call_id: u64) {
            let caller_binding = self.mgr.processes[RUNNING].reply_binding();
            self.wait(
                id,
                TARGET,
                PendingRequestKind::PluginToPluginNamespace {
                    plugin_id: TARGET.into(),
                    caller_plugin_id: RUNNING.into(),
                    call_id,
                    caller_binding,
                    deadline: later(),
                },
            );
        }

        fn forward_from_client(&mut self, id: u64) -> mpsc::Receiver<JsonRpcResponse> {
            let (response_tx, answer) = mpsc::sync_channel(4);
            self.wait(
                id,
                TARGET,
                PendingRequestKind::NamespaceInvoke {
                    plugin_id: TARGET.into(),
                    response_tx,
                    original_id: json!(1),
                    deadline: later(),
                },
            );
            answer
        }

        fn wait(&mut self, id: u64, to: &str, kind: PendingRequestKind) {
            self.mgr
                .pending_requests
                .insert(id, PendingRequest::now(to, kind));
        }

        fn answer(&self, id: u64) {
            self.target_answers
                .as_ref()
                .expect("connected target")
                .send(answered(id));
        }

        /// 호출한 플러그인이 받은 `ipc.result`의 (call_id, 결과, 오류 코드).
        fn results(&self) -> Vec<(u64, serde_json::Value, Option<i64>)> {
            let mut out = Vec::new();
            while let Ok(request) = self.caller.try_recv() {
                assert_eq!(request.method, tasty_plugin_protocol::METHOD_IPC_RESULT);
                out.push((
                    request.params["call_id"].as_u64().expect("call id"),
                    request.params["result"].clone(),
                    request.params["error_code"].as_i64(),
                ));
            }
            out
        }

        fn assert_nothing_started(&self) {
            assert!(self.target.try_recv().is_err(), "the target got new work");
            assert!(self.ext.try_recv().is_err(), "the extension got new work");
        }
    }

    fn answered(id: u64) -> PluginResponse {
        PluginResponse {
            id,
            result: Some(json!({"from": "target"})),
            error: None,
            error_code: None,
        }
    }

    fn local() -> (FinalCaller, mpsc::Receiver<JsonRpcResponse>) {
        let (response_tx, answer) = mpsc::sync_channel(4);
        let caller = FinalCaller::Local {
            response_tx,
            original_id: json!(1),
            origin: None,
        };
        (caller, answer)
    }

    fn hook() -> IpcHookDecl {
        IpcHookDecl {
            method: "target.do".into(),
            modifies: Vec::new(),
            mode: HookMode::Observe,
            timeout_ms: 100,
        }
    }

    /// 중단 전에 전달한 호출의 대상이 중단 뒤에 답하면 호출자가 원래 결과를 한 번 받는다.
    #[test]
    fn an_answer_after_the_halt_reaches_the_caller() {
        let mut rig = Rig::new();
        rig.forward_from_plugin(50, 7);
        let client = rig.forward_from_client(51);
        rig.mgr.collect_calls_while_halted(REFUSAL);
        assert!(rig.results().is_empty());
        assert!(rig.mgr.halted_answer_deadline().is_some());
        rig.answer(50);
        rig.answer(51);
        rig.mgr.collect_calls_while_halted(REFUSAL);
        assert_eq!(rig.results(), [(7, json!({"from": "target"}), None)]);
        let relayed = client.try_recv().expect("the client is answered");
        assert_eq!(relayed.result, Some(json!({"from": "target"})));
        rig.mgr.collect_calls_while_halted(REFUSAL);
        assert!(rig.results().is_empty() && client.try_recv().is_err());
        assert_eq!(rig.mgr.halted_answer_deadline(), None);
        rig.assert_nothing_started();
    }

    /// 회수 루프가 먼저 읽어 보관한 응답도 전달한다.
    #[test]
    fn an_answer_held_by_the_retirement_control_reaches_the_caller() {
        let mut rig = Rig::new();
        rig.forward_from_plugin(50, 7);
        rig.answer(50);
        rig.mgr.poll_retirement_control();
        assert!(rig.results().is_empty());
        rig.mgr.collect_calls_while_halted(REFUSAL);
        assert_eq!(rig.results(), [(7, json!({"from": "target"}), None)]);
    }

    /// 대상이 중단 뒤에 끊기면 먼저 보낸 답은 전달하고, 답이 없는 호출은 오류로 끝낸다.
    #[test]
    fn a_target_that_disconnects_after_the_halt_fails_its_calls() {
        let mut rig = Rig::new();
        rig.forward_from_plugin(50, 7);
        rig.forward_from_plugin(51, 8);
        rig.answer(50);
        rig.target_answers = None;
        rig.target_events = None;
        rig.mgr.collect_calls_while_halted(REFUSAL);
        assert_eq!(
            rig.results(),
            [
                (7, json!({"from": "target"}), None),
                (8, serde_json::Value::Null, Some(-32004)),
            ]
        );
        assert!(rig.mgr.pending_requests.is_empty());
    }

    /// 대상의 답을 받은 뒤 부를 hook은 시작하지 않고 대상의 결과를 그대로 전달한다.
    #[test]
    fn a_target_answer_skips_the_post_hook_after_the_halt() {
        let mut rig = Rig::new();
        let (final_caller, client) = local();
        rig.wait(
            50,
            TARGET,
            PendingRequestKind::NamespaceInvokeWithPostHook {
                target_plugin_id: TARGET.into(),
                method: "target.do".into(),
                extension_plugin_id: EXT.into(),
                post_hook_decl: hook(),
                final_caller,
                deadline: later(),
            },
        );
        rig.answer(50);
        rig.mgr.collect_calls_while_halted(REFUSAL);
        let relayed = client.try_recv().expect("the client is answered");
        assert_eq!(relayed.result, Some(json!({"from": "target"})));
        rig.assert_nothing_started();
    }

    /// 이미 시작한 post-hook의 답은 대상의 결과를 호출자에게 보내게 한다.
    #[test]
    fn a_post_hook_answer_after_the_halt_releases_the_target_result() {
        let mut rig = Rig::new();
        let (final_caller, client) = local();
        rig.wait(
            50,
            EXT,
            PendingRequestKind::ExtensionPostIpcHook {
                extension_plugin_id: EXT.into(),
                method: "target.do".into(),
                post_hook_mode: HookMode::Observe,
                target_outcome: TargetOutcome::Ok(json!("kept")),
                final_caller,
                deadline: later(),
            },
        );
        rig.ext_answers.send(answered(50));
        rig.mgr.collect_calls_while_halted(REFUSAL);
        let relayed = client.try_recv().expect("the client is answered");
        assert_eq!(relayed.result, Some(json!("kept")));
    }

    /// 대상을 부르기 전 hook의 답을 기다리던 호출은 대상을 시작하지 않고 거절한다.
    #[test]
    fn a_call_waiting_for_a_pre_hook_is_refused_after_the_halt() {
        let mut rig = Rig::new();
        let (final_caller, client) = local();
        rig.wait(
            50,
            EXT,
            PendingRequestKind::ExtensionPreIpcHook {
                target_plugin_id: TARGET.into(),
                extension_plugin_id: EXT.into(),
                method: "target.do".into(),
                params: json!({}),
                pre_hook_mode: HookMode::Observe,
                final_caller,
                post_hook: None,
                deadline: later(),
            },
        );
        rig.ext_answers.send(answered(50));
        rig.mgr.collect_calls_while_halted(REFUSAL);
        let refused = client.try_recv().expect("the client is answered");
        let error = refused.error.expect("refusal");
        assert_eq!((error.code, error.message.as_str()), (-32000, REFUSAL));
        rig.assert_nothing_started();
    }

    /// 대상이 답하지 않으면 원래 기한에 만료 오류를 받는다.
    #[test]
    fn an_unanswered_call_expires_after_the_halt() {
        let mut rig = Rig::new();
        rig.forward_from_plugin(50, 7);
        if let PendingRequestKind::PluginToPluginNamespace { deadline, .. } =
            &mut rig.mgr.pending_requests.get_mut(&50).unwrap().kind
        {
            *deadline = tasty_utils::test_wait::ago(std::time::Duration::from_secs(1));
        }
        rig.mgr.collect_calls_while_halted(REFUSAL);
        assert_eq!(rig.results(), [(7, serde_json::Value::Null, Some(-32004))]);
        rig.assert_nothing_started();
    }
}
