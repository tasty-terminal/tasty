//! popup 인스턴스 노드 키와 앱 전역 선언 색인: 송신 수락 때 할당, 소유 키 한 번 이동, 같은 선언 다시
//! 열기, 송신 실패, 낡은 열기 실패, 무통지 정리.

use std::sync::Arc;

use serde_json::json;
use tasty_plugin_protocol::popup_decl::PopupDecl;
use tasty_plugin_protocol::popup_spec::PopupDeclSpec;
use tasty_terminal::waker_factory::NoopWakerFactory;

use super::{FailedPopupOpen, PluginManager};
use crate::process::{PluginProcess, RequestTap};
use crate::protocol::{METHOD_POPUP_CLOSED, METHOD_POPUP_OPEN, PluginRequest, PluginResponse};

const PLUGIN: &str = "com.example.viewer";
const POPUP: &str = "confirm";

fn manager() -> (PluginManager, RequestTap) {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    let manifest: tasty_plugin_manifest::Manifest = toml::from_str(&format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Viewer"
version = "0.0.1"
api_version = "{}"

[entry]
type = "process"
command = "echo"
args = []
"#,
        tasty_plugin_manifest::HOST_API_VERSION
    ))
    .expect("manifest parses");
    mgr.set_packages_for_tests(vec![crate::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/viewer"),
        manifest,
    }]);
    let (process, tap) = PluginProcess::stub_with_request_rx(PLUGIN);
    mgr.processes.insert(PLUGIN.to_string(), process);
    let decl: PopupDecl = serde_json::from_value::<PopupDeclSpec>(
        json!({ "scope_kind": "surface", "size": { "width": 360, "height": 150 } }),
    )
    .expect("spec")
    .to_decl();
    mgr.declare_popup(PLUGIN, POPUP, decl).expect("declare");
    (mgr, tap)
}

fn drain(tap: &RequestTap) -> Vec<PluginRequest> {
    std::iter::from_fn(|| tap.try_recv().ok()).collect()
}

fn answer_error(mgr: &mut PluginManager, req: &PluginRequest) {
    mgr.handle_plugin_response(
        PLUGIN,
        PluginResponse {
            id: req.id,
            result: None,
            error: Some("no such popup".into()),
            error_code: None,
        },
    );
}

/// 실제 열기로 만든 인스턴스 메타를 복사하고 그 인스턴스는 무통지로 지운다.
fn plugin_popup(mgr: &mut PluginManager) -> super::PopupInstance {
    let iid = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    let inst = mgr.popup_instance(iid).cloned().unwrap();
    mgr.forget_popup_instance(iid);
    inst
}

/// 송신이 받아들여진 열기만 키를 받고, 소유 키는 한 번만 꺼낼 수 있다. 같은 선언 다시 열기는 같은 id 와
/// 키를 돌려주고 `popup.open` 을 다시 보내지 않으며 새 소유 키를 만들지 않는다.
#[test]
fn an_accepted_open_gets_one_key_and_a_reopen_reuses_it() {
    let (mut mgr, tap) = manager();
    let iid = mgr
        .open_popup_instance(PLUGIN, POPUP, json!({}))
        .expect("opens");
    let key = mgr.popup_node_key(iid).expect("key after the send");
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(key));
    assert_eq!(mgr.find_open_popup_instance(PLUGIN, POPUP), Some(iid));

    let owned = mgr.take_popup_node_key(iid).expect("owned key moves once");
    assert_eq!(owned.get(), key);
    assert!(mgr.take_popup_node_key(iid).is_none());
    assert_eq!(mgr.popup_node_key(iid), Some(key), "읽기 키는 남는다");

    let again = mgr.open_popup_instance(PLUGIN, POPUP, json!({}));
    assert_eq!(again, Some(iid));
    assert!(mgr.take_popup_node_key(iid).is_none());
    let sent: Vec<_> = drain(&tap).into_iter().map(|r| r.method).collect();
    assert_eq!(sent, [METHOD_POPUP_OPEN], "다시 열기는 popup.open 0번");
    assert_eq!(mgr.popup_keys.instance_len(), 1);
    assert_eq!(mgr.popup_keys.decl_len(), 1);
}

/// 닫은 뒤 같은 선언을 다시 열면 새 id 와 새 키를 받고 `popup.open` 을 한 번 보낸다.
#[test]
fn a_reopen_after_close_gets_a_new_instance_and_key() {
    let (mut mgr, tap) = manager();
    let first = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    let first_key = mgr.popup_node_key(first).unwrap();
    mgr.close_popup_instance(
        first,
        tasty_plugin_protocol::PopupCloseReason::PluginRequest,
    );
    assert!(mgr.popup_node_key(first).is_none());
    assert!(mgr.popup_decl_node_key(PLUGIN, POPUP).is_none());
    assert!(mgr.find_open_popup_instance(PLUGIN, POPUP).is_none());

    let second = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    assert_ne!(second, first);
    let second_key = mgr.popup_node_key(second).unwrap();
    assert_ne!(second_key, first_key);
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(second_key));
    let sent: Vec<_> = drain(&tap).into_iter().map(|r| r.method).collect();
    assert_eq!(
        sent,
        [METHOD_POPUP_OPEN, METHOD_POPUP_CLOSED, METHOD_POPUP_OPEN]
    );
}

/// 송신이 실패한 열기는 키도 색인 항목도 남기지 않고, 실패 기록도 만들지 않는다.
#[test]
fn a_send_failure_leaves_no_key_and_no_index_entry() {
    let (mut mgr, tap) = manager();
    drop(tap);
    assert!(mgr.open_popup_instance(PLUGIN, POPUP, json!({})).is_none());
    assert_eq!(mgr.popup_instances().count(), 0);
    assert_eq!(mgr.popup_keys.instance_len(), 0);
    assert_eq!(mgr.popup_keys.decl_len(), 0);
    assert!(mgr.take_failed_popup_open_records().is_empty());

    // 대조: 같은 매니저에 살아 있는 수신단을 다시 붙이면 열기가 키 하나를 남긴다.
    let (process, _tap) = PluginProcess::stub_with_request_rx(PLUGIN);
    mgr.processes.insert(PLUGIN.to_string(), process);
    let iid = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    assert!(mgr.popup_node_key(iid).is_some());
    assert_eq!(mgr.popup_keys.instance_len(), 1);
}

/// 열기 오류는 그 자리에서 선언을 중복 조회에서 빼고, 실패 기록에 옛 키를 싣는다. 같은 루프의 재요청은
/// 새 인스턴스·새 키를 받고, 실패 기록을 꺼내도 새 항목은 그대로다.
#[test]
fn an_open_failure_drops_the_declaration_at_once_and_keeps_the_new_open() {
    let (mut mgr, tap) = manager();
    let old = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    let old_key = mgr.popup_node_key(old).unwrap();
    let req = tap.try_recv().unwrap();
    answer_error(&mut mgr, &req);
    assert!(mgr.find_open_popup_instance(PLUGIN, POPUP).is_none());
    assert!(mgr.popup_node_key(old).is_none());

    let new = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    let new_key = mgr.popup_node_key(new).unwrap();
    assert_ne!(new, old);
    assert_eq!(
        mgr.take_failed_popup_open_records(),
        [FailedPopupOpen {
            instance_id: old,
            key: Some(old_key),
        }]
    );
    assert!(
        mgr.take_failed_popup_opens().is_empty(),
        "같은 기록을 비운다"
    );
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(new_key));
    assert_eq!(mgr.find_open_popup_instance(PLUGIN, POPUP), Some(new));
}

/// 닫고 다시 연 뒤 도착한 옛 열기의 오류 응답은 새 인스턴스·키·색인을 건드리지 않고 실패 기록도 남기지
/// 않는다.
#[test]
fn a_stale_open_failure_touches_only_the_old_instance() {
    let (mut mgr, tap) = manager();
    let old = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    let old_req = tap.try_recv().unwrap();
    mgr.close_popup_instance(old, tasty_plugin_protocol::PopupCloseReason::Escape);
    let new = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    let new_key = mgr.popup_node_key(new).unwrap();

    answer_error(&mut mgr, &old_req);
    assert!(mgr.take_failed_popup_open_records().is_empty());
    assert_eq!(mgr.popup_node_key(new), Some(new_key));
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(new_key));
    assert_eq!(mgr.find_open_popup_instance(PLUGIN, POPUP), Some(new));
    assert!(mgr.popup_instance(new).is_some());
}

/// 무통지 정리는 `popup.closed` 를 보내지 않고 인스턴스·키·색인·mesh 프레임을 함께 걷는다. 대조로 일반
/// 닫기는 `popup.closed` 를 한 번 보낸다.
#[test]
fn forgetting_an_instance_sends_nothing_and_releases_its_mesh() {
    let (mut mgr, tap) = manager();
    let iid = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    mgr.popup_mesh_frames.insert(
        iid,
        super::EguiMeshFrame {
            plugin_id: PLUGIN.into(),
            buffer_id: tasty_plugin_protocol::SharedBufferId(9),
            generation: 1,
            frame_seq: 1,
            full_textures: true,
            byte_len: 0,
            ime_cursor: None,
            banner_body_cut: None,
        },
    );
    // 앞서 보낸 popup.open 은 이 단정의 대상이 아니라 비운다.
    let _ = drain(&tap);
    mgr.forget_popup_instance(iid);
    assert!(drain(&tap).is_empty(), "popup.closed 0번");
    assert!(mgr.popup_instance(iid).is_none());
    assert!(mgr.popup_mesh_frame(iid).is_none());
    assert!(mgr.popup_node_key(iid).is_none());
    assert!(mgr.popup_decl_node_key(PLUGIN, POPUP).is_none());
    assert!(mgr.take_failed_popup_open_records().is_empty());

    let other = mgr.open_popup_instance(PLUGIN, POPUP, json!({})).unwrap();
    // 앞서 보낸 popup.open 은 이 단정의 대상이 아니라 비운다.
    let _ = drain(&tap);
    mgr.close_popup_instance(other, tasty_plugin_protocol::PopupCloseReason::Escape);
    let sent: Vec<_> = drain(&tap).into_iter().map(|r| r.method).collect();
    assert_eq!(sent, [METHOD_POPUP_CLOSED]);
}

/// 시험 주입도 실제 열기처럼 키를 받고 색인에 오른다. 같은 선언을 둘 주입하면 색인이 가리키는 쪽을 닫았을
/// 때 남은 쪽으로 다시 채운다. keyed 조회는 주입한 메타를 그대로 돌려준다.
#[test]
fn injected_instances_get_keys_and_stay_indexed() {
    let (mut mgr, _tap) = manager();
    let meta = plugin_popup(&mut mgr);
    assert_eq!(mgr.popup_keys.instance_len(), 0);
    mgr.insert_popup_instance_for_test(10, meta.clone());
    mgr.insert_popup_instance_for_test(11, meta.clone());
    let k10 = mgr.popup_node_key(10).unwrap();
    let k11 = mgr.popup_node_key(11).unwrap();
    assert_ne!(k10, k11);
    assert_eq!(mgr.find_open_popup_instance(PLUGIN, POPUP), Some(10));
    assert_eq!(
        mgr.popup_instance(11).map(|i| i.popup_id.as_str()),
        Some(POPUP)
    );
    assert!(mgr.popup_instance(12).is_none());

    mgr.forget_popup_instance(10);
    assert_eq!(mgr.find_open_popup_instance(PLUGIN, POPUP), Some(11));
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(k11));

    // 같은 id 로 다시 주입하면 옛 키를 버리고 새 키를 받는다.
    mgr.insert_popup_instance_for_test(11, meta);
    let again = mgr.popup_node_key(11).unwrap();
    assert_ne!(again, k11);
    assert_eq!(mgr.popup_keys.instance_len(), 1);
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(again));
}

/// 선언 색인은 키 하나만 들고 열린 id 는 그 키에서 얻는다. 색인이 가리키지 않는 인스턴스를 지워도 색인은
/// 그대로이고, 키 → id 대응도 지운 쪽만 빠진다.
#[test]
fn the_declaration_index_holds_one_key_and_the_id_follows_from_it() {
    let (mut mgr, _tap) = manager();
    let meta = plugin_popup(&mut mgr);
    mgr.insert_popup_instance_for_test(20, meta.clone());
    mgr.insert_popup_instance_for_test(21, meta);
    let k20 = mgr.popup_node_key(20).unwrap();
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(k20));

    mgr.forget_popup_instance(21);
    assert_eq!(mgr.popup_decl_node_key(PLUGIN, POPUP), Some(k20));
    assert_eq!(mgr.find_open_popup_instance(PLUGIN, POPUP), Some(20));
    assert_eq!(mgr.popup_keys.instance_len(), 1);
    assert_eq!(mgr.popup_keys.decl_len(), 1);

    mgr.close_popup_instance(20, tasty_plugin_protocol::PopupCloseReason::HostShutdown);
    assert_eq!(mgr.popup_keys.instance_len(), 0);
    assert_eq!(mgr.popup_keys.decl_len(), 0);
    assert!(mgr.find_open_popup_instance(PLUGIN, POPUP).is_none());
}
