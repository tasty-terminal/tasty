//! 보낸 뒤의 표를 값으로 본다. 정상 서버가 만들 수 없는 답도 여기서 본다.

use serde_json::json;
use tasty_account_envelope::{Generation, Mode};
use tasty_account_hub::{
    ApiError, ApiProblem, KeyStateCommit, LoginProvider, ProblemCode, SessionError,
    SettingsOverview, SlotSummary, Transient, TransientKind, UnconfirmedKind,
};

use super::*;

const SENDING: Asked = Asked::Sending { may_confirm: true };
const HELD: Asked = Asked::Sending { may_confirm: false };
/// 보내기 전의 리비전.
const BEFORE: u64 = 20;

fn note() -> KeyNote {
    KeyNote {
        state: KeyStateHash([1; 32]),
        key_epoch: 5,
        revision: BEFORE,
    }
}

fn record() -> DeviceRecord {
    DeviceRecord {
        mode: Mode::Plain,
        key_epoch: KeyEpoch::new(5).expect("an epoch"),
        generations: [Some(Generation::new(7).expect("a generation")); 3],
    }
}

fn overview(revision: u64, key_epoch: u64, generation: u64) -> SettingsOverview {
    SettingsOverview {
        account_id: Uuid::from_bytes([1; 16]),
        account: AccountProfile {
            display_name: None,
            login_provider: LoginProvider::Other,
        },
        account_revision: revision,
        key_state: Some(json!({ "v": 1, "mode": "plain", "key_epoch": key_epoch })),
        slots: SlotId::ALL.map(|slot| SlotSummary {
            slot,
            generation,
            empty: true,
            saved_at: None,
            size: 0,
        }),
    }
}

fn superseded(
    current: SettingsOverview,
    maybe_applied: bool,
) -> Result<KeyStateOutcome, RequestError> {
    Ok(KeyStateOutcome::Superseded {
        current,
        maybe_applied,
    })
}

fn transient(kind: TransientKind) -> SessionError {
    SessionError::Api(ApiError::Transient(Transient {
        kind,
        status: None,
        retry_after: None,
        earlier_outcome_unknown: false,
    }))
}

fn error(error: SessionError) -> Result<KeyStateOutcome, RequestError> {
    Err(RequestError::from(&error))
}

fn unconfirmed(
    kind: UnconfirmedKind,
    cause: SessionError,
) -> Result<KeyStateOutcome, RequestError> {
    let cause = Box::new(cause);
    error(SessionError::Unconfirmed { kind, cause })
}

fn unsure(reason: Reason, login_ended: bool) -> ChangeStep {
    ChangeStep::Unconfirmed {
        reason,
        login_ended,
    }
}

fn refused_step(reason: Reason, login_ended: bool) -> ChangeStep {
    ChangeStep::Refused {
        reason,
        login_ended,
    }
}

#[test]
fn a_change_is_sorted_by_the_first_row_that_fits() {
    use UnconfirmedKind::{AccountConflict, NoResponse, NotRead};
    let refused = || {
        SessionError::Api(ApiError::Refused(ApiProblem {
            status: 403,
            code: Some(ProblemCode::Forbidden),
            title: None,
            detail: None,
        }))
    };
    let committed = || {
        // 칸이 옛것이어도 확정이 먼저다.
        Ok(KeyStateOutcome::Committed {
            commit: KeyStateCommit {
                account_revision: 21,
                key_epoch: 6,
                generations: [8; 3],
            },
            observed: Some(overview(21, 6, 3)),
        })
    };
    let busy = || transient(TransientKind::RateLimited);
    let closed = || transient(TransientKind::NotConnected);
    let lost = || transient(TransientKind::ResponseLost);
    let conflict = |unsure| ChangeStep::Conflict { unsure };
    for (row, result, asked, was_lost, expected) in [
        ("1", committed(), SENDING, false, ChangeStep::Committed),
        (
            "1",
            committed(),
            Asked::Confirming,
            true,
            ChangeStep::Committed,
        ),
        // 막힌 것이 리비전이 같은 것보다 먼저다.
        (
            "2",
            superseded(overview(BEFORE, 4, 7), true),
            SENDING,
            true,
            ChangeStep::Blocked,
        ),
        (
            "2",
            superseded(overview(21, 6, 6), false),
            SENDING,
            false,
            ChangeStep::Blocked,
        ),
        (
            "3",
            superseded(overview(BEFORE, 5, 7), false),
            SENDING,
            false,
            ChangeStep::Unchanged,
        ),
        (
            "3",
            superseded(overview(BEFORE, 5, 7), true),
            Asked::Confirming,
            true,
            ChangeStep::Unchanged,
        ),
        (
            "4",
            superseded(overview(21, 6, 8), false),
            SENDING,
            false,
            conflict(false),
        ),
        // 키 세대가 그대로면 되지 않은 것이다. 응답을 잃었어도 리비전이 달라져 더는 될 수 없다.
        (
            "4",
            superseded(overview(21, 5, 8), true),
            SENDING,
            true,
            conflict(false),
        ),
        // 확인하는 호출은 앞선 쓰기를 모르므로 늘 적용됐을 수 있다고 한다. 처음 보낸 때의 것을 쓴다.
        (
            "4",
            superseded(overview(21, 6, 8), true),
            Asked::Confirming,
            false,
            conflict(false),
        ),
        (
            "5",
            superseded(overview(21, 6, 8), true),
            SENDING,
            true,
            conflict(true),
        ),
        (
            "5",
            superseded(overview(21, 6, 8), true),
            Asked::Confirming,
            true,
            conflict(true),
        ),
        (
            "6",
            unconfirmed(NoResponse, lost()),
            SENDING,
            true,
            ChangeStep::Confirm,
        ),
        (
            "6",
            unconfirmed(AccountConflict, closed()),
            SENDING,
            false,
            ChangeStep::Confirm,
        ),
        (
            "7",
            unconfirmed(NoResponse, busy()),
            HELD,
            true,
            unsure(Reason::Busy, false),
        ),
        (
            "7",
            unconfirmed(NoResponse, SessionError::LoginRequired),
            HELD,
            true,
            unsure(Reason::Server, true),
        ),
        (
            "7",
            unconfirmed(NotRead, closed()),
            Asked::Confirming,
            true,
            unsure(Reason::Unreachable, false),
        ),
        // 응답을 잃은 적 없이 거절됐으면 읽지 못했어도 되지 않은 것이다.
        (
            "8",
            unconfirmed(AccountConflict, closed()),
            HELD,
            false,
            refused_step(Reason::Unreachable, false),
        ),
        (
            "8",
            error(SessionError::LoginRequired),
            Asked::Confirming,
            false,
            refused_step(Reason::Server, true),
        ),
        // 확인하지 못한 것은 어떤 실패든 바뀌지 않았다는 뜻이 아니다.
        (
            "7",
            error(SessionError::LoginRequired),
            Asked::Confirming,
            true,
            unsure(Reason::Server, true),
        ),
        (
            "7",
            error(refused()),
            Asked::Confirming,
            true,
            unsure(Reason::Server, false),
        ),
        (
            "7",
            error(busy()),
            Asked::Confirming,
            true,
            unsure(Reason::Busy, false),
        ),
        (
            "앞",
            error(SessionError::LoginRequired),
            SENDING,
            false,
            ChangeStep::LoginEnded,
        ),
        (
            "앞",
            error(busy()),
            SENDING,
            false,
            ChangeStep::Failed(Reason::Busy),
        ),
        (
            "앞",
            error(closed()),
            HELD,
            false,
            ChangeStep::Failed(Reason::Unreachable),
        ),
        (
            "앞",
            error(refused()),
            SENDING,
            false,
            ChangeStep::Failed(Reason::Server),
        ),
    ] {
        let step = sort_change(&result, asked, &note(), was_lost, Some(&record()));
        assert_eq!(step, expected, "{row}: {result:?}");
    }
}

/// 메모리가 모자라면 암호를 시험하지 못한 것이다.
#[test]
fn too_little_memory_is_not_a_wrong_password() {
    assert!(matches!(
        not_opened(Error::KdfFailed),
        ChangeEnd::Failed {
            reason: Reason::Memory,
            cleared: false
        }
    ));
    assert!(matches!(
        not_opened(Error::AuthenticationFailed),
        ChangeEnd::Wrong
    ));
    for cleared in [false, true] {
        assert!(matches!(
            failed(&Error::KdfFailed, cleared),
            ChangeEnd::Failed { reason: Reason::Memory, cleared: now } if now == cleared
        ));
    }
}

#[test]
fn a_new_password_is_long_enough_and_typed_twice() {
    let check = |first, second| NewPassword::check(first, second).map(drop);
    assert_eq!(check("1234567890", "1234567890"), Ok(()));
    assert_eq!(
        check("123456789", "123456789"),
        Err(NewPasswordProblem::TooShort)
    );
    // 바이트가 아니라 글자로 센다.
    assert_eq!(
        check("가나다라마바사", "가나다라마바사"),
        Err(NewPasswordProblem::TooShort)
    );
    assert_eq!(
        check("1234567890", "1234567891"),
        Err(NewPasswordProblem::Differ)
    );
}
