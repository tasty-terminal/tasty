//! 대기열 밖에서 뜬 세션을 장비 예산 장부에 알린다.
//!
//! provider namespace 를 소유한 플러그인이 `terminal.spawn`·`terminal.respawn` 으로 만든 surface 가
//! 대상이다(`tasty claude spawn` 과 runner agent task 의 새 세션이 모두 이 경로다). 본체는 생성·교체를
//! 확정하며 응답에 세대 표지 `child_generation` 을 싣고, 같은 표지로 세션 항목을 알린다. runner 는
//! 그 표지가 맞을 때만 항목을 자기 task 의 것으로 표시한다. 알림은 쓰기를 기다리지 않는다
//! (`tasty_task_runtime::budget` 의 세션 알림).

use std::sync::OnceLock;

use crate::app::services::AppServices;

/// 이 프로세스의 런타임 epoch. PTY 세대는 프로세스마다 1부터 다시 세므로 표지에 함께 싣는다.
fn epoch() -> &'static str {
    static EPOCH: OnceLock<String> = OnceLock::new();
    EPOCH.get_or_init(|| {
        use rand::RngCore;
        let mut bytes = [0u8; 8];
        rand::rng().fill_bytes(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    })
}

/// surface 의 PTY 연결 하나를 가리키는 세대 표지 `<런타임 epoch>:<세대>`.
pub(crate) fn generation_tag(generation: tasty_terminal::ResourceGeneration) -> String {
    format!("{}:{}", epoch(), generation.value())
}

/// 플러그인이 소유한 provider namespace. 여럿이면 이름 순 첫째다. 소유한 것이 없으면 세션 종류를
/// 알 수 없어 장부에 넣지 않는다.
fn kind_of(plugin_id: &str) -> Option<String> {
    tasty_utils::plugin_namespaces::snapshot()?
        .into_iter()
        .find(|(_, owner)| owner.plugin_id == plugin_id)
        .map(|(namespace, _)| namespace)
}

/// 플러그인의 spawn·respawn 이 확정한 surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenedSession {
    pub plugin_id: String,
    pub surface: u32,
    pub generation: String,
}

/// 확정된 세션을 장부에 알린다.
pub(crate) fn opened(core: &AppServices, sessions: Vec<OpenedSession>) {
    for session in sessions {
        let Some(kind) = kind_of(&session.plugin_id) else {
            continue;
        };
        core.tasks
            .budget()
            .session_opened(session.surface, session.generation, Some(kind));
    }
}

/// surface 가 없어졌다. 세션 항목이 없는 surface 면 장부는 아무것도 지우지 않는다.
pub(crate) fn closed(core: &AppServices, surface: u32) {
    core.tasks.budget().session_closed(surface);
}

/// 재시작 뒤 첫 엔진이 복원한 surface 전부를 알린다. 장부는 그 밖의 surface 의 세션 항목을 지운다
/// (이전 실행에서 닫히지 못하고 남은 항목이 대기열을 계속 막지 않게 한다). 남은 항목은 그 surface
/// 가 닫히거나 플러그인이 PTY 를 다시 띄울 때 바뀐다.
pub(crate) fn survived(core: &AppServices, surfaces: Vec<u32>) {
    core.tasks.budget().sessions_survived(surfaces);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_session_takes_the_namespace_its_plugin_owns_as_its_kind() {
        tasty_test_support::namespace_owners::publish_fixture();
        let owned = tasty_utils::plugin_namespaces::snapshot().expect("published");
        let (namespace, owner) = owned.iter().next().expect("a fixture owner");
        assert_eq!(
            kind_of(&owner.plugin_id).as_deref(),
            Some(namespace.as_str())
        );
        assert_eq!(kind_of("no.such.plugin"), None);
    }
}
