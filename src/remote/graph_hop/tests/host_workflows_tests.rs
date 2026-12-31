//! mirror 로 보낼 사본의 크기 제한과 뺄 값. task 실행의 사본은 `TaskRunCard::for_remote` 의 시험이 본다.

use super::*;
use crate::runtime::workflow_query::fixtures::{card, host, run, slot};
use tasty_agent::TaskState;
use tasty_ipc::graph_hop::{GraphHopMsg, RemoteWorkflows};
use tasty_task_runtime::run_card::TogetherTask;

#[test]
fn a_remote_copy_leaves_out_run_inputs_and_job_results() {
    let mut sent = run("r1", vec![("build", vec![slot("a", None)])]);
    sent.inputs = serde_json::json!({"token": "secret"});
    sent.jobs[0].result = Some(serde_json::json!("secret"));
    let copy = host(vec![sent], Vec::new()).for_remote().expect("copy");
    assert!(copy.runs[0].inputs.is_null());
    assert_eq!(copy.runs[0].jobs[0].result, None);
    assert_eq!(copy.runs[0].jobs[0].slots[0].id, "a");
}

#[test]
fn a_host_with_too_many_slots_is_refused_whole() {
    let slots = |n: usize| (0..n).map(|i| slot(&format!("s{i}"), None)).collect();
    let read = |n| host(vec![run("r1", vec![("build", slots(n))])], Vec::new()).for_remote();
    assert!(read(MAX_NODES).is_ok());
    assert_eq!(read(MAX_NODES + 1), Err(Gap::Limit));
}

/// 고정한 판의 정의를 읽고, 사본에서는 명령의 인자를 뺀다. 읽지 못한 정의는 비운다.
#[test]
fn a_slot_without_a_task_run_gets_the_pinned_definition() {
    use tasty_agent::task_def::files;
    let folder = tempfile::tempdir().unwrap();
    let content = serde_json::json!({"command": {"kind": "run", "command": ["deploy", "secret"]}});
    let stored = files::save(folder.path(), Some("deploy"), &content).unwrap();
    let pinned = PinnedTask {
        task_id: stored.id.clone(),
        version: stored.version.clone(),
    };
    let key = def_key(&pinned);
    let mut waiting = slot("a", None);
    waiting.work = SlotWork::Task(pinned);
    let read = host(
        vec![run(
            "r1",
            vec![("build", vec![waiting, slot("gone", None)])],
        )],
        Vec::new(),
    )
    .with_task_defs(Some(folder.path()));
    assert_eq!(read.task_defs.keys().collect::<Vec<_>>(), [&key]);
    assert_eq!(read.task_defs[&key].command_text, "deploy secret");
    let sent = read.for_remote().expect("copy");
    assert_eq!(sent.task_defs[&key].command_text, "deploy");
}

fn ids(rows: &[RunRow]) -> Vec<&str> {
    rows.iter().map(|row| row.run_id.as_str()).collect()
}

/// 실행이 많고 자리 합계가 한 답의 상한을 넘는 호스트도 행은 모두 보낸다.
#[test]
fn a_busy_host_sends_the_rows_of_all_its_runs() {
    let runs: Vec<_> = (0..700)
        .map(|at| {
            let id = format!("tr-{at}");
            let slots = (0..4).map(|s| slot(&format!("s{s}"), Some(&id))).collect();
            let mut run = run(&format!("{at:032x}"), vec![("build", slots)]);
            run.name = Some("check the worktree on a build machine".into());
            run
        })
        .collect();
    let cards = (0..700).map(|at| failed(&format!("tr-{at}"), "out"));
    let read = host(runs, cards.collect());
    let whole = read.clone().narrowed(None, 0);
    assert_eq!(whole.for_remote(), Err(Gap::Limit), "an older mirror");
    let copy = read
        .narrowed(Some(&WorkflowScope::Rows), 0)
        .for_remote()
        .expect("rows");
    assert_eq!((copy.rows.len(), copy.rows_dropped), (700, 0));
    assert!(copy.runs.is_empty() && copy.task_runs.is_empty());
    received(&copy).expect("an answer within the limit");
}

/// 행도 넘치면 끝난 실행을 오래된 것부터 뺀다. 열린 실행은 오래됐어도 남고, 남은 행의 차례는 그대로다.
#[test]
fn the_oldest_finished_rows_are_dropped_first() {
    const RUNS: u64 = 40;
    let long = "n".repeat(MAX_BYTES / 20);
    let runs = (0..RUNS).map(|at| {
        let mut run = run(&format!("r{at:02}"), Vec::new());
        run.name = Some(long.clone());
        run.created_at = at;
        if at > 0 {
            run.state = tasty_workflow::RunState::Finished;
        }
        run
    });
    let read = host(runs.collect(), Vec::new());
    let copy = read.narrowed(Some(&WorkflowScope::Rows), 0);
    received(&copy).expect("an answer within the limit");
    let kept = copy.rows.len() as u64;
    assert_eq!(copy.rows_dropped as u64, RUNS - kept);
    assert!(kept >= 18, "{kept}");
    let newest = (RUNS + 1 - kept..RUNS).map(|at| format!("r{at:02}"));
    let expected: Vec<_> = std::iter::once("r00".to_string()).chain(newest).collect();
    assert_eq!(ids(&copy.rows), expected);
}

/// 실행 하나를 읽으면 그 실행과 카드만 싣고 행은 모두 싣는다. 자리 상한은 그 실행에만 적용한다.
#[test]
fn one_run_is_sent_with_every_row() {
    let slots = |n: usize| (0..n).map(|i| slot(&format!("s{i}"), None)).collect();
    let mut idle = run("idle", vec![("build", slots(MAX_NODES))]);
    idle.created_at = 9;
    let busy = run("busy", vec![("build", vec![slot("a", Some("tr-1"))])]);
    let huge = run("huge", vec![("build", slots(MAX_NODES + 1))]);
    let cards = vec![
        card("tr-1", TaskState::Running),
        card("tr-other", TaskState::Running),
    ];
    let read = host(vec![idle, busy, huge], cards);
    let one = |run_id: Option<&str>| {
        let scope = WorkflowScope::Run {
            run_id: run_id.map(str::to_owned),
        };
        read.clone().narrowed(Some(&scope), 0).for_remote()
    };
    // 정하지 않으면 도는 실행을 고른다.
    for asked in [Some("busy"), None] {
        let copy = one(asked).expect("a run");
        assert_eq!(copy.runs.len(), 1);
        assert_eq!(copy.runs[0].run_id, "busy");
        assert_eq!(copy.task_runs.keys().collect::<Vec<_>>(), ["tr-1"]);
        assert_eq!(ids(&copy.rows), ["idle", "busy", "huge"]);
    }
    assert!(one(Some("idle")).is_ok());
    assert_eq!(one(Some("huge")), Err(Gap::Limit));
    assert!(one(Some("gone")).expect("rows").runs.is_empty());
}

/// 사본을 답으로 보냈을 때 mirror 가 읽는 task 실행.
fn received(copy: &HostWorkflows) -> Result<BTreeMap<String, TaskRunCard>, Gap> {
    let value = |v: serde_json::Result<serde_json::Value>| v.expect("a value");
    let sent = GraphHopMsg::GraphWorkflowResult {
        request_id: u64::MAX,
        instance: tasty_ipc::instance::instance_id().into(),
        result: Ok(RemoteWorkflows {
            workspace: u32::MAX,
            runs: value(serde_json::to_value(&copy.runs)),
            unreadable: copy.unreadable.clone(),
            task_runs: value(serde_json::to_value(&copy.task_runs)),
            task_defs: value(serde_json::to_value(&copy.task_defs)),
            runner: copy.runner,
            rows: value(serde_json::to_value(&copy.rows)),
            rows_dropped: copy.rows_dropped as u32,
        }),
    };
    let Some(GraphHopMsg::GraphWorkflowResult {
        result: Ok(got), ..
    }) = GraphHopMsg::decode(&sent.encode()?)
    else {
        panic!("a workflow answer");
    };
    Ok(serde_json::from_value(got.task_runs).expect("cards"))
}

/// 끝부분 `tail` 을 남기고 실패한 실행.
fn failed(id: &str, tail: &str) -> TaskRunCard {
    let why = "Run exited with code 3".to_string();
    TaskRunCard {
        exit_code: Some(3),
        error_tail: Some(why.clone()),
        output_tail: Some(tail.to_string()),
        ..card(id, TaskState::Failed { error: why })
    }
}

/// 출력을 뺀 나머지.
fn without_output(card: &TaskRunCard) -> TaskRunCard {
    TaskRunCard {
        output_tail: None,
        output_dropped: None,
        ..card.clone()
    }
}

const STREAM: usize = 64 * 1024;

/// 실패한 실행이 여럿이면 출력만으로 프레임을 넘는다. 큰 출력부터 비우고 끝난 모양과 다른 실행은 그대로 보낸다.
#[test]
fn an_answer_above_the_frame_limit_drops_the_largest_output_first() {
    let mut cards: Vec<_> = (0..4)
        .map(|at| failed(&format!("tr-{at}"), &"x".repeat(2 * STREAM + at)))
        .collect();
    cards[3].output_dropped = Some(5);
    cards.push(card("tr-other", TaskState::Running));
    let read = host(
        vec![run("r1", vec![("build", vec![slot("a", None)])])],
        cards,
    );
    let copy = read.clone().for_remote().expect("copy");
    assert_eq!(copy.runs.len(), 1);
    let got = received(&copy).expect("an answer within the limit");
    assert_eq!(got.len(), 5);
    for (id, sent) in &read.task_runs {
        let (sent, got) = (sent.clone().for_remote(), &got[id]);
        assert_eq!(without_output(got), without_output(&sent));
        if id == "tr-3" {
            let dropped = 5 + 2 * STREAM as u64 + 3;
            assert_eq!(
                (&got.output_tail, got.output_dropped),
                (&None, Some(dropped))
            );
        } else {
            assert_eq!(got, &sent, "{id}");
        }
    }
}

/// 이스케이프가 많은 출력은 하나로도 넘는다. 함께 맡긴 task 의 출력도 비운다.
#[test]
fn an_output_full_of_escapes_is_measured_as_it_is_sent() {
    let loud = "\u{1b}".repeat(2 * STREAM);
    let quiet = failed("tr-quiet", "short");
    let mut bundle = card("tr-bundle", TaskState::Succeeded);
    let one = |tail: &str| TogetherTask {
        surface_id: None,
        input_wait: None,
        answer_command: None,
        awaiting_input_since: None,
        provider: None,
        command_kind: "run".into(),
        command_text: "make".into(),
        exit_code: Some(3),
        error_tail: Some("Run exited with code 3".into()),
        output_tail: Some(tail.into()),
        output_dropped: None,
    };
    bundle.together = [("a".into(), one(&loud)), ("b".into(), one("short"))].into();
    let cards = vec![failed("tr-loud", &loud), bundle, quiet.clone()];
    let copy = host(Vec::new(), cards).for_remote().expect("copy");
    let got = received(&copy).expect("an answer within the limit");
    let emptied = (None, Some(2 * STREAM as u64));
    let loud = &got["tr-loud"];
    assert_eq!((loud.output_tail.clone(), loud.output_dropped), emptied);
    assert_eq!(loud.exit_code, Some(3));
    let together = &got["tr-bundle"].together;
    let a = &together["a"];
    assert_eq!((a.output_tail.clone(), a.output_dropped), emptied);
    assert_eq!((a.exit_code, a.error_tail.is_some()), (Some(3), true));
    assert_eq!(together["b"], one("short"));
    assert_eq!(got["tr-quiet"], quiet.for_remote());
}

/// 출력을 모두 비워도 넘으면 답 전체를 거절한다.
#[test]
fn an_answer_too_large_without_any_output_is_still_refused() {
    let mut read = host(Vec::new(), vec![failed("tr-1", "out")]);
    read.unreadable = vec!["r".repeat(tasty_ipc::graph_hop::MAX_BYTES)];
    let copy = read.for_remote().expect("copy");
    assert_eq!(received(&copy), Err(Gap::Limit));
}
