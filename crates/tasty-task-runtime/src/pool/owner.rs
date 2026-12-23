//! 배정을 확정하는 흐름과 주인을 바꾸는 흐름. 둘 다 배정 표 파일을 쓰는 차례(`Inner::persist`)를 쥔 채
//! 한 군데에서 한다.
//!
//! - 확정([`PoolManager::confirm`]): 줄 순서 확인 → 기한·취소 확인 → 파일에 쓰기 → 다시 기한·취소 확인 →
//!   메모리에 공개 → 그 같은 상태로 답 만들기. 쓰지 못했거나 그 사이 기한이 지났으면 그 주인과 시각을
//!   공개하지 않고 요소를 반납된 것처럼 정리한다(정리하는 동안 목록에는 주인 없는 정리 중으로 보인다).
//! - 주인 바꾸기([`PoolManager::transfer_if`]·[`PoolManager::hold`]): 파일에 먼저 쓰고, 쓴 뒤에 새 주인을
//!   드러낸다. 쓰지 못하면 새 주인을 드러내지 않는다.
//! - 되돌리기([`PoolManager::undo_hold`]): 확보를 물려 요소를 원래 터미널에게 돌려놓는다. 파일 쓰기에 기대지
//!   않는다. 메모리를 먼저 되돌리고 파일은 뒤따라 맞춘다. 터미널로 돌아간 배정은 그 터미널이 받았던 시각까지
//!   되살아나므로 같은 배정이다.
//!
//! 확보한 요소는 확보한 이름의 것으로 원래 터미널과 함께 파일에 적힌다. 그래서 호스트가 다시 떠도 남고, 확보한
//! 쪽이 [`PoolManager::holders`] 로 남은 이름을 찾아 정리한다. 확보된 뒤에는 원래 터미널이 끝나도 그대로다.
//!
//! 만료된 터미널 배정(surface 가 닫혔거나 사용 시간이 다했거나 프로세스가 끝났다)은 넘기지 않는다. 주인을
//! 바꾸는 그 차례에 두 번 본다: 쓰기 전에, 그리고 임시 파일을 다 쓴 뒤 이름을 바꾸기 직전에. 쓰는 동안
//! 만료됐으면 이름을 바꾸지 않으므로 파일은 그대로이고 넘기지 않는다. 이름을 바꾼 뒤에는 다시 판정하지 않는다.
//! 파일에 적힌 것이 사실이다. 그 뒤에 되돌리면, 되돌려 쓰기 전에 호스트가 멈췄을 때 파일에 남은 주인이 메모리가
//! 정한 것과 달라진다.

use super::persist::Wrote;
use super::*;

/// 주인 바꾸기의 결과.
#[derive(Debug, Clone, PartialEq)]
pub enum Moved {
    /// 바꿨다. 그 요소다.
    Done(PoolElement),
    /// 그 주인이 쥔 요소가 아니다.
    NotHeld,
    /// 배정 표 파일에 쓰지 못했다. 새 주인으로 바뀌지 않았다.
    NotSaved,
}

/// 요소 여럿을 한꺼번에 확보한 결과. 모두 바꾸거나 하나도 바꾸지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MovedAll {
    Done,
    /// 그 순번의 요소를 터미널이 쥐고 있지 않다(그 터미널의 배정이 끝난 경우 포함). 하나도 바꾸지 않았다.
    NotHeld(usize),
    /// 배정 표 파일에 쓰지 못했다. 하나도 바꾸지 않았다.
    NotSaved,
}

/// 끝난 task 의 요소를 정리하는 중이라는 표지. 버려지면 내려간다.
pub struct ClearingTask {
    pools: PoolManager,
    key: (u32, String),
}

impl Drop for ClearingTask {
    fn drop(&mut self) {
        let mut state = self.pools.state();
        if let Some(count) = state.clearing.get_mut(&self.key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.clearing.remove(&self.key);
            }
        }
    }
}

/// 터미널의 배정이 끝났는가. 터미널이 쥔 요소에만 뜻이 있다.
fn lapsed(a: &Assignment, now_ms: impl FnOnce() -> u64) -> bool {
    first_lapsed(&[Some(a)], now_ms).is_some()
}

/// 터미널의 배정이 끝났거나 배정이 없는 첫 자리. 주인을 바꾸는 동안 surface 가 닫힌 것도 끝난 것이다.
/// 프로세스 조회는 시간이 걸리므로 먼저 모두 하고, 사용 시간은 그 뒤에 읽은 한 시각으로 모두 본다. 그래서
/// 답은 조회가 다 끝난 시점의 것이고, 앞 자리를 본 뒤 뒤 자리를 보는 동안 앞 자리의 사용 시간이 다한 것을
/// 놓치지 않는다.
fn first_lapsed(list: &[Option<&Assignment>], now_ms: impl FnOnce() -> u64) -> Option<usize> {
    let terminal = |a: &Assignment| match &a.owner {
        Owner::Terminal(t) => Some(t.clone()),
        _ => None,
    };
    let gone = list.iter().position(|a| {
        a.is_none_or(|a| {
            a.orphaned || terminal(a).is_some_and(|t| !super::terminal::process_alive(&t))
        })
    });
    if gone.is_some() {
        return gone;
    }
    #[cfg(test)]
    BETWEEN_CHECKS.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook();
        }
    });
    let now = now_ms();
    list.iter().position(|a| {
        a.and_then(terminal)
            .is_some_and(|t| t.expires_at_ms.is_some_and(|at| at <= now))
    })
}

#[cfg(test)]
thread_local! {
    /// 프로세스 조회와 사용 시간 읽기 사이에 부르는 시험용 자리(부른 스레드에만 선다).
    pub(crate) static BETWEEN_CHECKS: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

/// 사용 시간을 `now_ms` 부터 센 주인. 요청한 사용 시간(`for_ms`)이 없으면 그대로다.
fn started(owner: &Owner, now_ms: u64) -> Owner {
    let mut owner = owner.clone();
    if let Owner::Terminal(t) = &mut owner
        && let Some(ms) = t.for_ms.take()
    {
        t.expires_at_ms = Some(now_ms.saturating_add(ms));
    }
    owner
}

impl PoolManager {
    /// 배정마다 다른 시각. 같은 요소를 같은 주인이 다시 받아도 앞의 배정과 구분된다.
    fn next_since(&self, state: &mut State) -> u64 {
        state.last_since = self.now_ms().max(state.last_since + 1);
        state.last_since
    }

    /// 준비를 마친 요소를 그 주인의 것으로 확정한다. 쓰는 차례를 쥔 한 구역에서 차례로 한다: 줄의 맨 앞인지
    /// 보고, 기한과 중단을 보고, 파일에 쓰고, 쓰는 동안 기한이 지났거나 중단됐는지 다시 보고, 메모리에
    /// 드러내고, 드러낸 그 값으로 답을 만든다. 줄의 자리도 드러내는 그 차례에 비운다. 사용 시간은 드러내는
    /// 때부터 센다. 확정하지 못하면 요소를 반납된 것처럼 정리하고(파일에 적힌 것도 지워진다) 받지 않은 것으로
    /// 답한다.
    pub(super) fn confirm(
        &self,
        pool: &str,
        element: PoolElement,
        ticket: Option<u64>,
        limits: Limits,
        stop: &ScriptStop,
    ) -> Result<Grant, AcquireError> {
        let turn = recover_mutex(self.inner.persist.lock());
        let refusal = |state: &State| {
            let front = state
                .pools
                .get(pool)
                .and_then(|p| p.waiters.front().copied());
            if stop.is_cancelled() || (ticket.is_some() && front != ticket) {
                Some(AcquireError::Cancelled)
            } else if limits.over() {
                Some(AcquireError::TimedOut)
            } else {
                None
            }
        };
        let mut state = self.state();
        let mut refused = refusal(&state);
        let mut wrote = false;
        let since = self.next_since(&mut state);
        let asked = state
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(&element.id))
            .filter(|a| a.phase == Phase::Preparing)
            .map(|a| a.owner.clone());
        let mut filed = None;
        if let (Some(owner), None) = (&asked, &refused) {
            // 파일에는 쓰기 직전부터 센 사용 시간을 적는다. 드러낼 때 다시 세고 파일을 맞춘다.
            let as_filed = started(owner, self.now_ms());
            let written = self.write_as(state, pool, &element.id, &as_filed, since);
            filed = Some(as_filed);
            wrote = written;
            state = self.state();
            refused = if written {
                refusal(&state)
            } else {
                Some(AcquireError::Store(format!(
                    "the assignment of element '{}' could not be saved; it was given back",
                    element.id
                )))
            };
        }
        if let (Some(owner), None) = (&asked, &refused)
            && let Some(at) = state.pools.get_mut(pool)
            && let Some(a) = at.assigned.get_mut(&element.id)
        {
            // 사용 시간은 드러내는 때부터 센다. 파일에는 첫 쓰기 직전부터 센 시각이 적혀 있으므로, 먼저 그
            // 시각으로 드러내고, 다시 센 시각을 파일에 쓴 뒤에 메모리와 답을 그 시각으로 바꾼다. 그래서 목록과
            // 답은 파일에 적힌 것보다 늦은 시각을 보이지 않는다. 더 늦은 시각을 보이면, 그 뒤 호스트가 다시 떴을
            // 때 파일의 시각에 요소가 풀려 보인 시간 안에 다른 요청에 나갈 수 있다. 쓰지 못하면 첫 쓰기의 시각
            // 그대로다.
            let counted = started(owner, self.now_ms());
            let timed = matches!(&counted, Owner::Terminal(t) if t.expires_at_ms.is_some());
            let shown = filed.filter(|_| timed).unwrap_or_else(|| counted.clone());
            a.owner = shown.clone();
            a.since_ms = since;
            a.phase = Phase::Held;
            if let Some(ticket) = ticket {
                at.waiters.retain(|t| *t != ticket);
            }
            let mut grant = Grant {
                element,
                owner: shown,
                since_ms: since,
            };
            if !timed {
                drop(state);
            } else {
                // 쓰는 동안 터미널을 살피는 스레드가 첫 쓰기의 시각으로 이 배정을 반납하지 않게 표시한다.
                a.recounting = true;
                let written = self.write_as(state, pool, &grant.element.id, &counted, since);
                let mut state = self.state();
                if let Some(a) = state
                    .pools
                    .get_mut(pool)
                    .and_then(|p| p.assigned.get_mut(&grant.element.id))
                    .filter(|a| a.since_ms == since && a.owner == grant.owner)
                {
                    a.recounting = false;
                    if written && a.phase == Phase::Held {
                        a.owner = counted.clone();
                        grant.owner = counted;
                    }
                }
            }
            drop(turn);
            self.inner.changed.notify_all();
            return Ok(grant);
        }
        let marked = asked.is_some() && Self::mark_settling(&mut state, pool, &element.id);
        // 파일에 쓴 뒤에 거절했으면 답하기 전에, 쓰는 차례를 쥔 채로 파일에서 지운다. 정리(삭제 판정)는 오래
        // 걸릴 수 있어 그 끝을 기다리지 않는다. 지우지 못하면 터미널을 살피는 스레드가 다시 쓴다.
        if wrote {
            self.sync(state);
        } else {
            drop(state);
        }
        drop(turn);
        if marked {
            self.settle(pool.to_string(), element.id);
        }
        Err(refused.unwrap_or(AcquireError::Cancelled))
    }

    /// 배정의 주인을 바꾼다. 지금 주인이 `from` 일 때만 바꾼다.
    pub fn try_transfer(&self, pool: &str, element_id: &str, from: &Owner, to: Owner) -> Moved {
        self.transfer_if(pool, element_id, |held| held == from, to)
    }

    /// 실행에 주기로 한 요소를 그 실행으로 옮긴다. 확보된 요소이거나 터미널이 쥔 요소다.
    pub fn take_given(&self, pool: &str, element_id: &str, to: Owner) -> Moved {
        let given = |held: &Owner| matches!(held, Owner::Terminal(_) | Owner::Held { .. });
        self.transfer_if(pool, element_id, given, to)
    }

    /// `holder` 의 이름으로 확보한 요소 (풀, 요소 id).
    fn held_as(state: &State, holder: &str) -> Vec<(String, String)> {
        let ours = |a: &Assignment| {
            a.phase.is_held() && matches!(&a.owner, Owner::Held { holder: h } if h == holder)
        };
        let pools = state.pools.iter();
        pools
            .flat_map(|(name, pool)| {
                let held = pool.assigned.iter().filter(|(_, a)| ours(a));
                held.map(move |(id, _)| (name.clone(), id.clone()))
            })
            .collect()
    }

    /// 확보한 채 남은 이름. 겹치지 않는다.
    pub fn holders(&self) -> Vec<String> {
        let state = self.state();
        let held = state.pools.values().flat_map(|p| p.assigned.values());
        let names: std::collections::BTreeSet<String> = held
            .filter(|a| a.phase.is_held())
            .filter_map(|a| match &a.owner {
                Owner::Held { holder } => Some(holder.clone()),
                _ => None,
            })
            .collect();
        names.into_iter().collect()
    }

    /// 확보를 물린다. `holder` 의 이름으로 남은 요소를 원래 터미널에 돌려준다. 그 터미널이 그 사이 사라졌으면
    /// (surface 가 닫혔거나 프로세스가 끝났거나 사용 시간이 다했다) 풀로 돌려준다. 배정 표 파일을 쓰지 못해도
    /// 되돌린다.
    pub fn undo_hold(&self, holder: &str) {
        let held = Self::held_as(&self.state(), holder);
        let from = Owner::Held {
            holder: holder.to_string(),
        };
        for (pool, id) in held {
            if !self.give_back_to_terminal(&pool, &id, &from)
                && self.release(&pool, &id, &from).is_err()
            {
                tracing::debug!("pool '{pool}': element '{id}' left '{holder}' meanwhile");
            }
        }
    }

    /// `holder` 의 이름으로 남은 요소를 풀에 돌려준다. 배정 표 파일에 적힌 뒤에만 성공이다. 적지 못한 것이
    /// 있으면 그것은 확보한 채로 남는다.
    pub fn end_hold(&self, holder: &str) -> Result<(), NotReleased> {
        let held = Self::held_as(&self.state(), holder);
        let from = Owner::Held {
            holder: holder.to_string(),
        };
        for (pool, id) in held {
            match self.release_saved(&pool, &id, &from) {
                // 그 사이 실행이 받아 갔다.
                Ok(()) | Err(NotReleased::NotHeld) => {}
                Err(NotReleased::NotSaved) => return Err(NotReleased::NotSaved),
            }
        }
        Ok(())
    }

    /// 그 요소를 쥔 터미널. 터미널이 쥔 것이 아니면 없다.
    pub fn terminal_owner_of(&self, pool: &str, element_id: &str) -> Option<Owner> {
        self.terminal_grant(pool, element_id)
            .map(|(owner, _)| owner)
    }

    /// 그 요소를 쥔 터미널과 그 배정의 시각. 배정마다 시각이 다르므로, 같은 터미널이 같은 요소를 다시
    /// 받은 것과 앞의 배정을 가를 수 있다.
    pub fn terminal_grant(&self, pool: &str, element_id: &str) -> Option<(Owner, u64)> {
        let state = self.state();
        state
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(element_id))
            .filter(|a| a.phase.is_held() && a.owner.is_terminal())
            .map(|a| (a.owner.clone(), a.since_ms))
    }

    /// [`Self::terminal_grant`] 와 같되, 반납하는 중이거나 surface 가 닫힌 배정은 없는 것으로 본다. 그런 배정은
    /// 곧 풀로 돌아가므로 받은 것으로 답하면 안 된다.
    pub fn lasting_grant(&self, pool: &str, element_id: &str) -> Option<(Owner, u64)> {
        let state = self.state();
        state
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(element_id))
            .filter(|a| a.phase.is_held() && a.owner.is_terminal())
            .filter(|a| a.returning.is_none() && !a.orphaned)
            .map(|a| (a.owner.clone(), a.since_ms))
    }

    /// 주인을 바꾸는 한 군데. 파일에 먼저 쓰고, 쓴 뒤에 새 주인을 드러낸다. 쓰는 동안 요소는 앞 주인의 것으로
    /// 보이고 반납과 다른 주인 바꾸기를 받지 않는다. 쓰지 못하면 새 주인을 드러내지 않는다.
    ///
    /// 터미널이 쥔 요소는 그 터미널의 배정이 살아 있을 때만 옮긴다(surface 가 열려 있고, 프로세스가 살아 있고,
    /// 사용 시간이 남았다). 만료된 배정은 주기 점검이 아직 반납하지 않았어도 쥔 것으로 보지 않는다. 쓰기 전에
    /// 보고, 임시 파일을 다 쓴 뒤 이름을 바꾸기 직전에 다시 본다. 그때 끝나 있으면 파일을 바꾸지 않고 넘기지
    /// 않는다. 이름을 바꿨으면 넘긴 것이다.
    fn transfer_if(
        &self,
        pool: &str,
        element_id: &str,
        allowed: impl Fn(&Owner) -> bool,
        to: Owner,
    ) -> Moved {
        let turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        let since = self.next_since(&mut state);
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
            .filter(|a| a.phase == Phase::Held && allowed(&a.owner))
        else {
            return Moved::NotHeld;
        };
        if lapsed(a, || self.now_ms()) {
            return Moved::NotHeld;
        }
        let element = a.element(element_id);
        a.phase = Phase::Moving;
        // 쓰는 동안 그 터미널의 surface 가 닫혔거나 사용 시간이 다했거나 프로세스가 끝났으면 파일을 바꾸지 않는다.
        let ended = || {
            let state = self.state();
            let at = state
                .pools
                .get(pool)
                .and_then(|p| p.assigned.get(element_id));
            first_lapsed(&[at], || self.now_ms()).is_some()
        };
        let wrote = self.write_with(state, &[(pool, element_id, &to, since)], ended);
        let written = wrote == Wrote::Done;
        let mut state = self.state();
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
        else {
            return Moved::NotHeld;
        };
        a.phase = Phase::Held;
        // 쓰는 동안 그 터미널의 surface 가 닫혔다는 표시. 파일에 썼으면 넘긴 것이라 볼 일이 없다.
        let orphaned = std::mem::take(&mut a.orphaned);
        if written {
            a.owner = to;
            a.since_ms = since;
            a.origin = None;
        }
        // 쓰지 못했고 surface 가 닫힌 터미널이 여전히 주인이면 풀로 돌려준다.
        let gone = !written && orphaned && a.owner.is_terminal();
        let marked = gone && Self::mark_settling(&mut state, pool, element_id);
        if marked {
            self.sync(state);
        } else {
            drop(state);
        }
        drop(turn);
        if marked {
            self.settle(pool.to_string(), element_id.to_string());
        }
        match wrote {
            Wrote::Done => Moved::Done(element),
            Wrote::Stopped => Moved::NotHeld,
            Wrote::Failed => Moved::NotSaved,
        }
    }

    /// 터미널이 쥔 요소들을 `holder` 의 이름으로 한꺼번에 옮긴다. 배정 표 파일을 한 번 쓰고, 썼을 때만 모두
    /// 드러낸다. 하나라도 터미널이 쥔 것이 아니거나 그 터미널의 배정이 끝났으면(쓰기 전의 확인과 파일 이름을
    /// 바꾸기 직전의 확인에서 본다), 또는 쓰지 못했으면 하나도 옮기지 않는다. 그래서 일부만 옮겨진 상태가
    /// 메모리에도 파일에도 생기지 않는다.
    pub fn hold(&self, holder: &str, elements: &[HeldRef]) -> MovedAll {
        let to = Owner::Held {
            holder: holder.to_string(),
        };
        let turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        let list: Vec<Option<&Assignment>> = elements
            .iter()
            .map(|e| {
                let at = state.pools.get(&e.pool).and_then(|p| p.assigned.get(&e.id));
                at.filter(|a| a.phase == Phase::Held && a.owner.is_terminal())
            })
            .collect();
        if let Some(at) = first_lapsed(&list, || self.now_ms()) {
            return MovedAll::NotHeld(at);
        }
        let mut entries: Vec<(&str, &str, &Owner, u64)> = Vec::new();
        for HeldRef { pool, id } in elements {
            let since = self.next_since(&mut state);
            if let Some(a) = state
                .pools
                .get_mut(pool)
                .and_then(|p| p.assigned.get_mut(id))
            {
                a.phase = Phase::Moving;
            }
            entries.push((pool, id, &to, since));
        }
        // 쓰는 동안 하나라도 그 터미널의 배정이 끝났으면 파일을 바꾸지 않는다.
        let ended_at = || {
            let state = self.state();
            let list: Vec<Option<&Assignment>> = elements
                .iter()
                .map(|e| state.pools.get(&e.pool).and_then(|p| p.assigned.get(&e.id)))
                .collect();
            first_lapsed(&list, || self.now_ms())
        };
        let wrote = self.write_with(state, &entries, || ended_at().is_some());
        let ended = ended_at().filter(|_| wrote == Wrote::Stopped);
        let mut state = self.state();
        let mut gone = Vec::new();
        for (pool, id, to, since) in entries {
            let Some(a) = state
                .pools
                .get_mut(pool)
                .and_then(|p| p.assigned.get_mut(id))
            else {
                continue;
            };
            a.phase = Phase::Held;
            // 쓰는 동안 그 터미널의 surface 가 닫혔다는 표시.
            let orphaned = std::mem::take(&mut a.orphaned);
            if wrote == Wrote::Done {
                if let Some(mut origin) = a.origin_for(to) {
                    origin.closed = orphaned;
                    a.origin = Some(origin);
                }
                a.owner = to.clone();
                a.since_ms = since;
            } else if orphaned && Self::mark_settling(&mut state, pool, id) {
                gone.push((pool.to_string(), id.to_string()));
            }
        }
        if gone.is_empty() {
            drop(state);
        } else {
            self.sync(state);
        }
        drop(turn);
        for (pool, id) in gone {
            self.settle(pool, id);
        }
        match wrote {
            Wrote::Done => MovedAll::Done,
            Wrote::Stopped => MovedAll::NotHeld(ended.unwrap_or(0)),
            Wrote::Failed => MovedAll::NotSaved,
        }
    }

    /// 끝난 task 의 요소를 정리하는 동안 세우는 표지. 정리는 task 저장소에서 그 task 가 끝났다고 판정하고,
    /// 저장소 본문이 끝난 뒤에 배정을 바꾼다. 그 사이에 그 task 가 재시도로 다시 시작돼 같은 요소를 쓰면 뒤늦은
    /// 정리가 실행 중인 task 의 요소를 돌려주게 된다. 표지를 판정 전에 세우고 배정을 바꾼 뒤에 내리며, 러너는
    /// 표지가 선 task 를 시작하지 않고 다음 tick 으로 미룬다.
    pub fn clearing_task(&self, workspace_id: u32, task_id: &str) -> ClearingTask {
        let key = (workspace_id, task_id.to_string());
        *self.state().clearing.entry(key.clone()).or_default() += 1;
        ClearingTask {
            pools: self.clone(),
            key,
        }
    }

    /// 그 task 의 요소를 정리하는 중인가.
    pub fn is_clearing(&self, workspace_id: u32, task_id: &str) -> bool {
        self.state()
            .clearing
            .contains_key(&(workspace_id, task_id.to_string()))
    }

    /// `from` 이 확보한 요소를 원래 터미널에게 되돌린다. 그 터미널의 배정이 끝났으면 `false` 다. 메모리를 먼저
    /// 바꾸고 파일을 맞춘다. 파일을 쓰지 못하면 뒤에 다시 쓴다([`Self::sync`]).
    fn give_back_to_terminal(&self, pool: &str, element_id: &str, from: &Owner) -> bool {
        let _turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        let now = self.now_ms();
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
            .filter(|a| a.phase == Phase::Held && &a.owner == from)
        else {
            return false;
        };
        let Some(origin) = a.origin.take_if(|origin| origin.alive(now)) else {
            return false;
        };
        // 그 터미널이 받았던 시각으로 돌아간다. 같은 배정이다.
        a.since_ms = origin.since_ms;
        a.owner = Owner::Terminal(origin.terminal);
        Self::spawn_reaper(&self.inner, &mut state);
        self.sync(state);
        true
    }

    /// task 가 쥔 요소. `task` 를 주면 그 task 의 것만이다.
    pub fn held_by_tasks(&self, task: Option<(u32, &str)>) -> Vec<Held> {
        let state = self.state();
        let mut held: Vec<Held> = state
            .pools
            .iter()
            .flat_map(|(name, pool)| {
                pool.assigned.iter().filter_map(move |(id, a)| {
                    let Owner::Task {
                        workspace_id,
                        task_id,
                        slot,
                    } = &a.owner
                    else {
                        return None;
                    };
                    let wanted = task.is_none_or(|(w, t)| w == *workspace_id && t == task_id);
                    (wanted && a.phase.is_held()).then(|| Held {
                        workspace_id: *workspace_id,
                        task_id: task_id.clone(),
                        slot: slot.clone(),
                        pool: name.clone(),
                        element: a.element(id),
                    })
                })
            })
            .collect();
        held.sort_by(|a, b| {
            (a.workspace_id, &a.task_id, &a.slot).cmp(&(b.workspace_id, &b.task_id, &b.slot))
        });
        held
    }
}
