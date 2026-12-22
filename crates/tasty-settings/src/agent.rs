//! agent 협업 설정. 장비 예산 두 축과 세션 종류별 사용량 값이다.
//!
//! 장비 예산은 사용자나 사용자가 쓰는 agent 가 직접 적는다. 없으면 그 축은 제한이 없다(기본).
//! 단위는 장부와 같은 밀리코어와 MiB 다. 문자열 형식(`"2"`, `"9Gi"`)은 `tasty agent budget-set` 이
//! 내림으로 바꿔 넣는다. 숫자 상한은 `tasty_agent::budget::units` 와 같아야 하고 루트 패키지 시험이
//! 두 쪽을 대조한다(이 크레이트는 저장소 크레이트에 의존하지 않는다).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// CPU 예산 값 하나의 상한(밀리코어, 1,000 코어).
pub const MAX_BUDGET_CPU_MILLICORES: u32 = 1_000_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    /// 장비 예산의 CPU 축(밀리코어). 없으면 제한 없음.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_cpu_millicores: Option<u32>,
    /// 장비 예산의 메모리 축(MiB). 없으면 제한 없음.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_memory_mib: Option<u32>,
    /// 대기열 밖에서 뜬 세션 하나가 장부에서 차지하는 양. 키는 세션 종류(provider namespace,
    /// `claude`·`codex` 등)다. 적지 않은 종류는 0 이고 장부에는 개수만 보인다.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub budget_sessions: BTreeMap<String, SessionBudget>,
    /// 이름 붙인 한도. 키는 한도 이름이고 값은 이 머신에서 그 이름으로 동시에 쓸 수 있는 전체 양이다.
    /// task 는 `metadata.resources.limits` 에 쓰는 양을 적는다. 적지 않은 이름은 이 머신에 없는 한도다.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub budget_limits: BTreeMap<String, u32>,
}

/// 세션 종류 하나의 사용량 값. 단위는 예산과 같다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionBudget {
    pub cpu_millicores: u32,
    pub memory_mib: u32,
}

impl SessionBudget {
    pub fn is_zero(&self) -> bool {
        self.cpu_millicores == 0 && self.memory_mib == 0
    }
}

/// 한도 이름 하나의 길이 상한. `tasty_agent::budget::units` 와 같아야 하고 루트 패키지 시험이 대조한다.
pub const MAX_BUDGET_LIMIT_NAME_LEN: usize = 64;

/// 한도 이름: 소문자·숫자·`_`·`-`.
pub fn limit_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_BUDGET_LIMIT_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

impl AgentSettings {
    pub fn validate(&self) -> Result<(), String> {
        if let Some((kind, s)) = self
            .budget_sessions
            .iter()
            .find(|(_, s)| s.cpu_millicores > MAX_BUDGET_CPU_MILLICORES)
        {
            return Err(format!(
                "agent.budget_sessions.{kind}.cpu_millicores {} is above {MAX_BUDGET_CPU_MILLICORES}",
                s.cpu_millicores
            ));
        }
        if let Some((name, _)) = self
            .budget_limits
            .iter()
            .find(|(name, total)| !limit_name_ok(name) || **total == 0)
        {
            return Err(format!(
                "agent.budget_limits.{name} needs a name of lowercase letters, digits, '_' and '-' \
                 and a whole number above 0"
            ));
        }
        match self.budget_cpu_millicores {
            Some(c) if c > MAX_BUDGET_CPU_MILLICORES => Err(format!(
                "agent.budget_cpu_millicores {c} is above {MAX_BUDGET_CPU_MILLICORES}"
            )),
            _ => Ok(()),
        }
    }

    /// 설정 파일의 값이 검사를 통과하지 못하면 CPU 축을 비운다(제한 없음).
    pub(crate) fn normalize(&mut self, changed: &mut bool) {
        if self
            .budget_sessions
            .values()
            .any(|s| s.cpu_millicores > MAX_BUDGET_CPU_MILLICORES)
        {
            tracing::warn!(
                "agent.budget_sessions has a CPU value above the cap → those are cleared"
            );
            for s in self.budget_sessions.values_mut() {
                if s.cpu_millicores > MAX_BUDGET_CPU_MILLICORES {
                    s.cpu_millicores = 0;
                }
            }
            *changed = true;
        }
        let before = self.budget_limits.len();
        self.budget_limits
            .retain(|name, total| limit_name_ok(name) && *total > 0);
        if self.budget_limits.len() != before {
            tracing::warn!("agent.budget_limits has an invalid name or a 0 → those are dropped");
            *changed = true;
        }
        if let Err(e) = self.validate() {
            tracing::warn!("{e} → the CPU budget is cleared");
            self.budget_cpu_millicores = None;
            *changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_keys_round_trip_and_default_to_unlimited() {
        let empty: AgentSettings = toml::from_str("").unwrap();
        assert_eq!(empty, AgentSettings::default());
        let set: AgentSettings =
            toml::from_str("budget_cpu_millicores = 8000\nbudget_memory_mib = 32768\n").unwrap();
        assert_eq!(set.budget_cpu_millicores, Some(8000));
        assert_eq!(set.budget_memory_mib, Some(32768));
        assert_eq!(toml::to_string(&AgentSettings::default()).unwrap(), "");
    }

    #[test]
    fn a_cpu_budget_above_the_cap_is_cleared_on_load() {
        let mut s = AgentSettings {
            budget_cpu_millicores: Some(MAX_BUDGET_CPU_MILLICORES + 1),
            budget_memory_mib: Some(1),
            ..Default::default()
        };
        assert!(s.validate().is_err());
        let mut changed = false;
        s.normalize(&mut changed);
        assert!(changed);
        assert_eq!(s.budget_cpu_millicores, None);
        assert_eq!(s.budget_memory_mib, Some(1));
    }

    #[test]
    fn limits_are_read_by_name_and_an_invalid_entry_is_dropped_on_load() {
        let mut set: AgentSettings =
            toml::from_str("[budget_limits]\nbuild_run = 2\nBad = 3\nzero = 0\n").unwrap();
        assert!(set.validate().is_err());
        let mut changed = false;
        set.normalize(&mut changed);
        assert!(changed);
        assert_eq!(
            set.budget_limits,
            BTreeMap::from([("build_run".to_string(), 2)])
        );
        assert!(set.validate().is_ok());
    }

    #[test]
    fn session_amounts_are_read_by_kind_and_an_oversized_cpu_value_is_cleared() {
        let mut set: AgentSettings = toml::from_str(
            "[budget_sessions.claude]\ncpu_millicores = 500\nmemory_mib = 1024\n\
             [budget_sessions.codex]\ncpu_millicores = 2000000\n",
        )
        .unwrap();
        assert_eq!(
            set.budget_sessions["claude"],
            SessionBudget {
                cpu_millicores: 500,
                memory_mib: 1024
            }
        );
        assert!(set.validate().is_err());
        let mut changed = false;
        set.normalize(&mut changed);
        assert!(changed);
        assert!(set.budget_sessions["codex"].is_zero());
        assert_eq!(set.budget_sessions["claude"].cpu_millicores, 500);
        assert!(set.validate().is_ok());
    }
}
