use super::super::handle_children;
use super::super::tests::{child, engine_with_extra, ok};
use super::*;
use crate::runtime::terminals::child_terminal::ParentKey;
#[cfg(feature = "gui")]
use std::time::Instant;

fn ids(resp: &Value) -> Vec<Value> {
    resp["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|node| node["id"].clone())
        .collect()
}

fn node(resp: &Value, id: Value) -> &Value {
    resp["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not in {resp}"))
}

fn error_code(resp: JsonRpcResponse) -> (i32, String) {
    let error = resp.error.expect("expected an error");
    (error.code, error.message)
}

/// root(1) → a(2) → me(3) → c(4) → gc(5), root → b(6) → bc(7).
fn register_family(engine: &mut EngineMut<'_>) {
    let registry = &mut engine.runtime.child_terminals;
    for (parent, kid, index) in [
        (1, 2, 0),
        (2, 3, 0),
        (3, 4, 0),
        (4, 5, 0),
        (1, 6, 1),
        (6, 7, 0),
    ] {
        registry.register_child(parent, child(kid, index));
    }
}

/// 기준 3 은 조상 1·2 와 자손 4·5 를 보이고 삼촌 6·7 은 감춘다. 전체 트리는 1~7 이다.
#[test]
fn tree_shows_ancestors_and_every_descendant_but_not_uncles() {
    let mut session = engine_with_extra(&[2, 3, 4, 5, 6, 7]);
    let mut e = session.borrow_mut();
    register_family(&mut e);

    let off = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 3 }),
        None,
    ));
    assert_eq!(ids(&off), [1, 2, 3, 4, 5].map(|id| json!(id)));
    assert_eq!(off["base"], json!(3));
    assert_eq!(off["full_tree"], json!(false));
    assert_eq!(off["diagnostics"], json!([]));

    let on = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 3, "full_tree": true }),
        None,
    ));
    assert_eq!(ids(&on), [1, 2, 3, 4, 5, 6, 7].map(|id| json!(id)));
}

/// 자식 노드는 `terminal.children` 항목과 같은 필드를, root surface 는 관계 필드만 싣는다.
#[test]
fn a_child_node_carries_the_children_fields_and_the_root_only_its_relation() {
    let mut session = engine_with_extra(&[2]);
    let mut e = session.borrow_mut();
    let mut entry = child(2, 4);
    entry.nickname = Some("lane".into());
    entry.cwd = Some("/w".into());
    e.runtime.child_terminals.register_child(1, entry);
    let reported = e.runtime.child_terminals.last_state_report_at(2);

    let resp = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 2 }),
        None,
    ));
    let kid = node(&resp, json!(2));
    assert_eq!(kid["kind"], json!("surface"));
    assert_eq!(kid["parent"], json!(1));
    assert_eq!(kid["index"], json!(4));
    assert_eq!(kid["nickname"], json!("lane"));
    assert_eq!(kid["cwd"], json!("/w"));
    assert_eq!(kid["last_report_at"], json!(reported));
    assert!(kid["state"].is_string(), "{kid}");
    assert!(kid["evidence"].is_string(), "{kid}");
    let root = node(&resp, json!(1));
    assert_eq!(root["parent"], Value::Null);
    let mut keys: Vec<&str> = root
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["id", "kind", "parent"]);
}

/// 라우터가 붙인 모든 창의 열린 surface 에 있는 부모는 간선이다. 이 창의 것만 보면 닫힌 부모가 된다.
#[test]
fn a_parent_open_in_another_window_is_an_edge_only_with_every_windows_surfaces() {
    let other_window = 9_001;
    let mut session = engine_with_extra(&[2]);
    let mut e = session.borrow_mut();
    e.runtime
        .child_terminals
        .register_child(other_window, child(2, 0));
    let mut every = e.live_surface_ids();
    every.insert(other_window);

    let routed = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 2 }),
        Some(&every),
    ));
    assert_eq!(ids(&routed), [json!(other_window), json!(2)]);
    assert_eq!(node(&routed, json!(2))["parent"], json!(other_window));
    assert!(
        node(&routed, json!(other_window)).get("state").is_none(),
        "다른 창의 노드는 이 engine 이 관측하지 못한다"
    );

    let alone = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 2 }),
        None,
    ));
    assert_eq!(ids(&alone), [json!(2)]);
    assert_eq!(node(&alone, json!(2))["parent"], Value::Null);
    assert_eq!(
        alone["diagnostics"],
        json!([{ "kind": "parent_closed", "child": 2, "parent": other_window }])
    );
}

#[test]
fn an_external_base_and_a_remote_parent_name_their_keys_and_kinds() {
    let mut session = engine_with_extra(&[2, 3]);
    let mut e = session.borrow_mut();
    let registry = &mut e.runtime.child_terminals;
    registry.register_child(ParentKey::External("codex:t1".into()), child(2, 0));
    registry.register_child(ParentKey::External("attach:o3".into()), child(3, 0));

    let codex = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "parent_external": "codex:t1" }),
        None,
    ));
    assert_eq!(codex["base"], json!("codex:t1"));
    assert_eq!(ids(&codex), [json!("codex:t1"), json!(2)]);
    assert_eq!(node(&codex, json!("codex:t1"))["kind"], json!("external"));
    assert_eq!(node(&codex, json!(2))["parent"], json!("codex:t1"));

    let remote = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 3 }),
        None,
    ));
    let frontier = node(&remote, json!("attach:o3"));
    assert_eq!(frontier["kind"], json!("remote"));
    assert_eq!(frontier["origin"], json!(3));
    assert_eq!(frontier["parent"], Value::Null);
}

#[test]
fn a_malformed_remote_parent_is_reported_and_its_child_is_a_root() {
    let mut session = engine_with_extra(&[2]);
    let mut e = session.borrow_mut();
    e.runtime
        .child_terminals
        .register_child(ParentKey::External("attach:bad".into()), child(2, 0));
    let resp = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 2 }),
        None,
    ));
    assert_eq!(ids(&resp), [json!(2)]);
    assert_eq!(
        resp["diagnostics"],
        json!([{ "kind": "malformed_parent", "child": 2, "parent": "attach:bad" }])
    );
}

#[test]
fn a_bad_base_or_flag_is_refused_as_invalid_params() {
    let mut session = engine_with_extra(&[]);
    let mut e = session.borrow_mut();
    for (params, says) in [
        (json!({}), "missing"),
        (json!({ "surface": 77 }), "Surface 77 not found"),
        (json!({ "surface": 1, "full_tree": "yes" }), "'full_tree'"),
        (json!({ "parent_external": "attach:bad" }), "attach:bad"),
        (
            json!({ "surface": 1, "parent_external": "codex:t1" }),
            "not both",
        ),
    ] {
        let (code, message) = error_code(handle_tree(&mut e, json!(1), &params, None));
        assert_eq!(code, -32602, "{params}");
        assert!(message.contains(says), "{params}: {message}");
    }
}

/// registry의 부모 키 표에는 3의 부모 2가 있지만 2의 자식 목록에는 3이 없다(2·3 열림). 두 표가 일치하는
/// 관계만 그리므로 3은 root이고, 버린 링크는 두 모드 모두 registry_mismatch 진단으로 남는다.
#[test]
fn a_link_only_in_the_parent_index_is_a_registry_mismatch_diagnostic() {
    let mut session = engine_with_extra(&[2, 3]);
    let mut e = session.borrow_mut();
    e.runtime.child_terminals.register_child(2, child(3, 0));
    e.runtime
        .child_terminals
        .drop_list_entry_only(&ParentKey::Surface(2), 3);
    for full_tree in [false, true] {
        let params = json!({ "surface": 3, "full_tree": full_tree });
        let resp = ok(handle_tree(&mut e, json!(1), &params, None));
        assert_eq!(ids(&resp), [json!(3)], "{resp}");
        assert_eq!(node(&resp, json!(3))["parent"], Value::Null);
        assert_eq!(
            resp["diagnostics"],
            json!([{ "kind": "registry_mismatch", "child": 3, "parent": 2 }]),
            "full_tree={full_tree}"
        );
    }
}

/// 유일한 로컬 부모(1)가 있는 같은 registry에서 기준을 생략하면 children은 그 부모로 대신하지만, tree는
/// 유일 부모 폴백 없이 -32602로 거절하고 받을 수 있는 두 기준을 알린다.
#[test]
fn an_omitted_base_falls_back_for_children_but_not_for_the_tree() {
    let mut session = engine_with_extra(&[2]);
    let mut e = session.borrow_mut();
    e.runtime.child_terminals.register_child(1, child(2, 0));
    let children = ok(handle_children(&mut e, json!(1), &json!({})));
    assert_eq!(
        children["children"][0]["surface_id"],
        json!(2),
        "{children}"
    );
    let (code, message) = error_code(handle_tree(&mut e, json!(1), &json!({}), None));
    assert_eq!(code, -32602);
    assert!(
        message.contains("'surface'") && message.contains("'parent_external'"),
        "{message}"
    );
}

/// 거절한 요청은 reconcile하지 않는다. 닫힌 소유 자식(99)의 기록이 거절 뒤에도 남고, 받아들인 요청은 지운다.
/// 거절은 넷이다: 없는 workspace, 불리언이 아닌 `full_tree`, 기준 없음, 어느 창에도 열리지 않은 숫자 기준.
#[test]
fn a_refused_tree_request_leaves_the_registry_as_it_was() {
    let mut session = engine_with_extra(&[]);
    let mut e = session.borrow_mut();
    e.runtime
        .child_terminals
        .register_child(ParentKey::External("codex:t1".into()), child(99, 0));
    let recorded = |e: &EngineMut<'_>| e.runtime.child_terminals.relations().parent_of(99).cloned();
    for (params, says) in [
        (
            json!({ "parent_external": "codex:t1", "workspace": "no-such-workspace" }),
            "no-such-workspace",
        ),
        (
            json!({ "parent_external": "codex:t1", "full_tree": "yes" }),
            "'full_tree'",
        ),
        (json!({}), "'parent_external'"),
        (json!({ "surface": 4242 }), "Surface 4242 not found"),
    ] {
        let (code, message) = error_code(handle_tree(&mut e, json!(1), &params, None));
        assert_eq!(code, -32602, "{params}");
        assert!(message.contains(says), "{params}: {message}");
        assert_eq!(
            recorded(&e),
            Some(ParentKey::External("codex:t1".into())),
            "{params}"
        );
    }
    let params = json!({ "parent_external": "codex:t1", "workspace": "workspace" });
    ok(handle_tree(&mut e, json!(1), &params, None));
    assert_eq!(
        recorded(&e),
        None,
        "받아들인 요청은 닫힌 자식 기록을 정리한다"
    );
}

/// 창이 둘일 때 라우터는 어느 창에도 없는 `workspace`를 포커스 창으로 보낸다. 이 engine이 그 포커스 창이다.
/// 받은 창에 그 workspace가 없으면 그 창의 트리로 답하지 않고 거절한다. 있는 workspace(이름·ID)는 그대로 답한다.
#[test]
fn a_workspace_this_window_does_not_hold_is_refused() {
    let mut session = engine_with_extra(&[2]);
    let mut e = session.borrow_mut();
    e.runtime
        .child_terminals
        .register_child(ParentKey::External("codex:t1".into()), child(2, 0));
    for missing in ["no-such-workspace", "999"] {
        let params = json!({ "parent_external": "codex:t1", "workspace": missing });
        let (code, message) = error_code(handle_tree(&mut e, json!(1), &params, None));
        assert_eq!(code, -32602, "{missing}");
        assert!(message.contains(missing), "{message}");
    }
    for here in ["workspace", "1"] {
        let params = json!({ "parent_external": "codex:t1", "workspace": here });
        let resp = ok(handle_tree(&mut e, json!(1), &params, None));
        assert_eq!(ids(&resp), [json!("codex:t1"), json!(2)], "{here}");
    }
}

/// 다른 창에 열린 등록 자식은 이 engine이 관측하지 못하므로 판정 필드를 싣지 않는다. 원격 자식이면 원격 연결
/// 필드는 창과 관계없이 싣고, 끊긴 원격 자식은 그 필드가 판정 칸을 `unknown`으로 채운다.
#[test]
fn a_registered_child_in_another_window_has_no_local_judgment_but_its_remote_fields() {
    // 전역 attach client를 다른 시험과 나누므로 겹치지 않는 번호를 쓴다.
    let (connected, gone, local_only) = (71_402, 71_403, 71_404);
    let mut session = engine_with_extra(&[]);
    let mut e = session.borrow_mut();
    for (index, kid) in [connected, gone, local_only].into_iter().enumerate() {
        e.runtime
            .child_terminals
            .register_child(1, child(kid, index as u32));
    }
    // 다른 창이 등록해 병합으로 들어온 관계처럼 이 engine이 소유하지 않게 한다. 저장 전이라 슬롯 기록이 없어
    // 다른 슬롯으로 묶으면 소유 집합이 비고, reconcile은 소유한 surface만 지운다.
    e.runtime.child_terminals.bind_slot(Some(2));
    #[cfg(feature = "gui")]
    let _remote = RemoteChildren::insert(&[(connected, None), (gone, Some(Instant::now()))]);
    let mut every = e.live_surface_ids();
    every.extend([connected, gone, local_only]);

    let resp = ok(handle_tree(
        &mut e,
        json!(1),
        &json!({ "surface": 1 }),
        Some(&every),
    ));
    assert_eq!(
        ids(&resp),
        [json!(1), json!(connected), json!(gone), json!(local_only)]
    );
    for kid in [connected, local_only] {
        let item = node(&resp, json!(kid));
        assert_eq!(item["parent"], json!(1), "{item}");
        assert!(item.get("index").is_some(), "{item}");
        for field in ["state", "evidence", "confidence"] {
            assert!(item.get(field).is_none(), "{field}: {item}");
        }
    }
    assert!(node(&resp, json!(local_only)).get("remote").is_none());
    #[cfg(feature = "gui")]
    {
        let item = node(&resp, json!(connected));
        assert_eq!(item["remote"], json!(true));
        assert_eq!(item["liveness"], json!("connected"));
        let item = node(&resp, json!(gone));
        assert_eq!(item["remote"], json!(true));
        assert_eq!(item["liveness"], json!("unknown"));
        assert_eq!(item["state"], json!("unknown"));
        assert_eq!(item["evidence"], json!("remote_disconnected"));
        assert_eq!(item["confidence"], json!("unobserved"));
    }
}

/// 전역 attach client에 원격 자식과 연결된 holder 세션을 넣고, 끝나면 뺀다.
#[cfg(feature = "gui")]
struct RemoteChildren(Vec<u32>);

#[cfg(feature = "gui")]
impl RemoteChildren {
    fn insert(children: &[(u32, Option<Instant>)]) -> Self {
        use crate::remote::agent_children::client::{Child, client};
        let mut client = client();
        for (surface, gone_at) in children {
            let session = client.sessions.entry(*surface).or_default();
            session.connected = true;
            session.origin = Some(1);
            client.children.insert(
                *surface,
                Child {
                    workspace: *surface,
                    remote: 1,
                    plugin: "p".into(),
                    namespace: "p".into(),
                    gone_at: *gone_at,
                    hooks: None,
                },
            );
        }
        Self(children.iter().map(|(surface, _)| *surface).collect())
    }
}

#[cfg(feature = "gui")]
impl Drop for RemoteChildren {
    fn drop(&mut self) {
        let mut client = crate::remote::agent_children::client::client();
        for surface in &self.0 {
            client.children.remove(surface);
            client.sessions.remove(surface);
        }
    }
}
