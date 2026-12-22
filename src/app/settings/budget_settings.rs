//! 설정의 장비 예산(`agent.budget_*`)을 task runtime 의 장부 판정에 넣는다.

use tasty_agent::budget::Budget;
use tasty_settings::AgentSettings;

pub(crate) fn budget(settings: &AgentSettings) -> Budget {
    Budget {
        cpu_millis: settings.budget_cpu_millicores,
        memory_mib: settings.budget_memory_mib,
    }
}

/// 러너 스레드와 IPC 가 읽는 예산을 설정 값으로 바꾼다. 이미 승인된 예약은 그대로 둔다. 메모리 압박
/// 보류를 위해 이 장비의 측정기도 넣는다(시작과 설정 적용마다 같은 값이다).
pub(crate) fn apply(core: &crate::app::services::AppServices, settings: &tasty_settings::Settings) {
    let rt = core.tasks.budget();
    rt.set_budget(budget(&settings.agent));
    rt.set_limits(settings.agent.budget_limits.clone());
    rt.set_session_amounts(
        settings
            .agent
            .budget_sessions
            .iter()
            .map(|(kind, s)| {
                let amount = tasty_agent::budget::Amount {
                    cpu_millis: s.cpu_millicores,
                    memory_mib: s.memory_mib,
                };
                (kind.clone(), amount)
            })
            .collect(),
    );
    rt.set_probe(std::sync::Arc::new(
        tasty_task_runtime::budget::SystemMemory,
    ));
    publish_instance(!budget(&settings.agent).is_unlimited());
}

/// 이 인스턴스를 장비 등록부에 올리거나(예산이 있을 때) 내린다. 등록부를 쓸 수 없으면 다른 인스턴스가
/// 이 인스턴스를 보지 못할 뿐이라 기록만 남긴다.
fn publish_instance(budget_set: bool) {
    use tasty_agent::budget::instances;
    // 시험 프로세스는 이 장비의 등록부를 건드리지 않는다.
    if cfg!(test) {
        return;
    }
    let Some(dir) = instances::registry_dir() else {
        return;
    };
    let pid = std::process::id();
    let record = instances::InstanceRecord {
        pid,
        start: tasty_agent::platform::process_start::start_time(pid),
        home: tasty_utils::path::tasty_home()
            .map(|home| home.display().to_string())
            .unwrap_or_default(),
    };
    if let Err(error) = instances::publish(&dir, &record, budget_set) {
        tracing::warn!(%error, "budget instance registry: cannot write this instance's record");
    }
}

/// 종료할 때 이 인스턴스의 등록부 기록을 지운다. 화면 없는 빌드는 종료 처리 단계가 없어 기록을 남기고,
/// 다음에 읽는 인스턴스가 끝난 프로세스의 기록으로 지운다.
#[cfg(feature = "gui")]
pub(crate) fn withdraw_instance() {
    use tasty_agent::budget::instances;
    if let Some(dir) = instances::registry_dir() {
        instances::withdraw(&dir, std::process::id());
    }
}

/// 이 장비에서 예산을 설정해 도는 다른 Tasty 인스턴스.
pub(crate) fn other_instances() -> Vec<tasty_agent::budget::instances::InstanceRecord> {
    use tasty_agent::budget::instances;
    // 시험의 응답이 이 장비에서 도는 다른 Tasty 에 따라 달라지지 않게 한다.
    if cfg!(test) {
        return Vec::new();
    }
    instances::registry_dir().map_or_else(Vec::new, |dir| {
        instances::others(&dir, std::process::id(), &tasty_agent::budget::SystemProbe)
    })
}

/// 설정 창의 Resource budget 페이지가 보이는 잰 값. 창을 열 때 한 번 읽는다. `sessions` 는 떠 있는
/// 세션의 `(종류, 세션 프로세스 pid)` 다.
#[cfg(feature = "gui")]
pub(crate) fn facts(sessions: &[(String, u32)]) -> crate::settings_ui::BudgetFacts {
    use tasty_agent::budget::PressureReading;
    use tasty_task_runtime::budget::MemoryProbe as _;
    let memory_mib = match tasty_task_runtime::budget::SystemMemory.read() {
        PressureReading::Measured { total_mib, .. } => Some(total_mib),
        PressureReading::Unmeasured => None,
    };
    crate::settings_ui::BudgetFacts {
        cores: std::thread::available_parallelism().ok().map(|n| n.get()),
        memory_mib,
        other_instance: !other_instances().is_empty(),
        averages: tasty_task_runtime::budget::session_averages(sessions)
            .into_iter()
            .map(|(kind, usage)| {
                let average = crate::settings_ui::SessionAverage {
                    cpu_millis: usage.cpu_millis,
                    memory_mib: usage.memory_mib,
                };
                (kind, average)
            })
            .collect(),
    }
}

/// 부팅 때의 [`apply`]. 이어서 첫 엔진이 복원한 surface 를 장부에 알려, 이전 실행에서 닫히지 못하고
/// 남은 세션 항목을 지우게 한다.
pub(crate) fn apply_at_boot(
    core: &crate::app::services::AppServices,
    settings: &tasty_settings::Settings,
    state: &tasty_core::CoreState,
) {
    apply(core, settings);
    crate::app::settings::session_budget::survived(
        core,
        state
            .workspaces()
            .iter()
            .flat_map(|workspace| workspace.all_surface_ids())
            .collect(),
    );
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
        assert_eq!(
            tasty_settings::MAX_BUDGET_LIMIT_NAME_LEN,
            tasty_agent::budget::units::MAX_LIMIT_NAME_LEN
        );
        for name in ["build_run", "a-1", "", "Build", "a b"] {
            assert_eq!(
                tasty_settings::limit_name_ok(name),
                tasty_agent::budget::units::valid_limit_name(name),
                "{name:?}"
            );
        }
        assert!(budget(&AgentSettings::default()).is_unlimited());
    }

    /// `budget-set --session` 은 예산이 아니라 그 종류의 세션 사용량 값을 고친다. 비운 축은 0 이고
    /// 두 축이 0 이면 그 종류를 지운다.
    #[test]
    fn a_session_change_edits_only_the_amount_of_that_kind() {
        use crate::app::settings::settings_change::SettingsChange;
        let mut settings = tasty_settings::Settings::default();
        settings.agent.budget_cpu_millicores = Some(8000);
        let set = |cpu, memory| SettingsChange::AgentBudget {
            cpu,
            memory,
            session: Some("claude".into()),
        };
        assert_eq!(
            set(Some(Some(600)), Some(Some(1024))).apply(&mut settings),
            Ok(true)
        );
        let claude = settings.agent.budget_sessions["claude"];
        assert_eq!((claude.cpu_millicores, claude.memory_mib), (600, 1024));
        assert_eq!(
            settings.agent.budget_cpu_millicores,
            Some(8000),
            "예산은 그대로다"
        );
        assert_eq!(
            set(Some(Some(600)), None).apply(&mut settings),
            Ok(false),
            "같은 값"
        );
        assert_eq!(set(Some(None), None).apply(&mut settings), Ok(true));
        assert_eq!(settings.agent.budget_sessions["claude"].cpu_millicores, 0);
        assert_eq!(set(None, Some(None)).apply(&mut settings), Ok(true));
        assert!(
            settings.agent.budget_sessions.is_empty(),
            "두 축이 0 이면 지운다"
        );
    }
}
