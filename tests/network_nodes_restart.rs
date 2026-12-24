//! 맡은 노드나 마스터를 껐다 켜면, 어떻게 껐든 맡긴 task를 이어받는지를 실제 호스트 사이에서 확인한다. 도우미는
//! `network_nodes_common::placed`에 있다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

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

/// 돌던 명령은 꺼진 동안에도 돌고, 다시 켜진 노드는 또 돌리지 않고 지켜본다. 종료 코드는 알 수 없으므로 명령이 끝난
/// 뒤에 새 회차로 한 번 더 돈다. 그 머신에만 있는 실행도 이어진다.
#[test]
fn a_leaf_goes_on_with_the_run_however_it_went_off() {
    for (way, off) in WAYS_OFF {
        let mut net = Net::new();
        let (work, own) = (Work::new(), Work::new());
        let placed = place_watched(&net, &work);
        submit_local(&net.leaf, &own);
        off(&mut net.leaf);
        work.stays_running();
        own.stays_running();
        net.boot_leaf();
        // 마스터가 상태를 묻는 간격(3초)을 몇 번 지난다.
        tasty_utils::time::sleep(Duration::from_secs(8));
        work.stays_running();
        own.stays_running();
        assert_eq!((work.runs(), own.runs()), (1, 1), "{way}");
        assert_eq!(unconfirmed(&net.master, &placed), Vec::<Value>::new());
        assert_eq!(placed_state(&net.master, &placed.task), "running", "{way}");

        work.release();
        succeeded(&net.master, &placed);
        never_overlapped(&work);
        assert_eq!(work.runs(), 2, "{way}");
        let ended = unconfirmed(&net.master, &placed);
        assert_eq!(ended.len(), 1, "{way}: {ended:?}");
        assert_eq!(ended[0]["cause"], "result_lost", "{way}: {ended:?}");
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
