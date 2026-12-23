//! 대기열 밖에서 뜬 세션을 장부에 반영하는 길.
//!
//! 메인 루프는 세션이 열리고 닫힌 것만 알린다(쓰기를 기다리지 않는다). 알림은 순서대로 쌓이고,
//! 장부를 쓰는 쪽(runner tick, 예산 IPC)이 자기 쓰기 안에서 쌓인 알림을 처음부터 모두 반영한다.
//! 쓰기가 확정된 뒤에만 반영한 알림을 지우므로, 저장에 실패해 본문이 다시 돌아도 알림을 잃지 않는다.
//! 같은 알림을 다시 반영해도 결과가 같다(열기는 같은 세대가 있으면 그대로 두고, 닫기는 없으면
//! 아무것도 지우지 않는다).

use std::collections::{BTreeMap, HashMap, VecDeque};

use tasty_agent::budget::{Amount, Context, Ledger, direct};

use super::{BudgetRuntime, lock};

#[derive(Debug, Clone, PartialEq, Eq)]
enum SessionEvent {
    Opened {
        surface: u32,
        generation: String,
        kind: Option<String>,
        amount: Amount,
    },
    Closed {
        surface: u32,
    },
    /// 재시작 뒤 남아 있는 surface 전부.
    Survivors(Vec<u32>),
}

/// 쌓인 알림과 종류별 세션 사용량 값.
#[derive(Default)]
pub(super) struct Sessions {
    next_seq: u64,
    pending: VecDeque<(u64, SessionEvent)>,
    amounts: HashMap<String, Amount>,
    /// 이 실행에서 열린 것을 본 세션의 surface 와 종류. 사용량을 잴 대상을 고르는 데만 쓴다(장부가
    /// 아니다). 재시작 전에 열린 세션은 다시 열리기 전까지 없다.
    live: HashMap<u32, String>,
}

impl Sessions {
    fn push(&mut self, event: SessionEvent) {
        self.next_seq += 1;
        self.pending.push_back((self.next_seq, event));
    }
}

impl BudgetRuntime {
    /// 세션 종류(provider namespace)별 사용량 값. 설정이 바뀌면 App 이 넣는다. 이미 뜬 세션의 항목은
    /// 뜰 때 값 그대로 둔다.
    pub fn set_session_amounts(&self, amounts: HashMap<String, Amount>) {
        lock(&self.sessions).amounts = amounts;
    }

    /// 사용량 값을 정한 종류 전부.
    pub fn session_amounts(&self) -> BTreeMap<String, Amount> {
        let sessions = lock(&self.sessions);
        let amounts = sessions.amounts.iter();
        amounts
            .map(|(kind, amount)| (kind.clone(), *amount))
            .collect()
    }

    /// 그 종류 세션 하나의 사용량 값. 적지 않은 종류는 0 이다(장부에는 개수만 보인다).
    pub fn session_amount(&self, kind: &str) -> Amount {
        lock(&self.sessions)
            .amounts
            .get(kind)
            .copied()
            .unwrap_or_default()
    }

    /// provider 플러그인이 surface 를 만들었거나 그 PTY 를 바꿨다. `generation` 은 spawn 응답에 실은
    /// 세대 표지와 같은 값이다.
    pub fn session_opened(&self, surface: u32, generation: String, kind: Option<String>) {
        let mut s = lock(&self.sessions);
        let amount = kind
            .as_deref()
            .and_then(|k| s.amounts.get(k).copied())
            .unwrap_or_default();
        match &kind {
            Some(kind) => s.live.insert(surface, kind.clone()),
            None => s.live.remove(&surface),
        };
        s.push(SessionEvent::Opened {
            surface,
            generation,
            kind,
            amount,
        });
    }

    /// surface 가 없어졌다. 세션 항목이 없는 surface 면 반영 때 아무것도 지우지 않는다.
    pub fn session_closed(&self, surface: u32) {
        let mut s = lock(&self.sessions);
        s.live.remove(&surface);
        s.push(SessionEvent::Closed { surface });
    }

    /// 이 실행에서 열린 것을 본, 지금 떠 있는 세션의 `(surface, 종류)`.
    pub fn live_sessions(&self) -> Vec<(u32, String)> {
        let s = lock(&self.sessions);
        s.live
            .iter()
            .map(|(id, kind)| (*id, kind.clone()))
            .collect()
    }

    /// 재시작 뒤 남아 있는 surface 전부를 알린다. 그 밖의 세션 항목은 지운다.
    pub fn sessions_survived(&self, surfaces: Vec<u32>) {
        lock(&self.sessions).push(SessionEvent::Survivors(surfaces));
    }

    /// 반영하지 않은 알림이 있는가.
    pub fn has_pending_sessions(&self) -> bool {
        !lock(&self.sessions).pending.is_empty()
    }

    /// 쌓인 알림을 처음부터 모두 장부에 반영하고 마지막 순번을 돌려준다. 장부 쓰기 본문 안에서
    /// 부른다. 쓰기가 확정되면 그 순번으로 [`Self::confirm_sessions`] 를 부른다.
    pub fn apply_sessions(&self, ledger: &mut Ledger, ctx: &Context<'_>) -> u64 {
        let pending: Vec<(u64, SessionEvent)> =
            lock(&self.sessions).pending.iter().cloned().collect();
        let mut last = 0;
        for (seq, event) in pending {
            last = seq;
            match event {
                SessionEvent::Opened {
                    surface,
                    generation,
                    kind,
                    amount,
                } => {
                    direct::open(
                        ledger,
                        surface,
                        &generation,
                        kind.as_deref(),
                        amount,
                        ctx.now_ms,
                    );
                }
                SessionEvent::Closed { surface } => {
                    direct::close(ledger, surface, None, ctx);
                }
                SessionEvent::Survivors(surfaces) => {
                    direct::retain_surfaces(ledger, &|s| surfaces.contains(&s));
                }
            }
        }
        last
    }

    /// `seq` 까지의 알림이 저장됐다.
    pub fn confirm_sessions(&self, seq: u64) {
        let mut s = lock(&self.sessions);
        while s.pending.front().is_some_and(|(n, _)| *n <= seq) {
            s.pending.pop_front();
        }
    }
}

/// runner 가 쌓인 세션 알림을 장부에 쓴다. 쓸 것이 없으면 저장소에 가지 않는다.
pub(crate) fn flush(ctx: &crate::runner_host::RunnerContext) {
    let runtime = ctx.budget.clone();
    if !runtime.has_pending_sessions() {
        return;
    }
    let rt = runtime.clone();
    let res = ctx.with_memory(move |mem| {
        let snap = rt.snapshot(crate::runner_host::now_ms());
        super::transact(mem, |l| rt.apply_sessions(l, &snap.context()))
    });
    match res {
        Ok(seq) => runtime.confirm_sessions(seq),
        Err(e) => tracing::warn!("budget session entries not stored, retried next tick: {e}"),
    }
}
