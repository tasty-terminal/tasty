#[cfg(unix)]
mod run {
    use serde_json::{Value, json};
    use tasty_agent::TaskState;
    use tasty_agent::runner::RunnerLoop;
    use tasty_agent::task::TaskStore;
    use tasty_agent::task::report::{ReportAddress, ReportSource};

    use super::super::super::tests::fresh_ctx;
    use super::super::super::*;
    use crate::test_runs::{read_in as get, run_with, sh, stored_in};

    fn store_op<R>(ctx: &RunnerContext, f: impl FnOnce(&mut TaskStore) -> R) -> R {
        ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER);
            f(&mut store)
        })
    }

    fn run_to_end(ctx: &RunnerContext, content: Value, input: Value) -> Task {
        let id = "tr-r";
        stored_in(ctx, run_with(id, content, input));
        let mut runner = RunnerLoop::new(HostExecutor::new(ctx.clone()));
        for n in 0..200 {
            let snapshot = store_op(ctx, |s| s.list_in(1).unwrap());
            let (a, b) = (ctx.clone(), ctx.clone());
            runner.tick(
                1,
                10 + n,
                &snapshot,
                move |ws, id, st, n| store_op(&a, |s| s.set_state(ws, id, st, n).map(|_| ())),
                move |ws, id, c, n| store_op(&b, |s| s.complete(ws, id, c, n).map(|_| ())),
            );
            if get(ctx, id).state.is_terminal() {
                return get(ctx, id);
            }
            tasty_utils::time::sleep(Duration::from_millis(20));
        }
        // 마지막 sleep 뒤 러너를 더 돌리지 않고 한 번 더 읽는다.
        let task = get(ctx, id);
        assert!(task.state.is_terminal(), "{id} did not finish");
        task
    }

    fn stream(t: &Task, name: &str) -> String {
        t.typed_result
            .as_ref()
            .unwrap()
            .raw
            .execution
            .as_ref()
            .unwrap()[name]["text"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// run 은 자기 블록 주소를 환경 변수로 받고, stderr 의 표지 줄은 블록에 들어가며 stderr 에도 남는다.
    #[test]
    fn a_run_gets_its_address_and_its_stderr_markers_reach_its_block() {
        let (_td, ctx) = fresh_ctx();
        let script = "printf '%s' \"$TASTY_TASK_REPORT\"; \
                      echo 'plain' >&2; echo '::tasty-report::checked 3 files' >&2; \
                      printf '::tasty-report::no newline' >&2";
        let t = run_to_end(&ctx, sh(script), Value::Null);
        assert_eq!(t.state, TaskState::Succeeded);
        let addr = ReportAddress::parse(&stream(&t, "stdout")).expect("address");
        assert_eq!(addr.task_id, t.id);
        assert_eq!(addr.attempt, 1);
        assert_eq!(addr.source, ReportSource::Run);
        assert_eq!(addr.token, t.report_token.as_ref().unwrap().token);
        assert!(stream(&t, "stderr").contains("::tasty-report::checked 3 files"));
        let blocks = store_op(&ctx, |s| s.report_blocks(&t).unwrap());
        let entries: Vec<_> = blocks[0]
            .entries
            .iter()
            .map(|e| (e.source, e.text.as_str()))
            .collect();
        assert_eq!(
            entries,
            [
                (ReportSource::StderrMarker, "checked 3 files"),
                (ReportSource::StderrMarker, "no newline")
            ]
        );
    }

    /// reduce 의 custom 셸도 같은 블록 주소를 받는다.
    #[test]
    fn a_custom_reduce_shell_gets_the_address_of_its_own_block() {
        let (_td, ctx) = fresh_ctx();
        let t = run_to_end(
            &ctx,
            json!({"command": {"kind": "reduce", "strategy": {"kind": "custom",
                "command": "printf '\"%s\"' \"$TASTY_TASK_REPORT\""}},
                "output_schema": {"type": "string"}}),
            json!({"records": [{"task_id": "a", "state": "succeeded", "has_output": false}]}),
        );
        assert_eq!(t.state, TaskState::Succeeded, "{:?}", t.typed_result);
        let out = t.typed_result.as_ref().unwrap().output.to_wire();
        let addr = ReportAddress::parse(out.as_str().unwrap()).expect("address");
        assert_eq!(addr.task_id, t.id);
        assert_eq!(addr.source, ReportSource::ReduceCustom);
    }
}
