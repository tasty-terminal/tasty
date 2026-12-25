//! 결과를 나누는 표의 모든 행. 정상 서버가 만들 수 없는 것도 값으로 본다.

use serde_json::json;
use tasty_account_envelope::{Generation, KeyEpoch};
use tasty_account_hub::{
    AccountProfile, ApiError, ApiProblem, KeyStateCommit, LoginProvider, ProblemCode, SessionError,
    Transient, TransientKind,
};

use super::*;

const ONE: SlotId = SlotId::ALL[0];
/// 키 세대 5, 칸 1의 세대 7에서 보낸다.
const SENT: Sent = Sent {
    slot: ONE,
    generation: 7,
    key_epoch: 5,
};

fn record() -> DeviceRecord {
    let known = |value| Some(Generation::new(value).expect("a generation"));
    DeviceRecord {
        mode: Mode::Plain,
        key_epoch: KeyEpoch::new(5).expect("an epoch"),
        generations: [known(7), known(3), known(3)],
    }
}

/// 칸 2는 세대 3에 내용이 있고 칸 3은 세대 3의 빈 칸이다.
fn overview(key_epoch: u64, generation: u64, full: bool) -> SettingsOverview {
    let slot = |slot: SlotId, generation: u64, full: bool| SlotSummary {
        slot,
        generation,
        empty: !full,
        saved_at: full.then(|| "2026-12-24T00:00:00Z".to_owned()),
        size: if full { 9 } else { 0 },
    };
    let [one, two, three] = SlotId::ALL;
    SettingsOverview {
        account_id: Uuid::from_bytes([1; 16]),
        account: AccountProfile {
            display_name: None,
            login_provider: LoginProvider::Other,
        },
        account_revision: 20,
        key_state: (key_epoch > 0)
            .then(|| json!({ "v": 1, "mode": "plain", "key_epoch": key_epoch })),
        slots: [
            slot(one, generation, full),
            slot(two, 3, true),
            slot(three, 3, false),
        ],
    }
}

fn content(key_epoch: u64, generation: u64, full: bool) -> SlotContent {
    SlotContent {
        slot: ONE,
        generation,
        key_epoch,
        saved_at: None,
        payload: full.then(|| b"TSP1\x01else".to_vec()),
    }
}

fn transient(kind: TransientKind) -> SessionError {
    SessionError::Api(ApiError::Transient(Transient {
        kind,
        status: None,
        retry_after: None,
        earlier_outcome_unknown: false,
    }))
}

fn refused(status: u16, code: ProblemCode) -> SessionError {
    SessionError::Api(ApiError::Refused(ApiProblem {
        status,
        code: Some(code),
        title: None,
        detail: None,
    }))
}

fn error<T>(error: SessionError) -> Result<T, RequestError> {
    Err(RequestError::from(&error))
}

fn unconfirmed<T>(kind: UnconfirmedKind, cause: SessionError) -> Result<T, RequestError> {
    let cause = Box::new(cause);
    error(SessionError::Unconfirmed { kind, cause })
}

const KEYS_CHANGED: SaveEnd = SaveEnd::KeysChanged { login_ended: false };
const BUSY: TransientKind = TransientKind::RateLimited;
const CLOSED: TransientKind = TransientKind::NotConnected;
const LOST: TransientKind = TransientKind::ResponseLost;

/// 바뀐 것이 없는 실패. 쓰기의 종류와 상관없이 같은 이유다.
fn nothing_changed<T>() -> Vec<(Result<T, RequestError>, Reason)> {
    use tasty_account_hub::{StoreError, TokenError};
    let refresh = |kind| {
        let SessionError::Api(ApiError::Transient(transient)) = transient(kind) else {
            panic!("a transient failure");
        };
        error(SessionError::Refresh {
            error: TokenError::Transient(transient),
            within: None,
        })
    };
    vec![
        (error(transient(BUSY)), Reason::Busy),
        (refresh(BUSY), Reason::Busy),
        (error(transient(CLOSED)), Reason::Unreachable),
        (refresh(CLOSED), Reason::Unreachable),
        (refresh(LOST), Reason::Server),
        (
            error(SessionError::Store(StoreError("x".to_owned()))),
            Reason::Server,
        ),
        (error(refused(403, ProblemCode::Forbidden)), Reason::Server),
        (
            error(refused(409, ProblemCode::RequestIdReused)),
            Reason::Server,
        ),
    ]
}

fn unsure(reason: Reason, login_ended: bool) -> SaveEnd {
    SaveEnd::Unsure {
        reason,
        login_ended,
    }
}

fn certain(reason: Reason, login_ended: bool) -> SaveEnd {
    SaveEnd::Refused {
        reason,
        login_ended,
    }
}

#[test]
fn a_save_is_sorted_by_the_first_row_that_fits() {
    use UnconfirmedKind::{AccountConflict, NoResponse, NotRead, SlotConflict};
    let saved = |generation, observed| {
        Ok(SaveOutcome::Saved {
            generation,
            observed,
        })
    };
    let slot = |epoch, generation, full| {
        Ok(SaveOutcome::SlotChanged {
            current: content(epoch, generation, full),
        })
    };
    let keys = |current| Ok(SaveOutcome::KeyStateChanged { current });
    let mut older_epoch = overview(4, 9, true);
    older_epoch.account_revision = 99;
    let mut other_older = overview(5, 7, true);
    other_older.slots[1].generation = 2;
    let newer = |text| {
        let mut overview = overview(6, 9, true);
        overview.key_state = Some(text);
        overview
    };
    for (row, result, expected) in [
        (1, slot(5, 6, true), Err(SaveEnd::Blocked)),
        (1, slot(4, 9, true), Err(SaveEnd::Blocked)),
        (1, slot(6, 6, true), Err(SaveEnd::Blocked)),
        (
            1,
            saved(8, Some(content(4, 8, true))),
            Err(SaveEnd::Blocked),
        ),
        (1, keys(older_epoch), Err(SaveEnd::Blocked)),
        (1, keys(overview(6, 6, true)), Err(SaveEnd::Blocked)),
        (1, keys(overview(0, 0, false)), Err(SaveEnd::Blocked)),
        (
            1,
            keys(newer(json!({ "v": 9, "key_epoch": 6 }))),
            Err(SaveEnd::Blocked),
        ),
        (2, saved(8, None), Ok(8)),
        (2, saved(8, Some(content(5, 8, true))), Ok(8)),
        (3, slot(6, 9, true), Err(KEYS_CHANGED)),
        (3, slot(6, 8, false), Err(KEYS_CHANGED)),
        (4, slot(5, 7, true), Err(unsure(Reason::Server, false))),
        (4, slot(5, 7, false), Err(unsure(Reason::Server, false))),
        (5, slot(5, 8, false), Err(SaveEnd::Emptied)),
        (6, slot(5, 8, true), Err(SaveEnd::Conflict)),
        (7, keys(overview(6, 8, true)), Err(KEYS_CHANGED)),
        (
            8,
            keys(overview(5, 7, true)),
            Err(unsure(Reason::Server, false)),
        ),
        (
            8,
            keys(overview(5, 9, false)),
            Err(unsure(Reason::Server, false)),
        ),
        // 다른 칸이 옛것이어도 이 칸의 결과는 그대로다.
        (8, keys(other_older), Err(unsure(Reason::Server, false))),
        (
            9,
            unconfirmed(AccountConflict, transient(BUSY)),
            Err(certain(Reason::Busy, false)),
        ),
        (
            9,
            unconfirmed(AccountConflict, SessionError::LoginRequired),
            Err(certain(Reason::Server, true)),
        ),
        (
            9,
            unconfirmed(SlotConflict, transient(BUSY)),
            Err(certain(Reason::Busy, false)),
        ),
        (
            10,
            unconfirmed(NoResponse, transient(CLOSED)),
            Err(unsure(Reason::Unreachable, false)),
        ),
        (
            10,
            unconfirmed(NoResponse, SessionError::LoginRequired),
            Err(unsure(Reason::Server, true)),
        ),
        (
            10,
            unconfirmed(NotRead, transient(LOST)),
            Err(unsure(Reason::Server, false)),
        ),
        (
            0,
            error(SessionError::LoginRequired),
            Err(SaveEnd::LoginEnded),
        ),
    ] {
        assert_eq!(
            sort_save(&result, SENT, Some(&record())),
            expected,
            "row {row}: {result:?}"
        );
    }
    for (result, reason) in nothing_changed() {
        let sorted = sort_save(&result, SENT, Some(&record()));
        assert_eq!(sorted, Err(SaveEnd::NotSaved(reason)), "{result:?}");
    }
}

#[test]
fn a_first_save_is_sorted_by_the_first_row_that_fits() {
    use UnconfirmedKind::{AccountConflict, NoResponse, NotRead};
    let superseded = |epoch, maybe_applied| {
        Ok(KeyStateOutcome::Superseded {
            current: overview(epoch, epoch, false),
            maybe_applied,
        })
    };
    let committed = Ok(KeyStateOutcome::Committed {
        commit: KeyStateCommit {
            account_revision: 1,
            key_epoch: 1,
            generations: [1; 3],
        },
        observed: None,
    });
    // (다시 만들었음, 응답을 잃음, 확인할 수 있음)
    let so_far = |(rebuilt, lost, may_confirm)| FirstSave {
        rebuilt,
        lost,
        may_confirm,
        reason: Some(Reason::Busy),
    };
    let end = FirstStep::End;
    let changed = || end(KEYS_CHANGED);
    let lost = || unconfirmed(NoResponse, transient(BUSY));
    let conflict = || unconfirmed(AccountConflict, transient(BUSY));
    for (row, result, state, accepts, expected) in [
        (1, committed, (true, true, true), false, FirstStep::Saved),
        (
            2,
            superseded(1, false),
            (false, false, true),
            true,
            changed(),
        ),
        (2, superseded(1, true), (false, true, true), true, changed()),
        (
            3,
            superseded(0, false),
            (false, false, true),
            true,
            FirstStep::Rebuild,
        ),
        (
            4,
            superseded(0, false),
            (true, false, true),
            true,
            changed(),
        ),
        (
            4,
            superseded(0, false),
            (true, false, true),
            false,
            changed(),
        ),
        (
            5,
            superseded(0, false),
            (false, false, true),
            false,
            end(SaveEnd::NotSaved(Reason::Server)),
        ),
        (
            6,
            superseded(0, true),
            (false, true, true),
            true,
            end(unsure(Reason::Busy, false)),
        ),
        (
            6,
            superseded(0, true),
            (true, true, true),
            true,
            end(unsure(Reason::Busy, false)),
        ),
        (7, conflict(), (true, false, true), false, changed()),
        (
            8,
            conflict(),
            (false, false, true),
            false,
            end(certain(Reason::Busy, false)),
        ),
        (9, lost(), (false, true, true), false, FirstStep::Confirm),
        (9, lost(), (true, true, true), false, FirstStep::Confirm),
        (
            10,
            lost(),
            (false, true, false),
            false,
            end(unsure(Reason::Busy, false)),
        ),
        (
            10,
            unconfirmed(NotRead, SessionError::LoginRequired),
            (false, true, false),
            false,
            end(unsure(Reason::Server, true)),
        ),
        (
            0,
            error(SessionError::LoginRequired),
            (false, false, true),
            false,
            end(SaveEnd::LoginEnded),
        ),
    ] {
        let sorted = sort_first(&result, so_far(state), accepts);
        assert_eq!(sorted, expected, "row {row}: {result:?}");
    }
    for (result, reason) in nothing_changed() {
        let sorted = sort_first(&result, so_far((false, false, true)), false);
        assert_eq!(sorted, end(SaveEnd::NotSaved(reason)), "{result:?}");
    }
}

/// 응답을 잃은 전송이 하나라도 있으면 끝까지 기억한다.
#[test]
fn a_lost_answer_is_not_forgotten() {
    use UnconfirmedKind::{AccountConflict, NoResponse, SlotConflict};
    let superseded = |maybe_applied| {
        Ok(KeyStateOutcome::Superseded {
            current: overview(0, 0, false),
            maybe_applied,
        })
    };
    let mut so_far = FirstSave::default();
    for (result, lost) in [
        (superseded(false), false),
        (unconfirmed(AccountConflict, transient(LOST)), false),
        (error(transient(BUSY)), false),
        (unconfirmed(NoResponse, transient(BUSY)), true),
        (superseded(false), true),
    ] {
        so_far.note(&result);
        assert_eq!(so_far.lost, lost, "{result:?}");
    }
    assert_eq!(so_far.reason, Some(Reason::Busy));
    for (result, expected) in [
        (superseded(true), true),
        (unconfirmed(SlotConflict, transient(LOST)), true),
        (error(SessionError::LoginRequired), false),
    ] {
        assert_eq!(may_have_applied(&result), expected, "{result:?}");
    }
}

fn failed(reason: Reason, unsure: bool, login_ended: bool) -> ClearStep {
    ClearStep::End(ClearEnd::Failed {
        reason,
        unsure,
        login_ended,
    })
}

#[test]
fn a_clear_is_sorted_by_the_first_row_that_fits() {
    use UnconfirmedKind::{AccountConflict, NoResponse, SlotConflict};
    let cleared = |observed| {
        Ok(ClearOutcome::Cleared {
            generation: 8,
            observed,
        })
    };
    let changed = |current, maybe_applied| {
        Ok(ClearOutcome::Changed {
            current,
            maybe_applied,
        })
    };
    let end = ClearStep::End;
    let mut other_moved = overview(5, 7, true);
    other_moved.account_revision = 99;
    other_moved.slots[1].generation = 9;
    let mut other_older = overview(5, 8, true);
    other_older.slots[1].generation = 1;
    for (row, result, may_read, expected) in [
        (
            1,
            changed(overview(5, 6, true), false),
            true,
            end(ClearEnd::Blocked),
        ),
        (
            1,
            changed(overview(4, 8, false), true),
            true,
            end(ClearEnd::Blocked),
        ),
        (
            1,
            changed(overview(0, 0, false), false),
            true,
            end(ClearEnd::Blocked),
        ),
        (
            1,
            cleared(Some(overview(4, 8, false))),
            true,
            end(ClearEnd::Blocked),
        ),
        (2, cleared(None), true, ClearStep::Cleared(8)),
        (
            2,
            cleared(Some(overview(5, 8, false))),
            true,
            ClearStep::Cleared(8),
        ),
        (
            3,
            changed(overview(5, 8, false), false),
            true,
            failed(Reason::Server, true, false),
        ),
        (
            3,
            changed(overview(6, 8, false), true),
            true,
            failed(Reason::Server, true, false),
        ),
        (
            4,
            changed(overview(5, 7, true), false),
            true,
            failed(Reason::Server, false, false),
        ),
        (
            4,
            changed(overview(5, 7, true), true),
            true,
            failed(Reason::Server, true, false),
        ),
        (
            4,
            changed(other_moved.clone(), true),
            true,
            failed(Reason::Server, true, false),
        ),
        (
            5,
            changed(overview(5, 8, true), false),
            true,
            end(ClearEnd::Conflict),
        ),
        (
            5,
            changed(overview(6, 9, true), false),
            true,
            end(ClearEnd::Conflict),
        ),
        (
            5,
            changed(other_older, false),
            true,
            end(ClearEnd::Conflict),
        ),
        (
            6,
            changed(overview(5, 9, false), true),
            true,
            end(ClearEnd::ConflictUnsure),
        ),
        (
            6,
            changed(overview(5, 8, true), true),
            true,
            end(ClearEnd::ConflictUnsure),
        ),
        (
            7,
            unconfirmed(NoResponse, transient(LOST)),
            true,
            ClearStep::Read,
        ),
        (
            7,
            unconfirmed(SlotConflict, transient(LOST)),
            true,
            ClearStep::Read,
        ),
        (
            7,
            unconfirmed(AccountConflict, transient(LOST)),
            true,
            ClearStep::Read,
        ),
        (
            8,
            unconfirmed(NoResponse, transient(BUSY)),
            false,
            failed(Reason::Busy, true, false),
        ),
        (
            8,
            unconfirmed(NoResponse, SessionError::LoginRequired),
            false,
            failed(Reason::Server, true, true),
        ),
        (
            0,
            error(SessionError::LoginRequired),
            false,
            end(ClearEnd::LoginEnded),
        ),
    ] {
        let sorted = sort_clear(&result, SENT, Some(&record()), may_read);
        assert_eq!(sorted, expected, "row {row}: {result:?}");
    }
    for (result, reason) in nothing_changed() {
        let sorted = sort_clear(&result, SENT, Some(&record()), true);
        assert_eq!(sorted, failed(reason, false, false), "{result:?}");
    }

    // 비웠는지 몰라 읽은 목록.
    let unconfirmed = |kind| Failed::Unconfirmed {
        kind,
        reason: Reason::Busy,
        login_ended: false,
    };
    for (row, kind, current, expected) in [
        (
            1,
            AccountConflict,
            overview(5, 6, true),
            end(ClearEnd::Blocked),
        ),
        (1, NoResponse, overview(4, 8, false), end(ClearEnd::Blocked)),
        (
            2,
            AccountConflict,
            overview(5, 8, false),
            failed(Reason::Server, true, false),
        ),
        (
            2,
            AccountConflict,
            overview(5, 7, true),
            failed(Reason::Server, true, false),
        ),
        (3, NoResponse, overview(5, 8, false), ClearStep::Cleared(8)),
        (
            3,
            SlotConflict,
            overview(5, 8, false),
            ClearStep::Cleared(8),
        ),
        (
            4,
            NoResponse,
            other_moved,
            failed(Reason::Busy, true, false),
        ),
        (
            4,
            SlotConflict,
            overview(5, 7, true),
            failed(Reason::Busy, false, false),
        ),
        (
            5,
            SlotConflict,
            overview(5, 8, true),
            end(ClearEnd::Conflict),
        ),
        (
            5,
            NoResponse,
            overview(5, 8, true),
            end(ClearEnd::ConflictUnsure),
        ),
        (
            5,
            NoResponse,
            overview(6, 7, true),
            end(ClearEnd::ConflictUnsure),
        ),
    ] {
        let sorted = sort_read_clear(&current, &unconfirmed(kind), SENT, Some(&record()));
        assert_eq!(sorted, expected, "row {row}: {kind:?}");
    }
}
