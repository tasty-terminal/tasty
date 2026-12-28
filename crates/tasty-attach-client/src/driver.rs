//! Commands for the host after an attach transport settles.
use crate::{ConnectionEpoch, SessionState, transport_end::EndReason};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    None,
    Stop,
    Resync,
    Reconnect,
    Cleanup,
}

pub struct Driver {
    pub phase: SessionState,
    pub resync_released: bool,
    pub reconnect: bool,
}

impl Driver {
    pub fn ended(&self, reason: EndReason) -> Command {
        if self.phase != SessionState::Connected {
            Command::None
        } else if reason == EndReason::Forced {
            Command::Stop
        } else if self.resync_released {
            Command::Resync
        } else if self.reconnect {
            Command::Reconnect
        } else {
            Command::Cleanup
        }
    }
    pub fn observe(&self, current: &ConnectionEpoch, end: Option<&mut ObservedEnd>) -> Command {
        let Some(end) = end.filter(|e| !e.routed && e.epoch.same(current)) else {
            return Command::None;
        };
        end.routed = true;
        self.ended(end.reason)
    }
}

#[test]
fn stale_or_repeated_ends_do_not_affect_a_replacement() {
    let d = Driver {
        phase: SessionState::Connected,
        resync_released: true,
        reconnect: true,
    };
    let epoch = ConnectionEpoch::new();
    let mut e = ObservedEnd {
        epoch: epoch.clone(),
        reason: EndReason::Forced,
        routed: false,
        resync_discarded: false,
    };
    assert_eq!(
        d.observe(&ConnectionEpoch::new(), Some(&mut e)),
        Command::None
    );
    assert_eq!(d.observe(&epoch, Some(&mut e)), Command::Stop);
    assert_eq!(d.observe(&epoch, Some(&mut e)), Command::None);
    assert_eq!(d.ended(EndReason::Lost), Command::Resync);
}
/// 관측·설치 단계가 정한 멈춤. 정한 순간의 전송에 묶인다.
#[derive(Clone)]
pub struct DeferredStop {
    pub epoch: ConnectionEpoch,
    /// 멈춤을 미룬 동안 그 행에 명시적 연결이 왔다. 처리 단계는 멈춤을 적용한 뒤 그 연결을 잇는다.
    /// 이 멈춤의 일부라 멈춤이 끝나거나 새 멈춤으로 바뀌면 함께 사라진다.
    pub connect_after: bool,
    /// 그 명시적 연결이 고른 대상을 보여 준 원격 인스턴스 ID. 원격 팝업의 선택에만 있고, 의사와 함께 사라진다.
    pub expect_instance: Option<String>,
}

impl DeferredStop {
    pub fn new(epoch: ConnectionEpoch) -> Self {
        Self {
            epoch,
            connect_after: false,
            expect_instance: None,
        }
    }

    /// 이 멈춤이 `epoch` 전송의 것인지.
    pub fn is_for(&self, epoch: &ConnectionEpoch) -> bool {
        self.epoch.same(epoch)
    }
}

/// 회차 관측이 기록한 전송의 끝.
#[derive(Clone)]
pub struct ObservedEnd {
    pub epoch: ConnectionEpoch,
    pub reason: crate::transport_end::EndReason,
    /// 처리 단계가 이 끝을 이미 분류했다. 같은 끝을 다시 분류하지 않는다.
    pub routed: bool,
    /// 이 끝으로 시작한 재동기화의 연결 시도를 설치 단계가 낡음으로 버렸다. 처리 단계가 같은 회차의 이벤트를
    /// 적용한 뒤 재동기화를 끝낸다(저장 행은 재연결, 에이전트 mirror는 정리). 닫기 회신이 있을 수 있는 이벤트가
    /// 남으면 다음 회차로 넘긴다. 새 전송을 설치하면 끝 기록과 함께 사라지고, 사용자가 연결을 놓으면 지운다.
    pub resync_discarded: bool,
}
