//! 임시 거부가 켜진 머신이 네트워크가 맡긴 새 작업을 접수하지 않는지. 실제 엔진과 저장소를 거친다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_network_nodes::intake::DECLINES_NEW;
use tasty_network_nodes::submit::Stand;
use tasty_workflow::Error;

use super::host::{Host, ok};
use crate::adapters::test::submissions::FakeSubmissions;
use crate::app::services::workflows::submission::{Origin, Outcome, Submitter};

fn host() -> (Host, Arc<FakeSubmissions>) {
    let mut host = Host::new();
    let submissions = Arc::new(FakeSubmissions::default());
    host.core.submissions = submissions.clone();
    (host, submissions)
}

fn one(text: &str) -> Value {
    json!({"contract_version": 2, "name": "one", "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "a", "task": {"command": {"kind": "run", "command": ["echo", text]}}}]}}]})
}

fn submit(host: &mut Host, workflow: &Value, key: Option<&str>) -> Value {
    let params = json!({ "workflow": workflow });
    let caller = CallerContext::local();
    ok(host.send(&caller, "agent.workflow_submit", params, key))
}

fn runs(host: &mut Host) -> u64 {
    let listed = host.ok("agent.workflow_list", json!({}));
    listed["total"].as_u64().expect("a count")
}

/// 보관한 멱등 답을 거치지 않는 제출. 답이 만료된 뒤에 다시 온 것과 같다.
fn past_the_kept_answers(host: &Host, workflow: &Value, key: &str) -> Result<Outcome, Error> {
    let (submitter, workflow) = (Submitter::new(&host.core), workflow.clone());
    let origin = Origin {
        request_key: Some(key.into()),
        ..Origin::default()
    };
    std::thread::spawn(move || submitter.submit(&workflow, &Value::Null, origin))
        .join()
        .expect("the submission")
}

#[test]
fn only_new_work_from_the_network_is_declined() {
    let (mut host, submissions) = host();
    submissions.stands(Ok(Stand::Member));
    for key in ["decline-before", "decline-during", "decline-after"] {
        submissions.entrust(key);
    }
    let taken = submit(&mut host, &one("a"), Some("decline-before"));
    submissions.intake.decline(true);

    let answer = submit(&mut host, &one("b"), Some("decline-during"));
    assert_eq!(answer, json!({"admission": "busy", "reason": DECLINES_NEW}));
    assert_eq!(runs(&mut host), 1);

    // 이미 접수한 키는 새 작업이 아니다.
    let again = submit(&mut host, &one("a"), Some("decline-before"));
    assert_eq!(again, taken);
    match past_the_kept_answers(&host, &one("a"), "decline-before") {
        Ok(Outcome::Started(started)) => assert_eq!(json!(started.run_id), taken["run_id"]),
        _ => panic!("the run of that key was not found"),
    }
    let other = past_the_kept_answers(&host, &one("b"), "decline-before");
    assert!(matches!(other, Err(Error::Definition(_))));
    assert_eq!(runs(&mut host), 1);

    // 이 머신에서만 도는 것과 마스터에 넘기는 것은 그대로다.
    let mut local = one("c");
    local["local"] = json!(true);
    assert!(submit(&mut host, &local, None)["run_id"].is_string());
    let handed = submit(&mut host, &one("d"), None);
    assert_eq!(handed["handed_over"]["seq"], 1);
    assert_eq!(runs(&mut host), 2);

    submissions.intake.decline(false);
    assert!(submit(&mut host, &one("e"), Some("decline-after"))["run_id"].is_string());
    assert_eq!(runs(&mut host), 3);
}

/// 마스터가 아래에서 받은 제출은 실행을 만들어 다른 머신에 맡기는 것이라 이 머신이 맡는 작업이 아니다.
#[test]
fn a_declining_master_still_turns_submissions_from_below_into_runs() {
    let (mut host, submissions) = host();
    submissions.stands(Ok(Stand::Master));
    submissions.intake.decline(true);
    let params = json!({"workflow": one("a"), "from_below": "decline-from-below"});
    assert!(host.ok("agent.workflow_submit", params)["run_id"].is_string());
    assert!(submit(&mut host, &one("b"), None)["run_id"].is_string());
    assert_eq!(runs(&mut host), 2);
}

/// 제출이 이어지는 동안 켠다. 켜기를 기다린 뒤의 실행 수가 끝까지 그대로다.
#[test]
fn no_run_is_made_after_the_decline_is_settled() {
    let (mut host, submissions) = host();
    let settled = AtomicBool::new(false);
    let submitter = Submitter::new(&host.core);
    let counted = std::thread::scope(|scope| {
        let senders: Vec<_> = (0..4)
            .map(|sender| {
                let (submitter, submissions) = (submitter.clone(), submissions.clone());
                let settled = &settled;
                scope.spawn(move || {
                    let (mut made, mut late) = (0, 0);
                    for at in 0.. {
                        let was_settled = settled.load(Ordering::SeqCst);
                        let key = format!("decline-race-{sender}-{at}");
                        submissions.entrust(&key);
                        let origin = Origin {
                            request_key: Some(key),
                            ..Origin::default()
                        };
                        match submitter.submit(&one("a"), &Value::Null, origin) {
                            Ok(Outcome::Started(_)) => {
                                made += 1;
                                late += u64::from(was_settled);
                            }
                            Ok(Outcome::Busy(_)) if was_settled => break,
                            Ok(Outcome::Busy(_)) => {}
                            _ => panic!("neither made nor declined"),
                        }
                    }
                    (made, late)
                })
            })
            .collect();
        let made = |host: &Host| {
            let read = host.core.memory_access().run_blocking(0, |mem| {
                tasty_workflow_runtime::read::list(&*mem).map(|found| found.runs.len())
            });
            read.expect("memory").expect("the runs")
        };
        host.until(|host| (made(host) >= 8).then_some(()));
        submissions.intake.decline(true);
        submissions.intake.settle();
        let at_the_answer = made(&host);
        settled.store(true, Ordering::SeqCst);
        let ended = senders.into_iter().map(|one| one.join().expect("a sender"));
        let (all, late) = ended.fold((0, 0), |(a, b), (made, late)| (a + made, b + late));
        assert_eq!(late, 0);
        assert_eq!(at_the_answer as u64, all);
        all
    });
    assert_eq!(runs(&mut host), counted);
}

/// 풀 스크립트를 기다리느라 접수가 정해지지 않은 제출은, 켜면 스크립트를 기다리지 않고 거둔다. 받던 요소와 한도는
/// 돌아오고, 바로 꺼도 이미 거둔 제출은 받지 못한 것으로 끝난다. 요소와 한도는 답한 뒤에 러너가 돌려준다.
#[cfg(unix)]
#[test]
fn turning_it_on_takes_back_what_waits_for_a_pool_script() {
    use tasty_utils::local_path::LocalPathExt as _;

    use super::admission_ipc_tests as admission;
    use crate::adapters::ipc::handler::pipeline::deferred::CallerWatch;

    for turned_off in [false, true] {
        let (mut host, submissions) = host();
        submissions.stands(Ok(Stand::Member));
        submissions.entrust(admission::KEY);
        let limits = [("xxx_run".to_string(), 1)].into_iter().collect();
        host.core.tasks.budget().set_limits(limits);
        let dir = tempfile::tempdir().expect("a pool folder");
        let (gate, ran) = (dir.path().join_local("gate"), dir.path().join_local("ran"));
        // 요소를 준비하는 스크립트가 `gate` 가 생길 때까지 끝나지 않는다. 상한은 약 1분이다.
        let update = format!(
            "i=0; until [ -e '{}' ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done",
            gate.display()
        );
        let pool = json!({"name": "slots",
            "read": {"command": ["echo", "[{\"id\":\"e1\",\"value\":\"/e1\"}]"], "timeout_ms": 10_000},
            "update": {"command": ["sh", "-c", update], "timeout_ms": 90_000}});
        admission::define(&host, dir.path(), pool);
        admission::start_runner(&host);

        let mut workflow = admission::followed(admission::taking(), &ran);
        workflow
            .as_object_mut()
            .expect("a workflow")
            .remove("local");
        let task = workflow
            .pointer_mut("/jobs/0/graph/tasks/0/task")
            .expect("the task");
        task["metadata"]["resources"] = json!({"limits": {"xxx_run": 1}});
        let submitting = |host: &Host| {
            let caller = CallerWatch::default();
            admission::submitting(host, workflow.clone(), Value::Null, caller)
        };
        let free = |host: &mut Host| {
            let pools = host.ok("agent.pool_list", json!({"pool": "slots"}));
            let budget = host.ok("agent.budget_list", json!({}));
            (
                pools["pools"][0]["elements"][0]["state"] == "free",
                budget["limits"]["xxx_run"]["used"] == 0,
            )
        };
        let done = submitting(&host);
        tasty_utils::test_wait::holds_by_every(
            std::time::Instant::now() + std::time::Duration::from_secs(30),
            std::time::Duration::from_millis(20),
            |_| free(&mut host) == (false, false),
        );
        assert_eq!(free(&mut host), (false, false));
        assert!(!done.is_finished());

        submissions.intake.decline(true);
        if turned_off {
            // 거둔 실행의 자리가 끝났거나 실행이 이미 지워졌다.
            host.until(|host| {
                let ids = host.core.workflows.undecided.ids();
                let run = ids.first().and_then(|id| host.stored(id));
                run.is_none_or(|run| run.jobs[0].slots[0].state.is_terminal())
                    .then_some(())
            });
            submissions.intake.decline(false);
        } else {
            assert!(submissions.intake.settle());
        }
        assert_eq!(admission::busy(done), DECLINES_NEW);
        assert!(!gate.exists() && !ran.exists());
        assert_eq!(admission::total(&mut host), 0);
        assert_eq!(host.ok("agent.task_list", json!({}))["total"], 0);
        tasty_utils::test_wait::holds_by_every(
            std::time::Instant::now() + std::time::Duration::from_secs(30),
            std::time::Duration::from_millis(20),
            |_| free(&mut host) == (true, true),
        );
        assert_eq!(free(&mut host), (true, true));

        // 끈 뒤에 다시 맡긴 것은 그 요소와 한도를 받아 끝까지 돈다.
        submissions.intake.decline(false);
        std::fs::write(&gate, "").expect("the gate");
        let Ok(Ok(Outcome::Started(run))) = submitting(&host).join() else {
            panic!("the submission was not accepted");
        };
        host.finished(&run.run_id);
        assert!(ran.exists());
    }
}
