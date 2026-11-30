use super::super::tests::{child, engine_with_extra, ok};
use super::*;
use crate::runtime::child_terminal::ParentKey;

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
