//! 실행한 서버에 loopback attach를 연결해 list_dir_request/result와 실제 디렉터리 내용을 비교한다.
//! 공유 서버에서 각 시험이 workspace를 만들며 클라이언트 GUI의 파일 선택기 렌더링은 검사하지 않는다.

// 이유: 시험의 정리용 결과 무시는 제품 코드의 오류 처리 목록과 구분한다.
#![allow(clippy::let_underscore_must_use)]

mod attach_common;
mod common;

use attach_common::{
    open_stream_without_attach, open_workspace_attach, wait_for_control_event, write_control_frame,
};
use serde_json::json;

#[test]
fn list_dir_request_round_trips_over_attach_channel() {
    let server = common::shared();
    let ws = server.create_workspace("list-dir-round-trip");

    let scratch = tempfile::Builder::new()
        .prefix("tasty_list_dir_loopback_")
        .tempdir()
        .unwrap();
    let dir = scratch.path().to_path_buf();
    std::fs::create_dir_all(dir.join("sub_folder")).unwrap();
    std::fs::write(dir.join("hello.txt"), b"hello world").unwrap();

    let mut stream = open_workspace_attach(server.port(), ws.id);

    write_control_frame(
        &mut stream,
        &json!({
            "event": "list_dir_request",
            "request_id": 1,
            "dir": dir.to_string_lossy(),
        }),
    );

    let result = wait_for_control_event(&mut stream, "list_dir_result");

    assert_eq!(result["request_id"], 1);
    assert_eq!(result["ok"], true, "expected ok reply: {result:?}");
    assert_eq!(result["dir"], dir.to_string_lossy().as_ref());
    let entries = result["entries"].as_array().expect("entries array");
    assert_eq!(entries.len(), 2, "expected 2 entries: {entries:?}");
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"sub_folder"));
    assert!(names.contains(&"hello.txt"));
    let sub = entries.iter().find(|e| e["name"] == "sub_folder").unwrap();
    assert_eq!(sub["is_dir"], true);
    let file = entries.iter().find(|e| e["name"] == "hello.txt").unwrap();
    assert_eq!(file["is_dir"], false);
    assert_eq!(file["size"], 11);
    assert!(
        file["modified_unix"].as_u64().unwrap() > 0,
        "modified_unix should be a positive epoch: {file:?}"
    );
}

#[test]
fn list_dir_request_reports_permission_error_for_missing_dir() {
    let server = common::shared();
    let ws = server.create_workspace("list-dir-missing");
    let mut stream = open_workspace_attach(server.port(), ws.id);

    let missing = std::env::temp_dir().join(format!(
        "tasty_list_dir_loopback_missing_{}_{}",
        std::process::id(),
        server.pid()
    ));
    let _ = std::fs::remove_dir_all(&missing);

    write_control_frame(
        &mut stream,
        &json!({
            "event": "list_dir_request",
            "request_id": 2,
            "dir": missing.to_string_lossy(),
        }),
    );

    let result = wait_for_control_event(&mut stream, "list_dir_result");

    assert_eq!(result["request_id"], 2);
    assert_eq!(result["ok"], false, "expected error reply: {result:?}");
    assert!(result["reason"].as_str().is_some_and(|r| !r.is_empty()));
}

#[test]
fn list_dir_request_rejected_without_workspace_occupancy() {
    // 점유 없는 연결의 거절을 검증하므로 workspace를 만들거나 attach하지 않는다(docs/features/remote-attach/index.md).
    let server = common::shared();
    let mut stream = open_stream_without_attach(server.port());

    write_control_frame(
        &mut stream,
        &json!({
            "event": "list_dir_request",
            "request_id": 3,
            "dir": "/",
        }),
    );

    let result = wait_for_control_event(&mut stream, "list_dir_result");

    assert_eq!(result["request_id"], 3);
    assert_eq!(
        result["ok"], false,
        "unattached client must be rejected: {result:?}"
    );
    assert!(result["entries"].is_null(), "no entries on rejection");
}

#[test]
#[should_panic(expected = "workspace data preceded the descriptor")]
fn conformance_rejects_snapshot_before_workspace_descriptor() {
    // 첫 프레임에서 패닉해야 하므로 정상 반환값을 사용하지 않는다.
    let _ = attach_common::workspace_opening_frame((attach_common::TAG_DATA, vec![]), 7);
}

#[test]
#[should_panic(expected = "unexpected first workspace event")]
fn conformance_rejects_resize_before_workspace_descriptor() {
    // 첫 프레임에서 패닉해야 하므로 정상 반환값을 사용하지 않는다.
    let _ = attach_common::workspace_opening_frame(
        (
            attach_common::TAG_CONTROL,
            br#"{"event":"resize"}"#.to_vec(),
        ),
        7,
    );
}

#[test]
fn explorer_tabs_survive_disconnect_and_ignore_a_prior_grant() {
    let server = common::shared();
    let ws = server.create_workspace("explorer-navigation");
    let pane = server.first_pane_id_in_workspace(ws.id);
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let child = root.join("child");
    std::fs::create_dir(&child).unwrap();
    let tab = server.call(
        "tab.create",
        json!({"pane_id":pane,"type":"explorer","path":root}),
    );
    let sid = tab["surface_id"].as_u64().unwrap();
    let open = || {
        let (stream, descriptor) =
            attach_common::open_workspace_attach_with_descriptor(server.port(), ws.id);
        let nav = descriptor["surfaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["remote_id"] == sid)
            .expect("explorer row")["explorer_navigation"]
            .clone();
        assert!(!nav.is_null(), "{descriptor}");
        (stream, nav)
    };
    let release = |stream: attach_common::AttachStream| {
        drop(stream);
        assert!(tasty_utils::test_wait::holds_by(
            std::time::Instant::now() + common::RESPONSE_WAIT,
            || {
                server.call("attach.list", json!({}))["workspaces"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|w| w["workspace_id"] != ws.id)
            }
        ));
    };
    let (mut stream, initial) = open();
    let mut next = initial.clone();
    next["active"] = json!(1);
    next["tabs"] = json!([[root, child], [child, root]]);
    let send = |stream: &mut attach_common::AttachStream, state: &serde_json::Value| {
        write_control_frame(
            stream,
            &json!({"event":"explorer_navigation","surface_id":sid,"state":state}),
        );
        write_control_frame(
            stream,
            &json!({"event":"list_dir_request","request_id":73,"dir":root}),
        );
        assert_eq!(
            wait_for_control_event(stream, "list_dir_result")["ok"],
            true
        );
    };
    send(&mut stream, &next);
    release(stream);
    let (mut stream, restored) = open();
    assert_ne!(restored["grant"], initial["grant"]);
    assert_eq!(restored["tabs"], next["tabs"]);
    assert_eq!(restored["active"], 1);
    send(&mut stream, &initial);
    release(stream);
    let (_stream, latest) = open();
    assert_eq!(latest["tabs"], next["tabs"]);
}
