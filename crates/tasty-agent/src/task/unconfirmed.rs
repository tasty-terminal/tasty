//! 다른 머신에 맡긴 실행이 끝나지 않은 채 새로 시작한 회차. 실행을 확인하지 못했거나, 맡은 머신이 멈췄다.
//!
//! 원래 실행이 있는지, 시작했는지, 어떻게 끝났는지 확인할 수 없으면 그 회차를 여기에 남기고 같은 실행의 다음
//! 회차를 연다([`super::TaskStore::reopen_unconfirmed`]). 실행은 끝난 적이 없으므로 요청한 쪽은 끝났다는
//! 알림을 받지 않고 계속 기다린다.

use serde::{Deserialize, Serialize};

/// 실행을 확인하지 못한 회차가 실패한 이유로 적는 이름.
pub const RUN_UNCONFIRMED: &str = "run_unconfirmed";

/// 맡은 머신이 실행을 멈췄고 그 정리까지 확인한 회차가 실패한 이유로 적는 이름.
pub const RUN_STOPPED: &str = "run_stopped";

/// 실행을 시작했는지 모르는 채 호스트가 꺼진 task 의 결과 불명 사유 머리말. 맡긴 쪽이 이것으로
/// [`UnconfirmedCause::StartUnknown`] 을 가려낸다.
pub const RUN_START_UNKNOWN: &str = "run_start_unknown";

/// 새로 시작한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnconfirmedCause {
    /// 맡은 머신에 그 실행의 기록이 없고, 올라오는 중인 결과도 없다.
    NoRecord,
    /// 맡은 머신이 실행을 시작했는지 모른다.
    StartUnknown,
    /// 맡은 머신에서 실행이 끝났지만 그 결과를 알 수 없다.
    ResultLost,
    /// 맡은 머신이 이어서 하지 않기로 하고 멈췄다. 앞 실행이 끝난 것을 확인한 것이다.
    Stopped,
    /// 멈추고 새로 시작해야 하는데 맡은 머신에 닿을 길이 없어, 앞 실행이 멈춘 것을 확인하지 못했다.
    StopUnconfirmed,
}

impl UnconfirmedCause {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoRecord => "no_record",
            Self::StartUnknown => "start_unknown",
            Self::ResultLost => "result_lost",
            Self::Stopped => "stopped",
            Self::StopUnconfirmed => "stop_unconfirmed",
        }
    }

    /// 회차가 실패한 이유로 적는 이름.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Stopped => RUN_STOPPED,
            Self::NoRecord | Self::StartUnknown | Self::ResultLost | Self::StopUnconfirmed => {
                RUN_UNCONFIRMED
            }
        }
    }
}

/// 새로 시작하기로 확정한 실행. 회차를 지켜보던 쪽이 낸다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnconfirmedRun {
    /// 맡은 머신의 기기 ID 와 이름.
    pub device_id: String,
    pub machine: String,
    pub cause: UnconfirmedCause,
}

/// 새로 시작하려고 실패로 적은 회차 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnconfirmedAttempt {
    pub attempt_id: String,
    pub number: u32,
    pub started_at: u64,
    pub finished_at: u64,
    /// [`UnconfirmedCause::reason`] 이다.
    pub reason: String,
    pub cause: UnconfirmedCause,
    pub device_id: String,
    pub machine: String,
}
