//! 한 engine의 수명 단위. 창·parked·임시 어느 자리에 있든 같은 id로 식별한다.

use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_access::EngineRef;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::core::CoreState;

/// 프로세스 안에서만 쓰는 engine 번호. 창 ID·레이아웃 슬롯·IPC ID와 별개이며 저장하지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct EngineId(u32);

impl EngineId {
    /// 발급 순서대로 증가한다. 한 프로세스에서 같은 값을 두 번 주지 않는다.
    fn issue() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self::issue()
    }
}

/// 엔진 수명 원본. App registry의 루트(창·parked·pending·retiring) 하나가 소유하고 실행 자원은 이 객체와 함께 산다.
/// observer/hook/task를 Terminal보다 먼저 정리한다. TaskScope drop은 task 취소가 아니다.
pub(crate) struct EngineSession {
    pub(crate) id: EngineId,
    /// Advances whenever this session is published into a native window, including reuse of the same window ID.
    #[cfg(feature = "gui")]
    pub(crate) window_generation: u64,
    pub(crate) core_state: CoreState,
    pub(crate) persistence: EnginePersistence,
    pub(crate) remote: crate::remote::state::RemoteState,
    pub(crate) live: crate::core::live::LiveDomainState,
    pub(crate) engine_release:
        Option<crate::runtime::journaling::resource_retirement::EngineRelease>,
    pub(crate) first_plugin_surface: Option<(String, serde_json::Value)>,
    pub(crate) journal_binding: Option<crate::runtime::journaling::journal_product::EngineBinding>,
    pub(crate) pending_resource_retirements: std::collections::HashMap<
        tasty_core::OperationId,
        crate::runtime::journaling::resource_retirement::ResourceRetirement,
    >,
    pub(crate) pending_materializations: std::collections::HashMap<
        tasty_core::OperationId,
        crate::runtime::journaling::effect_runner::PreparedMaterialization,
    >,
    pub(crate) hooks: crate::hook_runtime::HookRuntimeState,
    pub(crate) task_scope: tasty_task_runtime::TaskScope,
    pub(crate) observer_router: crate::output_observer::ObserverRouter,
    pub(crate) runtime: crate::runtime::engine::engine_runtime::EngineRuntime,
    /// 실행 자원의 Drop까지 격리 홈이 살아 있어야 한다.
    #[cfg(test)]
    _isolated_home: Option<crate::test_support::IsolatedHome>,
    #[cfg(all(test, feature = "gui"))]
    pub(crate) test_host_commands:
        Option<std::sync::mpsc::Receiver<crate::plugin_bridge::host_cmd::HostCmd>>,
}

impl Drop for EngineSession {
    /// kind 객체는 잎 칸(`core_state`)에 들지만, 해제 순서는 이전 객체 맵의 자리를 지킨다. 잎 칸과 미배치
    /// mirror 보관의 객체를 `runtime`의 해제 순서 칸으로 옮겨 `runtime`과 함께 해제한다.
    fn drop(&mut self) {
        let objects = self.take_all_surface_objects();
        self.runtime.retiring_objects.extend(objects);
    }
}

/// Engine binding and capture scheduling values, separate from the committed structure.
/// SQLite and file execution remain owned by the App storage worker.
pub(crate) struct EnginePersistence {
    /// 메인 창 레이아웃 슬롯. `display`와 동시에 채워지지 않는다.
    pub(crate) slot: Option<crate::core::layout_persistence::LayoutSlotId>,
    /// 디스플레이 윈도우 레이아웃. `slot`과 동시에 채워지지 않는다.
    pub(crate) display: Option<crate::runtime::journaling::layout_stream::DisplayId>,
    pub(crate) dirty: crate::core::layout_persistence::LayoutDirtyTracker,
}
/// 호스트의 workflow workspace 를 뺀 workspace 의 수. "하나뿐인 workspace" 를 따지는 자리는 이 수를 쓴다:
/// workflow workspace 는 호스트가 두는 것이라 사용자의 workspace 로 세지 않는다.
pub(crate) fn regular_workspace_count(
    core: &crate::core::CoreState,
    scope: &tasty_task_runtime::TaskScope,
) -> usize {
    let workflow = scope.runner_registry().workflow_workspace();
    core.workspaces()
        .iter()
        .filter(|workspace| Some(workspace.id) != workflow)
        .count()
}
impl EnginePersistence {
    /// workflow workspace 를 담은 engine 인가.
    pub(crate) fn is_workflow(&self) -> bool {
        self.display.is_some_and(|display| display.is_workflow())
    }
    pub(crate) fn new(slot: Option<crate::core::layout_persistence::LayoutSlotId>) -> Self {
        Self {
            slot,
            display: None,
            dirty: crate::core::layout_persistence::LayoutDirtyTracker::new(),
        }
    }

    /// 이 engine이 쓰는 영속 레이아웃 stream. headless·슬롯 없는 engine은 `None`이다. 저장 타이머와
    /// capture는 슬롯이 아니라 이 값으로 저장 자격을 본다.
    pub(crate) fn layout_stream(
        &self,
    ) -> Option<crate::runtime::journaling::layout_stream::LayoutStream> {
        use crate::runtime::journaling::layout_stream::LayoutStream;
        debug_assert!(
            self.slot.is_none() || self.display.is_none(),
            "an engine owns a slot layout or a display layout, never both"
        );
        self.slot
            .map(LayoutStream::Slot)
            .or(self.display.map(LayoutStream::Display))
    }
}

impl EngineSession {
    #[cfg(feature = "gui")]
    pub(crate) fn read(&self) -> super::super::engine::engine_read::EngineRead<'_> {
        self.as_ref().read()
    }

    pub(crate) fn borrow_mut(&mut self) -> EngineMut<'_> {
        let mut engine = EngineMut {
            journal_binding: self.journal_binding.as_ref(),
            core: &mut self.core_state,
            persistence: &mut self.persistence,
            runtime: &mut self.runtime,
            remote: &mut self.remote,
            live: &mut self.live,
            hooks: &mut self.hooks,
            task_scope: &mut self.task_scope,
            observer_router: &mut self.observer_router,
        };
        engine.poll_child_registry_effects();
        engine
    }

    pub(crate) fn as_ref(&self) -> EngineRef<'_> {
        EngineRef {
            #[cfg(feature = "gui")]
            journal_binding: self.journal_binding.as_ref(),
            core: &self.core_state,
            persistence: &self.persistence,
            runtime: &self.runtime,
            remote: &self.remote,
            live: &self.live,
            hooks: &self.hooks,
            #[cfg(feature = "gui")]
            task_scope: &self.task_scope,
            observer_router: &self.observer_router,
        }
    }
}

mod bootstrap;
pub(crate) use bootstrap::EngineSessionSpec;

#[cfg(test)]
mod tests;
