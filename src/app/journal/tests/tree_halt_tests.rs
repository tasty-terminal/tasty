//! 저장된 레이아웃을 읽던 `window.tree`가 저널 중단 때 받는 회신.
use super::*;
use crate::app::journal::capture::halt_tests::{assert_refused, bootstrapped, halt, probe};
use crate::app::journal::stall_budget::StallBudget;
use crate::ipc::protocol::JsonRpcResponse;
use std::sync::mpsc;

/// 열려 있는 창의 행 없이 물어 저장된 레이아웃 읽기를 worker에 접수한다.
fn read(journal: &mut JournalApplication, id: u64) -> (u64, mpsc::Receiver<JsonRpcResponse>) {
    let (sender, rx) = mpsc::sync_channel(2);
    journal.read_layout_trees(
        BTreeMap::new(),
        Vec::new(),
        IpcCompletion::new(sender, json!(id)),
        false,
    );
    assert!(rx.try_recv().is_err(), "the layout is read by the worker");
    (journal.next_ticket - 1, rx)
}

/// 저장하는 레이아웃이 없는 플러그인 창의 행은 바로 답할 때도, 저장본을 읽은 뒤 답할 때도 목록 끝에 붙는다.
#[test]
fn plugin_windows_follow_the_saved_layouts() {
    let _home = crate::test_support::IsolatedHome::new();
    let (mut journal, _session, _) = bootstrapped();
    let plugin = json!({"kind":"plugin","plugin_id":"p","window":"w"});
    let (sender, rx) = mpsc::sync_channel(1);
    let layouts: Vec<_> = journal
        .known_layout_slots()
        .map(LayoutStream::Slot)
        .collect();
    let open = layouts
        .iter()
        .map(|l| (*l, json!({"kind":"main"})))
        .collect();
    journal.read_layout_trees(
        open,
        vec![plugin.clone()],
        IpcCompletion::new(sender, json!(1)),
        false,
    );
    let answer = rx
        .try_recv()
        .expect("nothing to read")
        .result
        .expect("rows");
    let rows = answer.as_array().expect("a list");
    assert_eq!(rows.len(), layouts.len() + 1);
    assert_eq!(rows.last(), Some(&plugin));

    let (sender, rx) = mpsc::sync_channel(1);
    journal.read_layout_trees(
        BTreeMap::new(),
        vec![plugin.clone()],
        IpcCompletion::new(sender, json!(2)),
        false,
    );
    let ticket = journal.next_ticket - 1;
    let read = Ok(ResultValue::LayoutTrees(Some(Default::default())));
    assert!(journal.tree_reads.finish(ticket, &read));
    let answer = rx.try_recv().expect("the read ended").result.expect("rows");
    assert_eq!(
        answer.as_array().and_then(|rows| rows.last()),
        Some(&plugin)
    );
}

/// 중단을 일으키는 완료가 읽기보다 먼저 오면 읽기는 끝나지 않은 채 남는다.
#[test]
fn a_halt_refuses_a_tree_whose_read_has_not_finished() {
    let _home = crate::test_support::IsolatedHome::new();
    let (mut journal, mut session, _) = bootstrapped();
    probe(&journal);
    let (ticket, rx) = read(&mut journal, 7);
    let reason = halt(&mut journal, &mut session);
    assert_refused(&rx, 7, &reason);

    // 뒤늦게 온 읽기 결과는 회신을 다시 만들지 않는다.
    let mut stall = StallBudget::new(&journal);
    let result = loop {
        match journal.worker.try_recv() {
            Ok(Completion::Finished { ticket: t, result }) if t == ticket => break result,
            Ok(_) => {}
            Err(_) => stall.nap("the late tree read"),
        }
    };
    let result = result.map_err(|error| error.to_string());
    assert!(!journal.tree_reads.finish(ticket, &result));
    assert!(rx.try_recv().is_err(), "answered once");
    assert!(journal.tree_retries().is_empty());
}

/// 읽는 동안 레이아웃이 바뀌어 다시 읽으려던 조회도 중단되면 거절된다.
#[test]
fn a_halt_refuses_a_tree_waiting_to_be_read_again() {
    let _home = crate::test_support::IsolatedHome::new();
    let (mut journal, mut session, _) = bootstrapped();
    probe(&journal);
    let (ticket, rx) = read(&mut journal, 8);
    assert!(
        journal
            .tree_reads
            .finish(ticket, &Ok(ResultValue::LayoutTrees(None)))
    );
    assert!(rx.try_recv().is_err(), "the read is retried first");
    let reason = halt(&mut journal, &mut session);
    assert_refused(&rx, 8, &reason);
    assert!(journal.tree_retries().is_empty());
}
