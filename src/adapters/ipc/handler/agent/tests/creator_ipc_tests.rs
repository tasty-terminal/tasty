//! 제출이 요청의 `caller_surface_id` 를 실행을 만든 surface 로 남기고, `agent.workflow_list` 가 그 값을 싣고
//! `created_by_surface` 로 고른다.

use serde_json::{Value, json};

use super::host::{Host, plain, two_jobs};

/// `(실행 id, created_by_surface)`.
fn creators(host: &mut Host, filter: Option<u32>) -> Vec<(String, Option<u64>)> {
    let listed = host.ok(
        "agent.workflow_list",
        json!({ "created_by_surface": filter }),
    );
    let runs = listed["workflows"].as_array().expect("workflows").iter();
    runs.map(|run| {
        let id = run["run_id"].as_str().expect("run id").to_string();
        (id, run["created_by_surface"].as_u64())
    })
    .collect()
}

fn submitted(host: &mut Host, method: &str, params: Value) -> String {
    let answer = host.ok(method, params);
    answer["run_id"].as_str().expect("run id").to_string()
}

#[test]
fn a_run_keeps_the_surface_that_asked_for_it_and_the_list_filters_by_it() {
    let mut host = Host::new();
    let one = json!({"task": plain(), "caller_surface_id": 7});
    let one = submitted(&mut host, "agent.task_create", one);
    let many = json!({"workflow": two_jobs(), "caller_surface_id": 4});
    let many = submitted(&mut host, "agent.workflow_submit", many);
    let anonymous = submitted(&mut host, "agent.task_create", json!({ "task": plain() }));

    let mut all = creators(&mut host, None);
    all.sort();
    let mut expected = vec![
        (one.clone(), Some(7)),
        (many.clone(), Some(4)),
        (anonymous, None),
    ];
    expected.sort();
    assert_eq!(all, expected);
    assert_eq!(creators(&mut host, Some(7)), [(one, Some(7))]);
    assert_eq!(creators(&mut host, Some(4)), [(many, Some(4))]);
    assert_eq!(creators(&mut host, Some(8)), []);
}

// 기록 쪽은 틀린 값을 무시한다. 만든 surface 는 부가 정보라 그 때문에 제출을 거절하지 않는다. 필터는 요청자가
// 고른 조건이라 무시하면 다른 목록이 나가므로 거절한다.
#[test]
fn a_malformed_creator_is_ignored_when_recorded_and_refused_as_a_filter() {
    let mut host = Host::new();
    for bad in [json!("seven"), json!(4_294_967_296_u64)] {
        let asked = json!({"task": plain(), "caller_surface_id": bad});
        let run = submitted(&mut host, "agent.task_create", asked);
        assert_eq!(host.run(&run).created_by_surface, None);
    }
    let (code, _) = host.refused(
        "agent.workflow_list",
        json!({"created_by_surface": "seven"}),
    );
    assert_eq!(code, -32602);
}
