//! 대기열을 거치지 않고 뜬 세션의 장부 항목.
//!
//! 항목은 surface 가 생길 때 넣고 없어질 때 뺀다. 키는 (surface id, 생성 세대)라서 종료 알림이
//! 겹치거나 세대가 바뀐 뒤 늦게 온 종료는 아무것도 지우지 않는다. runner 가 띄운 세션도 같은
//! 항목으로 서고, spawn 응답의 (surface, 세대)가 맞을 때만 그 task 의 것으로 표시한다.

use super::{Amount, Context, Entry, EntryOrigin, EntryState, Ledger, SessionOwner, settle};

fn is_session(e: &Entry, surface: u32) -> bool {
    matches!(&e.origin, EntryOrigin::Direct { surface_id, .. } if *surface_id == surface)
}

fn is_generation(e: &Entry, surface: u32, generation: &str) -> bool {
    matches!(&e.origin, EntryOrigin::Direct { surface_id, generation: g, .. }
        if *surface_id == surface && g == generation)
}

/// surface 가 생겼거나 그 PTY 가 바뀌었다. 그 surface 의 옛 세대 항목을 지우고 새 세대 항목을
/// 넣는다. 승인 판정 없이 바로 잡힌다. 같은 세대의 항목이 이미 있으면 그대로 둔다.
pub fn open(
    ledger: &mut Ledger,
    surface: u32,
    generation: &str,
    kind: Option<&str>,
    amount: Amount,
    now_ms: u64,
) -> bool {
    if ledger
        .entries
        .iter()
        .any(|e| is_generation(e, surface, generation))
    {
        return false;
    }
    ledger.remove_where(|e| is_session(e, surface));
    let id = ledger.next_id("d");
    ledger.entries.push(Entry {
        id,
        amount,
        state: EntryState::Granted,
        first_waiting_at: now_ms,
        granted_at: Some(now_ms),
        origin: EntryOrigin::Direct {
            surface_id: surface,
            generation: generation.to_string(),
            session_kind: kind.map(str::to_string),
            owner: None,
        },
    });
    true
}

/// surface 가 없어졌다. `generation` 이 있으면 그 세대의 항목만 지운다(늦은 종료 알림이 새 세대
/// 항목을 지우지 않는다). 없으면 그 surface 의 항목을 지운다(surface 자체가 닫혔다). 지웠으면
/// 풀린 몫으로 기다리던 요청을 판정한다.
pub fn close(
    ledger: &mut Ledger,
    surface: u32,
    generation: Option<&str>,
    ctx: &Context<'_>,
) -> bool {
    let gone = ledger.remove_where(|e| match generation {
        Some(g) => is_generation(e, surface, g),
        None => is_session(e, surface),
    });
    if !gone.is_empty() {
        settle(ledger, ctx, None);
    }
    !gone.is_empty()
}

/// runner task 의 spawn 이 (surface, 세대)로 답했다. 그 항목이 있으면 task 의 것으로 표시한다.
/// 항목이 있든 없든(이미 닫힘, 세대가 바뀜, 재시작) 그 task 의 예약에서 세션 대기분을 반환한다.
/// 표시했으면 참이다.
pub fn attribute(
    ledger: &mut Ledger,
    surface: u32,
    generation: Option<&str>,
    workspace_id: u32,
    task_id: &str,
    ctx: &Context<'_>,
) -> bool {
    let marked = generation.is_some_and(|g| {
        ledger
            .entries
            .iter_mut()
            .find(|e| is_generation(e, surface, g))
            .map(|e| {
                if let EntryOrigin::Direct { owner, .. } = &mut e.origin {
                    *owner = Some(SessionOwner {
                        workspace_id,
                        task_id: task_id.to_string(),
                    });
                }
            })
            .is_some()
    });
    release_session_share(ledger, workspace_id, task_id, ctx);
    marked
}

/// runner task 의 예약에서 세션 대기분을 반환한다. spawn 이 세션 없이 끝났을 때도 쓴다.
pub fn release_session_share(
    ledger: &mut Ledger,
    workspace_id: u32,
    task_id: &str,
    ctx: &Context<'_>,
) -> bool {
    let Some(idx) = ledger.runner_index(workspace_id, task_id) else {
        return false;
    };
    let entry = &mut ledger.entries[idx];
    let EntryOrigin::Runner { session_share, .. } = &mut entry.origin else {
        return false;
    };
    let share = std::mem::take(session_share);
    if share.is_zero() {
        return false;
    }
    entry.amount = Amount {
        cpu_millis: entry.amount.cpu_millis.saturating_sub(share.cpu_millis),
        memory_mib: entry.amount.memory_mib.saturating_sub(share.memory_mib),
    };
    settle(ledger, ctx, None);
    true
}

/// 재시작 뒤 장부를 실제 surface 에 맞춘다. 장부의 세대는 옛 프로세스의 것이라 비교할 수 없으므로,
/// 남아 있는 surface 의 항목은 `live` 가 준 새 세대로 다시 쓰고 남아 있지 않은 surface 의 항목은
/// 지운다. 바꾼 항목 수를 돌려준다.
pub fn reconcile(ledger: &mut Ledger, live: &dyn Fn(u32) -> Option<String>) -> usize {
    let mut changed = 0;
    for e in &mut ledger.entries {
        if let EntryOrigin::Direct {
            surface_id,
            generation,
            ..
        } = &mut e.origin
            && let Some(now) = live(*surface_id)
            && *generation != now
        {
            *generation = now;
            changed += 1;
        }
    }
    changed
        + ledger
            .remove_where(|e| {
                matches!(&e.origin, EntryOrigin::Direct { surface_id, .. } if live(*surface_id).is_none())
            })
            .len()
}
