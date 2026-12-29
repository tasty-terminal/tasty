//! 상위가 결과를 당기기 전에 노드가 네트워크에서 벗는 순서를 만든다. 스스로 끝난 실행은 결과로 끝나고, 멈춰서 끝난
//! 실행은 통지 기간을 기다리지 않고 멈춘 것으로 확인돼야 한다.

use tasty_network_nodes::results::{Progress, Report, WorkflowReports, WorkflowResults};

use super::leave::{chain, eventually, state};
use super::membership::membership;
use super::placement::Programs;
use super::results::{entrust, left, report};
use super::*;

/// 순서를 만드는 동안 지나지 않을 만큼 길다.
const NOTICE_SECS: u64 = 8;

/// leaf가 벗는 두 길. 제외되면 허브의 흐름에서 빠지고, 스스로 벗으면 허브가 흐름상 하위로 계속 당긴다.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Excluded,
    Left,
}

/// 마스터 → 허브 → leaf에서 leaf가 맡은 `k`를 `end`로 끝낸 뒤, 허브가 당기기 전에 벗는다.
fn leaves_before_the_pull(
    way: Way,
    end: &Report,
) -> (Arc<Net>, NetworkNodes, NetworkNodes, NetworkNodes) {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    for node in [&master, &hub, &leaf] {
        node.apply(&NetworkSettings {
            leave_notice_secs: NOTICE_SECS,
            ..node.settings()
        });
    }
    Programs::install(&net);
    entrust(&master, "l", "k");
    let pulling = crate::seam::hold(&hub, "pulling");
    pulling.wait_reached();
    assert_eq!(leaf.report(end.clone(), &BTreeSet::new()), Ok(true));
    match way {
        Way::Excluded => {
            master.apply(&NetworkSettings {
                exclude: vec!["l".into()],
                ..master.settings()
            });
            assert_eq!(configure(&master)["state"], "completed");
            eventually("the hub pulls it as one that left", || hub.has_lingering());
        }
        Way::Left => drop(leaf.leave().expect("left")),
    }
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(left(&leaf), 1);
    pulling.release();
    (net, master, hub, leaf)
}

/// 마스터가 포기하지 않은 채 `wanted`를 본다.
fn the_master_sees(master: &NetworkNodes, wanted: &Progress) {
    eventually(&format!("the master sees {wanted:?}"), || {
        let progress = master.progress("k").expect("progress");
        assert_ne!(progress, Progress::Stopping { give_up: true });
        progress == *wanted
    });
}

#[test]
fn a_result_that_was_ready_before_the_leaf_left_still_reaches_the_master() {
    for way in [Way::Excluded, Way::Left] {
        let end = report("k", "finished");
        let (_net, master, hub, leaf) = leaves_before_the_pull(way, &end);
        the_master_sees(&master, &Progress::Ended(end.clone()));
        // 확인까지 내려가 어느 목록에도 남지 않는다.
        eventually("the lists are empty", || left(&leaf) + left(&hub) == 0);
        assert_eq!(leaf.runs_to_stop(), Vec::<String>::new());
        if way == Way::Left {
            eventually("the master hears of the leave", || {
                state(&master, "l") == "left"
            });
        }
        assert_eq!(master.progress("k"), Ok(Progress::Ended(end)));
    }
}

/// 취소가 해제보다 먼저 닿아 실행이 이미 끝난 leaf다. 벗을 때 돌던 것이 없어도 멈춤 확인을 보낸다.
#[test]
fn a_run_that_was_stopped_before_the_leaf_left_is_confirmed_within_the_notice() {
    let slot = json!({"state": "cancelled", "cancel_cause": "stopped"});
    let end = Report {
        slots: [("a".to_string(), slot)].into(),
        ..report("k", "finished")
    };
    let (_net, master, _hub, leaf) = leaves_before_the_pull(Way::Excluded, &end);
    assert_eq!(leaf.runs_to_stop(), ["k"]);
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
}
