//! 계획한 종료의 기록이 무엇을 적고, 적힌 workflow의 어떤 끝을 올리지 않는지 본다.

use tasty_network_nodes::Report;
use tasty_network_nodes::WorkflowNodes;
use tasty_network_nodes::placement::Failure;
use tasty_network_nodes::results::{WorkflowReports, WorkflowResults};

use super::placement::needs;
use super::results::{entrust, left, quiet, report};
use super::*;
use crate::store::SHUTDOWN_FILE;

/// 취소로 끝난 보고.
pub(super) fn cancelled(key: &str) -> Report {
    let doc = json!({"state": "cancelled", "outputs": {}, "output_missing": []});
    Report {
        jobs: [("main".to_string(), doc)].into(),
        ..report(key, "finished")
    }
}

fn keys<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> BTreeMap<String, String> {
    let owned = |(key, node): (&str, &str)| (key.to_string(), node.to_string());
    pairs.into_iter().map(owned).collect()
}

#[test]
fn a_planned_shutdown_lists_what_runs_here_and_what_the_master_waits_for() {
    let (net, master, _hub, leaf) = quiet();
    entrust(&master, "l", "open");
    entrust(&master, "l", "over");
    assert_eq!(
        leaf.report(report("over", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    let here = leaf.record_shutdown(false).expect("recorded");
    assert_eq!(here.entrusted, keys([("open", "m")]));
    assert_eq!(here.to_stop(), ["open"]);
    assert!(here.expected.is_empty());
    // 결과가 아직 올라오지 않은 것은 마스터에게 끝나지 않은 것이다.
    let above = master.record_shutdown(true).expect("recorded");
    assert_eq!(above.expected, keys([("open", "l"), ("over", "l")]));
    assert!(above.to_stop().is_empty());

    let leaf = net.restart("l");
    assert_eq!(leaf.shutdown_record(), Ok(Some(here)));
    assert_eq!(net.restart("h").shutdown_record(), Ok(None));
}

#[test]
fn the_end_a_shutdown_caused_is_not_reported_even_after_the_restart() {
    let (net, master, _hub, leaf) = quiet();
    entrust(&master, "l", "stopped");
    entrust(&master, "l", "done");
    let recorded = leaf.record_shutdown(false).expect("recorded");
    assert_eq!(recorded.to_stop(), ["done", "stopped"]);
    assert_eq!(
        leaf.report(cancelled("stopped"), &BTreeSet::new()),
        Ok(false)
    );
    // 멈추기 전에 스스로 끝난 것은 올린다.
    assert_eq!(
        leaf.report(report("done", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(left(&leaf), 1);

    let leaf = net.restart("l");
    assert_eq!(
        leaf.report(cancelled("stopped"), &BTreeSet::new()),
        Ok(false)
    );
    assert_eq!(leaf.entrusted(), Ok(vec!["stopped".to_string()]));
    assert_eq!(left(&leaf), 1);
}

/// 여러 task를 함께 맡았으면 먼저 실패한 것이 있어도 종료가 나머지를 취소한 것이다. job은 실패로 끝나므로 task의
/// 상태를 본다.
#[test]
fn a_shutdown_that_cancels_what_is_left_after_a_failure_is_not_the_end() {
    let (_net, master, _hub, leaf) = quiet();
    let ended = |key: &str, job: &str, rest: &str| {
        let doc = json!({"state": job, "outputs": {}, "output_missing": []});
        let of = |state: &str| json!({ "state": state });
        Report {
            jobs: [("main".to_string(), doc)].into(),
            slots: [("a".to_string(), of("failed")), ("b".to_string(), of(rest))].into(),
            ..report(key, "finished")
        }
    };
    entrust(&master, "l", "stopped");
    entrust(&master, "l", "failed");
    entrust(&master, "l", "skipped");
    leaf.record_shutdown(false).expect("recorded");
    let told = |report| leaf.report(report, &BTreeSet::new());
    assert_eq!(told(ended("stopped", "failed", "cancelled")), Ok(false));
    assert_eq!(told(ended("failed", "failed", "skipped")), Ok(true));
    // 건너뛴 자리만 있어도 job 은 cancelled 다.
    assert_eq!(told(ended("skipped", "cancelled", "skipped")), Ok(true));
}

#[test]
fn a_cancel_that_no_shutdown_caused_is_reported() {
    let (net, master, _hub, leaf) = quiet();
    for key in ["before", "marked", "later"] {
        entrust(&master, "l", key);
    }
    assert_eq!(leaf.report(cancelled("before"), &BTreeSet::new()), Ok(true));
    leaf.record_shutdown(true).expect("recorded");
    assert_eq!(leaf.report(cancelled("marked"), &BTreeSet::new()), Ok(true));
    leaf.record_shutdown(false).expect("recorded");
    let leaf = net.restart("l");
    entrust(&master, "l", "new");
    assert_eq!(leaf.report(cancelled("new"), &BTreeSet::new()), Ok(true));
    assert_eq!(leaf.report(cancelled("later"), &BTreeSet::new()), Ok(false));
}

#[test]
fn a_file_that_is_no_record_counts_as_no_record() {
    let (net, master, _hub, leaf) = quiet();
    entrust(&master, "l", "k");
    let path = leaf.dir().expect("dir").join_local(SHUTDOWN_FILE);
    std::fs::write(&path, "{").expect("written");
    let leaf = net.restart("l");
    assert_eq!(leaf.shutdown_record(), Ok(None));
    assert_eq!(leaf.report(cancelled("k"), &BTreeSet::new()), Ok(true));
}

/// 기록에 없는 것은 멈추지 못하므로 기록하기 시작한 뒤에는 맡지 않는다.
#[test]
fn a_node_that_is_shutting_down_takes_nothing_until_the_record_fails() {
    let (net, master, _hub, leaf) = quiet();
    let file = lock(&net.homes)["l"]
        .path()
        .join_local("network")
        .join_local(SHUTDOWN_FILE);
    std::fs::create_dir(&file).expect("a folder in the way");
    let refused = leaf.record_shutdown(false).expect_err("not saved");
    assert_eq!(refused.reason, "shutdown_unsaved");
    entrust(&master, "l", "before");

    std::fs::remove_dir(&file).expect("cleared");
    let record = leaf.record_shutdown(false).expect("recorded");
    assert_eq!(record.to_stop(), ["before"]);
    master.expect("l", "late").expect("expected");
    let sent = master.submit("l", "late", &json!({}));
    assert!(matches!(sent, Err(Failure::NotSent(_))), "{sent:?}");
    assert_eq!(leaf.entrusted(), Ok(vec!["before".to_string()]));
    let choice = master.choose(&needs(&[], 100), false).expect("a choice");
    assert!(
        choice.ready.iter().all(|one| one.device_id != "l"),
        "{choice:?}"
    );
    let told = choice.notes.iter().any(|why| why.contains("shutting down"));
    assert!(told, "{choice:?}");
    // 다시 켜지면 맡는다.
    let _leaf = net.restart("l");
    entrust(&master, "l", "after");
}

/// 기록을 저장한 뒤에 맡긴 회차는 다시 켜졌을 때 판정에서 빠지므로 새로 맡기지 않는다.
#[test]
fn a_master_that_is_shutting_down_hands_over_nothing_new_until_the_record_fails() {
    let (net, master, _hub, _leaf) = quiet();
    let file = lock(&net.homes)["m"]
        .path()
        .join_local("network")
        .join_local(SHUTDOWN_FILE);
    std::fs::create_dir(&file).expect("a folder in the way");
    master.record_shutdown(false).expect_err("not saved");
    entrust(&master, "l", "before");

    std::fs::remove_dir(&file).expect("cleared");
    let record = master.record_shutdown(false).expect("recorded");
    assert_eq!(record.expected, keys([("before", "l")]));
    let refused = master.expect("l", "late").expect_err("refused");
    assert!(refused.contains("shutting_down"), "{refused}");
    // 같은 키를 다른 머신에 새로 맡기는 것도 기록과 다르다.
    master.expect("h", "before").expect_err("refused");
    // 기록에 있는 회차는 계속 기다린다.
    assert_eq!(master.expect("l", "before"), Ok(()));
    let master = net.restart("m");
    assert_eq!(master.expect("l", "late"), Ok(()));
}
