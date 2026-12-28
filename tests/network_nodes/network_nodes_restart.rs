//! 맡은 노드나 마스터를 껐다 켜면, 어떻게 껐든 맡긴 task를 이어받는지를 실제 호스트 사이에서 확인한다. 도우미는
//! `network_nodes_common::placed`에 있다.
#![cfg(unix)]

use crate::network_nodes_common;

use std::time::Duration;

use network_nodes_common::placed::*;
use network_nodes_common::restartable::Restartable;
use serde_json::Value;

type Off = fn(&mut Restartable);

/// 이름과 끄는 방법.
const WAYS_OFF: [(&str, Off); 3] = [
    ("quit", Restartable::quit),
    ("SIGTERM", Restartable::terminate),
    ("kill", Restartable::crash),
];

/// 돌던 명령은 꺼진 동안에도 돌고, 다시 켜진 노드는 또 돌리지 않고 그 결과를 받는다. 꺼진 동안 끝난 것도 켜진 뒤에
/// 끝난 것도 같다. 그 머신에만 있는 실행은 종료 코드와 출력까지 본다.
#[test]
fn a_leaf_goes_on_with_the_run_however_it_went_off() {
    for (way, off) in WAYS_OFF {
        let mut net = Net::new();
        let (work, own) = (Work::new(), Work::new());
        let placed = place_watched(&net, &work);
        let local = submit_local(&net.leaf, &own);
        off(&mut net.leaf);
        work.stays_running();
        own.stays_running();
        own.release();
        own.stopped();
        net.boot_leaf();
        reported(&net.leaf, &local);
        // 마스터가 상태를 묻는 간격(3초)을 몇 번 지난다.
        tasty_utils::time::sleep(Duration::from_secs(8));
        work.stays_running();
        assert_eq!((work.runs(), own.runs()), (1, 1), "{way}");
        assert_eq!(unconfirmed(&net.master, &placed), Vec::<Value>::new());
        assert_eq!(placed_state(&net.master, &placed.task), "running", "{way}");

        work.release();
        net.ran_once(&placed, &work);
        never_overlapped(&work);
    }
}

/// 마스터만 껐다 켜면 leaf에서 돌던 명령은 한 번만 돈다.
#[test]
fn a_master_keeps_the_run_of_the_leaf_however_it_went_off() {
    for (way, off) in WAYS_OFF {
        let mut net = Net::new();
        let work = Work::new();
        let placed = place_watched(&net, &work);
        off(&mut net.master);
        work.stays_running();
        boot(&mut net.master);
        start_runner(&net.master);
        tasty_utils::time::sleep(Duration::from_secs(8));
        work.stays_running();
        assert_eq!(work.runs(), 1, "{way}");
        work.release();
        net.ran_once(&placed, &work);
    }
}
