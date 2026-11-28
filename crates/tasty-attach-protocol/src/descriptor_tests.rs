//! descriptor의 wire 형식 시험. 기대값의 키는 글자로 적어 struct와 상수의 이름 변경을 함께 잡는다.

use super::AttachedWorkspaceDescriptor;
use crate::{
    DESCRIPTOR_CAPABILITIES, DESCRIPTOR_PATH_SYNTAX, DESCRIPTOR_PTY_INPUT, PATH_SYNTAX_WINDOWS,
    PTY_INPUT_VT,
};
use serde_json::json;

fn sample() -> AttachedWorkspaceDescriptor {
    AttachedWorkspaceDescriptor {
        workspace_id: 7,
        name: "work".to_string(),
        tree: json!({"kind": "leaf", "pane": 1}),
        surfaces: vec![json!({"remote_id": 3, "role": "terminal", "cols": 80, "rows": 24})],
        stream_capabilities: vec!["ipc.stream.resize-ack".to_string()],
        pty_input: "win32-console".to_string(),
        path_syntax: Some("windows".to_string()),
    }
}

#[test]
fn a_descriptor_serializes_to_the_wire_keys() {
    let value = serde_json::to_value(sample()).expect("descriptor serializes");
    assert_eq!(
        value,
        json!({
            "event": "attached_workspace",
            "workspace_id": 7,
            "name": "work",
            "tree": {"kind": "leaf", "pane": 1},
            "surfaces": [{"remote_id": 3, "role": "terminal", "cols": 80, "rows": 24}],
            "stream_capabilities": ["ipc.stream.resize-ack"],
            "pty_input": "win32-console",
            "path_syntax": "windows",
        })
    );
    assert_eq!(value[DESCRIPTOR_PATH_SYNTAX], json!(PATH_SYNTAX_WINDOWS));
    assert_eq!(
        value[DESCRIPTOR_CAPABILITIES],
        json!(["ipc.stream.resize-ack"])
    );
    assert_eq!(value[DESCRIPTOR_PTY_INPUT], json!("win32-console"));
    assert!(crate::descriptor_wants_win32_console_input(&value));
}

#[test]
fn a_descriptor_reads_back_what_it_writes() {
    let text = serde_json::to_string(&sample()).expect("descriptor serializes");
    let back: AttachedWorkspaceDescriptor = serde_json::from_str(&text).expect("descriptor parses");
    assert_eq!(back, sample());
}

#[test]
fn an_older_server_descriptor_reads_with_no_capabilities_and_vt_input() {
    let older = json!({
        "event": "attached_workspace",
        "workspace_id": 7,
        "name": "work",
        "tree": null,
        "surfaces": [],
    });
    let read: AttachedWorkspaceDescriptor =
        serde_json::from_value(older.clone()).expect("older descriptor parses");
    assert!(read.stream_capabilities.is_empty());
    assert_eq!(read.pty_input, PTY_INPUT_VT);
    assert_eq!(read.path_syntax, None);
    assert!(!crate::descriptor_wants_win32_console_input(&older));
}

#[test]
fn another_event_is_not_a_workspace_descriptor() {
    let mut other = serde_json::to_value(sample()).expect("descriptor serializes");
    other["event"] = json!("attach_error");
    assert!(serde_json::from_value::<AttachedWorkspaceDescriptor>(other.clone()).is_err());
    other
        .as_object_mut()
        .expect("descriptor is an object")
        .remove("event");
    assert!(serde_json::from_value::<AttachedWorkspaceDescriptor>(other).is_err());
}

#[test]
fn every_public_read_of_a_descriptor_checks_the_event() {
    let mut missing = serde_json::to_value(sample()).expect("descriptor serializes");
    missing
        .as_object_mut()
        .expect("descriptor is an object")
        .remove("event");
    let mut other = serde_json::to_value(sample()).expect("descriptor serializes");
    other["event"] = json!("attached");
    for value in [missing, other] {
        let text = value.to_string();
        assert!(
            serde_json::from_str::<AttachedWorkspaceDescriptor>(&text).is_err(),
            "from_str {text}"
        );
        assert!(
            serde_json::from_slice::<AttachedWorkspaceDescriptor>(text.as_bytes()).is_err(),
            "from_slice {text}"
        );
        assert!(
            serde_json::from_reader::<_, AttachedWorkspaceDescriptor>(text.as_bytes()).is_err(),
            "from_reader {text}"
        );
        assert!(
            serde_json::from_value::<AttachedWorkspaceDescriptor>(value.clone()).is_err(),
            "from_value {text}"
        );
        assert!(
            <AttachedWorkspaceDescriptor as serde::Deserialize>::deserialize(value).is_err(),
            "trait {text}"
        );
    }
}

#[test]
fn a_descriptor_missing_a_key_every_server_sends_is_rejected() {
    for key in ["event", "workspace_id", "name", "tree", "surfaces"] {
        let mut value = serde_json::to_value(sample()).expect("descriptor serializes");
        value
            .as_object_mut()
            .expect("descriptor is an object")
            .remove(key);
        assert!(
            serde_json::from_value::<AttachedWorkspaceDescriptor>(value).is_err(),
            "{key}"
        );
    }
}

#[test]
fn a_descriptor_without_a_path_syntax_writes_no_key_and_reads_back_none() {
    let mut descriptor = sample();
    descriptor.path_syntax = None;
    let value = serde_json::to_value(&descriptor).expect("descriptor serializes");
    assert!(value.get(DESCRIPTOR_PATH_SYNTAX).is_none(), "{value}");
    let back: AttachedWorkspaceDescriptor =
        serde_json::from_value(value).expect("descriptor parses");
    assert_eq!(back, descriptor);
}

#[test]
fn an_unknown_path_syntax_value_still_reads_the_descriptor() {
    let mut value = serde_json::to_value(sample()).expect("descriptor serializes");
    value[DESCRIPTOR_PATH_SYNTAX] = json!("vms");
    let read: AttachedWorkspaceDescriptor =
        serde_json::from_value(value).expect("descriptor parses");
    assert_eq!(read.path_syntax.as_deref(), Some("vms"));
}
