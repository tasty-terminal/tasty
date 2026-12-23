//! 맡긴 실행을 지켜보는 동안 맡은 머신의 러너를 켤 때를 정한다.
//!
//! Tasty 가 다시 시작하면 러너는 저절로 켜지지 않는다. 그래서 러너를 켠 호스트의 instance id 를 맡긴 곳과
//! 함께 적어 두고, 지금 호스트의 id 가 다를 때만 다시 켠다. 같은 주소에서 빠르게 다시 뜬 호스트도 알아보고,
//! 사람이 멈춘 러너를 접속이 끊겼다 이어졌다는 이유로 켜지 않는다.

use std::cell::RefCell;

use tasty_network_nodes::placement::Failure;

use super::Placed;
use super::machine::{Node, instance, start_runner};

#[derive(Default)]
pub(super) struct RunnerWatch {
    /// 마지막에 경고한 사유. 같은 사유를 되풀이해 남기지 않는다.
    told: RefCell<Option<String>>,
}

impl RunnerWatch {
    /// 러너가 있어야 나아가는 실행을 보았다. 러너를 켰으면 켠 호스트를 적은 자리를 돌려준다. 실패하면 다음에
    /// 상태를 물을 때 다시 한다.
    pub(super) fn keep(&self, node: &Node, at: &Placed) -> Option<Placed> {
        match restart_if_replaced(node, at) {
            Ok(started) => {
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
}

fn restart_if_replaced(node: &Node, at: &Placed) -> Result<Option<Placed>, Failure> {
    let now = instance(node)?;
    if now == at.runner_on {
        return Ok(None);
    }
    start_runner(node)?;
    Ok(Some(Placed {
        runner_on: now,
        ..at.clone()
    }))
}
