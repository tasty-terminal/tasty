//! 맡긴 실행을 지켜보는 동안 맡은 머신의 러너를 켤 때를 정한다.
//!
//! Tasty 가 다시 시작하면 러너는 저절로 켜지지 않는다. 그래서 러너를 켠 호스트의 instance id 를 맡긴 곳과
//! 함께 적어 두고, 지금 호스트의 id 가 다를 때만 다시 켠다. 같은 주소에서 빠르게 다시 뜬 호스트도 알아보고,
//! 사람이 멈춘 러너를 접속이 끊겼다 이어졌다는 이유로 켜지 않는다.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use tasty_machines::CallError;

use super::machine::{Reach, instance, start_runner};
use super::{Placed, RETRY_EVERY};

#[derive(Default)]
pub(super) struct RunnerWatch {
    /// 새로 접속한 뒤 아직 확인하지 않았다.
    reconnected: Cell<bool>,
    /// 다음에 확인할 때.
    pub(super) next: Cell<Option<Instant>>,
    /// 마지막에 경고한 사유. 같은 사유를 되풀이해 남기지 않는다.
    told: RefCell<Option<String>>,
}

impl RunnerWatch {
    pub(super) fn reconnected(&self) {
        self.reconnected.set(true);
        self.next.set(None);
    }

    /// 러너가 있어야 나아가는 실행을 보았다. 러너를 켰으면 켠 호스트를 적은 자리를 돌려준다. 확인은
    /// [`RETRY_EVERY`] 마다 하고, 실패하면 그 뒤에 다시 한다.
    pub(super) fn keep(&self, link: &Reach, at: &Placed) -> Option<Placed> {
        if self.next.get().is_some_and(|next| Instant::now() < next) {
            return None;
        }
        self.next.set(Some(Instant::now() + RETRY_EVERY));
        match self.restart_if_replaced(link, at) {
            Ok(started) => {
                self.reconnected.set(false);
                self.told.replace(None);
                started
            }
            Err(error) => {
                let why = error.to_string();
                if self.told.borrow().as_ref() != Some(&why) {
                    tracing::warn!("the runner of machine {} not started: {why}", at.machine);
                    self.told.replace(Some(why));
                }
                None
            }
        }
    }

    fn restart_if_replaced(&self, link: &Reach, at: &Placed) -> Result<Option<Placed>, CallError> {
        let now = instance(link)?;
        // id 를 주지 않는 호스트는 다시 시작했는지 알 수 없어, 새로 접속했을 때 한 번 켠다.
        let same = match (&now, &at.runner_on) {
            (None, None) => !self.reconnected.get(),
            (now, before) => now == before,
        };
        if same {
            return Ok(None);
        }
        start_runner(link, at.workspace_id)?;
        Ok(Some(Placed {
            runner_on: now,
            ..at.clone()
        }))
    }
}
