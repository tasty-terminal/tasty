//! 전이 조건, 건너뜀, 선택된 경로의 합류.

use serde_json::{Value, json};

use super::support::*;
use crate::*;

fn review_type() -> Value {
    object(json!({
        "verdict": {"type": "enum", "values": ["pass", "revise", "review"]},
        "confidence": {"type": "float64", "min": 0, "max": 1}}))
}

fn verdict_is(v: &str) -> Value {
    json!({"compare": {"path": "/verdict", "op": "eq", "value": v}})
}

fn reviewer(id: &str, transitions: Value) -> Value {
    slot(
        id,
        json!({"output_schema": review_type()}),
        json!({"transitions": transitions}),
    )
}

/// review 의 판정에 따라 ship·fix·human 중 하나를 고른다.
fn review_slots(transitions: Value) -> Vec<Value> {
    vec![
        reviewer("review", transitions),
        plain("ship"),
        plain("fix"),
        plain("human"),
    ]
}

fn three_way() -> Value {
    json!({"cases": [
        {"when": verdict_is("pass"), "to": ["ship"]},
        {"when": {"in": {"path": "/verdict", "values": ["revise"]}}, "to": ["fix"]}],
        "otherwise": ["human"]})
}

fn only_pass() -> Value {
    json!({"cases": [{"when": verdict_is("pass"), "to": ["ship"]}], "no_match": "finish"})
}

fn verdict(v: &str, confidence: f64) -> Value {
    json!({"verdict": v, "confidence": confidence})
}

fn blocked_by(source: &str, state: &str) -> Option<SkipReason> {
    Some(SkipReason::UpstreamUnavailable {
        source: source.into(),
        source_state: state.into(),
    })
}

#[test]
fn each_verdict_runs_only_its_own_branch() {
    for (v, chosen) in [("pass", "ship"), ("revise", "fix"), ("review", "human")] {
        let mut w = World::new();
        let run = w.graph(review_slots(three_way()));
        for t in ["ship", "fix", "human"] {
            assert_eq!(w.state(&run, t), SlotState::Pending, "{t} before review");
        }
        w.done(&run, "review", verdict(v, 0.95));
        let route = w.slot(&run, "review").route.expect("route");
        assert_eq!(route.selected, [chosen]);
        assert_eq!(route.otherwise, v == "review");
        for t in ["ship", "fix", "human"] {
            if t == chosen {
                assert_eq!(w.state(&run, t), SlotState::Requested, "{v}: {t}");
            } else {
                assert!(w.not_selected(&run, t), "{v}: {t}");
            }
        }
    }
}

#[test]
fn exclusive_cases_that_both_hold_fail_the_route_and_hide_no_branch() {
    let mut w = World::new();
    // 제출 때 겹침을 알 수 없는 두 조건(서로 다른 위치).
    let run = w.graph(review_slots(json!({"cases": [
        {"when": verdict_is("pass"), "to": ["ship"]},
        {"when": {"compare": {"path": "/confidence", "op": "ge", "value": 0.5}}, "to": ["fix"]}],
        "no_match": "finish"})));
    w.done(&run, "review", verdict("pass", 0.9));
    let review = w.slot(&run, "review");
    assert_eq!(review.state, SlotState::Failed);
    let error = review.error.expect("error");
    assert_eq!(error.stage, "route");
    assert!(error.message.contains("exclusive"), "{}", error.message);
    assert!(review.route.is_none());
    for t in ["ship", "fix"] {
        assert_eq!(w.slot(&run, t).skip, blocked_by("review", "failed"));
    }
}

#[test]
fn exclusive_cases_known_to_overlap_are_refused_at_submission() {
    for first in [
        verdict_is("review"),
        json!({"in": {"path": "/verdict", "values": ["pass", "review"]}}),
    ] {
        let mut w = World::new();
        let e = w.refused(one_job(review_slots(json!({"cases": [
            {"when": first, "to": ["ship"]},
            {"when": verdict_is("review"), "to": ["fix"]}], "no_match": "finish"}))));
        assert!(e.message.contains("can both hold"), "{}", e.message);
        assert_eq!(e.location, "/jobs/0/graph/tasks/0/transitions/cases/1/when");
    }
}

#[test]
fn all_matches_selects_every_true_case_and_the_join_waits_for_both() {
    let mut w = World::new();
    let mut slots = review_slots(json!({"mode": "all_matches", "cases": [
        {"when": verdict_is("pass"), "to": ["ship"]},
        {"when": {"compare": {"path": "/confidence", "op": "ge", "value": 0.5}}, "to": ["fix"]}],
        "no_match": "finish"}));
    slots.push(after("join", &["ship", "fix"]));
    let run = w.graph(slots);
    w.done(&run, "review", verdict("pass", 0.9));
    w.done(&run, "ship", json!({}));
    assert_eq!(w.state(&run, "join"), SlotState::Pending);
    w.done(&run, "fix", json!({}));
    assert_eq!(w.state(&run, "join"), SlotState::Requested);
}

#[test]
fn no_match_finish_selects_nothing_and_the_job_still_succeeds() {
    let mut w = World::new();
    let run = w.graph(review_slots(only_pass()));
    w.done(&run, "review", verdict("revise", 0.2));
    let review = w.slot(&run, "review");
    assert_eq!(review.state, SlotState::Succeeded);
    assert_eq!(review.route.expect("route").selected, [""; 0]);
    assert!(w.not_selected(&run, "ship"));
    // fix·human 은 전이 대상이 아니라 처음부터 돈다.
    w.done(&run, "fix", json!({}));
    w.done(&run, "human", json!({}));
    assert_eq!(w.job(&run, "main").state, JobState::Succeeded);
}

/// a 가 b 또는 c 를 고른다. c 아래로 c2 → c3 가 이어지고 d 는 b 와 c3 에서 합류한다.
fn diamond(mode: &str) -> Vec<Value> {
    vec![
        reviewer(
            "a",
            json!({"mode": mode, "cases": [
                {"when": verdict_is("pass"), "to": ["b"]},
                {"when": {"compare": {"path": "/confidence", "op": "lt", "value": 0.5}}, "to": ["c"]}],
                "no_match": "finish"}),
        ),
        plain("b"),
        plain("c"),
        after("c2", &["c"]),
        after("c3", &["c2"]),
        after("d", &["b", "c3"]),
    ]
}

#[test]
fn a_join_after_an_unselected_multistage_branch_waits_only_for_the_selected_one() {
    let mut w = World::new();
    let run = w.graph(diamond("exclusive"));
    w.done(&run, "a", verdict("pass", 0.9));
    for t in ["c", "c2", "c3"] {
        assert!(w.not_selected(&run, t), "{t}");
    }
    assert_eq!(w.state(&run, "d"), SlotState::Pending, "b still running");
    w.done(&run, "b", json!({}));
    assert_eq!(w.state(&run, "d"), SlotState::Requested);
}

#[test]
fn a_selected_branch_that_fails_is_not_hidden_by_the_join() {
    let mut w = World::new();
    let run = w.graph(diamond("exclusive"));
    w.done(&run, "a", verdict("pass", 0.9));
    w.fail(&run, "b");
    assert_eq!(w.slot(&run, "d").skip, blocked_by("b", "failed"));
    assert_eq!(w.job(&run, "main").state, JobState::Failed);
}

#[test]
fn two_selected_branches_join_only_after_both_finish() {
    let mut w = World::new();
    let run = w.graph(diamond("all_matches"));
    w.done(&run, "a", verdict("pass", 0.1));
    w.done(&run, "b", json!({}));
    w.done(&run, "c", json!({}));
    w.done(&run, "c2", json!({}));
    assert_eq!(w.state(&run, "d"), SlotState::Pending);
    w.done(&run, "c3", json!({}));
    assert_eq!(w.state(&run, "d"), SlotState::Requested);
}

#[test]
fn a_slot_with_no_selected_incoming_path_is_not_selected_either() {
    let mut w = World::new();
    let run = w.graph(diamond("exclusive"));
    let report = w.done(&run, "a", verdict("revise", 0.9));
    for t in ["b", "c", "c2", "c3", "d"] {
        assert!(w.not_selected(&run, t), "{t}");
    }
    assert_eq!(w.job(&run, "main").state, JobState::Succeeded);
    assert_eq!(report.finished_runs, [run]);
}

/// 경로가 정해지기 전에 다른 앞 자리가 먼저 끝나도 열지 않는다. 순서를 바꿔 두 번 본다.
#[test]
fn a_target_waits_for_its_route_even_when_its_other_dependency_finishes_first() {
    for route_first in [false, true] {
        let mut w = World::new();
        let mut slots = review_slots(three_way());
        slots.push(plain("prep"));
        slots[1]["depends_on"] = json!(["prep"]);
        let run = w.graph(slots);
        for prep in [!route_first, route_first] {
            assert_eq!(w.state(&run, "ship"), SlotState::Pending, "{route_first}");
            if prep {
                w.done(&run, "prep", json!({}));
            } else {
                w.done(&run, "review", verdict("pass", 1.0));
            }
        }
        assert_eq!(w.state(&run, "ship"), SlotState::Requested, "{route_first}");
    }
}

fn number() -> Value {
    object(json!({"v": {"type": "int64"}}))
}

/// d 가 갈래의 값을 `binding` 으로 받는다.
fn data_graph(binding: Value, field: Value) -> Vec<Value> {
    let mut slots = diamond("exclusive");
    slots[1] = gives("b", number());
    slots[2] = gives("c", number());
    slots[5] = takes("d", "v", field, binding);
    slots[5]["depends_on"] = json!(["b", "c3"]);
    slots
}

#[test]
fn a_required_input_from_a_branch_that_may_not_run_is_refused() {
    let mut w = World::new();
    let e = w.refused(one_job(data_graph(
        json!({"from_task": "b", "pointer": "/v"}),
        json!({"type": "int64"}),
    )));
    assert!(e.message.contains("one_of"), "{}", e.message);
    assert_eq!(e.location, "/jobs/0/graph/tasks/5/bindings/v");
}

#[test]
fn a_one_of_binding_takes_the_value_of_whichever_branch_ran() {
    for (v, confidence, ran, value) in [("pass", 0.9, "b", 7), ("revise", 0.1, "c", 9)] {
        let mut w = World::new();
        let run = w.graph(data_graph(
            json!({"one_of": [{"from_task": "b", "pointer": "/v"},
                              {"from_task": "c", "pointer": "/v"}]}),
            json!({"type": "int64"}),
        ));
        w.done(&run, "a", verdict(v, confidence));
        w.done(&run, ran, json!({"v": value}));
        if ran == "c" {
            w.done(&run, "c2", json!({}));
            w.done(&run, "c3", json!({}));
        }
        assert_eq!(w.input(&run, "d"), json!({"v": value}));
    }
}

#[test]
fn an_optional_input_from_an_unselected_branch_is_left_out() {
    let mut w = World::new();
    let run = w.graph(data_graph(
        json!({"from_task": "c", "pointer": "/v"}),
        json!({"type": "int64", "default": 0}),
    ));
    w.done(&run, "a", verdict("pass", 0.9));
    w.done(&run, "b", json!({"v": 7}));
    assert_eq!(w.input(&run, "d"), json!({"v": 0}));
}

#[test]
fn a_chain_inside_one_branch_may_read_its_own_producer() {
    let mut w = World::new();
    let mut slots = diamond("exclusive");
    slots[2] = gives("c", number());
    slots[3] = takes(
        "c2",
        "v",
        json!({"type": "int64"}),
        json!({"from_task": "c", "pointer": "/v"}),
    );
    let run = w.graph(slots);
    w.done(&run, "a", verdict("revise", 0.1));
    w.done(&run, "c", json!({"v": 3}));
    assert_eq!(w.input(&run, "c2"), json!({"v": 3}));
}

/// 원래 자리의 전이 대상은 경로가 정해지지 않았으므로 건너뛰고, 값은 실제로 성공한 쪽에서 받는다.
#[test]
fn a_failed_main_routes_nothing_and_its_fallback_supplies_the_value() {
    let mut w = World::new();
    let run = w.graph(vec![
        slot(
            "first",
            json!({"output_schema": number()}),
            json!({"on_failure": {"kind": "fallback", "task": "recover"},
                "transitions": {"cases": [
                    {"when": {"compare": {"path": "/v", "op": "gt", "value": 0}}, "to": ["next"]}],
                    "no_match": "finish"}}),
        ),
        gives("recover", number()),
        plain("next"),
        slot(
            "use",
            json!({"input_schema": number()}),
            json!({"depends_on": ["first"],
                "bindings": {"v": {"one_of": [{"from_task": "first", "pointer": "/v"},
                                              {"from_task": "recover", "pointer": "/v"}]}}}),
        ),
    ]);
    w.fail(&run, "first");
    assert_eq!(w.slot(&run, "next").skip, blocked_by("first", "failed"));
    w.done(&run, "recover", json!({"v": 5}));
    assert_eq!(w.input(&run, "use"), json!({"v": 5}));
}

#[test]
fn a_fallback_whose_main_was_not_selected_is_not_selected_either() {
    let mut w = World::new();
    let mut slots = review_slots(only_pass());
    slots[1]["on_failure"] = json!({"kind": "fallback", "task": "fix"});
    let run = w.graph(slots);
    w.done(&run, "review", verdict("revise", 0.5));
    assert!(w.not_selected(&run, "ship"));
    assert!(w.not_selected(&run, "fix"));
}

#[test]
fn transitions_are_checked_against_the_declared_output_and_targets() {
    let when =
        |when: Value| json!({"cases": [{"when": when, "to": ["ship"]}], "no_match": "finish"});
    let compare = |path: &str, op: &str, value: Value| {
        when(json!({"compare": {"path": path, "op": op, "value": value}}))
    };
    let to = |id: &str| json!({"cases": [{"when": verdict_is("pass"), "to": [id]}], "no_match": "finish"});
    let mut both = to("ship");
    both["otherwise"] = json!(["fix"]);
    let cases = [
        (compare("/confidence", "eq", json!(0.5)), "lt/le/gt/ge"),
        (compare("/verdict", "gt", json!("pass")), "eq/ne only"),
        (when(verdict_is("maybe")), "unknown enum value"),
        (compare("/nope", "eq", json!(1)), "missing field"),
        (compare("", "eq", json!(1)), "a condition compares"),
        (to("elsewhere"), "not a task of this job"),
        (to("review"), "cannot select itself"),
        (
            json!({"cases": [{"when": verdict_is("pass"), "to": ["ship"]}]}),
            "no_match",
        ),
        (both, "not both"),
        (
            json!({"cases": [], "no_match": "finish"}),
            "at least one case",
        ),
        (when(json!({"all": []})), "at least one condition"),
    ];
    for (transitions, expect) in cases {
        let mut w = World::new();
        let e = w.refused(one_job(review_slots(transitions)));
        assert!(e.message.contains(expect), "{expect}: {}", e.message);
        assert!(
            e.location.starts_with("/jobs/0/graph/tasks/0/transitions"),
            "{expect}: {}",
            e.location
        );
    }
}

#[test]
fn a_target_cannot_revive_itself_through_its_failure_policy() {
    let mut w = World::new();
    let mut slots = review_slots(three_way());
    slots[1]["on_failure"] = json!({"kind": "continue_downstream"});
    let e = w.refused(one_job(slots));
    assert!(e.message.contains("continue_downstream"), "{}", e.message);

    let mut slots = review_slots(three_way());
    slots.push(slot(
        "origin",
        json!({}),
        json!({"on_failure": {"kind": "fallback", "task": "fix"}}),
    ));
    let e = w.refused(one_job(slots));
    assert!(e.message.contains("fallback of origin"), "{}", e.message);
}

/// 선택되지 않은 자리 뒤는 실패한 자리 뒤가 아니다.
#[test]
fn continue_downstream_does_not_open_a_slot_after_an_unselected_branch() {
    let mut w = World::new();
    let run = w.graph(vec![
        slot(
            "p",
            json!({"output_schema": object(json!({"go": {"type": "boolean"}}))}),
            json!({"transitions": {"cases": [
                {"when": {"compare": {"path": "/go", "op": "eq", "value": true}}, "to": ["q"]}],
                "no_match": "finish"}}),
        ),
        plain("q"),
        slot(
            "after",
            json!({}),
            json!({"depends_on": ["q"], "on_failure": {"kind": "continue_downstream"}}),
        ),
    ]);
    w.done(&run, "p", json!({"go": false}));
    assert!(w.not_selected(&run, "q"));
    assert!(w.not_selected(&run, "after"));
}

#[test]
fn a_condition_that_reads_a_missing_optional_value_fails_the_route() {
    let mut w = World::new();
    let run = w.graph(vec![
        slot(
            "p",
            json!({"output_schema": object(json!({"score": {"type": "int64", "optional": true}}))}),
            json!({"transitions": {"cases": [
                {"when": {"compare": {"path": "/score", "op": "ge", "value": 3}}, "to": ["q"]}],
                "no_match": "finish"}}),
        ),
        plain("q"),
    ]);
    w.done(&run, "p", json!({}));
    let error = w.slot(&run, "p").error.expect("route failure");
    assert_eq!(error.stage, "route");
    assert!(error.message.contains("no value at '/score'"), "{error:?}");
    assert_eq!(w.state(&run, "q"), SlotState::Skipped);
}

/// 레코드 목록을 그대로 내는 자리의 조건은 레코드에 든 출력을 그 자리의 타입으로 읽는다.
#[test]
fn a_condition_reads_the_record_of_an_input_slot_with_that_slots_type() {
    let records = json!({"type": "list", "items": object(json!({
        "task_id": {"type": "string"},
        "state": {"type": "enum", "values": ["succeeded", "failed", "cancelled", "skipped"]},
        "has_output": {"type": "boolean"},
        "output": {"type": "json", "optional": true},
        "attempt_id": {"type": "string", "optional": true}}))});
    let slots = |op: &str, input: &str| {
        vec![
            gives("x", object(json!({"n": {"type": "int64"}}))),
            plain("y"),
            slot(
                "all",
                json!({"input_schema": object(json!({"inputs": records})),
                    "output_schema": records}),
                json!({"bindings": {"inputs": {"records_of": ["x", "y"]}},
                    "transitions": {"cases": [
                        {"when": {"compare": {"input": input, "path": "/n", "op": op,
                                              "value": "9007199254740993"}}, "to": ["big"]}],
                        "no_match": "finish"}}),
            ),
            plain("big"),
        ]
    };
    let mut w = World::new();
    let e = w.refused(one_job(slots("ge", "big")));
    assert!(e.message.contains("not an input"), "{}", e.message);
    let e = w.refused(one_job(slots("ge", "y")));
    assert!(e.message.contains("json"), "{}", e.message);

    let run = w.graph(slots("ge", "x"));
    w.done(&run, "x", json!({"n": 9007199254740993_i64}));
    w.fail(&run, "y");
    let input = w.input(&run, "all");
    assert_eq!(input["inputs"][0]["task_id"], "x");
    assert_eq!(input["inputs"][0]["output"]["n"], 9007199254740993_i64);
    assert_eq!(input["inputs"][1]["state"], "failed");
    assert_eq!(input["inputs"][1]["has_output"], false);
    w.done(&run, "all", input["inputs"].clone());
    assert_eq!(w.slot(&run, "all").route.expect("route").selected, ["big"]);
}

/// 선택된 자리가 실패하고 대신할 자리가 성공하면, 선택되지 않은 자리가 있어도 job 은 성공이다.
#[test]
fn a_selected_branch_recovered_by_its_fallback_ends_the_job_as_succeeded() {
    let mut w = World::new();
    let run = w.graph(vec![
        reviewer(
            "p",
            json!({"cases": [{"when": verdict_is("pass"), "to": ["a"]}], "otherwise": ["b"]}),
        ),
        slot(
            "a",
            json!({}),
            json!({"on_failure": {"kind": "fallback", "task": "fb"}}),
        ),
        plain("fb"),
        plain("b"),
        after("end", &["a"]),
    ]);
    w.done(&run, "p", verdict("pass", 1.0));
    w.fail(&run, "a");
    assert_eq!(w.state(&run, "end"), SlotState::Pending);
    w.done(&run, "fb", json!({}));
    w.done(&run, "end", json!({}));
    assert_eq!(w.job(&run, "main").state, JobState::Succeeded);
}

/// 선택되지 않은 자리는 무관한 자리의 실패를 가리지 않는다.
#[test]
fn an_unrelated_failure_still_fails_a_job_with_an_unselected_branch() {
    let mut w = World::new();
    let run = w.graph(vec![
        reviewer("review", only_pass()),
        plain("ship"),
        plain("z"),
    ]);
    w.done(&run, "review", verdict("revise", 0.2));
    w.fail(&run, "z");
    assert_eq!(w.job(&run, "main").state, JobState::Failed);
}
