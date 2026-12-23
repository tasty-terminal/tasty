//! 머신의 Tasty 로 가는 통로와, 그 머신이 지금 얼마나 쓰이고 있는지.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tasty_remote::browse::Forwarding;

/// 머신 하나의 Tasty 로 열린 통로. 살아 있는 동안 터널을 쥐고, 버리면 닫는다.
///
/// 여는 것과 요청 모두 블로킹이다(SSH, 소켓). 이벤트 루프에서 직접 부르지 않는다.
pub struct Link {
    /// SSH 터널. loopback 포트로 바로 닿는 프로필이면 없다.
    _tunnel: Option<Forwarding>,
    port: u16,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link")
            .field("port", &self.port)
            .field("tunnel", &self._tunnel.is_some())
            .finish()
    }
}

impl Link {
    /// `tasty-attach` 프로필로 통로를 연다. 프로필과 passkey 는 지금 저장된 것을 읽는다.
    pub fn open(profile: &str) -> Result<Self> {
        let (target, remote_tasty, port_mode, port_file) =
            tasty_remote::browse::resolve_connection_spec(profile)?;
        let (tunnel, port) = tasty_remote::browse::resolve_endpoint(
            &target,
            &remote_tasty,
            &port_mode,
            port_file.as_deref(),
        )?;
        Ok(Self {
            _tunnel: tunnel,
            port,
        })
    }

    /// 이 머신의 포트로 바로 여는 통로.
    pub fn loopback(port: u16) -> Self {
        Self {
            _tunnel: None,
            port,
        }
    }

    /// JSON-RPC 요청 하나를 보내고 결과를 받는다. 오류 응답은 `Err` 다.
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        tasty_remote::browse::probe_method(
            tasty_remote::browse::RpcTarget::forwarded(self.port, self._tunnel.as_ref()),
            method,
            params,
        )
    }

    /// JSON-RPC 요청 하나를 보낸다. `key` 는 같은 요청을 다시 보낼 때 그 머신이 한 번만 실행하게 하는
    /// 멱등 키다. 그 머신이 오류로 답한 것([`CallError::Refused`])과 답을 받지 못한 것
    /// ([`CallError::Unreachable`])을 구분한다.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        key: Option<&str>,
    ) -> Result<Value, CallError> {
        use tasty_remote::browse::RequestError;
        tasty_remote::browse::request(
            tasty_remote::browse::RpcTarget::forwarded(self.port, self._tunnel.as_ref()),
            method,
            params,
            key,
        )
        .map_err(|error| match error {
            RequestError::Refused {
                code,
                message,
                data,
            } => CallError::Refused {
                code,
                message,
                data,
            },
            RequestError::Unanswered(why) => CallError::Unreachable(format!("{why:#}")),
        })
    }

    /// 그 머신의 예산 장부에서 한도와 지금 쓰는 양을 읽는다.
    pub fn capacity(&self) -> Result<Capacity> {
        let view = self.call("agent.budget_list", serde_json::json!({}))?;
        serde_json::from_value(view).context("agent.budget_list answered an unexpected shape")
    }
}

/// [`Link::request`] 의 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// 그 머신의 Tasty 가 오류로 답했다. 실행됐는지, 다시 보내도 되는지는 코드와 `data` 가 정한다.
    Refused {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    /// 그 머신에 닿지 않았다. 아무것도 실행되지 않았고 그대로 다시 보내도 된다.
    NotSent(String),
    /// 답을 받지 못했다(접속 실패, 시간 초과, 읽을 수 없는 답). 요청이 실행됐는지는 알 수 없다.
    Unreachable(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused { code, message, .. } => write!(f, "refused (code {code}): {message}"),
            Self::NotSent(why) => write!(f, "not sent: {why}"),
            Self::Unreachable(why) => write!(f, "unreachable: {why}"),
        }
    }
}

impl std::error::Error for CallError {}

/// CPU(1/1000 코어)와 메모리(MiB)의 양.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub cpu_millis: u32,
    #[serde(default)]
    pub memory_mib: u32,
}

/// 한도. 없는 축은 제한이 없다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millis: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<u32>,
}

/// 머신 하나의 한도와 지금 쓰는 양.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capacity {
    /// 예산 한도.
    #[serde(default, rename = "budget")]
    pub limit: Limit,
    /// 대기열을 거쳐 승인된 양.
    #[serde(default)]
    pub used: Usage,
    /// 대기열 밖에서 직접 예약한 양.
    #[serde(default)]
    pub direct: Usage,
}

impl Capacity {
    /// 요청을 더 받은 뒤 남는 양의 비율(0.0~1.0). 두 축 가운데 더 빠듯한 쪽이다. 한도가 없는 축은
    /// 1.0 으로 치고, 요청이 한도를 넘는 축이 있으면 `None` 이다.
    pub fn headroom_after(&self, request: Usage) -> Option<f64> {
        let axis = |limit: Option<u32>, used: u32, direct: u32, want: u32| match limit {
            None => Some(1.0),
            Some(limit) => {
                let taken = u64::from(used) + u64::from(direct) + u64::from(want);
                (taken <= u64::from(limit) && limit > 0)
                    .then(|| (f64::from(limit) - taken as f64) / f64::from(limit))
                    .or((limit == 0 && taken == 0).then_some(0.0))
            }
        };
        let cpu = axis(
            self.limit.cpu_millis,
            self.used.cpu_millis,
            self.direct.cpu_millis,
            request.cpu_millis,
        )?;
        let memory = axis(
            self.limit.memory_mib,
            self.used.memory_mib,
            self.direct.memory_mib,
            request.memory_mib,
        )?;
        Some(cpu.min(memory))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_reads_the_budget_view_and_ignores_the_rest() {
        let view = serde_json::json!({
            "budget": {"cpu_millis": 8000},
            "used": {"cpu_millis": 2000, "memory_mib": 512},
            "direct": {"cpu_millis": 1000, "memory_mib": 0},
            "pressure": "ok", "entries": [],
        });
        let capacity: Capacity = serde_json::from_value(view).unwrap();
        assert_eq!(capacity.limit.cpu_millis, Some(8000));
        assert_eq!(capacity.limit.memory_mib, None);
        assert_eq!(capacity.used.memory_mib, 512);
        // 8000 가운데 2000 + 1000 + 1000 을 쓰면 절반이 남는다. 메모리는 한도가 없다.
        let left = capacity.headroom_after(Usage {
            cpu_millis: 1000,
            memory_mib: 4096,
        });
        assert_eq!(left, Some(0.5));
    }

    #[test]
    fn a_request_over_the_limit_has_no_headroom() {
        let capacity = Capacity {
            limit: Limit {
                cpu_millis: Some(4000),
                memory_mib: Some(1024),
            },
            used: Usage {
                cpu_millis: 3000,
                memory_mib: 0,
            },
            direct: Usage::default(),
        };
        assert_eq!(
            capacity.headroom_after(Usage {
                cpu_millis: 2000,
                memory_mib: 0
            }),
            None
        );
        assert_eq!(
            capacity.headroom_after(Usage {
                cpu_millis: 0,
                memory_mib: 2048
            }),
            None
        );
        // 더 빠듯한 축이 답이다: CPU 0.0, 메모리 0.5.
        assert_eq!(
            capacity.headroom_after(Usage {
                cpu_millis: 1000,
                memory_mib: 512
            }),
            Some(0.0)
        );
    }
}
