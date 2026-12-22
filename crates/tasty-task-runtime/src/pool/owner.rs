//! 배정을 확정하는 흐름과 주인을 바꾸는 흐름. 둘 다 배정 표 파일을 쓰는 차례(`Inner::persist`)를 쥔 채
//! 한 군데에서 한다.
//!
//! - 확정([`PoolManager::confirm`]): 줄 순서 확인 → 기한·취소 확인 → 파일에 쓰기 → 다시 기한·취소 확인 →
//!   메모리에 공개 → 그 같은 상태로 답 만들기. 쓰지 못했거나 그 사이 기한이 지났으면 그 주인과 시각을
//!   공개하지 않고 요소를 반납된 것처럼 정리한다(정리하는 동안 목록에는 주인 없는 정리 중으로 보인다).
//! - 주인 바꾸기([`PoolManager::transfer_if`]): 파일에 먼저 쓰고, 쓴 뒤에 새 주인을 드러낸다. 쓰지 못하면 새
//!   주인을 드러내지 않는다. 터미널의 요소를 접수 중의 임시 주인에게 옮기는 것은 파일을 쓰지 않는다.
//! - 되돌리기([`PoolManager::revert`]): 접수하지 못한 제출이 가져갔던 요소를 호출자가 고른 주인에게
//!   돌려놓는다(고르지 않으면 되돌리지 않는다). 파일 쓰기에 기대지 않는다. 메모리를 먼저 되돌리고 파일은 뒤따라
//!   맞춘다. 터미널로 돌아간 배정은 그 터미널이 받았던 시각까지 되살아나므로 같은 배정이다.
//!
//! 접수가 확보한 요소는 계획이 저장된 뒤에 그 task 로 옮긴다. 그래서 파일에 task 의 것으로 적힌 요소는 언제나
//! 저장된 task 의 것이다. 옮기는 쓰기 전에 호스트가 멈추면 파일에 그 task 의 배정은 없고, 터미널이 쥐고 있던
//! 요소는 그 터미널의 배정이 파일에 남아 있고 되살리는 조건(프로세스를 적었고, 그 프로세스가 끝났다고 판정되지
//! 않았고, 사용 시간이 남았다)에 맞을 때 그 터미널의 것으로 되살아난다(그 사이 surface 가 닫혔고 그것을 반영한
//! 표가 쓰였으면 파일에 없다). 옮기는 쓰기를 마친 뒤에 멈추면 task 의 것으로 되살아난다. 계획을 저장하는 동안에는 그 workspace 에 표지를 세워([`PoolManager::admission_gate`]) 러너가 요소가
//! 이어지기 전에 그 task 를 실행하려 들지 않게 한다.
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

impl Moved {
    pub fn is_done(&self) -> bool {
        matches!(self, Moved::Done(_))
    }
}

/// 요소 여럿의 주인을 한꺼번에 바꾼 결과. 모두 바꾸거나 하나도 바꾸지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MovedAll {
    Done,
    /// 그 순번의 요소를 그 주인이 쥐고 있지 않다(원래 터미널의 배정이 끝난 경우 포함). 하나도 바꾸지 않았다.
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

/// 터미널의 배정이 끝났는가. 터미널이 쥔 요소와 임시 주인이 터미널에게서 가져온 요소에만 뜻이 있다.
fn lapsed(a: &Assignment) -> bool {
    first_lapsed(&[Some(a)]).is_some()
}

/// 터미널의 배정이 끝났거나 배정이 없는 첫 자리. 주인을 바꾸는 동안 surface 가 닫힌 것도 끝난 것이다.
/// 프로세스 조회는 시간이 걸리므로 먼저 모두 하고, 사용 시간은 그 뒤에 읽은 한 시각으로 모두 본다. 그래서
/// 답은 조회가 다 끝난 시점의 것이고, 앞 자리를 본 뒤 뒤 자리를 보는 동안 앞 자리의 사용 시간이 다한 것을
/// 놓치지 않는다.
fn first_lapsed(list: &[Option<&Assignment>]) -> Option<usize> {
    let terminal = |a: &Assignment| match (&a.owner, &a.origin) {
        (Owner::Terminal(t), _) => Some((t.clone(), false)),
        (Owner::Admission { .. }, Some(origin)) => Some((origin.terminal.clone(), origin.closed)),
        _ => None,
    };
    let gone = list.iter().position(|a| {
        a.is_none_or(|a| {
            a.orphaned
                || terminal(a)
                    .is_some_and(|(t, closed)| closed || !super::terminal::process_alive(&t))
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
    let now = crate::runner_host::now_ms();
    list.iter().position(|a| {
        a.and_then(terminal)
            .is_some_and(|(t, _)| t.expires_at_ms.is_some_and(|at| at <= now))
    })
}

#[cfg(test)]
thread_local! {
    /// 프로세스 조회와 사용 시간 읽기 사이에 부르는 시험용 자리(부른 스레드에만 선다).
    pub(crate) static BETWEEN_CHECKS: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

/// 계획을 저장하는 중인 접수의 표지. 버려지면 내려간다.
pub struct AdmissionGate {
    pools: PoolManager,
    workspace_id: u32,
}

impl Drop for AdmissionGate {
    fn drop(&mut self) {
        let mut state = self.pools.state();
        if let Some(count) = state.admitting.get_mut(&self.workspace_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.admitting.remove(&self.workspace_id);
            }
        }
        drop(state);
        self.pools.inner.changed.notify_all();
    }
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
    fn next_since(state: &mut State) -> u64 {
        state.last_since = crate::runner_host::now_ms().max(state.last_since + 1);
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
        let since = Self::next_since(&mut state);
        let asked = state
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(&element.id))
            .filter(|a| a.phase == Phase::Preparing)
            .map(|a| a.owner.clone());
        let mut filed = None;
        if let (Some(owner), None) = (&asked, &refused) {
            // 파일에는 쓰기 직전부터 센 사용 시간을 적는다. 드러낼 때 다시 세고 파일을 맞춘다.
            let as_filed = started(owner, crate::runner_host::now_ms());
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
            let counted = started(owner, crate::runner_host::now_ms());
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

    /// 배정의 주인을 바꾼다. 지금 주인이 `from` 일 때만 바꾼다. 바꿨으면 `true` 다.
    pub fn transfer(&self, pool: &str, element_id: &str, from: &Owner, to: Owner) -> bool {
        self.try_transfer(pool, element_id, from, to).is_done()
    }

    /// [`Self::transfer`] 와 같되, 바꾸지 못한 까닭을 가른다.
    pub fn try_transfer(&self, pool: &str, element_id: &str, from: &Owner, to: Owner) -> Moved {
        self.transfer_if(pool, element_id, |held| held == from, to)
    }

    /// 터미널이 쥔 요소를 task 나 접수 중인 임시 주인으로 옮긴다. 옮긴 요소를 돌려준다.
    pub fn take_from_terminal(
        &self,
        pool: &str,
        element_id: &str,
        to: Owner,
    ) -> Option<PoolElement> {
        match self.try_take_from_terminal(pool, element_id, to) {
            Moved::Done(element) => Some(element),
            _ => None,
        }
    }

    /// [`Self::take_from_terminal`] 과 같되, 옮기지 못한 까닭을 가른다.
    pub fn try_take_from_terminal(&self, pool: &str, element_id: &str, to: Owner) -> Moved {
        self.transfer_if(pool, element_id, Owner::is_terminal, to)
    }

    /// 접수하지 못한 제출이 가져갔던 요소를 `from`(접수 중의 임시 주인이거나 접수하지 않은 계획의 task)에게서
    /// 원래 터미널로 되돌린다. 그 터미널이 그 사이 사라졌으면(surface 가 닫혔거나 프로세스가 끝났거나 사용
    /// 시간이 다했다) 풀로 돌려준다. 새로 받았던 요소(원래 터미널이 없다)도 풀로 돌려준다. 배정 표 파일을 쓰지
    /// 못해도 되돌린다. `from` 이 쥔 요소가 아니면 `false` 다.
    pub fn return_to_terminal(&self, pool: &str, element_id: &str, from: &Owner) -> bool {
        let back = |a: &Assignment| {
            let now = crate::runner_host::now_ms();
            a.origin
                .as_ref()
                .filter(|origin| origin.alive(now))
                .map(|origin| Owner::Terminal(origin.terminal.clone()))
        };
        self.revert(pool, element_id, from, back) || self.release(pool, element_id, from).is_ok()
    }

    /// 확보한 요소를 들고 계획을 저장하는 동안 세우는 표지. 계획이 저장되면 그 task 가 러너에게 보이는데,
    /// 요소는 저장된 뒤에 그 task 로 옮기므로 그 사이가 있다. 표지가 서 있는 동안 러너는 그 workspace 에서
    /// 요소가 이어지지 않은 task 의 요소를 스스로 받으려 하지 않고 다음 tick 으로 미룬다. 돌려받은 값을 버리면
    /// 내려간다.
    pub fn admission_gate(&self, workspace_id: u32) -> AdmissionGate {
        *self.state().admitting.entry(workspace_id).or_default() += 1;
        AdmissionGate {
            pools: self.clone(),
            workspace_id,
        }
    }

    /// 그 workspace 에서 접수가 계획을 저장하는 중인가.
    pub fn admitting(&self, workspace_id: u32) -> bool {
        self.state().admitting.contains_key(&workspace_id)
    }

    /// 그 주인에게 이어진 요소가 있는가.
    pub fn connected(&self, owner: &Owner) -> bool {
        let state = self.state();
        state
            .pools
            .values()
            .flat_map(|p| p.assigned.values())
            .any(|a| a.phase.is_held() && &a.owner == owner)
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

    /// 주인을 바꾸는 한 군데. 파일에 먼저 쓰고, 쓴 뒤에 새 주인을 드러낸다. 쓰는 동안 요소는 앞 주인의 것으로
    /// 보이고 반납과 다른 주인 바꾸기를 받지 않는다. 쓰지 못하면 새 주인을 드러내지 않는다. task 에서 task 로
    /// 넘기는 것을 쓰지 못했으면 그 요소에 표시를 해서, 앞 task 의 요소를 한꺼번에 돌려주는 정리가 건드리지
    /// 않게 한다.
    ///
    /// 터미널의 요소를 접수 중의 임시 주인에게 옮기는 것은 파일을 쓰지 않고 메모리의 주인만 바꾼다.
    ///
    /// 터미널이 쥔 요소(임시 주인이 터미널에게서 가져온 것 포함)는 그 터미널의 배정이 살아 있을 때만 옮긴다
    /// (surface 가 열려 있고, 프로세스가 살아 있고, 사용 시간이 남았다). 만료된 배정은 주기 점검이 아직 반납하지
    /// 않았어도 쥔 것으로 보지 않는다. 쓰기 전에 보고, 임시 파일을 다 쓴 뒤 이름을 바꾸기 직전에 다시 본다.
    /// 그때 끝나 있으면 파일을 바꾸지 않고 넘기지 않는다. 이름을 바꿨으면 넘긴 것이다.
    fn transfer_if(
        &self,
        pool: &str,
        element_id: &str,
        allowed: impl Fn(&Owner) -> bool,
        to: Owner,
    ) -> Moved {
        let turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        let since = Self::next_since(&mut state);
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
            .filter(|a| a.phase == Phase::Held && allowed(&a.owner))
        else {
            return Moved::NotHeld;
        };
        if lapsed(a) {
            return Moved::NotHeld;
        }
        let element = a.element(element_id);
        if let (Owner::Terminal(t), Owner::Admission { .. }) = (&a.owner, &to) {
            a.origin = Some(Origin {
                terminal: t.clone(),
                since_ms: a.since_ms,
                closed: false,
            });
            a.owner = to;
            return Moved::Done(element);
        }
        let hands_on = matches!((&a.owner, &to), (Owner::Task { .. }, Owner::Task { .. }));
        a.phase = Phase::Moving;
        // 쓰는 동안 그 터미널의 surface 가 닫혔거나 사용 시간이 다했거나 프로세스가 끝났으면 파일을 바꾸지 않는다.
        let ended = || {
            let state = self.state();
            let at = state
                .pools
                .get(pool)
                .and_then(|p| p.assigned.get(element_id));
            first_lapsed(&[at]).is_some()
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
            a.owed = false;
            a.origin = None;
        } else if hands_on && wrote == Wrote::Failed {
            a.owed = true;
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

    /// `from`(접수 중의 임시 주인)이 쥔 요소 여럿을 각각의 새 주인에게 한꺼번에 옮긴다. 배정 표 파일을 한 번
    /// 쓰고, 썼을 때만 모두 드러낸다. 하나라도 `from` 이 쥔 것이 아니거나 원래 터미널의 배정이 끝났으면(쓰기
    /// 전의 확인과 파일 이름을 바꾸기 직전의 확인에서 본다), 또는
    /// 쓰지 못했으면 하나도 옮기지 않는다. 그래서 일부만 옮겨진 상태가 메모리에도 파일에도 생기지 않는다.
    pub fn transfer_all(&self, from: &Owner, moves: &[(String, String, Owner)]) -> MovedAll {
        let turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        // 하나라도 `from` 이 쥔 것이 아니거나 원래 터미널의 배정이 끝났으면 하나도 옮기지 않는다.
        let list: Vec<Option<&Assignment>> = moves
            .iter()
            .map(|(pool, id, _)| {
                let at = state.pools.get(pool).and_then(|p| p.assigned.get(id));
                at.filter(|a| a.phase == Phase::Held && &a.owner == from)
            })
            .collect();
        if let Some(at) = first_lapsed(&list) {
            return MovedAll::NotHeld(at);
        }
        let mut entries: Vec<(&str, &str, &Owner, u64)> = Vec::new();
        for (pool, id, to) in moves {
            let since = Self::next_since(&mut state);
            if let Some(a) = state
                .pools
                .get_mut(pool)
                .and_then(|p| p.assigned.get_mut(id))
            {
                a.phase = Phase::Moving;
            }
            entries.push((pool, id, to, since));
        }
        // 쓰는 동안 하나라도 원래 터미널의 배정이 끝났으면 파일을 바꾸지 않는다.
        let ended_at = || {
            let state = self.state();
            let list: Vec<Option<&Assignment>> = moves
                .iter()
                .map(|(pool, id, _)| state.pools.get(pool).and_then(|p| p.assigned.get(id)))
                .collect();
            first_lapsed(&list)
        };
        let wrote = self.write_with(state, &entries, || ended_at().is_some());
        let written = wrote == Wrote::Done;
        let ended = ended_at().filter(|_| wrote == Wrote::Stopped);
        let mut state = self.state();
        for (pool, id, to, since) in entries {
            let Some(a) = state
                .pools
                .get_mut(pool)
                .and_then(|p| p.assigned.get_mut(id))
            else {
                continue;
            };
            a.phase = Phase::Held;
            a.orphaned = false;
            if written {
                a.owner = to.clone();
                a.since_ms = since;
                a.owed = false;
                a.origin = None;
            }
        }
        drop(state);
        drop(turn);
        match (wrote, ended) {
            (Wrote::Done, _) => MovedAll::Done,
            (Wrote::Stopped, at) => MovedAll::NotHeld(at.unwrap_or(0)),
            (Wrote::Failed, _) => MovedAll::NotSaved,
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

    /// 요소를 앞 주인에게 되돌리는 한 군데. `from` 이 쥔 요소를 `to` 가 고른 주인에게 돌려놓는다. 메모리를 먼저
    /// 바꾸고 파일을 맞춘다. 파일을 쓰지 못하면 뒤에 다시 쓴다([`Self::sync`]).
    fn revert(
        &self,
        pool: &str,
        element_id: &str,
        from: &Owner,
        to: impl FnOnce(&Assignment) -> Option<Owner>,
    ) -> bool {
        let _turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
            .filter(|a| a.phase == Phase::Held && &a.owner == from)
        else {
            return false;
        };
        let Some(to) = to(a) else {
            return false;
        };
        // 터미널로 돌아가는 배정은 그 터미널이 받았던 시각으로 돌아간다. 같은 배정이다.
        if let Some(origin) = a.origin.take() {
            a.since_ms = origin.since_ms;
        }
        let watched = to.is_terminal();
        a.owner = to;
        a.owed = false;
        if watched {
            Self::spawn_reaper(&self.inner, &mut state);
        }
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
