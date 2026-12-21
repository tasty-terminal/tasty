//! 세션 알림의 반영: 순서, 다시 반영해도 같은 결과, 저장이 확정된 뒤에만 지우기.

use tasty_agent::budget::{
    Amount, Budget, Context, EntryOrigin, Ledger, PressureReading, SystemProbe,
};

use crate::budget::BudgetRuntime;

fn ctx() -> Context<'static> {
    Context {
        budget: Budget::default(),
        now_ms: 5,
        pressure: PressureReading::Unmeasured,
        probe: &SystemProbe,
    }
}

fn surfaces(l: &Ledger) -> Vec<(u32, Amount)> {
    l.entries
        .iter()
        .filter_map(|e| match &e.origin {
            EntryOrigin::Direct { surface_id, .. } => Some((*surface_id, e.amount)),
            _ => None,
        })
        .collect()
}

const CLAUDE: Amount = Amount {
    cpu_millis: 500,
    memory_mib: 1024,
};

fn runtime() -> BudgetRuntime {
    let rt = BudgetRuntime::default();
    rt.set_session_amounts([("claude".to_string(), CLAUDE)].into());
    rt
}

/// 종류에 적은 값으로 서고, 적지 않은 종류는 0 으로 선다(개수만 보인다).
#[test]
fn a_session_takes_the_amount_set_for_its_kind() {
    let rt = runtime();
    rt.session_opened(7, "e:1".into(), Some("claude".into()));
    rt.session_opened(8, "e:2".into(), Some("codex".into()));
    let mut l = Ledger::default();
    rt.apply_sessions(&mut l, &ctx());
    assert_eq!(surfaces(&l), vec![(7, CLAUDE), (8, Amount::default())]);
    // 값을 바꿔도 이미 뜬 세션의 항목은 뜰 때 값 그대로다.
    rt.set_session_amounts(Default::default());
    rt.session_opened(9, "e:3".into(), Some("claude".into()));
    rt.apply_sessions(&mut l, &ctx());
    assert_eq!(
        surfaces(&l),
        vec![(7, CLAUDE), (8, Amount::default()), (9, Amount::default())]
    );
}

/// 저장이 확정되지 않은 알림은 남아 다음 쓰기가 처음부터 다시 반영한다. 다시 반영해도 결과가 같다.
#[test]
fn an_unconfirmed_notice_is_applied_again_with_the_same_result() {
    let rt = runtime();
    rt.session_opened(7, "e:1".into(), Some("claude".into()));
    rt.session_closed(7);
    rt.session_opened(8, "e:2".into(), Some("claude".into()));
    // 저장에 실패한 쓰기: 반영한 장부를 버린다.
    let mut lost = Ledger::default();
    rt.apply_sessions(&mut lost, &ctx());
    assert!(rt.has_pending_sessions());
    let mut l = Ledger::default();
    let seq = rt.apply_sessions(&mut l, &ctx());
    assert_eq!(surfaces(&l), vec![(8, CLAUDE)]);
    // 저장은 됐지만 확정을 알리기 전에 한 번 더 반영해도 같다.
    assert_eq!(rt.apply_sessions(&mut l, &ctx()), seq);
    assert_eq!(surfaces(&l), vec![(8, CLAUDE)]);
    rt.confirm_sessions(seq);
    assert!(!rt.has_pending_sessions());
    // 확정 뒤에 온 알림만 남는다.
    rt.session_closed(8);
    rt.confirm_sessions(seq);
    assert!(
        rt.has_pending_sessions(),
        "앞 순번의 확정이 새 알림을 지우지 않는다"
    );
    rt.apply_sessions(&mut l, &ctx());
    assert!(surfaces(&l).is_empty());
}

/// 재시작 뒤 알린 surface 밖의 세션 항목은 지운다.
#[test]
fn a_restart_keeps_only_the_sessions_whose_surface_survived() {
    let rt = runtime();
    let mut l = Ledger::default();
    rt.session_opened(7, "old:1".into(), Some("claude".into()));
    rt.session_opened(8, "old:2".into(), Some("claude".into()));
    let seq = rt.apply_sessions(&mut l, &ctx());
    rt.confirm_sessions(seq);
    rt.sessions_survived(vec![8, 9]);
    rt.apply_sessions(&mut l, &ctx());
    assert_eq!(surfaces(&l), vec![(8, CLAUDE)]);
}
