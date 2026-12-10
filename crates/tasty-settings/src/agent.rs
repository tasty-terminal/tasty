//! agent 협업 설정. 지금은 장비 예산 두 축이다.
//!
//! 장비 예산은 사용자나 사용자가 쓰는 agent 가 직접 적는다. 없으면 그 축은 제한이 없다(기본).
//! 단위는 장부와 같은 밀리코어와 MiB 다. 문자열 형식(`"2"`, `"9Gi"`)은 `tasty agent budget-set` 이
//! 내림으로 바꿔 넣는다. 숫자 상한은 `tasty_agent::budget::units` 와 같아야 하고 루트 패키지 시험이
//! 두 쪽을 대조한다(이 크레이트는 저장소 크레이트에 의존하지 않는다).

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
}

impl AgentSettings {
    pub fn validate(&self) -> Result<(), String> {
        match self.budget_cpu_millicores {
            Some(c) if c > MAX_BUDGET_CPU_MILLICORES => Err(format!(
                "agent.budget_cpu_millicores {c} is above {MAX_BUDGET_CPU_MILLICORES}"
            )),
            _ => Ok(()),
        }
    }

    /// 설정 파일의 값이 검사를 통과하지 못하면 CPU 축을 비운다(제한 없음).
    pub(crate) fn normalize(&mut self, changed: &mut bool) {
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
        };
        assert!(s.validate().is_err());
        let mut changed = false;
        s.normalize(&mut changed);
        assert!(changed);
        assert_eq!(s.budget_cpu_millicores, None);
        assert_eq!(s.budget_memory_mib, Some(1));
    }
}
