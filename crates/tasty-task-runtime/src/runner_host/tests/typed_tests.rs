//! 타입을 가진 결과의 실행 경계: Run 의 허용 종료 코드, reduce, custom 접수 응답.

use serde_json::json;
use tasty_agent::TaskState;
use tasty_agent::task::TaskStore;

use super::tests::fresh_ctx;
use super::*;
#[cfg(unix)]
use crate::test_runs::sh;
use crate::test_runs::{read_in, run_of, run_with, stored_in};

#[cfg(unix)]
fn wait_outcome(exec: &mut HostExecutor, handle: &DispatchHandle) -> PollOutcome {
    for _ in 0..100 {
        match exec.poll(handle) {
            PollOutcome::Active => tasty_utils::time::sleep(Duration::from_millis(50)),
            other => return other,
        }
    }
    // 마지막 sleep 뒤 한 번 더 거둔다. poll 은 끝난 run 의 결과를 거두기만 한다.
    match exec.poll(handle) {
        PollOutcome::Active => panic!("run did not finish"),
        other => other,
    }
}

#[cfg(unix)]
#[test]
fn a_run_accepts_declared_exit_codes_and_reports_the_code_as_output() {
    let (_td, ctx) = fresh_ctx();
    let mut exec = HostExecutor::new(ctx.clone());
    let strict = sh("echo out; exit 7");
    let mut allowed = strict.clone();
    allowed["allowed_exit_codes"] = json!([0, 7]);
    let seven_ok = stored_in(&ctx, run_of("allowed", allowed));
    let seven_strict = stored_in(&ctx, run_of("strict", strict));

    let outcome_of = |exec: &mut HostExecutor, task: &Task| match exec.dispatch(task) {
        DispatchOutcome::Started(h) => wait_outcome(exec, &h),
        other => panic!("expected Started, got {other:?}"),
    };
    let ok = outcome_of(&mut exec, &seven_ok);
    let PollOutcome::Done(result) = ok else {
        panic!("declared exit 7 should succeed: {ok:?}");
    };
    assert_eq!(result.exit_code, Some(7));
    let strict_outcome = outcome_of(&mut exec, &seven_strict);
    let PollOutcome::Exited(failed) = strict_outcome else {
        panic!("exit 7 outside the declared list fails: {strict_outcome:?}");
    };
    // 실패한 회차도 종료 코드와 출력 꼬리를 결과와 report 의 auto 에 남긴다.
    let report = ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER);
        store
            .set_state(1, &seven_strict.id, TaskState::Running, 1)
            .unwrap();
        let task = store
            .complete(
                1,
                &seven_strict.id,
                tasty_agent::task::Completion::exited(None, failed),
                2,
            )
            .unwrap()
            .task;
        assert!(
            matches!(task.state, TaskState::Failed { .. }),
            "{:?}",
            task.state
        );
        let raw = &task.typed_result.as_ref().unwrap().raw;
        assert_eq!(raw.exit_code, Some(7));
        tasty_agent::task::report::project_task(&task, &[], &[], None, true, 100)
    });
    assert_eq!(report["auto"]["exit_code"], json!(7), "{report}");
    assert_eq!(report["auto"]["raw"]["stdout"]["text"], json!("out\n"));
    assert!(
        report["auto"]["failure"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Run exited with code 7\n")
    );

    let finished = ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER);
        store
            .set_state(1, &seven_ok.id, TaskState::Running, 1)
            .unwrap();
        let done = tasty_agent::task::Completion::succeeded(None, result);
        store.complete(1, &seven_ok.id, done, 2).unwrap().task
    });
    assert_eq!(finished.state, TaskState::Succeeded);
    let typed = finished.typed_result.unwrap();
    assert_eq!(typed.output.to_internal(), json!(7));
    let raw = typed.raw.execution.unwrap();
    assert_eq!(raw["stdout"]["text"], json!("out\n"));
}

/// 두 줄기가 모두 수집 상한을 채운 실패 Run 도 레코드와 재시작용 셀이 memory 값 상한 안에
/// 들어 Failed 로 끝난다. 이스케이프로 크게 불어나는 출력(빈 줄·ANSI·바이너리·NUL)을 포함한다.
#[cfg(unix)]
#[test]
fn a_failed_run_with_full_escape_heavy_tails_still_settles() {
    use super::run_result::{CAPTURE_TAIL_CAP, FAILURE_MESSAGE_TAIL_CAP, persist_run_result};
    use super::store_keys::run_result_key;
    let cases = [
        ("plain", "yes 'hello world log line'"),
        ("blank_lines", "yes ''"),
        ("ansi", "yes \"$(printf '\\033[31mE\\033[0m')\""),
        ("binary", "cat /dev/urandom"),
        ("nul", "cat /dev/zero"),
    ];
    let (_td, ctx) = fresh_ctx();
    let mut exec = HostExecutor::new(ctx.clone());
    for (name, generator) in cases {
        let gen_cmd = format!("{generator} | head -c 200000");
        let script = format!("{gen_cmd}; {gen_cmd} >&2; exit 3");
        let task = stored_in(&ctx, run_of(name, sh(&script)));
        let outcome = match exec.dispatch(&task) {
            DispatchOutcome::Started(h) => wait_outcome(&mut exec, &h),
            other => panic!("{name}: expected Started, got {other:?}"),
        };
        let PollOutcome::Exited(result) = &outcome else {
            panic!("{name}: expected Exited, got {outcome:?}");
        };
        let output = result.output.as_ref().unwrap();
        assert!(
            output["stdout"]["truncated"].as_bool().unwrap()
                && output["stderr"]["truncated"].as_bool().unwrap(),
            "{name}: both streams fill the {CAPTURE_TAIL_CAP} byte capture"
        );
        let error = result.error.as_deref().unwrap();
        assert!(
            error.len() <= 2 * FAILURE_MESSAGE_TAIL_CAP + 256,
            "{name}: message {} bytes",
            error.len()
        );
        // 재시작용 셀이 저장된다.
        let proc = super::RunProc {
            pid: 4242,
            started_at: None,
        };
        persist_run_result(&ctx.memory, 1, &task.id, proc, &outcome);
        let stored = ctx.with_store(|mem| {
            mem.get(&tasty_memory::Scope::Global, &run_result_key(&task.id))
                .unwrap()
        });
        assert!(stored.is_some(), "{name}: run_result cell stored");
        let settled = ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER);
            store.set_state(1, &task.id, TaskState::Running, 1).unwrap();
            store.complete(
                1,
                &task.id,
                tasty_agent::task::Completion::exited(None, result.clone()),
                2,
            )
        });
        let task = settled
            .unwrap_or_else(|e| panic!("{name}: completion stored: {e}"))
            .task;
        assert!(matches!(task.state, TaskState::Failed { .. }), "{name}");
        assert_eq!(task.typed_result.unwrap().raw.exit_code, Some(3), "{name}");
    }
}

#[test]
fn a_reduce_merges_the_records_of_its_input() {
    let (_td, ctx) = fresh_ctx();
    let mut exec = HostExecutor::new(ctx.clone());
    let input = json!({"records": [
        {"task_id": "a", "state": "succeeded", "has_output": true, "output": "x"},
        {"task_id": "b", "state": "succeeded", "has_output": true, "output": "y"}]});
    let mut merged = |strategy: &str| {
        let content = json!({"command": {"kind": "reduce", "strategy": {"kind": strategy}}});
        let task = stored_in(&ctx, run_with(strategy, content, input.clone()));
        match exec.dispatch(&task) {
            DispatchOutcome::Started(DispatchHandle::ReduceImmediate(r)) => r,
            other => panic!("expected ReduceImmediate, got {other:?}"),
        }
    };
    let all = merged("all");
    assert_eq!(all.exit_code, None);
    let records = all.output.unwrap();
    assert_eq!(records[0]["has_output"], json!(true));
    assert_eq!(records[0]["output"], json!("x"));
    assert_eq!(records[1]["state"], json!("succeeded"));
    assert_eq!(merged("concat_text").output, Some(json!("xy")));
}

/// 완료를 따로 기다리는 custom 은 dispatch 응답을 `raw.accepted` 에, 완료를 알린 poll 응답을
/// `raw.execution` 에 둔다. 너무 큰 접수 응답은 앞부분만 남기고 잘렸다고 표시한다.
#[test]
fn an_async_custom_keeps_its_accepted_response_apart_from_the_final_one() {
    use super::scripted_ipc::{self, Step};
    use tasty_agent::runner::RunnerLoop;
    use tasty_agent::task::contract::ACCEPTED_RESPONSE_CAP;

    let (_td, ctx) = fresh_ctx();
    let big = "가".repeat(ACCEPTED_RESPONSE_CAP);
    let big_reply = big.clone();
    let _ipc = scripted_ipc::install_responder(&ctx, move |cmd| {
        Step::answer(
            match (cmd.request.method.as_str(), cmd.request.params.get("job")) {
                ("fake.start", _) => match cmd.request.params.get("big") {
                    Some(_) => json!({"job": "J2", "blob": big_reply}),
                    None => json!({"job": "J1"}),
                },
                ("fake.poll", Some(job)) => json!({"state": "done", "job": job}),
                ("system.ping", _) => json!({"pong": true}),
                other => panic!("unexpected call {other:?}"),
            },
        )
    });
    let poll = json!({"poll_method": "fake.poll", "map_from_response": {"job": "job"},
        "state_field": "state", "terminal_states": ["done"], "interval_ms": 1});
    for (id, command) in [
        (
            "tr-small",
            json!({"kind": "custom", "ipc_method": "fake.start", "poll": poll}),
        ),
        (
            "tr-large",
            json!({"kind": "custom", "ipc_method": "fake.start",
            "params": {"big": true}, "poll": poll}),
        ),
        (
            "tr-now",
            json!({"kind": "custom", "ipc_method": "system.ping"}),
        ),
    ] {
        stored_in(&ctx, run_of(id, json!({"command": command})));
    }
    let get = |id: &str| read_in(&ctx, id);
    let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
    for n in 0..200 {
        let snapshot = ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER).list_in(1).unwrap());
        let (set_ctx, res_ctx) = (ctx.clone(), ctx.clone());
        runner.tick(
            1,
            10 + n,
            &snapshot,
            move |ws, id, st, now| {
                set_ctx.with_store(|mem| {
                    TaskStore::new(mem, HOST_OWNER)
                        .set_state(ws, id, st, now)
                        .map(|_| ())
                })
            },
            move |ws, id, c, now| {
                res_ctx.with_store(|mem| {
                    TaskStore::new(mem, HOST_OWNER)
                        .complete(ws, id, c, now)
                        .map(|_| ())
                })
            },
        );
        if ["tr-small", "tr-large", "tr-now"]
            .iter()
            .all(|id| get(id).state.is_terminal())
        {
            break;
        }
        tasty_utils::time::sleep(Duration::from_millis(10));
    }

    let small = get("tr-small");
    assert_eq!(small.state, TaskState::Succeeded, "{:?}", small.result);
    // 확정하면 접수 응답은 결과로 옮겨 task 쪽에는 남지 않는다.
    assert!(small.accepted.is_none());
    let raw = &small.typed_result.as_ref().unwrap().raw;
    let accepted = raw.accepted.as_ref().expect("accepted response");
    assert_eq!(accepted.response, Some(json!({"job": "J1"})));
    assert!(!accepted.truncated);
    assert_eq!(raw.execution, Some(json!({"state": "done", "job": "J1"})));

    let large = get("tr-large");
    assert_eq!(large.state, TaskState::Succeeded, "{:?}", large.result);
    let accepted = large.typed_result.unwrap().raw.accepted.expect("accepted");
    let full = json!({"job": "J2", "blob": big}).to_string();
    let text = accepted.text.expect("truncated text");
    assert!(accepted.truncated && accepted.response.is_none());
    assert!(text.len() <= ACCEPTED_RESPONSE_CAP, "{}", text.len());
    assert!(full.starts_with(&text));
    assert_eq!(accepted.dropped_bytes as usize, full.len() - text.len());

    // 응답으로 바로 끝나는 custom 은 그 응답이 결과라 접수 응답을 따로 두지 않는다.
    let now = get("tr-now");
    assert_eq!(now.state, TaskState::Succeeded, "{:?}", now.result);
    assert!(now.accepted.is_none());
    let raw = now.typed_result.unwrap().raw;
    assert!(raw.accepted.is_none());
    assert_eq!(raw.execution, Some(json!({"pong": true})));
}

#[cfg(unix)]
#[test]
fn a_restarted_runner_collects_the_original_watchers_exit_code() {
    use tasty_utils::local_path::LocalPathExt as _;
    let (td, ctx) = fresh_ctx();
    let release = td.path().join_local("release");
    let script = r#"for n in 1 2 3 4 5 6 7 8 9 10; do
        if test -f "$1"; then exit 7; fi
        sleep 1
    done
    exit 2"#;
    let command = json!({"kind": "run", "command": ["sh", "-c", script, "test", release]});
    let task = stored_in(&ctx, run_of("restart", json!({"command": command})));
    let mut first = HostExecutor::new(ctx.clone());
    let DispatchOutcome::Started(handle) = first.dispatch(&task) else {
        panic!("dispatch")
    };
    let running = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER)
            .set_state(1, &task.id, TaskState::Running, 1)
            .unwrap()
    });
    drop(first);
    let mut resumed = HostExecutor::new(ctx);
    resumed.adopt_restored_run(1, &running);
    assert!(matches!(
        resumed.poll_task(&task.id, &handle),
        PollOutcome::Active
    ));
    std::fs::write(release, b"ok").unwrap();
    for _ in 0..200 {
        match resumed.poll_task(&task.id, &handle) {
            PollOutcome::Active => tasty_utils::time::sleep(Duration::from_millis(20)),
            PollOutcome::Exited(result) => {
                assert_eq!(result.exit_code, Some(7));
                return;
            }
            other => panic!("{other:?}"),
        }
    }
    panic!("no result after runner restart");
}
