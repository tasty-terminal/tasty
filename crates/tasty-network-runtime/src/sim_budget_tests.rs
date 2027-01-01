use super::*;
use crate::{BudgetSeen, BudgetStatus};

fn reading(cpu: u32) -> Value {
    json!({"budget":{"cpu_millis":8000}, "used":{"cpu_millis":cpu,"memory_mib":4096},
        "direct":{"cpu_millis":1000,"memory_mib":2048}, "other_instances":[{"used":{"cpu_millis":99}}]})
}

fn wait_for(master: &NetworkNodes, ready: impl Fn(&[BudgetSeen]) -> bool) -> Vec<BudgetSeen> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let rows = master.budgets();
        if ready(&rows) {
            return rows;
        }
        assert!(Instant::now() < deadline, "{rows:?}");
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
}

#[test]
fn main_thread_reads_direct_and_relayed_budgets_once_per_device() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h", "b"]);
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    net.add("b", NetworkRole::Hub, &["l"]);
    net.add("l", NetworkRole::Leaf, &[]);
    assert_eq!(hub.refresh_budgets().unwrap_err().reason, "not_master");
    assert_eq!(configure(&master)["state"], "completed");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = calls.clone();
    *lock(&net.program) = Some(Arc::new(move |id, method, _, _| {
        assert_eq!(method, "agent.budget_list");
        lock(&log).push(id.to_owned());
        Ok(reading(2000))
    }));
    std::thread::spawn(move || {
        crate::mark_main_thread();
        master.refresh_budgets().unwrap();
        let rows = wait_for(&master, |rows| {
            rows.iter().all(|r| r.status == BudgetStatus::Read)
        });
        assert_eq!(rows.len(), 4);
        for row in rows {
            let last = row.last.unwrap();
            assert_eq!(last.used.cpu_millis, 2000);
            assert_eq!(last.direct.memory_mib, 2048);
            assert_eq!(last.budget.memory_mib, None);
        }
    })
    .join()
    .unwrap();
    let mut calls = lock(&calls);
    calls.sort();
    assert_eq!(*calls, ["b", "h", "l", "m"]);
}

#[test]
fn slow_and_failed_budgets_keep_their_own_previous_reading() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["l"]);
    net.add("l", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| Ok(reading(100))));
    master.refresh_budgets().unwrap();
    wait_for(&master, |rows| {
        rows.iter().all(|r| r.status == BudgetStatus::Read)
    });
    let before = net.relayed("l");
    let (tx, rx) = std::sync::mpsc::channel();
    let rx = Mutex::new(rx);
    *lock(&net.program) = Some(Arc::new(move |id, _, _, _| {
        if id == "l" {
            lock(&rx).recv_timeout(Duration::from_secs(5)).unwrap();
            Err(json!({"code":-32603,"message":"unavailable"}))
        } else {
            Ok(reading(300))
        }
    }));
    master.refresh_budgets().unwrap();
    wait_for(&master, |r| r[1].status == BudgetStatus::Read);
    master.refresh_budgets().unwrap();
    let rows = wait_for(&master, |r| r[1].status == BudgetStatus::Read);
    assert_eq!(rows[0].status, BudgetStatus::Reading);
    assert_eq!(rows[1].last.unwrap().used.cpu_millis, 300);
    tx.send(()).unwrap();
    let rows = wait_for(&master, |r| {
        matches!(r[0].status, BudgetStatus::Failed { .. })
    });
    assert_eq!(rows[0].last.unwrap().used.cpu_millis, 100);
    assert_eq!(net.relayed("l") - before, 1);
}

#[test]
fn a_lost_hub_and_its_descendants_keep_old_values_without_another_connection() {
    let (net, master, hub, _leaf) = super::poll::chain();
    hub.start_polling();
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| Ok(reading(100))));
    master.refresh_budgets().unwrap();
    wait_for(&master, |rows| {
        rows.iter().all(|r| r.status == BudgetStatus::Read)
    });
    net.swap("h", Peer::Down);
    master.start_polling();
    super::poll::eventually("hub unreachable", || {
        node(&master.show(false).unwrap(), "h")["reach"]["reachable"] == false
    });
    let before = net.relayed("h");
    master.refresh_budgets().unwrap();
    let rows = wait_for(&master, |rows| {
        rows.iter().all(|r| r.status != BudgetStatus::Reading)
    });
    for row in rows.iter().filter(|r| r.device_id != "m") {
        assert!(matches!(row.status, BudgetStatus::Failed { .. }));
        assert_eq!(row.last.unwrap().used.cpu_millis, 100);
    }
    assert_eq!(net.relayed("h"), before);
    net.swap("h", Peer::Node(hub));
    super::poll::eventually("hub and leaf back", || {
        let graph = master.show(false).unwrap();
        ["h", "l"]
            .iter()
            .all(|id| node(&graph, id)["reach"]["reachable"] == true)
    });
    master.refresh_budgets().unwrap();
    wait_for(&master, |rows| {
        rows.iter().all(|r| r.status == BudgetStatus::Read)
    });
}
