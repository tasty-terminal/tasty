use serde_json::{Value, json};
use tasty_memory::{ListOpts, Scope};

use super::*;
use crate::task::attempt::Completion;
use crate::task::runs::{create, echo, fresh_store};
use crate::task::{TaskResult, TaskStore};

fn limits(append: u64, block: u64) -> ReportLimits {
    ReportLimits {
        append_bytes: append,
        block_bytes: block,
    }
}

#[test]
fn the_limits_keep_append_below_block_and_inside_their_ranges() {
    assert!(ReportLimits::default().validate().is_ok());
    assert!(limits(64, 128).validate().is_ok());
    assert!(limits(1024, 1024).validate().is_err());
    assert!(limits(2048, 1024).validate().is_err());
    assert!(limits(63, 1024).validate().is_err());
    assert!(limits(1024, 128 * 1024 + 1).validate().is_err());
}

#[test]
fn an_append_over_the_limit_is_cut_on_a_char_boundary_and_marked() {
    let mut b = ReportBlock::new(1);
    // "가" 는 3바이트다. 64바이트 상한은 22번째 글자 중간에 걸린다.
    let text = "가".repeat(30);
    let out = b.append(ReportSource::Run, &text, limits(64, 1024), 5);
    let e = &b.entries[0];
    assert_eq!(e.text.len(), 63);
    assert_eq!(e.text, "가".repeat(21));
    assert_eq!(e.omit_by_limit, Some(90 - 63));
    assert_eq!(
        out,
        AppendOutcome::Stored {
            seq: 1,
            omit_by_limit: Some(27)
        }
    );
    let short = b.append(ReportSource::Agent, "ok", limits(64, 1024), 6);
    assert_eq!(
        short,
        AppendOutcome::Stored {
            seq: 2,
            omit_by_limit: None
        }
    );
    assert_eq!(b.stored_bytes, 65);
    assert_eq!(
        serde_json::to_value(&b.entries[1]).unwrap(),
        json!({"seq": 2, "at": 6, "source": "agent", "text": "ok"})
    );
}

#[test]
fn appends_past_the_block_limit_are_counted_but_not_stored() {
    let mut b = ReportBlock::new(1);
    let l = limits(100, 200);
    for _ in 0..2 {
        assert!(matches!(
            b.append(ReportSource::Run, &"x".repeat(100), l, 1),
            AppendOutcome::Stored { .. }
        ));
    }
    assert_eq!(
        b.append(ReportSource::Run, "y", l, 2),
        AppendOutcome::Omitted { seq: 3 }
    );
    assert_eq!(
        b.append(ReportSource::Run, "z", l, 3),
        AppendOutcome::Omitted { seq: 4 }
    );
    assert_eq!(b.entries.len(), 2);
    assert_eq!(b.omitted_appends, 2);
    assert_eq!(b.stored_bytes, 200);
}

#[test]
fn the_env_address_round_trips() {
    let a = ReportAddress {
        task_id: "tr-ab12".into(),
        attempt: 3,
        source: ReportSource::ReduceCustom,
        token: "ab12".into(),
    };
    let v = a.to_env_value();
    assert_eq!(v, "tr-ab12.3.ab12.reduce_custom");
    assert_eq!(ReportAddress::parse(&v).unwrap(), a);
    for bad in [
        "",
        "tr-a.3.ab12",
        "tr-a.x.t.run",
        "tr-a.3.t.nope",
        "tr-a..t.run",
        ".3.t.run",
    ] {
        assert!(ReportAddress::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn report_keys_of_different_tasks_never_collide() {
    assert_eq!(
        report_key(&"a".to_string(), 11).unwrap(),
        "tasty.agent.task_report.a.11"
    );
    assert_ne!(
        report_key(&"a.1".to_string(), 1).unwrap(),
        report_key(&"a".to_string(), 11).unwrap()
    );
}

// ── 저장소 ──────────────────────────────────────────────────────────────

fn typed_run(store: &mut TaskStore, name: &str) -> TaskId {
    create(store, name, echo(), Value::Null).id
}

/// dispatch 처럼 토큰을 발급하고 Running 으로 넘긴다.
fn open_attempt(store: &mut TaskStore, id: &TaskId, n: u32, token: &str) -> ReportAddress {
    store
        .issue_report_token(
            1,
            id,
            ReportToken {
                attempt: n,
                token: token.into(),
            },
        )
        .unwrap();
    store.set_state(1, id, TaskState::Running, 10).unwrap();
    ReportAddress {
        task_id: id.clone(),
        attempt: n,
        source: ReportSource::Run,
        token: token.into(),
    }
}

fn exit(code: i32) -> TaskResult {
    TaskResult {
        exit_code: Some(code),
        output: Some(json!({"stdout": {"text": ""}})),
        error: None,
    }
}

fn texts(b: &ReportBlock) -> Vec<&str> {
    b.entries.iter().map(|e| e.text.as_str()).collect()
}

fn marker_line(seq: u64, text: &str) -> StderrLine {
    StderrLine {
        seq,
        at_ms: 100 + seq,
        text: text.into(),
        cut_before: 0,
    }
}

/// 같은 표지 줄을 다시 읽어도 한 번만 들어가고, 잃은 줄도 한 번만 센다. 공개 순번은 다른 출처와 이어진다.
#[test]
fn stderr_marker_lines_read_again_are_stored_and_counted_once() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let id = typed_run(&mut store, "a");
    let addr = open_attempt(&mut store, &id, 1, "tok");
    let markers = ReportAddress {
        source: ReportSource::StderrMarker,
        ..addr.clone()
    };
    let l = ReportLimits::default();
    let first = [marker_line(1, "one"), marker_line(2, "two")];
    let last = store.append_stderr_markers(&markers, &first, None, l);
    assert_eq!(last.unwrap(), 2);
    store.append_report(&addr, "ipc", l, 11).unwrap();
    // 4번 줄은 본문을 잃었고, 6번과 7번은 상한을 넘어 파일에 없다.
    let all = [
        marker_line(1, "one"),
        marker_line(2, "two"),
        marker_line(3, "three"),
        marker_line(5, "five"),
    ];
    for _ in 0..2 {
        let last = store.append_stderr_markers(&markers, &all, Some(7), l);
        assert_eq!(last.unwrap(), 7);
        let block = store.report_block(&id, 1).unwrap().unwrap();
        assert_eq!(texts(&block), ["one", "two", "ipc", "three", "five"]);
        let seqs: Vec<u64> = block.entries.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [1, 2, 3, 4, 6]);
        assert_eq!(block.entries[0].at, 101);
        assert_eq!(block.omitted_appends, 3);
    }
}

#[test]
fn stderr_marker_lines_past_a_full_block_are_counted() {
    let mut block = ReportBlock::new(1);
    let lines: Vec<_> = (1..=4).map(|n| marker_line(n, &"x".repeat(64))).collect();
    let source = ReportSource::StderrMarker;
    assert!(block.append_stderr(source, &lines, None, limits(64, 128)));
    assert_eq!((block.entries.len(), block.omitted_appends), (2, 2));
    assert!(!block.append_stderr(source, &lines, Some(4), limits(64, 128)));
    assert_eq!((block.omitted_appends, block.stderr_seq), (2, 4));
}

#[test]
fn appends_are_refused_once_the_attempt_settles_and_for_another_tasks_token() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let a = typed_run(&mut store, "a");
    let b = typed_run(&mut store, "b");
    let addr_a = open_attempt(&mut store, &a, 1, "tok-a");
    let addr_b = open_attempt(&mut store, &b, 1, "tok-b");
    let l = ReportLimits::default();
    store.append_report(&addr_a, "first", l, 11).unwrap();

    // b 의 토큰으로 a 의 블록을 쓸 수 없다.
    let forged = ReportAddress {
        token: addr_b.token.clone(),
        ..addr_a.clone()
    };
    let e = store.append_report(&forged, "x", l, 12).unwrap_err();
    assert!(e.to_string().contains("TokenMismatch"), "{e}");
    // 회차 번호만 바꿔도 거절한다.
    let other_attempt = ReportAddress {
        attempt: 2,
        ..addr_a.clone()
    };
    assert!(store.append_report(&other_attempt, "x", l, 12).is_err());

    store
        .complete(1, &a, Completion::failed(None, "boom".into()), 20)
        .unwrap();
    let e = store.append_report(&addr_a, "late", l, 21).unwrap_err();
    assert!(
        matches!(
            e,
            crate::AgentError::ReportRejected {
                reason: crate::ReportRejection::Closed,
                state: Some("failed"),
                ..
            }
        ),
        "{e}"
    );
    let blocks = store
        .report_blocks(&store.get(1, &a).unwrap().unwrap())
        .unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(texts(&blocks[0]), ["first"]);

    // 결과를 회수하지 못한 회차(unknown)도 닫힌다.
    store.append_report(&addr_b, "b1", l, 13).unwrap();
    store
        .complete(1, &b, Completion::lost(None, "gone".into()), 22)
        .unwrap();
    assert!(store.append_report(&addr_b, "b2", l, 23).is_err());
}

#[test]
fn each_attempt_keeps_its_own_block_across_retry_and_a_reopened_store() {
    let (_td, mut mem) = fresh_store();
    let id;
    {
        let mut store = TaskStore::new(&mut mem, "_host");
        id = typed_run(&mut store, "r");
        let l = ReportLimits::default();
        let first = open_attempt(&mut store, &id, 1, "t1");
        store.append_report(&first, "try 1", l, 11).unwrap();
        store
            .complete(1, &id, Completion::failed(None, "boom".into()), 12)
            .unwrap();
        store.retry(1, &id, 13).unwrap();
        // 같은 회차를 두 번 남기지 않는다(retry 뒤 실행 전에 다시 끝난 경우).
        store.set_state(1, &id, TaskState::Cancelled, 14).unwrap();
        store.retry(1, &id, 15).unwrap();
        let second = open_attempt(&mut store, &id, 2, "t2");
        // 이전 회차의 토큰은 더 쓰지 못한다.
        assert!(store.append_report(&first, "stale", l, 16).is_err());
        store.append_report(&second, "try 2", l, 16).unwrap();
    }
    // 재시작 뒤에도 열린 회차의 토큰과 기록이 남는다.
    let mut store = TaskStore::new(&mut mem, "_host");
    let again = ReportAddress {
        task_id: id.clone(),
        attempt: 2,
        source: ReportSource::StderrMarker,
        token: "t2".into(),
    };
    store
        .append_report(&again, "after restart", ReportLimits::default(), 17)
        .unwrap();
    store
        .complete(1, &id, Completion::succeeded(None, exit(0)), 18)
        .unwrap();
    let task = store.get(1, &id).unwrap().unwrap();
    let blocks = store.report_blocks(&task).unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(texts(&blocks[0]), ["try 1"]);
    assert!(matches!(blocks[0].settled, Some(TaskState::Failed { .. })));
    assert_eq!(texts(&blocks[1]), ["try 2", "after restart"]);
    assert_eq!(blocks[1].settled, None);

    // retry 가 닫은 회차 #1 의 auto 는 retry 때 한 번 굳혀 저장했다. 두 번째 retry 는 덮지 않는다.
    let sealed = store.sealed_autos(&task).unwrap();
    assert_eq!(sealed.len(), 1);
    assert_eq!(sealed[0].0, 1);
    assert_eq!(sealed[0].1["state"]["kind"], json!("failed"));
    assert_eq!(sealed[0].1["failure"]["message"], json!("boom"));

    let report = project_task(&task, &blocks, &sealed, None, false, 100);
    let attempts = report["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["state"]["kind"], json!("failed"));
    assert_eq!(attempts[0]["auto"]["failure"]["message"], json!("boom"));
    assert_eq!(attempts[1]["state"]["kind"], json!("succeeded"));
    // 지금 회차의 auto 는 맨 위에만 있고 레코드에서 투영한다.
    assert!(attempts[1].get("auto").is_none());
    assert_eq!(report["auto"]["exit_code"], json!(0));
    // 이전 회차만 고르면 맨 위 auto 는 그 회차의 굳힌 값이다.
    let only_first = project_task(&task, &blocks, &sealed, Some(1), false, 100);
    assert_eq!(only_first["auto"]["state"]["kind"], json!("failed"));
    assert_eq!(only_first["attempts"].as_array().unwrap().len(), 1);
}

/// 굳힌 auto 는 raw 를 담아 저장하고, 조회가 raw 를 원할 때만 보인다.
#[test]
fn a_retried_attempt_keeps_its_auto_and_raw_only_shows_when_asked() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let id = typed_run(&mut store, "s");
    let first = open_attempt(&mut store, &id, 1, "t1");
    let mut failed = Completion::failed(None, "exit 2".into());
    failed.result.exit_code = Some(2);
    failed.result.output = Some(json!({"stdout": {"text": "o1"}, "stderr": {"text": "e1"}}));
    store.complete(1, &id, failed, 5).unwrap();
    store.retry(1, &id, 6).unwrap();
    // 다음 회차가 열리기 전에도(레코드는 Ready, 토큰은 이전 회차 것) 닫힌 회차에는 쓰지 못한다.
    assert!(matches!(
        store.append_report(&first, "late", ReportLimits::default(), 7),
        Err(crate::AgentError::ReportRejected {
            reason: crate::ReportRejection::Closed,
            ..
        })
    ));
    let task = store.get(1, &id).unwrap().unwrap();
    // retry 가 원본을 지웠다.
    assert!(task.typed_result.is_none());
    let sealed = store.sealed_autos(&task).unwrap();
    let blocks = store.report_blocks(&task).unwrap();
    let plain = project_task(&task, &blocks, &sealed, Some(1), false, 100);
    assert_eq!(plain["auto"]["exit_code"], json!(2));
    assert_eq!(plain["auto"]["failure"]["message"], json!("exit 2"));
    assert!(plain["auto"].get("raw").is_none());
    // 다음 회차가 열리기 전에도 닫힌 회차는 굳힌 값으로 보이고, 맨 위 auto 는 지금 레코드다.
    let whole = project_task(&task, &blocks, &sealed, None, false, 100);
    assert_eq!(whole["auto"]["state"]["kind"], json!("ready"));
    assert_eq!(whole["attempts"][0]["auto"]["exit_code"], json!(2));
    assert_eq!(whole["attempts"][0]["state"]["kind"], json!("failed"));
    let raw = project_task(&task, &blocks, &sealed, Some(1), true, 100);
    assert_eq!(raw["auto"]["raw"]["stdout"]["text"], json!("o1"));
    assert_eq!(
        raw["attempts"][0]["auto"]["raw"]["stderr"]["text"],
        json!("e1")
    );
}

/// report 키가 memory 키 길이를 넘는 task id 는 쓸 수 없다.
#[test]
fn a_task_id_too_long_for_its_report_keys_is_refused() {
    let longest = "a".repeat(
        tasty_memory::MAX_KEY_LEN - REPORT_AUTO_KEY_PREFIX.len() - format!(".{}", u32::MAX).len(),
    );
    assert!(check_report_key_room(&longest).is_ok());
    let over = format!("{longest}a");
    let err = check_report_key_room(&over).unwrap_err().to_string();
    assert!(err.contains("too long for its report keys"), "{err}");
}

#[test]
fn deleting_a_task_removes_its_blocks() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let id = typed_run(&mut store, "d");
    let keep = typed_run(&mut store, "keep");
    let addr = open_attempt(&mut store, &id, 1, "t");
    let kept = open_attempt(&mut store, &keep, 1, "k");
    store
        .append_report(&addr, "x", ReportLimits::default(), 1)
        .unwrap();
    store
        .append_report(&kept, "y", ReportLimits::default(), 1)
        .unwrap();
    store
        .complete(1, &id, Completion::failed(None, "x".into()), 2)
        .unwrap();
    // retry 가 굳힌 auto 키도 함께 지운다.
    store.retry(1, &id, 3).unwrap();
    assert_eq!(
        store
            .sealed_autos(&store.get(1, &id).unwrap().unwrap())
            .unwrap()
            .len(),
        1
    );
    store.delete(1, &id).unwrap();
    drop(store);
    let autos = mem
        .list(
            &Scope::Global,
            &ListOpts {
                prefix: Some(REPORT_AUTO_KEY_PREFIX.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(autos.is_empty());
    let keys: Vec<String> = mem
        .list(
            &Scope::Global,
            &ListOpts {
                prefix: Some(REPORT_KEY_PREFIX.to_string()),
                ..Default::default()
            },
        )
        .unwrap()
        .into_iter()
        .map(|e| e.key)
        .collect();
    assert_eq!(keys, vec![format!("{REPORT_KEY_PREFIX}{keep}.1")]);
}

#[test]
fn the_auto_part_projects_stored_values_and_hides_streams_unless_asked() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let ok = typed_run(&mut store, "ok");
    open_attempt(&mut store, &ok, 1, "t");
    let result = TaskResult {
        exit_code: Some(0),
        output: Some(json!({"stdout": {"text": "out"}, "stderr": {"text": "err"}})),
        error: None,
    };
    store
        .complete(1, &ok, Completion::succeeded(None, result), 5)
        .unwrap();
    let task = store.get(1, &ok).unwrap().unwrap();
    let r = project_task(&task, &[], &[], None, false, 100);
    assert_eq!(r["auto"]["kind"], json!("run"));
    assert_eq!(r["auto"]["state"]["kind"], json!("succeeded"));
    assert_eq!(r["auto"]["exit_code"], json!(0));
    // int64 출력은 wire 형식(10진 문자열)이다.
    assert_eq!(r["auto"]["output"], json!("0"));
    assert!(r["auto"].get("raw").is_none());
    let with_raw = project_task(&task, &[], &[], None, true, 100);
    assert_eq!(with_raw["auto"]["raw"]["stdout"]["text"], json!("out"));
    assert_eq!(with_raw["auto"]["raw"]["stderr"]["text"], json!("err"));
    // 블록이 없어도 실행한 회차는 나온다.
    assert_eq!(r["attempts"][0]["attempt"], json!(1));
    assert_eq!(r["attempts"][0]["custom"]["entries"], json!([]));

    let bad = typed_run(&mut store, "bad");
    open_attempt(&mut store, &bad, 1, "u");
    store
        .complete(1, &bad, Completion::failed(None, "exit 3".into()), 6)
        .unwrap();
    let task = store.get(1, &bad).unwrap().unwrap();
    let r = project_task(&task, &[], &[], None, false, 100);
    assert_eq!(r["auto"]["failure"]["stage"], json!("execution"));
    assert_eq!(r["auto"]["failure"]["message"], json!("exit 3"));
    assert_eq!(r["auto"]["output"], Value::Null);
}

#[test]
fn process_time_excludes_poll_delay_and_is_sealed_across_retry() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let id = typed_run(&mut store, "run");
    open_attempt(&mut store, &id, 1, "t");
    let mut result = exit(7);
    result.output.as_mut().unwrap()[crate::task::timing::RUN_SPAN] = json!([12, 27]);
    let completion = Completion::exited(None, result);
    let done = store
        .complete(1, &id, completion.clone(), 100)
        .unwrap()
        .task;
    assert!(store.complete(1, &id, completion, 110).unwrap().duplicate);
    let timing = done.activity().timing(200);
    assert_eq!((timing.executing_ms, timing.waiting_ms), (15, 85));
    assert!(
        !serde_json::to_string(&done)
            .unwrap()
            .contains(crate::task::timing::RUN_SPAN)
    );
    store.retry(1, &id, 140).unwrap();
    let next = store.set_state(1, &id, TaskState::Running, 160).unwrap();
    let t = next.activity().timing(165);
    assert_eq!((t.executing_ms, t.waiting_ms), (5, 20));
    assert_eq!(
        store.sealed_autos(&next).unwrap()[0].1["timing"]["executing_ms"],
        15
    );
}
