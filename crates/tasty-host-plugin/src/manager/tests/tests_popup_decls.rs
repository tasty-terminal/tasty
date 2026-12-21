//! 실행 중 팝업 선언: 등록 검사, 매니페스트보다 먼저 쓰는 조회, 프로세스 정리, 옛 인스턴스 표에 여는 값.

use std::sync::Arc;

use serde_json::json;
use tasty_plugin_protocol::popup_decl::{PopupDecl, PopupScopeKind};
use tasty_plugin_protocol::popup_spec::PopupDeclSpec;
use tasty_terminal::waker_factory::NoopWakerFactory;

use super::PluginManager;
use crate::process::{PluginProcess, RequestTap};

const PLUGIN: &str = "com.example.viewer";

/// 매니저와 stub 수신단. 수신단을 놓으면 `popup.open` 송신이 끊겨 열기가 실패한다.
fn manager_with(popups: &str, api: &str) -> (PluginManager, RequestTap) {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    let manifest: tasty_plugin_manifest::Manifest = toml::from_str(&format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Viewer"
version = "0.0.1"
api_version = "{api}"

[entry]
type = "process"
command = "echo"
args = []
{popups}
"#
    ))
    .expect("manifest parses");
    mgr.set_packages_for_tests(vec![crate::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/viewer"),
        manifest,
    }]);
    let (process, tap) = PluginProcess::stub_with_request_rx(PLUGIN);
    mgr.processes.insert(PLUGIN.to_string(), process);
    (mgr, tap)
}

fn manager() -> (PluginManager, RequestTap) {
    manager_with("", tasty_plugin_manifest::HOST_API_VERSION)
}

fn decl(spec: serde_json::Value) -> PopupDecl {
    serde_json::from_value::<PopupDeclSpec>(spec)
        .expect("spec")
        .to_decl()
}

fn surface_decl() -> PopupDecl {
    decl(json!({ "scope_kind": "surface", "size": { "width": 360, "height": 150 } }))
}

#[test]
fn legacy_api_one_can_open_both_kinds_of_dynamic_ui() {
    use tasty_plugin_protocol::{BannerDecl, BannerTarget};
    let (mut mgr, _tap) = manager_with("", "1");
    mgr.declare_popup(PLUGIN, "confirm", surface_decl())
        .unwrap();
    mgr.open_popup_instance(PLUGIN, "confirm", json!({"surface_id": 7}))
        .unwrap();
    let decl: BannerDecl =
        serde_json::from_value(json!({"scope_kind":"pane","ttl_seconds":3})).unwrap();
    mgr.declare_banner(PLUGIN, "notice", decl).unwrap();
    assert!(mgr.send_banner_open(PLUGIN, "notice", BannerTarget::Pane(10), 1, 7));
}

#[test]
fn a_plugin_without_manifest_popups_declares_and_opens_one() {
    let (mut mgr, _tap) = manager();
    assert!(mgr.popup_decl(PLUGIN, "confirm").is_none());
    mgr.declare_popup(PLUGIN, "confirm", surface_decl())
        .expect("declare");
    assert_eq!(mgr.popup_decl(PLUGIN, "confirm"), Some(surface_decl()));
    assert!(
        mgr.plugin_surface_popup_ids()
            .contains(&format!("{PLUGIN}/confirm"))
    );
    let iid = mgr
        .open_popup_instance(PLUGIN, "confirm", json!({ "surface_id": 7 }))
        .expect("opens");
    // 범위 대상은 매니저가 아니라 호스트 View 가 이 키로 붙인 노드가 든다.
    assert!(mgr.take_popup_node_key(iid).is_some());
    let (_, inst) = mgr
        .popup_instances()
        .find(|(id, _)| *id == iid)
        .expect("instance");
    let size = inst.contribute.size_hint.expect("size");
    assert_eq!((size.width, size.height), (360, 150));
    assert_eq!(
        inst.contribute.scope,
        tasty_plugin_manifest::PopupScopeDecl::Surface
    );
    // 기본 선언의 바깥 클릭은 포커스 해제라 렌더러에서는 닫지 않는다.
    assert!(!inst.contribute.dismiss_on_outside_click);
}

/// 덮음·좁은 범위·Esc·키 선언은 여는 인스턴스까지 그대로 간다. 매니페스트 선언은 기본값이고 키는 `Text`다.
#[test]
fn the_layout_of_a_run_time_declaration_reaches_the_instance() {
    use tasty_plugin_protocol::popup_decl::{PopupEscape, PopupFit, PopupKeyboard};
    let (mut mgr, _tap) = manager();
    let layout_decl = decl(json!({
        "scope_kind": "surface", "size": { "width": 360, "height": 150 },
        "covers_scope": false, "fit": "shrink", "scope_inset": false, "escape": "ignore",
        "keyboard": "none"
    }));
    mgr.declare_popup(PLUGIN, "confirm", layout_decl)
        .expect("declare");
    let iid = mgr
        .open_popup_instance(PLUGIN, "confirm", json!({ "surface_id": 7 }))
        .expect("opens");
    let (_, inst) = mgr
        .popup_instances()
        .find(|(id, _)| *id == iid)
        .expect("instance");
    let layout = inst.contribute.layout;
    assert!(!layout.covers_scope);
    assert_eq!(layout.fit, PopupFit::Shrink);
    assert!(!layout.scope_inset);
    assert_eq!(layout.escape, PopupEscape::Ignore);
    assert_eq!(layout.keyboard, PopupKeyboard::None);
    assert_eq!(inst.contribute.to_decl().keyboard, PopupKeyboard::None);
    assert_eq!(layout, tasty_plugin_manifest::PopupLayout::of(&layout_decl));
    assert_eq!(
        tasty_plugin_manifest::PopupLayout::default(),
        tasty_plugin_manifest::PopupLayout {
            keyboard: PopupKeyboard::Text,
            ..tasty_plugin_manifest::PopupLayout::of(&PopupDecl::new(
                PopupScopeKind::Window,
                tasty_plugin_manifest::DEFAULT_POPUP_SIZE
            ))
        }
    );
}

#[test]
fn only_the_running_plugin_can_register_its_popup() {
    let (mut mgr, _tap) = manager_with(
        r#"
[[contributes.popup]]
id = "viewer"
trigger = { kind = "ipc" }
size_hint = { width = 480, height = 360 }
"#,
        tasty_plugin_manifest::HOST_API_VERSION,
    );
    assert!(mgr.popup_decl(PLUGIN, "viewer").is_none());
    assert!(mgr.declared_popup_keys().is_empty());
    assert!(
        mgr.open_popup_instance(PLUGIN, "viewer", json!({}))
            .is_none()
    );
    assert!(mgr.plugin_surface_popup_ids().is_empty());

    mgr.declare_popup(PLUGIN, "viewer", surface_decl())
        .expect("declare");
    assert_eq!(mgr.popup_decl(PLUGIN, "viewer"), Some(surface_decl()));
    assert_eq!(mgr.declared_popup_keys().len(), 1);
    assert!(
        mgr.plugin_surface_popup_ids()
            .contains(&format!("{PLUGIN}/viewer"))
    );
}

#[test]
fn invalid_declarations_are_refused() {
    let (mut mgr, _tap) = manager();
    let err = mgr
        .declare_popup(PLUGIN, "Bad_Id", surface_decl())
        .expect_err("bad id");
    assert!(err.contains("invalid popup id"), "{err}");
    let err = mgr
        .declare_popup(
            PLUGIN,
            "zero",
            decl(json!({ "scope_kind": "window", "size": { "width": 0, "height": 10 } })),
        )
        .expect_err("zero size");
    assert!(err.contains("positive"), "{err}");
    let err = mgr
        .declare_popup(
            PLUGIN,
            "point",
            decl(json!({
                "scope_kind": "window",
                "size": { "width": 10, "height": 10 },
                "anchor": "at_point"
            })),
        )
        .expect_err("at_point");
    assert!(err.contains("at_point"), "{err}");
    let err = mgr
        .declare_popup("com.example.absent", "p", surface_decl())
        .expect_err("not running");
    assert!(err.contains("not running"), "{err}");
    assert!(mgr.declared_popup_keys().is_empty());
}

#[test]
fn an_older_api_version_cannot_declare() {
    let (mut mgr, _tap) = manager_with("", "0.0.0-old");
    let err = mgr
        .declare_popup(PLUGIN, "confirm", surface_decl())
        .expect_err("api mismatch");
    assert!(err.contains("api_version"), "{err}");
}

#[test]
fn forgetting_the_process_drops_its_declarations() {
    let (mut mgr, _tap) = manager();
    mgr.declare_popup(PLUGIN, "confirm", surface_decl())
        .expect("declare");
    mgr.forget_plugin_runtime(PLUGIN, "test");
    assert!(mgr.popup_decl(PLUGIN, "confirm").is_none());
}

#[test]
fn a_layout_popup_requires_an_explicit_target_for_its_first_open() {
    let (mut mgr, _tap) = manager();
    mgr.declare_popup(
        PLUGIN,
        "pane-note",
        decl(json!({ "scope_kind": "pane", "size": { "width": 10, "height": 10 } })),
    )
    .expect("pane scope is a valid declaration");
    assert!(
        mgr.open_popup_instance(PLUGIN, "pane-note", serde_json::Value::Null)
            .is_none()
    );
    assert_eq!(mgr.popup_instances().count(), 0);
    let id = mgr
        .open_targeted_popup_instance(PLUGIN, "pane-note", json!({}))
        .unwrap();
    let instance = mgr.popup_instance(id).unwrap();
    assert_eq!(
        instance.contribute.scope,
        tasty_plugin_manifest::PopupScopeDecl::Pane
    );
    assert_eq!(
        mgr.open_targeted_popup_instance(PLUGIN, "pane-note", json!({})),
        Some(id)
    );
    assert_eq!(mgr.popup_instances().count(), 1);
}

#[test]
fn an_open_instance_keeps_the_declaration_it_opened_with() {
    let (mut mgr, _tap) = manager();
    mgr.declare_popup(PLUGIN, "confirm", surface_decl())
        .expect("declare");
    let iid = mgr
        .open_popup_instance(PLUGIN, "confirm", serde_json::Value::Null)
        .expect("opens");
    mgr.declare_popup(
        PLUGIN,
        "confirm",
        decl(json!({ "scope_kind": "surface", "size": { "width": 500, "height": 300 } })),
    )
    .expect("redeclare");
    let (_, inst) = mgr
        .popup_instances()
        .find(|(id, _)| *id == iid)
        .expect("instance");
    assert_eq!(inst.contribute.size_hint.expect("size").width, 360);
}

#[test]
fn a_column_declaration_opens_at_the_center_until_the_renderer_draws_columns() {
    let (mut mgr, _tap) = manager();
    mgr.declare_popup(
        PLUGIN,
        "notice",
        decl(json!({
            "scope_kind": "window",
            "size": { "width": 320, "height": 120 },
            "anchor": "column"
        })),
    )
    .expect("a column anchor is a valid plugin declaration");
    let iid = mgr
        .open_popup_instance(PLUGIN, "notice", serde_json::Value::Null)
        .expect("opens");
    let (_, inst) = mgr
        .popup_instances()
        .find(|(id, _)| *id == iid)
        .expect("instance");
    assert_eq!(
        inst.contribute.anchor,
        tasty_plugin_manifest::PopupAnchor::ScreenCenter
    );
}

/// `popup.open` 을 보내지 못하면(연결 종료·송신 큐 포화) 인스턴스를 남기지 않는다. 남으면 호스트가 그 인스턴스에
/// 포커스를 주어 뒤 글자를 삼킨다.
#[test]
fn a_popup_open_that_cannot_be_sent_leaves_no_instance() {
    let (mut mgr, tap) = manager();
    mgr.declare_popup(PLUGIN, "confirm", surface_decl())
        .expect("declare");
    drop(tap);
    assert!(
        mgr.open_popup_instance(PLUGIN, "confirm", serde_json::Value::Null)
            .is_none()
    );
    assert_eq!(mgr.popup_instances().count(), 0);

    let (full, _full_tap) = PluginProcess::stub_with_request_rx_capacity(PLUGIN, 1);
    mgr.processes.insert(PLUGIN.to_string(), full);
    mgr.declare_popup(PLUGIN, "other", surface_decl())
        .expect("declare");
    let first = mgr
        .open_popup_instance(PLUGIN, "confirm", serde_json::Value::Null)
        .expect("the first open fills the queue");
    assert!(
        mgr.open_popup_instance(PLUGIN, "other", serde_json::Value::Null)
            .is_none(),
        "포화된 큐에 넣지 못한 열기는 실패다"
    );
    let left: Vec<u64> = mgr.popup_instances().map(|(id, _)| id).collect();
    assert_eq!(left, [first]);
    assert!(mgr.take_failed_popup_opens().is_empty());
}

/// plugin 이 `popup.open` 에 오류로 답하면 인스턴스를 지우고 호스트가 풀 수 있게 한 번 알린다.
#[test]
fn an_error_answer_to_popup_open_removes_the_instance() {
    let (mut mgr, tap) = manager();
    mgr.declare_popup(PLUGIN, "confirm", surface_decl())
        .expect("declare");
    let iid = mgr
        .open_popup_instance(PLUGIN, "confirm", serde_json::Value::Null)
        .expect("opens");
    let req = tap.try_recv().expect("popup.open was sent");
    assert_eq!(req.method, crate::protocol::METHOD_POPUP_OPEN);
    mgr.handle_plugin_response(
        PLUGIN,
        crate::protocol::PluginResponse {
            id: req.id,
            result: None,
            error: Some("no such popup".into()),
            error_code: None,
        },
    );
    assert_eq!(mgr.popup_instances().count(), 0);
    assert_eq!(mgr.take_failed_popup_opens(), [iid]);
    assert!(mgr.take_failed_popup_opens().is_empty(), "한 번만 알린다");
}

#[test]
fn runtime_banner_declarations_are_local_to_the_process_and_snapshot_on_open() {
    use tasty_plugin_protocol::{BannerDecl, BannerTarget};
    let (mut mgr, _tap) = manager();
    let decl: BannerDecl =
        serde_json::from_value(json!({"scope_kind":"pane","ttl_seconds":3})).unwrap();
    assert!(mgr.declare_banner(PLUGIN, "Bad_Id", decl).is_err());
    assert!(mgr.declare_banner("other", "notice", decl).is_err());
    mgr.declare_banner(PLUGIN, "notice", decl).unwrap();
    assert!(
        mgr.banner_decl(PLUGIN, "notice", BannerTarget::Tab(10))
            .is_none()
    );
    let target = BannerTarget::Pane(10);
    let snapshot = mgr.banner_decl(PLUGIN, "notice", target).unwrap();
    assert!(mgr.send_banner_open(PLUGIN, "notice", target, 1, 7));
    assert!(!mgr.send_banner_open(PLUGIN, "notice", target, 2, 7));
    mgr.declare_banner(
        PLUGIN,
        "notice",
        BannerDecl {
            ttl_seconds: None,
            ..decl
        },
    )
    .unwrap();
    assert_eq!(snapshot, decl);
    assert_eq!(
        mgr.banner_decl(PLUGIN, "notice", target)
            .unwrap()
            .ttl_seconds,
        None
    );
    assert!(mgr.send_banner_open(PLUGIN, "notice", target, 2, 8));
    assert_eq!(mgr.banner_window(7), Some(1));
    assert!(mgr.owns_banner(PLUGIN, 7));
    assert!(!mgr.owns_banner("other", 7));
    mgr.close_banner_instance(7, tasty_plugin_protocol::BannerCloseReason::ScopeGone);
    assert_eq!(mgr.banner_window(7), None);
    assert_eq!(mgr.banner_window(8), Some(2));
    mgr.forget_plugin_runtime(PLUGIN, "stopped");
    assert_eq!(mgr.take_retired_banners(), [(2, 8)]);
    assert_eq!(mgr.banner_window(8), None);
    assert!(mgr.banner_decl(PLUGIN, "notice", target).is_none());
}

#[test]
fn banner_rejects_invalid_dimensions_or_window_scope_and_failed_sends() {
    use tasty_plugin_protocol::{BannerDecl, BannerTarget};
    for value in [
        json!({"scope_kind":"view"}),
        json!({"scope_kind":"window"}),
        json!({"scope_kind":"surface","ttl_seconds":0}),
        json!({"scope_kind":"tab","size_hint":{"height":0}}),
    ] {
        assert!(serde_json::from_value::<BannerDecl>(value).is_err());
    }
    let (mut mgr, tap) = manager();
    let decl = serde_json::from_value(json!({"scope_kind":"workspace"})).unwrap();
    mgr.declare_banner(PLUGIN, "notice", decl).unwrap();
    drop(tap);
    assert!(!mgr.send_banner_open(PLUGIN, "notice", BannerTarget::Workspace(2), 1, 7));
    assert_eq!(mgr.banner_window(7), None);
}

#[test]
fn only_the_live_input_callback_or_host_command_can_open_a_banner() {
    use tasty_plugin_protocol::{PluginResponse, RawInputEventWire, SurfaceSetContextParams};
    let (mut mgr, tap) = manager();
    let mut context = SurfaceSetContextParams {
        surface_id: 3,
        ..Default::default()
    };
    context
        .raw_input
        .events
        .push(RawInputEventWire::PointerMoved { x: 2.0, y: 1.0 });
    mgr.send_surface_set_context(PLUGIN, &context);
    let motion = tap.try_recv().unwrap().id;
    assert!(!mgr.has_banner_input(PLUGIN, Some(motion)));
    context.raw_input.events.push(RawInputEventWire::Key {
        key: "Enter".into(),
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    });
    mgr.send_surface_set_context(PLUGIN, &context);
    let id = tap.try_recv().unwrap().id;
    assert!(mgr.has_banner_input(PLUGIN, Some(id)));
    assert!(!mgr.has_banner_input("other", Some(id)));
    assert!(!mgr.has_banner_input(PLUGIN, None));
    mgr.handle_plugin_response(
        PLUGIN,
        PluginResponse {
            id,
            result: Some(json!({})),
            error: None,
            error_code: None,
        },
    );
    assert!(!mgr.has_banner_input(PLUGIN, Some(id)));
    mgr.send_command_invoke(PLUGIN, 3, "show");
    let command = tap.try_recv().unwrap().id;
    assert!(mgr.has_banner_input(PLUGIN, Some(command)));
    mgr.forget_plugin_runtime(PLUGIN, "restart");
    assert!(!mgr.has_banner_input(PLUGIN, Some(command)));
}

#[test]
fn a_key_focus_move_can_open_a_banner_while_its_callback_runs() {
    use tasty_plugin_protocol::EventScope;
    let (mut mgr, tap) = manager();
    let payload = json!({ "surface_id": 3, "prev_surface_id": null });
    mgr.emit_host_event_to_plugin(PLUGIN, "surface.focused", &payload, EventScope::System);
    let focus = tap.try_recv().unwrap().id;
    assert!(mgr.has_banner_input(PLUGIN, Some(focus)));
    assert!(!mgr.has_banner_input("other", Some(focus)));
    mgr.emit_host_event_to_plugin(
        PLUGIN,
        "surface.title_changed",
        &payload,
        EventScope::System,
    );
    let title = tap.try_recv().unwrap().id;
    assert!(!mgr.has_banner_input(PLUGIN, Some(title)));
}

#[test]
fn banner_click_requires_a_matching_press_and_cannot_be_reused() {
    use tasty_plugin_protocol::{PointerButtonWire, RawInputEventWire, SurfaceSetContextParams};
    let (mgr, tap) = manager();
    let input = |surface_id, pressed| {
        let mut ctx = SurfaceSetContextParams {
            surface_id,
            ..Default::default()
        };
        ctx.raw_input.events.push(RawInputEventWire::PointerButton {
            x: 1.,
            y: 1.,
            button: PointerButtonWire::Primary,
            pressed,
            modifiers: Default::default(),
        });
        mgr.send_surface_set_context(PLUGIN, &ctx);
        mgr.has_banner_input(PLUGIN, Some(tap.try_recv().unwrap().id))
    };
    assert!(!input(1, false));
    assert!(input(1, true));
    assert!(!input(2, false));
    assert!(input(2, true));
    assert!(input(2, false));
    assert!(!input(2, false));
}

#[test]
fn stopped_owner_releases_both_kinds_of_ui_once() {
    use tasty_plugin_protocol::{BannerDecl, BannerTarget};
    let (mut mgr, _tap) = manager();
    mgr.declare_popup(PLUGIN, "confirm", surface_decl())
        .unwrap();
    let popup = mgr
        .open_popup_instance(PLUGIN, "confirm", json!({"surface_id": 7}))
        .unwrap();
    let decl: BannerDecl =
        serde_json::from_value(json!({"scope_kind":"pane","ttl_seconds":3})).unwrap();
    mgr.declare_banner(PLUGIN, "notice", decl).unwrap();
    assert!(mgr.send_banner_open(PLUGIN, "notice", BannerTarget::Pane(10), 1, 7));
    mgr.stop_owner("com.other");
    assert!(mgr.popup_instance(popup).is_some());
    mgr.stop_owner(PLUGIN);
    mgr.stop_owner(PLUGIN);
    assert!(mgr.popup_instance(popup).is_none());
    assert!(
        mgr.banner_decl(PLUGIN, "notice", BannerTarget::Pane(10))
            .is_none()
    );
    assert!(mgr.popup_decl(PLUGIN, "confirm").is_none());
    assert_eq!(mgr.take_retired_banners().len(), 1);
    assert_eq!(mgr.take_stopped_owners()[PLUGIN], vec![popup]);
    assert!(mgr.take_stopped_owners().is_empty());
}
