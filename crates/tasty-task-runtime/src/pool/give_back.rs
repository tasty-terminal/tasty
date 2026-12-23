//! 배정 표 파일에서 지운 뒤에 된 것으로 하는 반납: 터미널이 요청한 반납, surface 가 닫힌 터미널의 반납, 확보한
//! 쪽의 반납.
//!
//! 터미널의 반납은 두 단계다. 요청이 도착한 자리에서 [`PoolManager::begin_release`] 로 그 배정을 반납하는
//! 중으로 표시하고(파일을 쓰지 않는다), 다른 스레드에서 [`TerminalReturn::finish`] 로 파일을 쓰고 끝낸다.
//! 요청의 순서는 도착한 자리에서 정해진다. surface 가 닫힐 때([`PoolManager::surface_closed`])도 같은 두 단계다.
//!
//! - 반납할 배정은 도착했을 때의 그 배정이다. 끝내는 동안 그 요소가 다른 주인에게 갔으면 건드리지 않는다.
//! - 뒤에 온 배정 요청은 앞서 온 반납이 끝나기를 기다린 뒤에 고른다([`PoolManager::wait_returns`]).

use super::*;

/// 도착했지만 끝나지 않은 터미널의 반납. 끝내지 않고 버리면 배정은 그 터미널의 것으로 남는다.
/// 그 surface 가 닫혔으면 풀로 돌아간다.
#[must_use = "the element stays with its terminal until the return is finished"]
pub struct TerminalReturn {
    pools: PoolManager,
    pool: String,
    element_id: String,
    /// 도착했을 때의 배정. 배정마다 다르다.
    since_ms: u64,
    ticket: u64,
    /// 이 반납이 배정을 반납하는 중으로 표시했는가. 도착했을 때 다른 일이 그 배정을 바꾸는 중이었으면 아직
    /// 표시하지 못했다.
    marked: bool,
}

/// 배정을 반납하는 중으로 표시한 결과.
enum Mark {
    Marked,
    /// 다른 일이 그 배정을 바꾸는 중이다.
    Changing,
    NotHeld,
}

impl TerminalReturn {
    fn assignment<'a>(&self, state: &'a mut State) -> Option<&'a mut Assignment> {
        state
            .pools
            .get_mut(&self.pool)
            .and_then(|p| p.assigned.get_mut(&self.element_id))
    }

    fn mark(&mut self, state: &mut State) -> Mark {
        let (since_ms, ticket) = (self.since_ms, self.ticket);
        let Some(a) = self
            .assignment(state)
            .filter(|a| a.since_ms == since_ms && a.owner.is_terminal())
        else {
            return Mark::NotHeld;
        };
        match a.phase {
            Phase::Held => {
                a.phase = Phase::Moving;
                a.returning = Some(ticket);
                self.marked = true;
                Mark::Marked
            }
            Phase::Moving => Mark::Changing,
            Phase::Preparing | Phase::Settling => Mark::NotHeld,
        }
    }

    /// 배정 표 파일에서 그 배정을 지우고 반납을 끝낸다. 지우지 못했으면 배정은 그 터미널의 것으로 남고
    /// [`NotReleased::NotSaved`] 다. 쓰는 동안 그 surface 가 닫혔으면 그 배정은 끝난 것이라, 지우지 못했어도
    /// 풀로 돌려주고 반납한 것으로 답한다. 파일을 쓰므로 메인 루프에서 부르지 않는다.
    pub fn finish(mut self) -> Result<(), NotReleased> {
        self.write()
    }

    /// [`Self::finish`] 의 본체. 끝나면 배정에 이 반납의 표시가 없다.
    pub(super) fn write(&mut self) -> Result<(), NotReleased> {
        tasty_utils::loop_thread::assert_may_wait("writing the pool assignments for a release");
        let pools = self.pools.clone();
        if !self.marked {
            // 앞서 그 배정을 바꾸던 일이 끝나기를 기다린다. 넘어갔으면 이 터미널의 것이 아니다.
            let mut state = pools.state();
            loop {
                match self.mark(&mut state) {
                    Mark::Marked => break,
                    Mark::NotHeld => return Err(NotReleased::NotHeld),
                    Mark::Changing => state = pools.wait(state),
                }
            }
        }
        let turn = recover_mutex(pools.inner.persist.lock());
        let state = pools.state();
        pools.write_return(turn, state, &self.pool, &self.element_id)
    }

    /// 닫힌 surface 의 반납을 끝낸다. 파일에서 지우지 못해도 풀로 돌아가고, 터미널을 살피는 스레드가 표를 다시
    /// 쓴다.
    pub(super) fn finish_closed(self, surface_id: u32) {
        let (pool, id) = (self.pool.clone(), self.element_id.clone());
        match self.finish() {
            Ok(()) => {
                tracing::info!(
                    "pool '{pool}': element '{id}' returned, surface {surface_id} closed"
                );
            }
            Err(reason) => tracing::warn!(
                "pool '{pool}': element '{id}' of closed surface {surface_id} not returned: {reason:?}"
            ),
        }
    }
}

impl Drop for TerminalReturn {
    /// 기다리는 배정 요청을 깨운다. 시작만 하고 끝내지 않은 반납이면 표시를 지우고 배정을 그 터미널의 것으로
    /// 되돌린다. 쓰지 못한 반납은 [`PoolManager::write_return`] 이 이미 되돌렸다. 그 뒤의 `Moving` 은 다른 일이
    /// 세운 것이다.
    fn drop(&mut self) {
        if !self.marked {
            return;
        }
        let pools = self.pools.clone();
        let mut state = pools.state();
        let ticket = self.ticket;
        let mut gone = false;
        if let Some(a) = self
            .assignment(&mut state)
            .filter(|a| a.returning == Some(ticket))
        {
            a.returning = None;
            if a.phase == Phase::Moving {
                a.phase = Phase::Held;
                gone = std::mem::take(&mut a.orphaned);
            }
        }
        // 그 사이 surface 가 닫혔으면 되돌릴 터미널이 없다.
        let settling = gone && PoolManager::mark_settling(&mut state, &self.pool, &self.element_id);
        drop(state);
        if settling {
            pools.settle(self.pool.clone(), self.element_id.clone());
        }
        pools.inner.changed.notify_all();
    }
}

impl PoolManager {
    /// 터미널이 쥔 배정의 반납을 시작한다. task 가 쥔 배정은 task 가 끝나야 풀린다. 요청이 도착한 자리에서
    /// 부르고, 돌려받은 것을 다른 스레드에서 [`TerminalReturn::finish`] 로 끝낸다. 파일을 쓰지 않는다.
    ///
    /// 끝날 때까지 배정은 주인을 바꾸는 중([`Phase::Moving`])이다. 목록에는 그 터미널의 것으로 보이고, 다른
    /// 반납과 주인 바꾸기를 받지 않는다.
    pub fn begin_release(
        &self,
        pool: &str,
        element_id: &str,
    ) -> Result<TerminalReturn, NotReleased> {
        self.begin_in(&mut self.state(), pool, element_id)
            .ok_or(NotReleased::NotHeld)
    }

    /// [`Self::begin_release`] 의 본체. 상태를 쥔 채로 부른다. 터미널이 쥔 배정이 아니면 없다.
    pub(super) fn begin_in(
        &self,
        state: &mut State,
        pool: &str,
        element_id: &str,
    ) -> Option<TerminalReturn> {
        let since_ms = state
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(element_id))
            .map(|a| a.since_ms)?;
        state.next_ticket += 1;
        let mut begun = TerminalReturn {
            pools: self.clone(),
            pool: pool.to_string(),
            element_id: element_id.to_string(),
            since_ms,
            ticket: state.next_ticket,
            marked: false,
        };
        match begun.mark(state) {
            Mark::Marked | Mark::Changing => Some(begun),
            Mark::NotHeld => None,
        }
    }

    /// 터미널이 쥔 배정을 반납하고 끝날 때까지 기다린다([`Self::begin_release`], [`TerminalReturn::finish`]).
    pub fn release_terminal(&self, pool: &str, element_id: &str) -> Result<(), NotReleased> {
        self.begin_release(pool, element_id)?.finish()
    }

    /// 지금까지 도착한 요청의 마지막 번호. 배정 요청이 도착한 자리에서 적어 두고 [`Self::wait_returns`] 에
    /// 넘긴다.
    pub fn arrived(&self) -> u64 {
        self.state().next_ticket
    }

    /// 그 풀에서 `arrived` 까지 도착한 반납이 끝나기를 기다린다. 기다리지 않으면, 먼저 온 반납이 파일을 쓰는
    /// 사이 뒤에 온 배정 요청이 그 요소를 아직 쓰이는 것으로 본다.
    pub fn wait_returns(
        &self,
        pool: &str,
        arrived: u64,
        deadline: Option<Instant>,
        stop: &ScriptStop,
    ) -> Result<(), AcquireError> {
        let mut state = self.state();
        loop {
            let left = state.pools.get(pool).is_some_and(|p| {
                let mut returning = p.assigned.values().filter_map(|a| a.returning);
                returning.any(|ticket| ticket <= arrived)
            });
            if !left {
                return Ok(());
            }
            if stop.is_cancelled() {
                return Err(AcquireError::Cancelled);
            }
            if deadline.is_some_and(|at| Instant::now() >= at) {
                return Err(AcquireError::TimedOut);
            }
            state = self.wait(state);
        }
    }

    /// [`Self::release`] 와 같되, 배정 표 파일에서 그 배정을 지운 뒤에만 반납한 것으로 답한다. 지우지 못했으면
    /// 배정은 `owner` 의 것으로 남는다. 그 배정을 다른 주인에게 옮기거나 반납하는 중이면 기다리지 않고
    /// [`NotReleased::NotSaved`] 로 답한다. 어느 쪽이든 다시 부르면 된다.
    pub fn release_saved(
        &self,
        pool: &str,
        element_id: &str,
        owner: &Owner,
    ) -> Result<(), NotReleased> {
        let moving = self
            .state()
            .pools
            .get(pool)
            .and_then(|p| p.assigned.get(element_id))
            .is_some_and(|a| a.phase == Phase::Moving && &a.owner == owner);
        if moving {
            return Err(NotReleased::NotSaved);
        }
        let turn = recover_mutex(self.inner.persist.lock());
        let mut state = self.state();
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
            .filter(|a| a.phase == Phase::Held && &a.owner == owner)
        else {
            return Err(NotReleased::NotHeld);
        };
        a.phase = Phase::Moving;
        self.write_return(turn, state, pool, element_id)
    }

    /// 주인을 바꾸는 중으로 표시한 배정을 배정 표 파일에서 지운 뒤에 반납하는 본체. 파일을 쓰는 차례 `turn` 을
    /// 쥔 채 부른다.
    fn write_return(
        &self,
        turn: MutexGuard<'_, ()>,
        state: MutexGuard<'_, State>,
        pool: &str,
        element_id: &str,
    ) -> Result<(), NotReleased> {
        let written = self.write_without(state, pool, element_id);
        let mut state = self.state();
        let Some(a) = state
            .pools
            .get_mut(pool)
            .and_then(|p| p.assigned.get_mut(element_id))
        else {
            return Err(NotReleased::NotHeld);
        };
        a.phase = Phase::Held;
        // 쓰는 동안 그 surface 가 닫혔으면 그 배정은 끝났다. 지우지 못했어도 풀로 돌려준다.
        let orphaned = std::mem::take(&mut a.orphaned);
        if !written && !orphaned {
            // 같은 잠금 안에서 지운다. 잠금을 놓은 뒤에는 다른 일이 이 배정을 바꾸기 시작할 수 있다.
            a.returning = None;
            return Err(NotReleased::NotSaved);
        }
        let _marked = Self::mark_settling(&mut state, pool, element_id);
        if written {
            drop(state);
        } else {
            self.sync(state);
        }
        drop(turn);
        self.settle(pool.to_string(), element_id.to_string());
        Ok(())
    }
}
