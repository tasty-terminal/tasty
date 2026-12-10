//! 설정의 장비 예산(`agent.budget_*`)을 task runtime 의 장부 판정에 넣는다.

use tasty_agent::budget::Budget;
use tasty_settings::AgentSettings;

pub(crate) fn budget(settings: &AgentSettings) -> Budget {
    Budget {
        cpu_millis: settings.budget_cpu_millicores,
        memory_mib: settings.budget_memory_mib,
    }
}

/// 러너 스레드와 IPC 가 읽는 예산을 설정 값으로 바꾼다. 이미 승인된 예약은 그대로 둔다.
pub(crate) fn apply(core: &crate::app::services::AppServices, settings: &tasty_settings::Settings) {
    core.tasks.budget().set_budget(budget(&settings.agent));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 설정 크레이트는 저장소 크레이트에 의존하지 않아 같은 상한을 따로 둔다.
    #[test]
    fn the_settings_cap_matches_the_ledger_units() {
        assert_eq!(
            tasty_settings::MAX_BUDGET_CPU_MILLICORES,
            tasty_agent::budget::units::MAX_CPU_MILLIS
        );
        assert!(budget(&AgentSettings::default()).is_unlimited());
    }
}
