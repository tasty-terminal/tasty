//! 확인받은 손상된 칸을 비우고 하려던 변경을 잇는다.

use tasty_account_hub::SlotId;

use super::{ChangeEnd, Cleanup, Cleared, OwnClears, Tried, UnknownClear, change};
use crate::request::Reason;
use crate::shown::Scope;
use crate::slots::{ClearEnd, clear};
use crate::snapshot::{ReadError, Snapshot, load};
use crate::work::{Late, Work};

/// 확인받은 칸을 하나씩 비운다. 결과가 무엇이든 상태를 처음부터 다시 읽고, 읽은 것으로 칸을 다시 살펴본다. 비웠는지 모르는 채
/// 남은 칸은 `unknown`에, 비웠거나 비웠을 수 있는 칸은 `own`에 둔다.
pub(super) fn clean(
    work: &mut Work<'_>,
    cleanup: Cleanup,
    unknown: &mut Option<UnknownClear>,
    own: &mut OwnClears,
) -> Result<ChangeEnd, Late> {
    let Cleanup {
        mut snapshot,
        task,
        earlier,
        access,
        mut slots,
        mut cleared,
        failure: _,
    } = cleanup;
    // 물은 뒤에 다른 변경을 보았으면 그 상태로는 보낼 수 없다. 새로 읽어, 물은 세대 그대로인 칸만 비운다.
    let mut read = None;
    if let Some(first) = slots.first()
        && work.is_outdated(snapshot.basis(), Scope::Slot(*first))
    {
        let now = load(work, &earlier)?;
        match &now {
            Ok(now) if !now.standing().blocks_any() && now.key_value() == snapshot.key_value() => {
                for slot in slots
                    .iter()
                    .filter(|slot| was_cleared(&snapshot, now, **slot))
                {
                    cleared = true;
                    own.sent(&snapshot, *slot);
                    own.note_done();
                }
                slots.retain(|slot| {
                    now.content(*slot).generation == snapshot.content(*slot).generation
                });
                snapshot = now.clone();
            }
            _ => read = Some(now),
        }
    }
    let to_clear: &[SlotId] = if read.is_some() { &[] } else { &slots };
    let mut stopped = None;
    let mut done = 0;
    for slot in to_clear {
        match clear(work, &snapshot, *slot)? {
            ClearEnd::Cleared { .. } => {
                cleared = true;
                done += 1;
                own.sent(&snapshot, *slot);
                own.note_done();
            }
            ClearEnd::LoginEnded => return Ok(ChangeEnd::LoginEnded { cleared }),
            end => {
                stopped = Some((*slot, end));
                break;
            }
        }
    }
    let refused = matches!(stopped, Some((_, ClearEnd::Refused { .. })));
    let failed = match &stopped {
        Some((slot, ClearEnd::Failed { reason, .. })) => Some((*slot, *reason)),
        _ => None,
    };
    *unknown = match stopped {
        Some((
            slot,
            ClearEnd::Failed { unsure: true, .. } | ClearEnd::ConflictUnsure | ClearEnd::Blocked,
        )) => Some(UnknownClear {
            slot,
            sent: snapshot.mark(),
        }),
        _ => None,
    };
    if let Some(unknown) = unknown {
        own.sent(&snapshot, unknown.slot);
    }
    let reason = failed.map(|(_, reason)| reason);
    if read.is_none() && work.may_follow() {
        read = Some(load(work, &earlier)?);
    }
    let read = match read {
        Some(read) => read.map_err(|error| {
            // 까닭은 Hub가 기다리라고 했을 때만 바쁘다고 한다.
            let failed = if refused {
                work.unread(error.reason())
            } else {
                error.reason()
            };
            work.hold();
            match error {
                ReadError::KeyStore(error) => (failed, Some(error)),
                _ => (failed, None),
            }
        }),
        None => Err((work.unread(Reason::Server), None)),
    };
    let fresh = match read {
        Ok(fresh) => fresh,
        Err((reason, _)) if refused => {
            return Ok(ChangeEnd::Refused {
                reason,
                login_ended: work.login_ended(),
                cleared,
                tried: Tried::default(),
            });
        }
        Err((_, Some(error))) => return Ok(ChangeEnd::KeyStore { error, cleared }),
        Err((not_read, None)) => {
            let reason = reason.unwrap_or(not_read);
            let slots = slots.split_off(done);
            if slots.is_empty() {
                return Ok(if work.login_ended() {
                    ChangeEnd::LoginEnded { cleared }
                } else {
                    ChangeEnd::Failed { reason, cleared }
                });
            }
            return Ok(ChangeEnd::ClearFailed {
                left: Cleanup {
                    snapshot,
                    task,
                    earlier,
                    access,
                    slots,
                    cleared,
                    failure: Some(reason),
                },
                reason,
                login_ended: work.login_ended(),
                cleared,
            });
        }
    };
    // 작업을 시작할 때의 상태는 이제 앞의 것이다.
    work.note_changed();
    // 비웠는지 모르던 칸도 다시 읽은 것으로 안다.
    cleared |= slots
        .iter()
        .any(|slot| was_cleared(&snapshot, &fresh, *slot));
    if unknown
        .take_if(|unknown| was_cleared(&snapshot, &fresh, unknown.slot))
        .is_some()
    {
        own.note_done();
    }
    if fresh.standing().blocks_any() {
        return Ok(ChangeEnd::Blocked {
            sent: false,
            cleared,
            pending: None,
        });
    }
    if fresh.key_value() != snapshot.key_value() {
        return Ok(ChangeEnd::Conflict {
            cleared,
            unsure: false,
            tried: Tried::on(&snapshot),
        });
    }
    let clearing = Cleared {
        any: cleared,
        failed,
    };
    change(work, fresh, task, earlier, access, clearing)
}

pub(super) fn was_cleared(before: &Snapshot, now: &Snapshot, slot: SlotId) -> bool {
    let content = now.content(slot);
    content.payload.is_none()
        && content.generation.checked_sub(1) == Some(before.content(slot).generation)
}
