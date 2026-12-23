//! 호스트가 정리할 틈 없이 꺼져도 제출한 workflow 가 이어지고, 같은 일을 두 번 하지 않는지 본다.

use super::restartable_host::{Host, eventually, restart};
use super::*;
use tasty_utils::local_path::LocalPathExt as _;

/// 돌 때마다 `runs` 에 한 줄을 적는 task.
fn counted(dir: &std::path::Path) -> Value {
    let dir = dir.to_str().expect("utf-8");
    json!({"command":{"kind":"run",
        "command":["sh","-c","echo run >> \"$0/runs\"",dir]}})
}

fn runs(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join_local("runs")).map_or(0, |text| text.lines().count())
}

fn start_runner(host: &Host) {
    host.call("agent.task_run", json!({"action":"start"}));
}

fn view(host: &Host, run_id: &str) -> Value {
    host.call("agent.workflow_get", json!({"run_id":run_id}))["workflow"].clone()
}

/// 제출의 답을 받자마자 꺼진 호스트는 다시 켠 뒤 그 실행을 처음부터 끝까지 한 번만 돌린다. 꺼지는 때에 자리의
/// 요청이 어디까지 갔는지는 정하지 않는다. 어디까지 갔든 결과가 같아야 한다.
#[test]
fn a_run_submitted_just_before_the_host_dies_runs_once() {
    let mut host = Host::start();
    for round in 0..3 {
        let dir = tempfile::tempdir().expect("dir");
        // 러너가 꺼져 있으면 명령이 도는 중에 꺼지는 경우가 섞이지 않는다.
        let submitted = host.call(
            "agent.workflow_submit",
            json!({"workflow":{"contract_version":2,"local":true,"jobs":[
                {"id":"first","graph":{"tasks":[{"id":"one","task":counted(dir.path())}]}},
                {"id":"second","needs":["first"],
                 "graph":{"tasks":[{"id":"two","task":counted(dir.path())}]}}]}}),
        );
        let run_id = submitted["run_id"].as_str().expect("run id").to_string();
        restart(&mut host);
        start_runner(&host);
        eventually("the run finishes", || {
            view(&host, &run_id)["state"] == "finished"
        });
        let run = view(&host, &run_id);
        assert_eq!(run["jobs"][1]["state"], "succeeded", "round {round}: {run}");
        assert_eq!(runs(dir.path()), 2, "round {round}: {run}");
        host.call("agent.task_run", json!({"action":"stop"}));
        eventually("the runner stops", || {
            host.call("agent.task_run", json!({"action":"status"}))["state"] == "stopped"
        });
    }
}

/// task 가 끝난 것을 본 직후 꺼진 호스트는 다시 켠 뒤 그 결과를 읽어 다음 자리를 연다. 끝난 task 를 다시 돌리지
/// 않는다. 뒤 자리는 사람의 답을 기다리므로, 꺼지는 때에 이미 돌고 있었어도 이어진다.
#[test]
fn a_task_that_ended_just_before_the_host_dies_opens_the_next_one() {
    let mut host = Host::start();
    let dir = tempfile::tempdir().expect("dir");
    start_runner(&host);
    let submitted = host.call(
        "agent.workflow_submit",
        json!({"workflow":{"contract_version":2,"local":true,"jobs":[{"id":"main","graph":{"tasks":[
            {"id":"work","task":counted(dir.path())},
            {"id":"ask","depends_on":["work"],
             "task":{"command":{"kind":"human_input","prompt":"Go on?"}}}]}}]}}),
    );
    let run_id = submitted["run_id"].as_str().expect("run id").to_string();
    let work = common::task_run_of(|m, p| host.call(m, p), &run_id, "work");
    let ended = host.call("agent.task_await", json!({"id":work,"timeout_ms":30000}));
    assert_eq!(ended["state"], "succeeded", "{ended}");

    restart(&mut host);
    let ask = common::task_run_of(|m, p| host.call(m, p), &run_id, "ask");
    start_runner(&host);
    let mut wait = Value::Null;
    eventually("the next task waits for an answer", || {
        let found = host.call("agent.task_get", json!({"id":ask}));
        wait = found["task"]["input_wait"]["wait_id"].clone();
        wait.is_string()
    });
    host.call(
        "agent.task_answer",
        json!({"id":ask,"wait_id":wait,"answer":"yes"}),
    );
    eventually("the run finishes", || {
        view(&host, &run_id)["state"] == "finished"
    });
    let run = view(&host, &run_id);
    assert_eq!(run["jobs"][0]["state"], "succeeded", "{run}");
    assert_eq!(common::slot(&run, "work")["task_run"], work.as_str());
    assert_eq!(runs(dir.path()), 1);
}
