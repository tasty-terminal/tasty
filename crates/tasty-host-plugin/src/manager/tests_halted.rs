//! 저널이 중단된 뒤의 이벤트 수거: 호출은 거절하도록 넘기고 버퍼 반환과 연결 끊김만 정리한다.

use std::sync::Arc;

use serde_json::json;
use tasty_plugin_protocol::{PluginEvent, SharedBufferId};
use tasty_terminal::waker_factory::NoopWakerFactory;

use super::{EguiMeshFrame, PluginManager};
use crate::process::{EventFeed, PluginProcess, RequestTap};

const ENDED: &str = "com.example.ended";
const RUNNING: &str = "com.example.running";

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
    mgr.collect_calls_while_halted();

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
    mgr.collect_calls_while_halted();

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
    mgr.collect_calls_while_halted();
    assert!(mgr.take_stopped_owners().is_empty());
}
