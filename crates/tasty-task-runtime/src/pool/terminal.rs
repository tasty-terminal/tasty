//! 터미널 주인의 수명: surface 가 닫히거나, 프로세스가 끝나거나, 사용 시간이 다하면 배정을 반납한다.
//! 받는 중인 요청도 그 터미널이 사라지면 그만두게 한다.

use super::*;

/// 터미널 주인이 아직 살아 있는가. 판정할 수 없으면 살아 있다고 본다.
pub(super) fn terminal_alive(owner: &TerminalOwner, now_ms: u64) -> bool {
    if owner.expires_at_ms.is_some_and(|at| at <= now_ms) {
        return false;
    }
    process_alive(owner)
}

/// 터미널 주인의 프로세스가 살아 있는가. 사용 시간은 보지 않는다. 판정할 수 없으면 살아 있다고 본다.
pub(super) fn process_alive(owner: &TerminalOwner) -> bool {
    match owner.pid {
        Some(pid) => same_process_checked(pid, owner.started_at) != Some(false),
        None => true,
    }
}

impl PoolManager {
    /// 요청한 프로세스가 끝나면 그 요청을 그만두게 한다.
    pub fn cancel_when_gone(&self, stop: &Arc<ScriptStop>, pid: u32, started_at: Option<u64>) {
        self.state().watched.push(Watched {
            stop: Arc::downgrade(stop),
            pid,
            started_at,
        });
        self.start_reaper();
    }

    /// 그 surface 가 닫히면 그 요청을 그만두게 한다. 요청이 도착한 자리에서, surface 가 열려 있는 것을 확인한
    /// 그 차례에 부른다. 그래야 요청을 받는 동안 닫힌 surface 에 요소가 묶이지 않는다.
    pub fn cancel_when_closed(&self, stop: &Arc<ScriptStop>, surface_id: u32) {
        let mut state = self.state();
        state.closing.retain(|(_, stop)| stop.strong_count() > 0);
        state.closing.push((surface_id, Arc::downgrade(stop)));
    }

    /// 그 surface 에 묶인 터미널 배정을 반납하고, 그 surface 가 받는 중인 요청을 그만두게 한다. surface 가
    /// 닫힐 때 부른다. 둘을 한 차례에 하므로, 받는 중이던 요청은 이미 받아 여기서 반납되거나 중단을 보고 받은
    /// 것을 돌려준다.
    pub fn surface_closed(&self, surface_id: u32) {
        let released = self.release_after(
            |state| {
                state.closing.retain(|(surface, stop)| {
                    let Some(stop) = stop.upgrade() else {
                        return false;
                    };
                    if *surface == surface_id {
                        stop.cancel();
                        return false;
                    }
                    true
                });
                // 접수하느라 임시 주인에게 가 있는 요소는 이 surface 로 되돌리지 않고 task 로 옮기지도 않게
                // 표시한다(그 터미널의 배정은 여기서 끝났다). 주인을 바꾸는 중인 것은 바꾸기가 끝난 자리에서
                // 처리하도록 표시한다.
                let of_surface = |t: &TerminalOwner| t.surface_id == Some(surface_id);
                let from_here = |o: &Origin| of_surface(&o.terminal);
                for a in state
                    .pools
                    .values_mut()
                    .flat_map(|p| p.assigned.values_mut())
                {
                    let was_here = a.origin.as_ref().is_some_and(from_here);
                    let is_here = matches!(&a.owner, Owner::Terminal(t) if of_surface(t));
                    if was_here && let Some(origin) = a.origin.as_mut() {
                        origin.closed = true;
                    }
                    if a.phase == Phase::Moving && (was_here || is_here) {
                        a.orphaned = true;
                    }
                }
            },
            |a| matches!(&a.owner, Owner::Terminal(t) if t.surface_id == Some(surface_id)),
        );
        self.inner.changed.notify_all();
        for (pool, id) in released {
            tracing::info!("pool '{pool}': element '{id}' returned, surface {surface_id} closed");
        }
    }

    /// 주인이 끝났거나 사용 시간이 다한 터미널 배정을 반납하고, 요청한 프로세스가 끝난 요청을 그만두게
    /// 한다.
    pub fn reap(&self) {
        let now = crate::runner_host::now_ms();
        // 쓰지 못한 반납이나 되돌리기가 있으면 표를 다시 쓴다.
        if self.state().unsaved {
            self.persist();
        }
        {
            let mut state = self.state();
            state.watched.retain(|w| {
                let Some(stop) = w.stop.upgrade() else {
                    return false;
                };
                if same_process_checked(w.pid, w.started_at) == Some(false) {
                    stop.cancel();
                    return false;
                }
                true
            });
        }
        self.inner.changed.notify_all();
        // 다시 센 사용 시간을 쓰는 중인 배정은 건너뛴다. 메모리의 시각이 아직 첫 쓰기의 것이라, 여기서 반납하면
        // 다시 센 시각이 파일에 적히고도 요소가 그보다 일찍 돌아간다. 쓰기가 끝나면 다음 차례에 본다.
        let released = self.release_after(
            |_| {},
            |a| !a.recounting && matches!(&a.owner, Owner::Terminal(t) if !terminal_alive(t, now)),
        );
        for (pool, id) in released {
            tracing::info!(
                "pool '{pool}': element '{id}' returned, its holder ended or its time ran out"
            );
        }
    }

    /// 저장된 배정 표를 지금 읽는다. 터미널의 배정을 되살렸으면 그 수명을 살피는 스레드가 여기서 뜬다
    /// ([`Self::state`]). 호스트가 뜰 때 부른다. 부르지 않으면 풀을 처음 쓸 때 읽는다.
    pub fn watch_restored(&self) {
        drop(self.state());
    }

    /// 터미널 주인을 살피는 스레드를 띄운다. 관리자가 모두 사라지면 끝난다.
    pub(super) fn start_reaper(&self) {
        let mut state = self.state();
        Self::spawn_reaper(&self.inner, &mut state);
    }

    /// [`Self::start_reaper`] 의 본체. 상태를 쥔 채로 부른다. 저장된 터미널 배정을 되살린 자리에서도 부른다.
    pub(super) fn spawn_reaper(inner: &Arc<Inner>, state: &mut State) {
        if state.reaper {
            return;
        }
        let inner = Arc::downgrade(inner);
        let spawned = std::thread::Builder::new()
            .name("agent-pool-reaper".into())
            .spawn(move || {
                loop {
                    tasty_utils::time::sleep(REAP_INTERVAL);
                    let Some(inner) = inner.upgrade() else {
                        return;
                    };
                    PoolManager { inner }.reap();
                }
            });
        match spawned {
            Ok(_) => state.reaper = true,
            Err(e) => tracing::warn!("pool reaper thread not started: {e}"),
        }
    }
}
