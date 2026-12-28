//! 실행 경로가 필요한 원본과 현재 journal binding을 빌린다. EngineSession의 소유권·View 관계는 노출하지 않는다.
//! 구조만 읽거나 바꾸는 함수는 계속 CoreState를 받는다. 이 대여는 effect 분리를 대신하지 않는다.
use super::super::engine::engine_runtime::EngineRuntime;
use crate::core::CoreState;
use crate::hook_runtime::HookRuntimeState;
use crate::output_observer::ObserverRouter;
use std::ops::{Deref, DerefMut};
use tasty_task_runtime::TaskScope;

pub(crate) struct EngineMut<'a> {
    pub(crate) journal_binding:
        Option<&'a super::super::journaling::journal_product::EngineBinding>,
    pub(crate) core: &'a mut CoreState,
    pub(crate) persistence: &'a mut super::super::engine::engine_session::EnginePersistence,
    pub(crate) remote: &'a mut crate::remote::state::RemoteState,
    pub(crate) live: &'a mut crate::core::live::LiveDomainState,
    pub(crate) runtime: &'a mut EngineRuntime,
    pub(crate) hooks: &'a mut HookRuntimeState,
    pub(crate) task_scope: &'a mut TaskScope,
    pub(crate) observer_router: &'a mut ObserverRouter,
}

#[derive(Clone, Copy)]
pub(crate) struct EngineRef<'a> {
    #[cfg(feature = "gui")]
    pub(crate) journal_binding:
        Option<&'a super::super::journaling::journal_product::EngineBinding>,
    pub(crate) core: &'a CoreState,
    pub(crate) persistence: &'a super::super::engine::engine_session::EnginePersistence,
    pub(crate) remote: &'a crate::remote::state::RemoteState,
    pub(crate) live: &'a crate::core::live::LiveDomainState,
    pub(crate) runtime: &'a EngineRuntime,
    pub(crate) hooks: &'a HookRuntimeState,
    pub(crate) task_scope: &'a TaskScope,
    pub(crate) observer_router: &'a ObserverRouter,
}

impl EngineMut<'_> {
    pub(crate) fn poll_child_registry_effects(&mut self) {
        self.runtime
            .child_terminals
            .poll_effects(self.core, self.live, &self.runtime.terminals);
    }
    pub(crate) fn read(&self) -> super::super::engine::engine_read::EngineRead<'_> {
        self.as_ref().read()
    }

    pub(crate) fn as_ref(&self) -> EngineRef<'_> {
        EngineRef {
            #[cfg(feature = "gui")]
            journal_binding: self.journal_binding,
            core: self.core,
            persistence: self.persistence,
            remote: self.remote,
            live: self.live,
            runtime: self.runtime,
            hooks: self.hooks,
            task_scope: self.task_scope,
            observer_router: self.observer_router,
        }
    }
}
impl EngineMut<'_> {
    /// terminal 입력 실행에 필요한 범위만 빌린다. 나머지 runtime·hook·task·observer 상태는 넘기지 않는다.
    pub(crate) fn terminal_input(
        &mut self,
    ) -> super::super::terminals::terminal_input_access::TerminalInputAccess<'_> {
        super::super::terminals::terminal_input_access::TerminalInputAccess {
            core: self.core,
            occupancy: &self.live.occupancy,
            terminals: &mut self.runtime.terminals,
            pending_submits: &mut self.runtime.pending_submits,
            waker: &self.runtime.waker,
            children: &mut self.runtime.child_terminals,
        }
    }
}
impl Deref for EngineMut<'_> {
    type Target = CoreState;
    fn deref(&self) -> &CoreState {
        self.core
    }
}
impl DerefMut for EngineMut<'_> {
    fn deref_mut(&mut self) -> &mut CoreState {
        self.core
    }
}
impl Deref for EngineRef<'_> {
    type Target = CoreState;
    fn deref(&self) -> &CoreState {
        self.core
    }
}

impl<'a> EngineRef<'a> {
    pub(crate) fn find_surface_by_id(&self, id: u32) -> Option<&'a dyn tasty_model::Surface> {
        self.surface_object(id)
    }
}
impl EngineMut<'_> {
    pub(crate) fn find_surface_by_id(&self, id: u32) -> Option<&dyn tasty_model::Surface> {
        self.surface_object(id)
    }
}

impl EngineRef<'_> {
    /// leaf를 조회해 attach 후보를 분류한다. plugin 복원을 기다리는 EmptySurface는
    /// PTY 생성 대상이 아니므로 터미널이 아니다.
    pub(crate) fn classify_attach_surfaces(
        &self,
        workspace_id: u32,
    ) -> tasty_model::AttachSurfaceClass {
        let mut class = tasty_model::AttachSurfaceClass::default();
        let Some(workspace) = self
            .core
            .workspaces()
            .into_iter()
            .find(|workspace| workspace.id == workspace_id)
        else {
            return class;
        };
        for id in workspace.all_surface_ids() {
            let Some(s) = self.find_surface_by_id(id) else {
                continue;
            };
            let content = s.attach_content_info();
            let mesh = s.attach_mesh_info();
            if content.is_some() || mesh.is_some() {
                let registry = &self.runtime.surface_registry;
                let independent = content.as_ref().is_some_and(|(kind, owner, _)| {
                    registry.get_live(kind).is_some_and(|def| {
                        def.source.plugin_id() == Some(*owner) && def.capabilities.mirror_content
                    })
                });
                let mirrored = mesh.is_some_and(|(kind, owner)| {
                    crate::runtime::surfaces::surface_registry::egui_mesh::is_registered_egui_mesh_kind(
                        registry, kind, owner,
                    )
                });
                match super::super::attach_policy::choose(
                    super::super::attach_policy::WORKSPACE,
                    independent,
                    mirrored,
                ) {
                    Some(super::super::attach_policy::Route::Independent) => {
                        if let Some((kind, plugin, file)) = content {
                            class
                                .content_candidates
                                .push((id, kind.into(), plugin.into(), file));
                        }
                    }
                    Some(super::super::attach_policy::Route::Mesh) => {
                        if let Some((kind, plugin)) = mesh {
                            class.mesh_candidates.push((id, kind.into(), plugin.into()));
                        }
                    }
                    None => class.non_terminals.push(id),
                }
                continue;
            }
            if let Some(explorer) = s.as_any().downcast_ref::<tasty_model::ExplorerPanel>() {
                class
                    .explorers
                    .push((id, explorer.current_root().to_path_buf()));
                continue;
            }
            let is_terminal = s
                .as_any()
                .downcast_ref::<crate::runtime::surfaces::surface_restorer::JournalPlaceholder>()
                .is_some_and(|placeholder| placeholder.kind == "terminal")
                || s.kind() == "terminal";
            if is_terminal {
                class.terminals.push(id);
            } else {
                class.non_terminals.push(id);
            }
        }
        class
    }
}
impl EngineMut<'_> {
    pub(crate) fn classify_attach_surfaces(
        &self,
        workspace_id: u32,
    ) -> tasty_model::AttachSurfaceClass {
        self.as_ref().classify_attach_surfaces(workspace_id)
    }
}

/// 강제 끊기 결과. `notified`는 holder 큐에 `force_detached` 통지를 넣었는지다.
/// 넣지 못했으면 연결을 닫아 holder가 점유를 잃었다는 것만 알게 된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ForcedDetach {
    pub(crate) holder: crate::core::attach::AttachClientId,
    /// surface를 지정했어도 workspace 점유의 멤버였으면 그 workspace 점유 전체를 풀었다.
    pub(crate) workspace_id: Option<u32>,
    pub(crate) notified: bool,
}

impl EngineMut<'_> {
    /// GUI 점유 테두리 버튼과 IPC `attach.force_detach`가 같이 쓰는 hard 점유 강제 해제.
    /// 대상이 workspace 점유의 멤버면 workspace 점유와 멤버 제한을 함께 푼다. soft 점유는 건드리지 않는다.
    /// holder에게는 `force_detached` Control 뒤에 Detach를 보낸다. 연결을 준비하는 동안(첫 Control 전)이면
    /// `force_detached` 대신 강제 해제 사유의 `attach_error`를 보낸다([`RemoteState::notify_detached`]).
    ///
    /// [`RemoteState::notify_detached`]: crate::remote::state::RemoteState::notify_detached
    pub(crate) fn force_detach(&mut self, id: u32) -> Option<ForcedDetach> {
        if let Some(ws) = self.live.occupancy.workspace_of_surface(id) {
            return self.force_detach_workspace(ws);
        }
        let attached = self.live.occupancy.surface_attachment_ready(id);
        let holder = self.live.occupancy.force_detach(id)?;
        let notified = self
            .remote
            .notify_detached(holder, "force_detach", attached);
        Some(ForcedDetach {
            holder,
            workspace_id: None,
            notified,
        })
    }
    /// 사이드바 확인 팝업과 IPC `attach.force_detach_workspace`가 같이 쓰는 workspace 점유 강제 해제.
    pub(crate) fn force_detach_workspace(&mut self, id: u32) -> Option<ForcedDetach> {
        self.detach_workspace_with_reason(id, "force_detach_workspace")
    }
    /// 점유한 workspace가 사라져 점유를 정리한다. 강제 끊기 결정이 아니라는 사유를 보내 client가
    /// 연결 끊김처럼 다시 붙어 보고 그 workspace가 없다는 것을 확인하게 한다.
    pub(crate) fn detach_missing_workspace(&mut self, id: u32) -> Option<ForcedDetach> {
        self.detach_workspace_with_reason(id, tasty_ipc::stream::FORCE_DETACH_WORKSPACE_GONE)
    }
    fn detach_workspace_with_reason(&mut self, id: u32, reason: &str) -> Option<ForcedDetach> {
        self.remote.forget_structure_sent(id);
        let attached = self.live.occupancy.workspace_attachment_ready(id);
        let holder = self.live.occupancy.force_detach_workspace(id)?;
        let notified = self.remote.notify_detached(holder, reason, attached);
        Some(ForcedDetach {
            holder,
            workspace_id: Some(id),
            notified,
        })
    }
    /// workspace 점유를 얻는다. 살아 있는 점유자가 양보를 밝혔으면 그 자리를 이어받고 끊긴 쪽에 알린다.
    /// `own_previous`는 요청자의 직전 연결이다(`OccupancyRegistry::take_over_workspace`).
    pub(crate) fn acquire_or_take_over_workspace(
        &mut self,
        id: u32,
        terminals: &[u32],
        members: &[u32],
        client: u32,
        own_previous: Option<u32>,
    ) -> Result<crate::core::attach::AttachLock, crate::core::attach::AttachError> {
        let (lock, yielded) = self.live.occupancy.take_over_workspace(
            id,
            terminals,
            members,
            client,
            own_previous,
        )?;
        if let Some(previous) = yielded {
            self.remote.forget_structure_sent(id);
            let notified = self.remote.notify_detached(
                previous.holder,
                tasty_ipc::stream::FORCE_DETACH_YIELDED,
                previous.ready,
            );
            tracing::info!(
                "attach: client {} yielded workspace {id} to client {client} (notified: {notified})",
                previous.holder
            );
        }
        Ok(lock)
    }
    /// 원격 변경으로 사라지는 surface의 기록을 지운다. 이 길에는 닫기 알림이 없다. 사용자가 먼저 닫은 surface는 이미
    /// 트리에 없고 닫기 알림이 따로 나간다.
    #[cfg(feature = "gui")]
    pub(crate) fn forget_remotely_gone_surface(&mut self, id: u32) {
        if self.has_surface(id) {
            self.runtime.departed_surfaces.push(id);
        }
        self.forget_closed_surface(id);
    }
    pub(crate) fn forget_closed_surface(&mut self, id: u32) -> bool {
        self.live.display_modes.forget(id);
        #[cfg(feature = "gui")]
        self.runtime.surface_sizes.forget(id);
        let workspace = self.live.occupancy.workspace_of_surface(id);
        let changed = self.live.occupancy.forget_closed_surface(id);
        if let Some(workspace) = workspace
            && self.live.occupancy.workspace_holder(workspace).is_some()
        {
            self.remote.mark_structure_changed(workspace);
        }
        changed
    }
}

impl EngineRef<'_> {
    /// 설정과 factory가 있으면 surface별 waker, 아니면 공용 waker를 반환한다.
    pub fn make_waker(&self, surface_id: u32) -> tasty_terminal::Waker {
        if self.runtime.settings.performance.targeted_pty_polling
            && let Some(factory) = &self.runtime.waker_factory
        {
            return factory.make_targeted_waker(surface_id);
        }
        self.runtime.waker.clone()
    }
}
impl EngineMut<'_> {
    pub(crate) fn make_waker(&self, id: u32) -> tasty_terminal::Waker {
        self.as_ref().make_waker(id)
    }
}

/// Borrowed presentation joins immutable View choices and live observations for one query.
pub(crate) struct ObservedPresentation<'a> {
    selection: &'a dyn tasty_model::StructurePresentation,
    titles: &'a std::collections::HashMap<u32, tasty_model::SurfaceTitle>,
}
impl<'a> ObservedPresentation<'a> {
    pub(crate) fn new(
        selection: &'a dyn tasty_model::StructurePresentation,
        titles: &'a std::collections::HashMap<u32, tasty_model::SurfaceTitle>,
    ) -> Self {
        Self { selection, titles }
    }
}
impl tasty_model::StructurePresentation for ObservedPresentation<'_> {
    fn surface_title(&self, id: u32) -> Option<&tasty_model::SurfaceTitle> {
        self.titles.get(&id)
    }
    fn pane_id(&self, workspace: &tasty_model::Workspace) -> Option<u32> {
        self.selection.pane_id(workspace)
    }
    fn tab_index(&self, pane: &tasty_model::Pane) -> usize {
        self.selection.tab_index(pane)
    }
    fn surface_id(&self, tab: &tasty_model::Tab) -> Option<u32> {
        self.selection.surface_id(tab)
    }
    fn category_collapsed(&self, id: u32) -> bool {
        self.selection.category_collapsed(id)
    }
    fn split_focus_second(&self, node: &tasty_model::SplitNode) -> bool {
        self.selection.split_focus_second(node)
    }
}
impl EngineRef<'_> {
    pub(crate) fn tab_display_name(&self, tab: &tasty_model::Tab, surface: Option<u32>) -> String {
        tab.display_name(surface.and_then(|id| self.live.surface_titles.get(&id)))
    }
    pub(crate) fn observed_presentation<'a>(
        &'a self,
        selection: &'a dyn tasty_model::StructurePresentation,
    ) -> ObservedPresentation<'a> {
        ObservedPresentation {
            selection,
            titles: &self.live.surface_titles,
        }
    }
}

impl EngineRef<'_> {
    pub(crate) fn is_surface_busy(&self, id: u32) -> bool {
        self.read().is_surface_busy(id)
    }
    /// 로컬 폴링 값이 없으면 원격 mirror가 받은 값을 돌려준다.
    pub(crate) fn foreground_name(&self, id: u32) -> Option<&str> {
        self.live
            .foreground_names
            .get(&id)
            .map(String::as_str)
            .or_else(|| self.remote.client.mirror_foreground.name(id))
    }
    pub(crate) fn is_typing(&self, id: u32) -> bool {
        self.live
            .last_key_input
            .get(&id)
            .is_some_and(|last| last.elapsed().as_secs_f64() < 5.0)
    }
}
