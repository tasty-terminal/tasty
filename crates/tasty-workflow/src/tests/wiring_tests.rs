//! 자리의 연결 — 타입, 변환, 기본값, 순서, 대신할 자리.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

fn int() -> Value {
    json!({"type": "int64"})
}

#[test]
fn an_int64_field_feeds_an_int64_input_and_a_string_input_only_with_a_conversion() {
    let slots = |label: Value| {
        vec![
            takes(
                "count.user",
                "n",
                int(),
                json!({"from_task": "producer", "pointer": "/count"}),
            ),
            takes("label.user", "label", json!({"type": "string"}), label),
            gives("producer", object(json!({"count": int()}))),
        ]
    };
    let mut w = World::new();
    let e = w.refused(one_job(slots(
        json!({"from_task": "producer", "pointer": "/count"}),
    )));
    assert_eq!(e.location, "/jobs/0/graph/tasks/1/bindings/label");
    for part in ["label.user", "producer", "/count", "string", "int64"] {
        assert!(e.message.contains(part), "{part}: {}", e.message);
    }

    let run = w.graph(slots(
        json!({"from_task": "producer", "pointer": "/count", "convert": "to_string"}),
    ));
    // 뒤에 선언한 자리를 앞의 자리가 읽어도 된다.
    assert_eq!(w.state(&run, "producer"), SlotState::Requested);
    assert_eq!(w.state(&run, "count.user"), SlotState::Pending);
    w.done(&run, "producer", json!({"count": 3}));
    assert_eq!(w.input(&run, "count.user"), json!({"n": 3}));
    assert_eq!(w.input(&run, "label.user"), json!({"label": "3"}));
}

#[test]
fn dotted_ids_and_escaped_pointers_reach_the_right_field() {
    let mut w = World::new();
    let run = w.graph(vec![
        gives(
            "stage.one",
            object(json!({"a/b": {"type": "string"}, "a~b": int()})),
        ),
        slot(
            "stage.two",
            json!({"input_schema": object(json!({"slash": {"type": "string"}, "tilde": int()}))}),
            json!({"bindings": {
                "slash": {"from_task": "stage.one", "pointer": "/a~1b"},
                "tilde": {"from_task": "stage.one", "pointer": "/a~0b"}}}),
        ),
    ]);
    w.done(&run, "stage.one", json!({"a/b": "slash", "a~b": 7}));
    assert_eq!(
        w.input(&run, "stage.two"),
        json!({"slash": "slash", "tilde": 7})
    );
}

#[test]
fn cycles_missing_fields_and_unknown_sources_are_refused_before_anything_is_stored() {
    let any = || json!({"type": "json"});
    let mut w = World::new();
    let e = w.refused(one_job(vec![
        takes("a", "v", any(), json!({"from_task": "b"})),
        takes("b", "v", any(), json!({"from_task": "a"})),
    ]));
    assert_eq!(e.location, "/jobs/0/graph/tasks");
    assert!(e.message.starts_with("dependency cycle: "), "{}", e.message);
    for id in ["a", "b"] {
        assert!(e.message.contains(id), "{}", e.message);
    }

    let e = w.refused(one_job(vec![
        gives("p", object(json!({"count": int()}))),
        takes(
            "c",
            "n",
            int(),
            json!({"from_task": "p", "pointer": "/cnt"}),
        ),
    ]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/1/bindings/n/pointer");

    let e = w.refused(one_job(vec![takes(
        "c",
        "n",
        int(),
        json!({"from_task": "ghost"}),
    )]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/bindings/n");
    assert!(e.message.contains("not found: ghost"), "{}", e.message);

    let e = w.refused(one_job(vec![slot(
        "c",
        json!({"input_schema": object(json!({"n": int()}))}),
        json!({}),
    )]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/bindings/n");
}

/// 대신할 자리는 원래 자리를 기다린다. 원래 자리가 그 결과를 기다리면 서로 기다린다.
#[test]
fn a_main_that_waits_for_its_own_fallback_is_a_cycle() {
    let mut w = World::new();
    let e = w.refused(one_job(vec![
        slot(
            "first",
            json!({}),
            json!({"depends_on": ["recover"],
                "on_failure": {"kind": "fallback", "task": "recover"}}),
        ),
        plain("recover"),
    ]));
    assert!(e.message.starts_with("dependency cycle"), "{}", e.message);
}

/// 순서로 기다리는 자리는 원래 자리가 실패하면 대신할 자리까지 기다린다. 대신할 자리가 그 자리를
/// 기다리면 둘 다 영영 돌지 못한다.
#[test]
fn a_fallback_that_waits_for_a_slot_behind_its_main_is_a_cycle() {
    let main = || {
        slot(
            "m",
            json!({}),
            json!({"on_failure": {"kind": "fallback", "task": "f"}}),
        )
    };
    let mut w = World::new();
    for slots in [
        vec![main(), after("f", &["m"])],
        vec![main(), after("d", &["m"]), after("f", &["d"])],
    ] {
        let e = w.refused(one_job(slots));
        assert_eq!(e.location, "/jobs/0/graph/tasks");
        assert!(e.message.starts_with("dependency cycle"), "{}", e.message);
    }
}

/// 여러 자리가 같은 자리로 대신하면, 원래 자리가 모두 실패했을 때만 그 자리가 돈다. 선언 순서와 무관하다.
#[test]
fn a_shared_fallback_does_not_depend_on_the_order_of_its_mains() {
    let main = |id: &str| {
        slot(
            id,
            json!({}),
            json!({"on_failure": {"kind": "fallback", "task": "f"}}),
        )
    };
    for order in [["a", "b"], ["b", "a"]] {
        for b_fails in [true, false] {
            let mut w = World::new();
            let run = w.graph(vec![main(order[0]), main(order[1]), plain("f")]);
            w.fail(&run, "a");
            assert_eq!(w.state(&run, "f"), SlotState::Pending, "{order:?}");
            if b_fails {
                w.fail(&run, "b");
                assert_eq!(w.state(&run, "f"), SlotState::Requested, "{order:?}");
            } else {
                w.done(&run, "b", json!({}));
                assert!(w.not_selected(&run, "f"), "{order:?}");
            }
        }
    }
}

#[test]
fn defaults_fill_unbound_fields_and_literals_are_checked_against_the_field() {
    let slots = |limit: Value| {
        vec![slot(
            "c",
            json!({"input_schema": object(json!({
                "mode": {"type": "enum", "values": ["fast", "slow"], "default": "fast"},
                "limit": int()}))}),
            json!({"bindings": {"limit": {"literal": limit}}}),
        )]
    };
    let mut w = World::new();
    let e = w.refused(one_job(slots(json!("ten"))));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/bindings/limit");
    let run = w.graph(slots(json!("10")));
    assert_eq!(w.input(&run, "c"), json!({"mode": "fast", "limit": 10}));
}

fn value_type() -> Value {
    object(json!({"value": int()}))
}

/// main 이 실패하면 recover 가 돌고, use 는 `binding` 으로 값을 받는다.
fn with_fallback(mut consumer: Value, waits: bool) -> Vec<Value> {
    if waits {
        consumer["depends_on"] = json!(["first"]);
    }
    vec![
        slot(
            "first",
            json!({"output_schema": value_type()}),
            json!({"on_failure": {"kind": "fallback", "task": "recover"}}),
        ),
        gives("recover", value_type()),
        consumer,
    ]
}

fn from_first() -> Value {
    json!({"from_task": "first", "pointer": "/value"})
}

fn from_either() -> Value {
    json!({"one_of": [from_first(), {"from_task": "recover", "pointer": "/value"}]})
}

#[test]
fn a_fallback_replaces_the_order_but_not_the_output_of_its_main() {
    let mut w = World::new();
    // 순서는 대신한 자리로 채워지지만 값은 원래 자리에서만 읽는 조합에는 값의 출처가 없다.
    let mixed = with_fallback(takes("use", "v", int(), from_first()), true);
    let e = w.refused(one_job(mixed));
    assert_eq!(e.location, "/jobs/0/graph/tasks/2/bindings");

    let run = w.graph(with_fallback(takes("use", "v", int(), from_either()), true));
    assert_eq!(w.state(&run, "recover"), SlotState::Pending);
    w.fail(&run, "first");
    assert_eq!(w.state(&run, "recover"), SlotState::Requested);
    assert_eq!(w.state(&run, "use"), SlotState::Pending);
    w.done(&run, "recover", json!({"value": 41}));
    assert_eq!(w.input(&run, "use"), json!({"v": 41}));
}

#[test]
fn a_fallback_does_not_run_when_its_main_succeeds() {
    let mut w = World::new();
    let run = w.graph(with_fallback(takes("use", "v", int(), from_either()), true));
    w.done(&run, "first", json!({"value": 1}));
    assert!(w.not_selected(&run, "recover"));
    w.done(&run, "use", json!({}));
    assert_eq!(w.job(&run, "main").state, JobState::Succeeded);
}

#[test]
fn a_main_only_binding_skips_the_consumer_when_the_fallback_ran() {
    let mut w = World::new();
    let run = w.graph(with_fallback(takes("use", "v", int(), from_first()), false));
    w.fail(&run, "first");
    w.done(&run, "recover", json!({"value": 41}));
    assert_eq!(w.state(&run, "use"), SlotState::Skipped);
}

#[test]
fn a_fallback_is_a_slot_of_the_job_and_continue_downstream_reads_no_failed_value() {
    let mut w = World::new();
    let fallback =
        |policy: Value| one_job(vec![slot("m", json!({}), json!({"on_failure": policy}))]);
    let e = w.refused(fallback(json!({"kind": "fallback", "task": "ghost"})));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/on_failure/task");
    let e = w.refused(fallback(
        json!({"kind": "fallback", "inline": {"name": "x"}}),
    ));
    assert_eq!(e.location, "/jobs/0/graph/tasks/0/on_failure");

    let mut reader = takes("c", "v", json!({"type": "json"}), json!({"from_task": "p"}));
    reader["on_failure"] = json!({"kind": "continue_downstream"});
    let e = w.refused(one_job(vec![plain("p"), reader]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/1/on_failure");
}

#[test]
fn continue_downstream_runs_after_a_failed_dependency() {
    let mut w = World::new();
    let run = w.graph(vec![
        plain("p"),
        slot(
            "cleanup",
            json!({}),
            json!({"depends_on": ["p"], "on_failure": {"kind": "continue_downstream"}}),
        ),
        after("strict", &["p"]),
    ]);
    w.fail(&run, "p");
    assert_eq!(w.state(&run, "cleanup"), SlotState::Requested);
    assert_eq!(w.state(&run, "strict"), SlotState::Skipped);
}

/// 값에 든 셸 구문이나 자리표시는 문자열 그대로 간다.
#[test]
fn a_string_value_is_passed_on_untouched() {
    let text = "${task.p.output} $(rm -rf /)";
    let mut w = World::new();
    let run = w.graph(vec![
        gives("p", json!({"type": "string"})),
        takes(
            "c",
            "text",
            json!({"type": "string"}),
            json!({"from_task": "p"}),
        ),
    ]);
    w.done(&run, "p", json!(text));
    assert_eq!(w.input(&run, "c"), json!({"text": text}));
}

#[test]
fn a_one_of_with_no_succeeded_source_skips_a_required_input() {
    let either = json!({"one_of": [{"from_task": "a"}, {"from_task": "b"}]});
    let mut w = World::new();
    let run = w.graph(vec![
        plain("a"),
        plain("b"),
        takes("c", "v", json!({"type": "json"}), either.clone()),
        takes("d", "v", json!({"type": "json", "optional": true}), either),
    ]);
    w.fail(&run, "a");
    assert_eq!(
        w.state(&run, "c"),
        SlotState::Pending,
        "waits for every source"
    );
    w.fail(&run, "b");
    assert_eq!(w.state(&run, "c"), SlotState::Skipped);
    assert_eq!(w.input(&run, "d"), json!({}));
}

/// 앞 자리가 내지 않은 값을 읽는 필드는, 빠져도 되면 비워 두고 기본값이 있으면 그것을 쓴다.
#[test]
fn an_optional_source_value_that_is_absent_is_left_out() {
    let text = |extra: &str, value: Value| {
        let mut v = json!({"type": "string"});
        v[extra] = value;
        v
    };
    let note = |from: &str| json!({"from_task": from, "pointer": "/note"});
    let source = || object(json!({"note": text("optional", json!(true))}));
    let mut w = World::new();
    let run = w.graph(vec![
        gives("a", source()),
        gives("b", source()),
        takes("bare", "v", text("optional", json!(true)), note("a")),
        takes("filled", "v", text("default", json!("none")), note("a")),
        takes(
            "either",
            "v",
            text("default", json!("none")),
            json!({"one_of": [note("a"), note("b")]}),
        ),
    ]);
    w.done(&run, "a", json!({}));
    w.fail(&run, "b");
    assert_eq!(w.input(&run, "bare"), json!({}));
    assert_eq!(w.input(&run, "filled"), json!({"v": "none"}));
    assert_eq!(w.input(&run, "either"), json!({"v": "none"}));
}

/// 두 출처가 모두 성공하면 하나를 고르지 않고 입력 단계에서 실패한다.
#[test]
fn a_one_of_with_two_succeeded_sources_fails_at_the_input_stage() {
    let either = json!({"one_of": [{"from_task": "a"}, {"from_task": "b"}]});
    let mut w = World::new();
    let run = w.graph(vec![
        plain("a"),
        plain("b"),
        takes("c", "v", json!({"type": "json"}), either),
    ]);
    w.done(&run, "a", json!(1));
    w.done(&run, "b", json!(2));
    let c = w.slot(&run, "c");
    assert_eq!(c.state, SlotState::Failed);
    let error = c.error.expect("error");
    assert_eq!(error.stage, "input");
    assert!(error.message.contains("exactly one"), "{}", error.message);
    assert!(c.request_key.is_none(), "no run is requested");
}

/// 확인하지 않은 `json` 값은 읽을 때 검사한다. 어긋나면 실행을 요청하지 않는다.
#[test]
fn an_asserted_value_of_another_type_fails_at_the_input_stage() {
    let mut w = World::new();
    let run = w.graph(vec![
        plain("p"),
        takes(
            "c",
            "n",
            int(),
            json!({"from_task": "p", "convert": "assert"}),
        ),
    ]);
    w.done(&run, "p", json!("text"));
    let c = w.slot(&run, "c");
    assert_eq!(c.error.expect("error").stage, "input");
    assert_eq!(w.tasks.runs.borrow().len(), 1);
}

#[test]
fn a_session_is_read_from_a_task_that_keeps_one() {
    let read = json!({"from_task": "talk", "read": "session"});
    let mut w = World::new();
    let e = w.refused(one_job(vec![
        plain("talk"),
        takes("next", "s", json!({"type": "string"}), read.clone()),
    ]));
    assert_eq!(e.location, "/jobs/0/graph/tasks/1/bindings/s/read");

    let run = w.local_graph(vec![
        slot("talk", json!({"session": true}), json!({})),
        takes("next", "s", json!({"type": "string"}), read),
    ]);
    let id = w.task_run(&run, "talk");
    w.tasks
        .change(&id, |r| r.report.session = Some(json!("session-1")));
    w.done(&run, "talk", json!(null));
    assert_eq!(w.input(&run, "next"), json!({"s": "session-1"}));
}

/// 실패한 자리가 남긴 세션은 `one_of` 의 후보가 아니다.
#[test]
fn a_one_of_reads_the_session_of_the_slot_that_succeeded() {
    let talk = |id: &str| slot(id, json!({"session": true}), json!({}));
    let read = |id: &str| json!({"from_task": id, "read": "session"});
    let mut w = World::new();
    let run = w.local_graph(vec![
        talk("a"),
        talk("b"),
        takes(
            "next",
            "s",
            json!({"type": "string"}),
            json!({"one_of": [read("a"), read("b")]}),
        ),
    ]);
    for id in ["a", "b"] {
        let task_run = w.task_run(&run, id);
        w.tasks
            .change(&task_run, |r| r.report.session = Some(json!(id)));
    }
    w.fail(&run, "a");
    w.done(&run, "b", json!(null));
    assert_eq!(w.input(&run, "next"), json!({"s": "b"}));
}
