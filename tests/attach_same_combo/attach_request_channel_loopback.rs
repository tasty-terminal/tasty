//! 실행한 서버에 handshake v2 요청 채널(`purpose = request`)을 열어 `workspace.overview`를 읽는다.
//! 비허용 메서드는 `-32601`로 답한다(docs/features/remote-attach/index.md).

// 이유: 시험의 정리용 결과 무시는 제품 코드의 오류 처리 목록과 구분한다.
#![allow(clippy::let_underscore_must_use)]

use crate::{attach_common, common};

use std::time::Duration;

use attach_common::open_request_channel;
use serde_json::{Value, json};
use tasty_ipc::remote_link::{NET_REQUEST_CAPABILITY, RequestClient, RequestError};

const CALL_WAIT: Duration = Duration::from_secs(30);

/// 응답에서 `id`가 `workspace_id`인 워크스페이스의 이름.
fn name_of(overview: &Value, workspace_id: u64) -> Option<String> {
    overview["workspaces"]
        .as_array()?
        .iter()
        .find(|row| row["id"].as_u64() == Some(workspace_id))?["name"]
        .as_str()
        .map(str::to_string)
}

/// Given 이 시험이 만든 워크스페이스 둘 When 요청 채널과 로컬 IPC로 각각 `workspace.overview`를 부르면
/// Then 두 응답 모두 두 워크스페이스를 같은 이름으로 담는다. busy·제목·점유는 호출 시점에 따라 바뀔 수
/// 있어 비교하지 않는다. 공유 서버라 다른 시험의 워크스페이스도 있을 수 있어 자기 ID만 본다.
#[test]
fn a_request_channel_reads_the_same_workspaces_as_local_ipc() {
    let server = common::shared();
    let first = server.create_workspace("request-channel-a");
    let second = server.create_workspace("request-channel-b");
    let client = open_request_channel(server.port());
    assert!(
        client.peer().has_cap(NET_REQUEST_CAPABILITY),
        "the server did not advertise request channels"
    );

    let remote = client
        .call("workspace.overview", json!({}), CALL_WAIT)
        .expect("workspace.overview over the request channel");
    let local = server.call("workspace.overview", json!({}));
    for (id, name) in [
        (first.id, "request-channel-a"),
        (second.id, "request-channel-b"),
    ] {
        assert_eq!(
            name_of(&remote, id).as_deref(),
            Some(name),
            "remote: {remote}"
        );
        assert_eq!(name_of(&local, id).as_deref(), Some(name), "local: {local}");
    }
    assert_eq!(remote["capabilities"], local["capabilities"]);
}

/// Given 로컬 IPC에는 있는 메서드 When 요청 채널로 부르면 Then 정수 `-32601`이고 채널은 계속 쓸 수 있다.
#[test]
fn other_methods_are_not_found_on_the_request_channel() {
    let server = common::shared();
    let client = open_request_channel(server.port());
    match client.call("workspace.list", json!({}), CALL_WAIT) {
        Err(RequestError::Remote(error)) => assert_eq!(error["code"].as_i64(), Some(-32601)),
        other => panic!("workspace.list over the request channel: {other:?}"),
    }
    client
        .call("workspace.overview", json!({}), CALL_WAIT)
        .expect("the channel still answers");
}

#[cfg(unix)]
#[path = "../attach_common/machines.rs"]
mod machines;
#[path = "../attach_common/workflow.rs"]
mod workflow;

#[test]
fn creation_rejects_unknown_options_and_is_visible_in_the_overview() {
    let server = common::shared();
    let client = open_request_channel(server.port());
    for params in [
        json!({"command":"invalid"}),
        json!({"cwd":42}),
        json!({"inherit_cwd":{"surface":1,"command":"bad"}}),
        json!({"inherit_cwd":{"surface":-1}}),
        json!({"name":null}),
        json!([]),
    ] {
        match client.call("workspace.create", params, CALL_WAIT) {
            Err(RequestError::Remote(error)) => assert_eq!(error["code"], -32602),
            other => panic!("invalid create: {other:?}"),
        }
    }
    let name = "request-channel-create";
    // 생성은 구조 요청이라 journal의 동기 commit을 여러 번 거친다. 다른 프로세스가 같은 디스크에 쓰는
    // 동안에는 응답이 30초를 넘은 적이 있어(docs/dev-guide/e2e-tests.md "응답 대기 상한"), 다시 묻기까지
    // 30초를 기다리는 `tasty_remote::create::create_on` 대신 같은 요청을 이 파일의 대기 상한으로 직접 보낸다.
    let created: tasty_ipc::stream::rpc::WorkspaceCreated = serde_json::from_value(
        client
            .call("workspace.create", json!({ "name": name }), CALL_WAIT)
            .expect("workspace.create over the request channel"),
    )
    .expect("workspace.create result");
    let rows = tasty_remote::browse::list_on(&client).unwrap();
    let row = rows.iter().find(|row| row.id == created.id).unwrap();
    assert_eq!(row.name, name);
    assert!(row.pane_count > 0);
}

/// 목록에서 이름이 `name`인 워크스페이스의 ID.
fn ids_named(client: &RequestClient, name: &str) -> Vec<u64> {
    let overview = client
        .call("workspace.overview", json!({}), CALL_WAIT)
        .expect("workspace.overview over the request channel");
    let rows = overview["workspaces"].as_array().expect("rows");
    rows.iter()
        .filter(|row| row["name"] == name)
        .filter_map(|row| row["id"].as_u64())
        .collect()
}

fn create_with_key(client: &RequestClient, name: &str, key: &str) -> u64 {
    client
        .call(
            "workspace.create",
            json!({ "name": name, "idempotency_key": key }),
            CALL_WAIT,
        )
        .expect("workspace.create over the request channel")["id"]
        .as_u64()
        .expect("workspace.create returns id")
}

/// Given 키를 실은 만들기 When 같은 키로 다시 부르면 Then 같은 ID가 오고 워크스페이스는 하나다. 대조: 다른 키는
/// 하나 더 만든다.
#[test]
fn the_same_key_answers_the_first_creation_again() {
    let server = common::shared();
    let client = open_request_channel(server.port());
    let name = "request-channel-same-key";
    let first = create_with_key(&client, name, "same-key-1");
    assert_eq!(create_with_key(&client, name, "same-key-1"), first);
    assert_eq!(ids_named(&client, name), [first]);

    let second = create_with_key(&client, name, "same-key-2");
    assert_ne!(second, first);
    assert_eq!(ids_named(&client, name).len(), 2);
}

/// Given 답을 기다리지 않고 포기한 만들기 When 같은 채널에서 같은 키로 다시 물으면 Then 처음 만든 워크스페이스의
/// 답이 오고 하나만 있다.
#[test]
fn a_creation_that_timed_out_is_answered_on_the_same_channel() {
    let server = common::shared();
    let client = open_request_channel(server.port());
    let name = "request-channel-ask-again";
    let given_up = client.call(
        "workspace.create",
        json!({ "name": name, "idempotency_key": "ask-again" }),
        Duration::ZERO,
    );
    assert!(
        matches!(given_up, Err(RequestError::TimedOut)),
        "{given_up:?}"
    );
    let made = create_with_key(&client, name, "ask-again");
    assert_eq!(ids_named(&client, name), [made]);
}
