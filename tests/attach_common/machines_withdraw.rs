//! 다른 머신에 맡긴 task 의 취소. 맡은 머신의 실행을 멈추고, 멈춘 것을 확인한 뒤에 이 머신의 점유를
//! 돌려주는지 본다. 도구는 `machines_recovery` 의 것을 쓴다.

use super::machines_recovery::*;
use super::*;
use common::TastyInstance;
use tasty_utils::local_path::LocalPathExt as _;

fn cancel(call: Call<'_>, ws: u64, task: &str) {
    call("agent.task_cancel", json!({"workspace_id":ws,"id":task}));
}

/// 맡긴 task 를 취소하면 맡은 머신의 프로세스가 멈춘다.
#[test]
fn cancelling_a_placed_task_stops_it_on_the_machine() {
    let node = TastyInstance::spawn();
    let (central, ws) = restartable_central(&node, &Relay::to(node.port()));
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    cancel(&|m, p| central.call(m, p), ws, &task);
    work.stopped();
    assert_eq!(work.runs(), 1);
}

/// 다시 시작한 뒤 runner 를 켜기 전에 취소해도 맡은 머신의 실행이 멈춘다.
#[cfg(feature = "gui")]
#[test]
fn cancelling_after_a_restart_without_a_runner_stops_the_machine() {
    let node = TastyInstance::spawn();
    let (mut central, ws) = restartable_central(&node, &Relay::to(node.port()));
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    restart(&mut central, ws);
    cancel(&|m, p| central.call(m, p), ws, &task);
    work.stopped();
}

/// 끊긴 동안 취소하면 다시 닿았을 때 맡은 머신의 실행을 멈춘다.
#[test]
fn cancelling_while_the_machine_is_unreachable_stops_it_once_it_is_back() {
    cancel_while_cut(false);
}

/// 제출 응답까지 잃어 실행 id 를 모르는 채 취소해도, 다시 닿으면 그 실행을 찾아 멈춘다.
#[test]
fn cancelling_after_a_lost_answer_stops_the_run_once_the_machine_is_back() {
    cancel_while_cut(true);
}

fn cancel_while_cut(lost_answer: bool) {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    if lost_answer {
        relay.plan(SUBMIT, Meddle::LoseAndCut);
    }
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    if !lost_answer {
        recorded_as_running(&|m, p| central.call(m, p), ws, &task);
        relay.set_cut(true);
    }
    cancel(&|m, p| central.call(m, p), ws, &task);
    let refused = relay.refused();
    eventually("the cancel meets the cut", || relay.refused() > refused);
    let before = work.beat();
    eventually("the script still runs while unreachable", || {
        work.beat() > before
    });
    assert!(unsettled(&|m, p| central.call(m, p), ws, &task));
    relay.set_cut(false);
    work.stopped();
    assert_eq!(work.runs(), 1);
}

/// 다시 시작한 runner 가 맡긴 실행을 한 번 조회한 뒤에 취소해도 맡은 머신의 실행이 멈춘다.
#[cfg(feature = "gui")]
#[test]
fn cancelling_after_the_first_poll_of_a_restarted_runner_stops_the_machine() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    let (mut central, ws) = restartable_central(&node, &relay);
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    restart(&mut central, ws);
    let looked = relay.seen(VIEW);
    start_runner(&|m, p| central.call(m, p), ws);
    eventually("the restored run is watched again", || {
        relay.seen(VIEW) > looked
    });
    cancel(&|m, p| central.call(m, p), ws, &task);
    work.stopped();
    assert_eq!(work.runs(), 1);
}

/// 제출이 맡은 머신에 닿기 전에 취소하면, 그 제출이 뒤늦게 닿아도 실행되지 않는다.
#[test]
fn a_submission_that_arrives_after_the_cancel_does_not_run() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    relay.plan(SUBMIT, Meddle::Hold);
    // 취소 전에 다시 맡기지 않게 한다.
    relay.plan("agent.workflow_list", Meddle::LoseAndCut);
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let (_, task) = submit(&|m, p| central.call(m, p), ws, &work);
    eventually("the submission is held and the link is cut", || {
        relay.spent()
    });
    cancel(&|m, p| central.call(m, p), ws, &task);
    assert!(unsettled(&|m, p| central.call(m, p), ws, &task));
    relay.set_cut(false);
    eventually("the attempt is settled", || {
        !unsettled(&|m, p| central.call(m, p), ws, &task)
    });
    let late = relay.deliver();
    assert!(late["result"].is_null(), "{late}");
    assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 0, "{late}");
    assert_eq!(work.runs(), 0);
}

/// 맡은 머신에 닿지 않은 제출을 취소한다. 다시 닿은 머신은 그 키를 이미 안다고 답한다.
fn cancel_an_unanswered_submission(call: Call<'_>, ws: u64, relay: &Relay, work: &Work) -> String {
    relay.plan(SUBMIT, Meddle::Hold);
    relay.plan("agent.workflow_list", Meddle::LoseAndCut);
    let (_, task) = submit(call, ws, work);
    eventually("the submission is held and the link is cut", || {
        relay.spent()
    });
    cancel(call, ws, &task);
    relay.plan("agent.workflow_delete", Meddle::Refuse(key_taken()));
    task
}

/// 저장하지 못한 제출은 맡은 머신이 키를 아는 동안에도 취소가 끝난다.
#[test]
fn cancelling_a_submission_the_machine_could_not_store_still_settles() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    let (central, ws) = central_behind(&relay, node_record(&node));
    let call: Call<'_> = &|m, p| central.call(m, p);
    let work = Work::new();
    let task = cancel_an_unanswered_submission(call, ws, &relay, &work);
    assert!(unsettled(call, ws, &task));
    // 맡은 머신은 오류 답도 키와 함께 보관하므로 되풀이해 물어도 같은 답을 낸다.
    for _ in 0..40 {
        relay.plan("agent.workflow_delete", Meddle::Refuse(key_taken()));
        relay.plan(SUBMIT, Meddle::Refuse(unstored()));
    }
    relay.set_cut(false);
    eventually("the attempt is settled", || !unsettled(call, ws, &task));
    assert_eq!(relay.seen(SUBMIT), 2);
    assert_eq!(accepted_runs(&|m, p| node.call(m, p)), 0);
    assert_eq!(work.runs(), 0);
}

/// 회수 중에 다시 보내지 말라는 답을 받았으면, 호스트가 다시 시작한 뒤에도 그 제출을 보내지 않는다.
#[cfg(feature = "gui")]
#[test]
fn a_refusal_met_while_cancelling_is_remembered_after_a_restart() {
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    let (mut central, ws) = restartable_central(&node, &relay);
    let work = Work::new();
    let task = cancel_an_unanswered_submission(&|m, p| central.call(m, p), ws, &relay, &work);
    relay.plan(SUBMIT, Meddle::Refuse(already_ran()));
    relay.plan("agent.workflow_list", Meddle::Pass);
    relay.plan("agent.workflow_list", Meddle::LoseAndCut);
    relay.set_cut(false);
    eventually("the refusal arrives and the link is cut", || relay.spent());
    let sent = relay.seen(SUBMIT);
    restart(&mut central, ws);
    assert!(unsettled(&|m, p| central.call(m, p), ws, &task));
    relay.plan("agent.workflow_delete", Meddle::Refuse(key_taken()));
    relay.set_cut(false);
    eventually("the attempt is settled", || {
        !unsettled(&|m, p| central.call(m, p), ws, &task)
    });
    assert_eq!(relay.seen(SUBMIT), sent);
    assert_eq!(work.runs(), 0);
}

/// 맡은 머신의 프로세스 묶음에 아직 끝나지 않은 구성원이 있으면 이 머신은 그 회차를 정리하지 않는다.
///
/// 구성원은 종료 신호를 받아도, 묶음 밖의 부모가 거둘 때까지 묶음에 남는다. 그 부모는 `reap` 이 생길
/// 때까지 거두지 않는다.
#[test]
fn the_attempt_stays_unsettled_until_the_machine_confirms_its_processes_ended() {
    const LINGER: &str = r#"
import os, sys, time
d = sys.argv[1]
group = os.getpgrp()
if os.fork() == 0:
    os.setpgid(0, 0)
    null = os.open(os.devnull, os.O_RDWR)
    for fd in (0, 1, 2):
        os.dup2(null, fd)
    member = os.fork()
    if member == 0:
        os.setpgid(0, group)
        open(d + "/runs", "a").write("run\n")
        time.sleep(240)
        os._exit(0)
    for _ in range(2400):
        if os.path.exists(d + "/reap"):
            break
        time.sleep(0.1)
    os.waitpid(member, 0)
    os._exit(0)
for _ in range(2400):
    open(d + "/beat", "a").write("beat\n")
    time.sleep(0.1)
"#;
    let node = TastyInstance::spawn();
    let relay = Relay::to(node.port());
    let (central, ws) = central_behind(&relay, node_record(&node));
    let work = Work::new();
    let mut definition = work.definition(ws);
    let dir = work.0.path().to_str().expect("utf-8");
    definition["jobs"][0]["graph"]["tasks"][0]["command"]["command"] =
        json!(["python3", "-c", LINGER, dir]);
    let (_, task) = submit_definition(&|m, p| central.call(m, p), ws, &definition);
    work.started();
    recorded_as_running(&|m, p| central.call(m, p), ws, &task);
    let placed = central.call("agent.task_get", json!({"workspace_id":ws,"id":task}))["accepted"]
        ["response"]
        .clone();
    cancel(&|m, p| central.call(m, p), ws, &task);
    work.stopped();
    eventually("the machine reports the run finished", || {
        let view = node.call(
            VIEW,
            json!({"workspace_id":placed["workspace_id"],"id":placed["workflow"],"format":"json"}),
        );
        view["run"]["state"] == "finished"
    });
    // 맡긴 머신은 실행이 끝났다는 답을 받고도 확인을 되풀이한다.
    let looked = relay.seen(VIEW);
    eventually("the machine is asked again", || {
        assert!(unsettled(&|m, p| central.call(m, p), ws, &task));
        relay.seen(VIEW) > looked + 2
    });
    std::fs::write(work.0.path().join_local("reap"), "").expect("reap");
    eventually("the attempt is settled", || {
        !unsettled(&|m, p| central.call(m, p), ws, &task)
    });
}
