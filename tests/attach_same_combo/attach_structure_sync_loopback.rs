//! 셸 종료로 바뀐 구조가 attach holder에 전달되고, 이미 사라진 surface의 요청은 IPC와 같은 이유로 거절되는지 확인한다.
//! holder가 아닌 로컬 IPC가 점유된 workspace에 탭을 끼워 넣거나 닫는 우회 경로도 거절되는지 확인한다.
//! 양보를 밝힌 점유만 다른 client에게 넘어가고 끊긴 쪽이 새 점유를 되찾거나 바꾸지 못하는지, 서버가 허용하면 점유
//! 중에도 로컬 IPC가 레이아웃을 바꿀 수 있는지 확인한다.
//! 각 실행은 빌드한 GUI 또는 헤드리스 서버 경로 하나를 검증한다(docs/dev-guide/attach-behavior.md).

// 이유: 시험의 정리용 결과 무시는 제품 코드의 오류 처리 목록과 구분한다.
#![allow(clippy::let_underscore_must_use)]

use crate::{attach_common, common};

use std::time::{Duration, Instant};

use attach_common::{
    AttachStream, FRAME_READ_TIMEOUT, TAG_CONTROL, open_workspace_attach, open_workspace_attach_as,
    read_frame, read_frame_result, wait_for_control_event, write_control_frame,
    write_workspace_input,
};
use serde_json::{Value, json};
use tasty_ipc::remote_link::{AttachOptions, ResumeClaim, parse_instance_id};

fn split_and_read_new_surface(stream: &mut attach_common::AttachStream, anchor: u64) -> u64 {
    write_control_frame(
        stream,
        &json!({ "event": "structural_op", "op_id": 1, "op": {
            "kind": "split_surface", "surface_id": anchor, "direction": "vertical",
        }}),
    );
    let deadline = Instant::now() + STRUCTURAL_WAIT;
    let created = attach_common::conformance::split_frames(
        || {
            let left = deadline
                .checked_duration_since(Instant::now())
                .expect("split timed out");
            stream.set_read_timeout(Some(left)).unwrap();
            read_frame(stream)
        },
        1,
        anchor,
    );
    stream.set_read_timeout(Some(FRAME_READ_TIMEOUT)).unwrap();
    created
}

/// 다른 출력 프레임이 계속 오면 읽기 타임아웃이 발생하지 않을 수 있어 별도 경과 시간 제한을 둔다.
/// holder의 구조 요청도 IPC 요청처럼 journal commit을 거치므로 하네스의 응답 대기 상한을 쓴다.
const STRUCTURAL_WAIT: Duration = common::RESPONSE_WAIT;

/// 예상한 구조 프레임을 기다린다. 성공한 structural_result는 delta 앞에서 건너뛰고 다른 순서는 실패시킨다.
fn next_structural(stream: &mut attach_common::AttachStream, event: &str) -> Value {
    let deadline = Instant::now() + STRUCTURAL_WAIT;
    // 기한 검사가 프레임 소비 앞에 있다. 기한 뒤 재읽기는 프레임 읽기 timeout 까지 막히는 읽기로 프레임을 하나 더
    // 소비하게 되어 읽기 계약이 달라지므로 원래 루프를 둔다.
    loop {
        assert!(
            Instant::now() < deadline,
            "no {event} within {STRUCTURAL_WAIT:?}"
        );
        let (tag, payload) = read_frame(stream);
        if tag != TAG_CONTROL {
            continue;
        }
        let v: Value = serde_json::from_slice(&payload).unwrap();
        match v.get("event").and_then(|e| e.as_str()) {
            Some(e) if e == event => return v,
            Some("structural_result") if event != "structural_result" => {
                assert_eq!(v["ok"], true, "forward rejected: {v:?}");
            }
            Some(e @ ("structural_delta" | "structural_result")) => {
                panic!("expected {event}, got {e}: {v:?}")
            }
            _ => continue,
        }
    }
}

fn structural_delta_until(
    stream: &mut attach_common::AttachStream,
    until: Instant,
) -> Option<Value> {
    // 링크가 Ping을 걸러 프레임이 없으면 읽기가 깨어나지 않는다. 읽기마다 남은 시간만 기다린다.
    let found = loop {
        let Some(left) = until
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
        else {
            break None;
        };
        stream.set_read_timeout(Some(left)).expect("read timeout");
        let (tag, payload) = match read_frame_result(stream) {
            Ok(frame) => frame,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut && !stream.has_ended() => {
                break None;
            }
            Err(e) => panic!("structural delta read failed: {e:?}"),
        };
        if tag != TAG_CONTROL {
            continue;
        }
        let v: Value = serde_json::from_slice(&payload).unwrap();
        match v.get("event").and_then(|e| e.as_str()) {
            Some("structural_delta") => break Some(v),
            Some("structural_result") => panic!("unexpected structural_result: {v:?}"),
            _ => continue,
        }
    };
    stream
        .set_read_timeout(Some(FRAME_READ_TIMEOUT))
        .expect("read timeout");
    found
}

fn surface_ids(delta: &Value) -> Vec<u64> {
    delta["surfaces"]
        .as_array()
        .expect("surfaces array")
        .iter()
        .filter_map(|s| s["remote_id"].as_u64())
        .collect()
}

#[test]
fn a_shell_exit_on_the_server_reaches_the_holder_as_a_delta() {
    let server = common::shared();
    let ws = server.create_workspace("structure-sync-exit");
    let mut stream = open_workspace_attach(server.port(), ws.id);
    let b = split_and_read_new_surface(&mut stream, ws.surface_id);

    // 셸이 아직 입력을 못 받을 수 있어 delta가 올 때까지 exit를 반복한다. 종료된 surface의 입력은 서버가 버린다.
    let deadline = Instant::now() + STRUCTURAL_WAIT;
    // 기한 검사가 exit 재전송 앞에 있다. 기한 뒤 읽기는 exit 를 다시 써서 기다리던 delta 를 새로 만들 수 있고,
    // 재전송 없이 delta 를 관측할 길이 없어 원래 루프를 둔다.
    let delta = loop {
        assert!(
            Instant::now() < deadline,
            "no structural_delta within {STRUCTURAL_WAIT:?}"
        );
        write_workspace_input(&mut stream, b as u32, b"exit\r");
        let resend_at = Instant::now() + Duration::from_secs(2);
        if let Some(d) = structural_delta_until(&mut stream, resend_at) {
            break d;
        }
    };
    assert_eq!(delta["workspace_id"], ws.id);
    assert_eq!(
        surface_ids(&delta),
        vec![ws.surface_id],
        "셸이 끝난 surface 가 빠진 트리여야 한다: {delta:?}"
    );
}

/// workspace는 남아 있고 surface만 사라진 경우의 거절을 IPC와 비교한다. 요청 이름은 structural op에 맞춰 다르다.
#[test]
fn a_forward_naming_a_gone_surface_is_answered_like_ipc() {
    let server = common::shared();
    let ws = server.create_workspace("structure-sync-gone");
    let mut stream = open_workspace_attach(server.port(), ws.id);
    let b = split_and_read_new_surface(&mut stream, ws.surface_id);

    let close = json!({ "event": "structural_op", "op_id": 2, "op": {
        "kind": "close_surface", "surface_id": b,
    }});
    write_control_frame(&mut stream, &close);
    let first = next_structural(&mut stream, "structural_result");
    assert_eq!(first["ok"], true, "{first:?}");
    next_structural(&mut stream, "structural_delta");

    write_control_frame(&mut stream, &close);
    let again = next_structural(&mut stream, "structural_result");
    assert_eq!(again["ok"], false, "{again:?}");
    let reason = again["reason"].as_str().expect("reason");
    assert!(
        reason.starts_with(&format!(
            "no live surface {b} (named by 'structural_op.close_surface'); "
        )),
        "IPC 와 같은 문구여야 한다: {reason}"
    );

    let resp = server.call_raw("surface.close", json!({ "surface_id": b }));
    let ipc = resp["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("IPC close of a gone surface must fail: {resp:?}"))
        .to_string();
    assert!(
        ipc.contains(&format!("no live surface {b} (named by 'surface.close'); ")),
        "대조군 IPC 문구: {ipc}"
    );
    assert_eq!(
        reason.split_once("); ").map(|(_, tail)| tail),
        ipc.split_once("); ").map(|(_, tail)| tail),
        "꼬리 문장까지 같아야 한다"
    );
}

/// forward된 move_surface의 target이 점유하지 않은 workspace에 있으면 서버가 거절한다.
/// 받아들이면 source가 다른 workspace로 옮겨 가고 그 자리의 surface가 파괴된다.
#[test]
fn a_move_surface_target_outside_the_held_workspace_is_rejected() {
    let server = common::shared();
    let held = server.create_workspace("structure-sync-move-held");
    let other = server.create_workspace("structure-sync-move-other");
    let mut stream = open_workspace_attach(server.port(), held.id);
    // source가 떠나도 held가 비지 않도록 surface를 하나 더 만든다.
    let src = split_and_read_new_surface(&mut stream, held.surface_id);

    write_control_frame(
        &mut stream,
        &json!({ "event": "structural_op", "op_id": 2, "op": {
            "kind": "move_surface", "source_surface_id": src,
            "target_surface_id": other.surface_id,
        }}),
    );
    let result = next_structural(&mut stream, "structural_result");
    assert_eq!(
        result["ok"], false,
        "다른 workspace target 을 받아들였다: {result:?}"
    );
    let reason = result["reason"].as_str().expect("reason");
    assert!(
        reason.starts_with(&format!(
            "no live surface {} (named by 'structural_op.move_surface'); ",
            other.surface_id
        )),
        "점유 범위 밖 target 은 없는 surface 와 같은 문구로 거절한다: {reason}"
    );

    let list = server.call("surface.list", json!({}));
    let arr = list.as_array().expect("surface.list array");
    let ws_of = |sid: u64| {
        arr.iter()
            .find(|s| s["id"].as_u64() == Some(sid))
            .map(|s| s["workspace_id"].clone())
    };
    assert_eq!(
        ws_of(other.surface_id),
        Some(json!(other.id)),
        "다른 workspace 의 surface 는 그대로여야 한다"
    );
    assert_eq!(
        ws_of(src),
        Some(json!(held.id)),
        "source 는 held 에 남아야 한다"
    );
}

/// preset.apply와 pty.attach_surface도 tab.create처럼 점유된 workspace의 구조를 바꾸므로 거절돼야 한다.
/// 거절됐다면 holder에게 보낼 구조 변경도 없다.
#[test]
fn a_non_holder_cannot_insert_tabs_through_preset_or_pty_adoption() {
    let server = common::shared();
    let src = server.create_workspace("structure-sync-preset-src");
    let held = server.create_workspace("structure-sync-preset-held");
    let src_pane = server.first_pane_id_in_workspace(src.id);
    let held_pane = server.first_pane_id_in_workspace(held.id);
    let src_tab = server.call("tab.list", json!({ "pane_id": src_pane }))["tabs"][0]["id"]
        .as_u64()
        .expect("source tab id");
    server.call(
        "preset.capture",
        json!({ "kind": "tab", "source_id": src_tab, "name": "structure-sync-tab-preset" }),
    );
    let pty_id = server.call("pty.spawn", json!({}))["pty_id"]
        .as_u64()
        .expect("pty.spawn returns pty_id");

    let mut stream = open_workspace_attach(server.port(), held.id);
    let tabs = |pane: u64| {
        server.call("tab.list", json!({ "pane_id": pane }))["tabs"]
            .as_array()
            .expect("tabs array")
            .len()
    };
    let before = tabs(held_pane);

    for (method, params) in [
        (
            "preset.apply",
            json!({ "kind": "tab", "name": "structure-sync-tab-preset", "target_pane_id": held_pane }),
        ),
        (
            "pty.attach_surface",
            json!({ "id": pty_id, "pane_id": held_pane }),
        ),
    ] {
        let resp = server.call_raw(method, params);
        let message = resp["error"]["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{method} must be refused on a held workspace: {resp:?}"));
        assert!(
            message.contains("hard-occupied"),
            "{method}: tab.create 와 같은 점유 사유여야 한다: {message}"
        );
    }

    assert_eq!(tabs(held_pane), before, "거절된 요청은 탭을 만들면 안 된다");
    assert!(
        structural_delta_until(&mut stream, Instant::now() + Duration::from_secs(2)).is_none(),
        "거절됐으므로 holder 에게 보낼 구조 변경이 없어야 한다"
    );
}

/// terminal.kill은 child 터미널을 닫으므로 surface.close와 같은 이유로 거절돼야 한다.
/// 거절 전에 점유를 풀면 holder가 workspace에서 강제로 떨어져 나간다.
#[test]
fn a_non_holder_cannot_kill_a_child_terminal_in_a_held_workspace() {
    let server = common::shared();
    let parent_ws = server.create_workspace("structure-sync-kill-parent");
    let held = server.create_workspace("structure-sync-kill-held");
    let split = server.call(
        "split",
        json!({ "level": "surface", "direction": "vertical", "target_surface": held.surface_id }),
    );
    let child = split["new_surface_id"].as_u64().expect("new_surface_id");
    let adopt = server.call(
        "terminal.adopt",
        json!({ "surface": parent_ws.surface_id, "target": child }),
    );
    let idx = adopt["child_index"].as_u64().expect("child_index");
    assert_eq!(
        attach_common::try_open_workspace_attach(server.port(), held.id),
        "attach_error:already_attached"
    );
    let listed = server.call("attach.list", json!({}));
    let marker = listed["soft_surfaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["surface_id"] == child)
        .unwrap();
    let seq = marker["granted_seq"].as_u64().unwrap();
    let release = |sequence| {
        server.call(
            "attach.release_marker",
            json!({"surface_id":child,"granted_seq":sequence}),
        )
    };
    assert_eq!(release(seq + 1)["released"], false);
    assert_eq!(release(seq)["released"], true);

    let mut stream = open_workspace_attach(server.port(), held.id);

    let control = server.call_raw("surface.close", json!({ "surface_id": child }));
    assert!(
        control.get("error").is_some(),
        "대조군 surface.close 는 거절돼야 한다: {control:?}"
    );
    let kill = server.call_raw(
        "terminal.kill",
        json!({ "surface": parent_ws.surface_id, "child": idx }),
    );
    let message = kill["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("terminal.kill must be refused on a held workspace: {kill:?}"));
    assert!(message.contains("hard-occupied"), "{message}");

    let surfaces = server.call("surface.list", json!({}));
    assert!(
        surfaces
            .as_array()
            .expect("surface list")
            .iter()
            .any(|s| s["id"].as_u64() == Some(child)),
        "거절된 kill 은 surface 를 닫으면 안 된다"
    );
    let children = server.call(
        "terminal.children",
        json!({ "surface": parent_ws.surface_id }),
    );
    assert!(
        children["children"]
            .as_array()
            .expect("children array")
            .iter()
            .any(|c| c["surface_id"].as_u64() == Some(child)),
        "거절된 kill 은 child 관계를 지우면 안 된다: {children}"
    );
    // holder가 강제 해제됐다면 force_detached가 오고 이후 split은 holder 거절로 실패한다.
    let r = split_and_read_new_surface(&mut stream, held.surface_id);
    assert_ne!(
        r, held.surface_id,
        "holder 는 여전히 구조 변경을 forward 할 수 있어야 한다"
    );
}

#[test]
fn only_the_final_surface_close_marks_the_workspace_closed() {
    let server = common::shared();
    let ws = server.create_workspace("close-surface-marker");
    let mut stream = open_workspace_attach(server.port(), ws.id);
    let second = split_and_read_new_surface(&mut stream, ws.surface_id);
    for (op_id, surface, last) in [(2, second, false), (3, ws.surface_id, true)] {
        write_control_frame(
            &mut stream,
            &json!({"event":"structural_op","op_id":op_id,"op":{"kind":"close_surface","surface_id":surface}}),
        );
        let result = next_structural(&mut stream, "structural_result");
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["op_id"], op_id);
        assert_eq!(
            result["workspace_closed"].as_bool().unwrap_or(false),
            last,
            "{result}"
        );
        if !last {
            let delta = next_structural(&mut stream, "structural_delta");
            assert_eq!(surface_ids(&delta), vec![ws.surface_id]);
        }
    }
    let live = server.call("workspace.list", json!({}));
    assert!(!live.as_array().unwrap().iter().any(|r| r["id"] == ws.id));
}

#[test]
fn occupancy_rejections_identify_the_link_that_still_holds_the_row() {
    let server = common::shared();
    let ws = server.create_workspace("reconnect-owner");
    let first = open_workspace_attach(server.port(), ws.id);
    let mut second = attach_common::open_workspace_attach_no_read(server.port(), ws.id);
    let error: Value =
        serde_json::from_slice(&attach_common::read_control_frame(&mut second)).unwrap();
    assert_eq!(error["reason"], "already_attached");
    assert_eq!(error["holder"], first.client_id());
}

#[test]
fn local_structure_sharing_is_bound_to_the_live_grant() {
    let server = common::shared();
    let ws = server.create_workspace("control-policy");
    let mut stream = open_workspace_attach(server.port(), ws.id);
    let list = server.call("attach.list", json!({}));
    let grant = list["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["workspace_id"] == ws.id)
        .unwrap();
    let sequence = grant["granted_seq"].as_u64().unwrap();
    let share = |seq, shared| {
        server.call_raw(
            "attach.workspace_control",
            json!({"workspace_id":ws.id,"granted_seq":seq,"shared":shared}),
        )
    };
    let split = || {
        server.call_raw(
            "split",
            json!({"level":"surface","direction":"vertical","target_surface":ws.surface_id}),
        )
    };
    assert!(share(sequence + 1, true).get("error").is_some());
    assert!(split().get("error").is_some());
    assert_eq!(share(sequence, true)["result"]["shared"], true);
    let created = split();
    let id = created["result"]["new_surface_id"]
        .as_u64()
        .unwrap_or_else(|| panic!("{created}"));
    let delta = next_structural(&mut stream, "structural_delta");
    assert!(surface_ids(&delta).contains(&id));
    assert_eq!(share(sequence, false)["result"]["shared"], false);
    let close = || server.call_raw("surface.close", json!({"surface_id":id}));
    assert!(close().get("error").is_some());
    assert_eq!(share(sequence, true)["result"]["shared"], true);
    assert_eq!(close()["result"]["closed"], true);
}

fn yielding() -> AttachOptions {
    AttachOptions {
        yields: true,
        ..AttachOptions::default()
    }
}

/// `previous`를 잇는 자동 재연결. 양보 의사도 함께 밝힌다.
fn resuming(server: &common::TastyInstance, previous: u32) -> AttachOptions {
    let info = server.call("system.info", json!({}));
    AttachOptions {
        yields: true,
        resume: Some(ResumeClaim {
            client: previous,
            instance: parse_instance_id(info["instance_id"].as_str().expect("instance_id"))
                .expect("a hex instance id"),
            explicit: false,
        }),
        ..AttachOptions::default()
    }
}

fn attach_as(
    server: &common::TastyInstance,
    workspace: u64,
    options: &AttachOptions,
) -> AttachStream {
    let (stream, first) = open_workspace_attach_as(server.port(), workspace, options);
    assert_eq!(first["event"], "attached_workspace", "{first}");
    stream
}

fn holder(server: &common::TastyInstance, workspace: u64) -> Option<u64> {
    server.call("attach.list", json!({}))["workspaces"]
        .as_array()
        .expect("workspaces")
        .iter()
        .find(|row| row["workspace_id"] == workspace)
        .and_then(|row| row["holder"].as_u64())
}

/// 양보를 밝힌 점유자는 통지를 받고 끊기고, 요청자가 그 요청으로 점유한다. 목록 조회와 붙을 수 없는 요청은
/// 점유를 풀지 않는다. 옛 연결이 늦게 보낸 구조 변경과 연결 종료는 새 점유를 바꾸지 않는다.
#[test]
fn a_yielding_holder_hands_the_workspace_to_the_next_client() {
    let server = common::shared();
    let ws = server.create_workspace("yield-takeover");
    let mut first = attach_as(server, ws.id, &yielding());
    let held = Some(u64::from(first.client_id()));

    let overview = server.call("workspace.overview", json!({}));
    let row = overview["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == ws.id)
        .unwrap();
    assert_eq!(row["ws_yields"], true, "{row}");
    let (_missing, refused) = open_workspace_attach_as(server.port(), 4_000_000, &yielding());
    assert_eq!(refused["reason"], "workspace_not_found");
    assert_eq!(holder(server, ws.id), held);

    let mut second = attach_as(server, ws.id, &AttachOptions::default());
    let held = Some(u64::from(second.client_id()));
    assert_eq!(holder(server, ws.id), held);
    let notice = wait_for_control_event(&mut first, "force_detached");
    assert_eq!(notice["reason"], "yielded");
    drop(first);
    assert!(
        structural_delta_until(&mut second, Instant::now() + Duration::from_secs(1)).is_none(),
        "the old link changes nothing"
    );
    assert_eq!(holder(server, ws.id), held);
    // 새 점유자는 구조 변경과 입력을 그대로 할 수 있다. 양보를 밝히지 않았으므로 자리를 지킨다.
    let split = split_and_read_new_surface(&mut second, ws.surface_id);
    assert_ne!(split, ws.surface_id);
    let (_third, refused) = open_workspace_attach_as(server.port(), ws.id, &yielding());
    assert_eq!(refused["reason"], "already_attached");
    assert_eq!(refused["holder"], second.client_id());
}

/// 통지를 읽지 않고 끊긴 쪽이 장애로 알고 다시 붙어도, 양쪽이 모두 양보해도 자리를 되찾지 못한다. 상대가
/// 자리를 비운 뒤의 같은 재연결도 거절한다.
#[test]
fn a_client_that_missed_the_yield_notice_cannot_take_the_workspace_back() {
    let server = common::shared();
    let ws = server.create_workspace("yield-lost-notice");
    let first = attach_as(server, ws.id, &yielding());
    let resume = resuming(server, first.client_id());
    let second = attach_as(server, ws.id, &yielding());
    drop(first);

    let (_again, refused) = open_workspace_attach_as(server.port(), ws.id, &resume);
    assert_eq!(refused["event"], "attach_error", "{refused}");
    assert_eq!(refused["reason"], "force_detached");
    assert_eq!(
        holder(server, ws.id),
        Some(u64::from(second.client_id())),
        "one handover only"
    );
    drop(second);
    assert!(
        tasty_utils::test_wait::holds_by(Instant::now() + STRUCTURAL_WAIT, || {
            holder(server, ws.id).is_none()
        }),
        "the second client left"
    );
    let (_again, refused) = open_workspace_attach_as(server.port(), ws.id, &resume);
    assert_eq!(refused["reason"], "force_detached");
    assert_eq!(holder(server, ws.id), None);
}

/// 자리를 넘긴 연결이 아직 열려 있어도, 다른 연결로 온 요청이 그 번호를 이으면 거절하고 새 점유자를 그대로
/// 둔다. 같은 대상의 다른 저장 행이 앞 행의 직전 연결을 싣는 요청이다.
#[test]
fn another_link_resuming_a_yielded_one_cannot_take_the_workspace_back() {
    let server = common::shared();
    let ws = server.create_workspace("yield-other-link");
    let first = attach_as(server, ws.id, &yielding());
    let resume = resuming(server, first.client_id());
    let second = attach_as(server, ws.id, &yielding());
    let held = Some(u64::from(second.client_id()));

    let (other, refused) = open_workspace_attach_as(server.port(), ws.id, &resume);
    assert_ne!(other.client_id(), first.client_id());
    assert_eq!(refused["event"], "attach_error", "{refused}");
    assert_eq!(refused["reason"], "force_detached");
    assert_eq!(holder(server, ws.id), held, "one handover only");
}

/// 통지를 놓친 쪽의 재시도 링크가 ACK만 받고 답을 읽기 전에 끊겨도, 그 링크의 번호를 잇는 다음 재시도는 자리를
/// 되찾지 못한다. 서버가 끊김과 점유 요청 가운데 무엇을 먼저 처리하는지는 여기서 정할 수 없고 결과는 어느 쪽이든
/// 같아야 한다. 등록이 먼저 풀린 순서는 `attach_activation`의 `takeover_tests`가 고정한다.
#[test]
fn a_retry_that_dropped_before_its_answer_cannot_be_resumed_into_the_workspace() {
    let server = common::shared();
    let ws = server.create_workspace("yield-dropped-retry");
    let first = attach_as(server, ws.id, &yielding());
    let mut resume = resuming(server, first.client_id());
    let second = attach_as(server, ws.id, &yielding());
    let held = Some(u64::from(second.client_id()));
    drop(first);

    for _ in 0..5 {
        let retry = attach_common::open_workspace_attach_as_no_read(server.port(), ws.id, &resume);
        let dropped = retry.client_id();
        drop(retry);
        resume = resuming(server, dropped);
    }
    let (_again, refused) = open_workspace_attach_as(server.port(), ws.id, &resume);
    assert_eq!(refused["event"], "attach_error", "{refused}");
    assert_eq!(refused["reason"], "force_detached");
    assert_eq!(holder(server, ws.id), held, "one handover only");
}

/// 재시도가 점유를 얻었지만 client가 답을 읽지 않고 그 연결을 버렸고, 그 점유를 양보로 넘겨받은 상대도 양보를 켰을
/// 때, 버린 연결의 번호를 잇는 자동 요청은 새 점유자를 끊지 못한다. 재연결 시간이 지나 버린 시도의 번호를 싣는 요청이다.
#[test]
fn an_abandoned_retry_that_yielded_cannot_be_resumed_into_the_workspace() {
    let server = common::shared();
    let ws = server.create_workspace("yield-abandoned-retry");
    let first = attach_as(server, ws.id, &yielding());
    let resume = resuming(server, first.client_id());
    drop(first);
    // 앞 점유가 남아 있으면 재시도가 자기 직전 연결의 점유로 거절된다.
    assert!(
        tasty_utils::test_wait::holds_by(Instant::now() + STRUCTURAL_WAIT, || {
            holder(server, ws.id).is_none()
        }),
        "the first link was released"
    );
    let retry = attach_common::open_workspace_attach_as_no_read(server.port(), ws.id, &resume);
    let abandoned = retry.client_id();
    assert!(
        tasty_utils::test_wait::holds_by(Instant::now() + STRUCTURAL_WAIT, || {
            holder(server, ws.id) == Some(u64::from(abandoned))
        }),
        "the retry took the workspace"
    );
    let second = attach_as(server, ws.id, &yielding());
    let held = Some(u64::from(second.client_id()));
    drop(retry);

    let (_again, refused) =
        open_workspace_attach_as(server.port(), ws.id, &resuming(server, abandoned));
    assert_eq!(refused["event"], "attach_error", "{refused}");
    assert_eq!(refused["reason"], "force_detached");
    assert_eq!(holder(server, ws.id), held, "one handover only");
}

/// 원본 서버가 허용하면 연결마다 승인하지 않아도 로컬 IPC가 점유된 workspace의 레이아웃을 바꾸고 holder가 그
/// 결과를 받는다. 터미널 입력은 여전히 holder만 한다. 공유를 멈추면 그 점유 동안 막히고 새 점유는 설정값으로
/// 다시 시작한다. markdown 분할은 번들이 필요해 `attach_markdown_content_loopback`이 확인한다.
#[test]
fn an_allowed_server_lets_local_agents_change_a_held_layout() {
    let server =
        common::TastyInstance::spawn_with_config("\n[remote_attach]\nallow_local_layout = true\n");
    let ws = server.create_workspace("allowed-layout");
    let mut stream = open_workspace_attach(server.port(), ws.id);
    let pane = server.first_pane_id_in_workspace(ws.id);

    let split = |level: &str| {
        server.call_raw(
            "split",
            json!({"level":level,"direction":"vertical","target_surface":ws.surface_id}),
        )
    };
    let created = split("surface");
    let split_surface = created["result"]["new_surface_id"]
        .as_u64()
        .unwrap_or_else(|| panic!("the split is allowed: {created}"));
    let delta = next_structural(&mut stream, "structural_delta");
    assert!(surface_ids(&delta).contains(&split_surface), "{delta}");
    let tab = server.call("tab.create", json!({"pane_id": pane}));
    let tab_surface = tab["surface_id"].as_u64().expect("surface_id");
    let delta = next_structural(&mut stream, "structural_delta");
    assert!(surface_ids(&delta).contains(&tab_surface), "{delta}");
    assert_eq!(tab["active_tab"], 0, "the viewed tab stays: {tab}");

    let refused = server.call_raw(
        "surface.send",
        json!({"surface_id": ws.surface_id, "text": "echo no"}),
    );
    assert!(
        refused.get("error").is_some(),
        "input stays with the holder"
    );
    for surface in [tab_surface, split_surface] {
        let closed = server.call_raw("surface.close", json!({"surface_id": surface}));
        assert!(closed.get("error").is_none(), "{closed}");
        let delta = next_structural(&mut stream, "structural_delta");
        assert!(!surface_ids(&delta).contains(&surface), "{delta}");
    }

    let grant = server.call("attach.list", json!({}))["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["workspace_id"] == ws.id)
        .unwrap()["granted_seq"]
        .clone();
    server.call(
        "attach.workspace_control",
        json!({"workspace_id":ws.id,"granted_seq":grant,"shared":false}),
    );
    assert!(
        split("pane").get("error").is_some(),
        "stopped for this occupancy"
    );
    drop(stream);
    assert!(
        tasty_utils::test_wait::holds_by(Instant::now() + STRUCTURAL_WAIT, || {
            holder(&server, ws.id).is_none()
        }),
        "the holder left"
    );
    let _stream = open_workspace_attach(server.port(), ws.id);
    let created = split("pane");
    assert!(
        created.get("error").is_none(),
        "a new occupancy starts from the setting: {created}"
    );
}
