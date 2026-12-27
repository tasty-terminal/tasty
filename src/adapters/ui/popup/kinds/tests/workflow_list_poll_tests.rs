//! 목록 조회의 원격 실패 처리와, 가려진 팝업의 조회 예약.

use super::*;
use crate::adapters::ui::popup::{PopupPayload, defs};
use crate::runtime::engine::engine_session::EngineSession;
use crate::runtime::workflow_query::{HostWorkflows, LocalResult, ReadError, fixtures};
use tasty_ipc::graph_hop::Gap;

fn host(run: &str) -> HostWorkflows {
    let slots = vec![fixtures::slot("a", None)];
    fixtures::host(vec![fixtures::run(run, vec![("job", slots)])], Vec::new())
}

/// 조회 하나를 시작해 mirror 의 답과 이 호스트의 결과로 끝내고 목록에 반영한다.
fn read(
    list: &mut WorkflowListState,
    engine: &EngineSession,
    mirrors: Vec<(u32, Result<HostWorkflows, Gap>)>,
    result: LocalResult,
) {
    list.list_query = None;
    list.last_list_poll = None;
    list.poll_list(&engine.read());
    let query = list.list_query.as_mut().unwrap();
    for (workspace, answer) in mirrors {
        match answer {
            Ok(host) => query.answer_mirror(workspace, host),
            Err(reason) => query.fail_mirror(workspace, reason),
        }
    }
    engine
        .runtime
        .workflow_reads
        .take(engine.journal_binding.as_ref())
        .unwrap()
        .complete(result);
    list.poll_list(&engine.read());
}

fn names(list: &WorkflowListState) -> Vec<&str> {
    let mut names: Vec<_> = list.rows.iter().map(|r| r.run.run_id.as_str()).collect();
    names.sort_unstable();
    names
}

/// 로컬 조회가 성공하고 mirror 하나만 시간을 넘기면 그 mirror 의 행은 남고 로컬 행은 새로 바뀐다. 연결이
/// 끊긴 mirror 의 행은 지운다.
#[test]
fn a_timed_out_mirror_keeps_its_rows_beside_fresh_local_rows() {
    let (_, engine) = crate::state::tests::test_state();
    let mirror = 1001;
    let mut list = WorkflowListState::default();
    read(
        &mut list,
        &engine,
        vec![(mirror, Ok(host("remote")))],
        Ok(host("old")),
    );
    assert_eq!(names(&list), ["old", "remote"]);

    read(
        &mut list,
        &engine,
        vec![(mirror, Err(Gap::Timeout))],
        Ok(host("new")),
    );
    assert_eq!(names(&list), ["new", "remote"]);

    read(
        &mut list,
        &engine,
        vec![(mirror, Err(Gap::Disconnected))],
        Ok(host("new")),
    );
    assert_eq!(names(&list), ["new"]);
}

/// 모든 대상이 mirror 일 때도 시간을 넘긴 것만 남긴다. 남은 행이 없을 때만 이유를 적는다.
#[test]
fn a_failed_remote_only_read_keeps_only_the_timed_out_rows() {
    crate::i18n::init("en");
    let (_, engine) = crate::state::tests::test_state();
    let mut list = WorkflowListState::default();
    read(
        &mut list,
        &engine,
        vec![(1001, Ok(host("slow"))), (1002, Ok(host("cut")))],
        Ok(HostWorkflows::default()),
    );
    read(
        &mut list,
        &engine,
        vec![(1001, Err(Gap::Timeout)), (1002, Err(Gap::Disconnected))],
        Err(ReadError::Remote(Gap::Timeout)),
    );
    assert_eq!(names(&list), ["slow"]);
    assert!(list.list_error.is_none());

    read(
        &mut list,
        &engine,
        vec![(1001, Err(Gap::Refused))],
        Err(ReadError::Remote(Gap::Refused)),
    );
    assert!(list.rows.is_empty());
    assert!(list.list_error.is_some());
}

/// 이 호스트의 행이 남아 있어도 읽지 못한 mirror 의 이름과 까닭, 오래된 실행을 뺀 호스트와 그 수를 보인다. 다음
/// 조회가 모두 읽으면 안내는 없어진다.
#[test]
fn hosts_not_shown_in_full_are_named_above_the_remaining_rows() {
    crate::i18n::init("en");
    let (_, engine) = crate::state::tests::test_state();
    let mut list = WorkflowListState::default();
    let cut = HostWorkflows {
        rows_dropped: 7,
        ..host("recent")
    };
    read(
        &mut list,
        &engine,
        vec![(1001, Err(Gap::Limit)), (1002, Ok(cut))],
        Ok(host("local")),
    );
    assert_eq!(names(&list), ["local", "recent"]);
    let limit = read_error_text(&ReadError::Remote(Gap::Limit));
    assert_eq!(limit, t("workflow_list.read_limit"));
    assert_eq!(
        list.notices,
        [
            t_fmt2("workflow_list.unread_host", "1001", &limit),
            t_count("workflow_list.rows_dropped", 7, &["1002", "7"]),
        ]
    );

    read(
        &mut list,
        &engine,
        vec![(1001, Ok(host("back"))), (1002, Ok(host("recent")))],
        Ok(host("local")),
    );
    assert_eq!(names(&list), ["back", "local", "recent"]);
    assert!(list.notices.is_empty());
}

/// 다른 워크스페이스로 가려진 팝업은 열려 있어도 조회를 예약하지 않고, 다시 보이면 곧바로 읽는다.
#[test]
fn a_hidden_popup_schedules_no_read_and_reads_at_once_when_shown_again() {
    let (mut state, engine) = crate::state::tests::test_state();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state.popups.open_at_focused(
        WORKFLOW_LIST_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    let mut list = WorkflowListState::default();
    list.poll_list(&engine.read());
    let pending = engine
        .runtime
        .workflow_reads
        .take(engine.journal_binding.as_ref())
        .unwrap();
    for popup in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
        if popup.open {
            popup.payload = PopupPayload::WorkflowList(Box::new(std::mem::take(&mut list)));
        }
    }
    let now = Instant::now();
    let show = |state: &mut MainViewState, visible| {
        for popup in state.popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
            popup.scope_visible = visible;
        }
    };
    show(&mut state, true);
    assert!(next_popup_poll(&mut state.popups, now).is_some_and(|at| at > now));
    assert!(pending.is_live());

    show(&mut state, false);
    assert!(state.popups.is_open(WORKFLOW_LIST_POPUP_ID));
    assert_eq!(next_popup_poll(&mut state.popups, now), None);
    assert!(!pending.is_live(), "the read in flight is dropped");

    show(&mut state, true);
    assert_eq!(next_popup_poll(&mut state.popups, now), Some(now));
}
