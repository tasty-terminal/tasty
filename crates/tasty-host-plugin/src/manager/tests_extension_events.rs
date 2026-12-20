//! 확장 상태가 바뀔 때만 `extension.*`를 한 번 알리는지 구독자 쪽에서 확인한다.

use std::sync::Arc;

use serde_json::{Value, json};
use tasty_plugin_manifest::{Manifest, PluginPackage};
use tasty_terminal::waker_factory::NoopWakerFactory;

use crate::manager::{CallerStub, PluginManager};

const TARGET: &str = "com.example.notice_target";
const FIRST: &str = "com.example.notice_a";
const SECOND: &str = "com.example.notice_b";
const WATCHER: &str = "com.example.notice_watcher";

fn package(id: &str, version: &str, requires: Option<&str>) -> PluginPackage {
    let extends = requires.map_or(String::new(), |req| {
        format!(
            "\n[extends]\nplugin_id = \"{TARGET}\"\nversion_req = \"{req}\"\napi_version = \"1.0\"\n"
        )
    });
    let manifest: Manifest = toml::from_str(&format!(
        r#"
manifest_version = 1
id = "{id}"
name = "Notice Fixture"
version = "{version}"
api_version = "1.0"

[entry]
type = "process"
command = "fake-bin"
args = []
{extends}"#
    ))
    .expect("fixture manifest should parse");
    PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/notice-fixture"),
        manifest,
    }
}

fn watched() -> (PluginManager, CallerStub) {
    let mut manager = PluginManager::new(Arc::new(NoopWakerFactory));
    let stub = manager.attach_caller_stub_for_test(WATCHER);
    manager
        .event_bus
        .set_plugin_declarations(WATCHER, vec!["extension.*".into()], vec![]);
    manager
        .event_bus
        .subscribe_plugin(WATCHER, 1, "extension.*".into())
        .expect("subscribes");
    (manager, stub)
}

fn recompute(manager: &mut PluginManager, stub: &CallerStub) -> Vec<(String, Value)> {
    manager.recompute_extensions();
    stub.drain_requests()
        .into_iter()
        .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_EVENT_DISPATCH)
        .map(|(_, params)| {
            let envelope = &params["envelope"];
            (
                envelope["key"].as_str().unwrap_or_default().to_owned(),
                envelope["payload"].clone(),
            )
        })
        .collect()
}

fn activated(id: &str) -> (String, Value) {
    (
        "extension.activated".into(),
        json!({"extension_id": id, "target_id": TARGET}),
    )
}

fn pending(id: &str, reason: &str) -> (String, Value) {
    (
        "extension.pending".into(),
        json!({"extension_id": id, "target_id": TARGET, "reason": reason}),
    )
}

#[test]
fn each_state_change_is_announced_once() {
    let (mut manager, stub) = watched();
    manager.packages.push(package(FIRST, "1.0.0", Some("^1")));
    assert_eq!(
        recompute(&mut manager, &stub),
        [pending(FIRST, "target_missing")]
    );
    assert_eq!(recompute(&mut manager, &stub), []);

    manager.packages.push(package(TARGET, "2.0.0", None));
    assert_eq!(
        recompute(&mut manager, &stub),
        [pending(FIRST, "version_mismatch")]
    );

    manager.packages[1] = package(TARGET, "1.2.0", None);
    assert_eq!(recompute(&mut manager, &stub), [activated(FIRST)]);
    // 대상의 호환되는 판올림은 확장의 상태를 바꾸지 않는다.
    manager.packages[1] = package(TARGET, "1.3.0", None);
    assert_eq!(recompute(&mut manager, &stub), []);

    manager.packages.push(package(SECOND, "1.0.0", Some("^1")));
    assert_eq!(
        recompute(&mut manager, &stub),
        [(
            "extension.conflict".into(),
            json!({"extension_id": SECOND, "target_id": TARGET, "conflicting_id": FIRST})
        )]
    );

    // 끈 확장은 알리지 않고, 뒤에 있던 확장이 활성이 된다.
    manager.config.disable(FIRST);
    assert_eq!(recompute(&mut manager, &stub), [activated(SECOND)]);
    manager.config.disable(SECOND);
    assert_eq!(recompute(&mut manager, &stub), []);
    manager.config.enable(SECOND);
    assert_eq!(recompute(&mut manager, &stub), [activated(SECOND)]);

    manager.config.disable(TARGET);
    assert_eq!(
        recompute(&mut manager, &stub),
        [pending(SECOND, "target_disabled")]
    );
}
