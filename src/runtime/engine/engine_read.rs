//! Borrowed display queries. No runtime owner, transport sender, writer, waker or task control escapes.
use super::super::{
    engine::engine_access::{EngineRef, ObservedPresentation},
    terminals::terminal_store::TerminalStore,
};
use crate::core::{CoreState, live::LiveDomainState};
use std::{
    collections::{HashMap, HashSet},
    ops::Deref,
};
#[cfg(feature = "gui")]
use tasty_model::Tab;
use tasty_model::{StructurePresentation, Surface};

#[derive(Clone)]
pub(crate) struct EngineRead<'a> {
    pub(crate) core: &'a CoreState,
    pub(crate) layout_slot: Option<crate::core::layout_persistence::LayoutSlotId>,
    pub(crate) live: &'a LiveDomainState,
    pub(crate) settings: &'a crate::settings::Settings,
    pub(crate) terminals: TerminalRead<'a>,
    /// engine의 미배치 mirror 보관(`EngineRuntime::unplaced_mirror_objects`). 객체 조회가 잎 칸 다음에 본다.
    unplaced_mirror_objects: &'a [Box<dyn tasty_model::Surface>],
    pub(crate) surface_registry: super::super::surfaces::kind_catalog::KindCatalog,
    #[cfg(feature = "gui")]
    pub(crate) file_handler: HandlerCatalog<'a>,
    #[cfg(feature = "gui")]
    pub(crate) explorer_favorites: &'a [crate::core::explorer_favorites::ExplorerFavorite],
    #[cfg(feature = "gui")]
    pub(crate) port_favorites: &'a [crate::core::port_favorites::PortFavorite],
    #[cfg(feature = "gui")]
    pub(crate) attach_mesh_frames: &'a crate::remote::mesh_frames::AttachMeshFrameStore,
    #[cfg(feature = "gui")]
    pub(crate) input_target_changes:
        &'a super::super::surfaces::input_target_changes::InputTargetChanges,
    #[cfg(feature = "gui")]
    explorer_writable: &'a HashSet<u32>,
    #[cfg(feature = "gui")]
    remote_favorites: &'a HashMap<u32, Vec<crate::core::explorer_favorites::ExplorerFavorite>>,
    #[cfg(feature = "gui")]
    explorer_hosts: &'a HashMap<u32, crate::remote::state::ExplorerRemoteHost>,
    #[cfg(feature = "gui")]
    mirror_workspace_ids: &'a HashMap<u32, u32>,
    #[cfg(feature = "gui")]
    mirror_locations: &'a HashMap<u32, crate::remote::state::MirrorLocation>,
    /// 저장된 원격 행의 연결 상태 이름(`workspace.list`의 `remote_state`와 같은 값).
    #[cfg(feature = "gui")]
    row_states: &'a HashMap<u32, &'static str>,
    #[cfg(feature = "gui")]
    row_views: &'a HashMap<u32, crate::remote::state::RowView>,
    #[cfg(feature = "gui")]
    mirror_capture_pastes: &'a HashMap<u32, crate::remote::state::MirrorCapturePaste>,
    mirror_cwd: &'a HashMap<u32, crate::core::state::RemoteCwd>,
    #[cfg(feature = "gui")]
    html_entry_hosts: &'a HashSet<u32>,
    mirror_busy: &'a HashSet<u32>,
    #[cfg(feature = "gui")]
    mirror_foreground: &'a crate::core::state::MirrorForegrounds,
    #[cfg(feature = "gui")]
    readonly: &'a HashMap<u32, tasty_terminal::Terminal>,
    #[cfg(feature = "gui")]
    child_registry: &'a super::super::terminals::child_terminal::ChildTerminalRegistry,
    #[cfg(feature = "gui")]
    workflow_source: super::super::workflow_query::WorkflowSource<'a>,
    /// 이 호스트의 workflow workspace id. 아직 준비되지 않았으면 없다.
    #[cfg(feature = "gui")]
    workflow_workspace: Option<u32>,
}
#[derive(Clone, Copy)]
pub(crate) struct TerminalRead<'a>(&'a TerminalStore);
impl<'a> TerminalRead<'a> {
    #[cfg(feature = "gui")]
    pub(crate) fn get(&self, id: u32) -> Option<&'a tasty_terminal::Terminal> {
        self.0.get(id)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn contains(&self, id: u32) -> bool {
        self.0.contains(id)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn generation(&self, id: u32) -> Option<tasty_terminal::ResourceGeneration> {
        self.0.generation(id)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn has_pty(&self, id: u32) -> bool {
        self.0.pty(id).is_some()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn foreground_process_name(&self, id: u32) -> Option<String> {
        self.0
            .pty(id)?
            .foreground_process_info()
            .map(|info| info.name)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn process_id(&self, id: u32) -> Option<u32> {
        self.0.pty(id)?.process_id()
    }
    pub(crate) fn cwd(&self, id: u32) -> Option<std::path::PathBuf> {
        self.0.cwd(id)
    }
}
impl<'a> EngineRef<'a> {
    pub(crate) fn read(&self) -> EngineRead<'a> {
        EngineRead {
            core: self.core,
            layout_slot: self.persistence.slot,
            live: self.live,
            settings: &self.runtime.settings,
            terminals: TerminalRead(&self.runtime.terminals),
            unplaced_mirror_objects: &self.runtime.unplaced_mirror_objects,
            surface_registry: super::super::surfaces::kind_catalog::KindCatalog::new(
                self.runtime.surface_registry.clone(),
            ),
            #[cfg(feature = "gui")]
            file_handler: HandlerCatalog(&self.runtime.file_handler),
            #[cfg(feature = "gui")]
            explorer_favorites: &self.runtime.explorer_favorites.items,
            #[cfg(feature = "gui")]
            port_favorites: &self.runtime.port_favorites.items,
            #[cfg(feature = "gui")]
            attach_mesh_frames: &self.remote.client.attach_mesh_frames,
            #[cfg(feature = "gui")]
            input_target_changes: &self.runtime.input_target_changes,
            #[cfg(feature = "gui")]
            explorer_writable: &self.remote.client.explorer_writable,
            #[cfg(feature = "gui")]
            explorer_hosts: &self.remote.client.explorer_hosts,
            #[cfg(feature = "gui")]
            remote_favorites: &self.remote.client.remote_favorites,
            #[cfg(feature = "gui")]
            mirror_workspace_ids: &self.remote.client.mirror_workspace_ids,
            #[cfg(feature = "gui")]
            mirror_locations: &self.remote.client.mirror_locations,
            #[cfg(feature = "gui")]
            row_states: &self.remote.client.row_states,
            #[cfg(feature = "gui")]
            row_views: &self.remote.client.row_views,
            #[cfg(feature = "gui")]
            mirror_capture_pastes: &self.remote.client.mirror_capture_pastes,
            mirror_cwd: &self.remote.client.mirror_surface_cwd,
            #[cfg(feature = "gui")]
            html_entry_hosts: &self.remote.host.html_entry_hosts,
            mirror_busy: &self.remote.client.mirror_busy_surfaces,
            #[cfg(feature = "gui")]
            mirror_foreground: &self.remote.client.mirror_foreground,
            #[cfg(feature = "gui")]
            readonly: &self.runtime.readonly_views,
            #[cfg(feature = "gui")]
            child_registry: &self.runtime.child_terminals,
            #[cfg(feature = "gui")]
            workflow_source: self.runtime.workflow_reads.source(self.journal_binding),
            #[cfg(feature = "gui")]
            workflow_workspace: self.task_scope.runner_registry().workflow_workspace(),
        }
    }
}
#[cfg(feature = "gui")]
impl EngineRead<'_> {
    pub(crate) fn graph_relations(&self) -> super::super::terminals::child_terminal::Relations {
        self.child_registry.relations()
    }

    pub(crate) fn child_evidence(
        &self,
        id: u32,
    ) -> (
        crate::core::state::child_liveness::ChildLiveness,
        Option<u64>,
    ) {
        use crate::core::state::child_liveness::{ChildObservation, derive_child_state};
        let observation = ChildObservation {
            surface_live: self.find_surface_by_id(id).is_some(),
            pty_ready: self.terminals.contains(id),
            busy: self.is_surface_busy(id),
            foreground_is_shell: self
                .foreground_name(id)
                .map(tasty_terminal::foreground_process::is_known_shell_name),
            output_silence: self
                .find_terminal_by_id(id)
                .map(|t| t.silence_since().elapsed()),
            hook_silence: self
                .child_registry
                .hook_silence(id, super::super::terminals::child_terminal::now_epoch_ms()),
        };
        (
            derive_child_state(self.child_registry.state_of(id), &observation),
            self.child_registry.last_state_report_at(id),
        )
    }

    /// surface 가 든 mirror workspace 의 로컬 ID. 로컬 surface 거나 찾지 못하면 None.
    pub(crate) fn mirror_workspace_of(&self, surface_id: u32) -> Option<u32> {
        let (idx, _) = self.find_workspace_index_for_surface(surface_id)?;
        self.workspace_at(idx)
            .filter(|ws| ws.mirror)
            .map(|ws| ws.id)
    }

    /// 저장된 원격 행의 연결 상태. 아직 상태가 실리지 않은 행은 연결 전으로 본다.
    pub(crate) fn remote_row_state(&self, workspace_id: u32) -> tasty_ui_widgets::RemoteRowState {
        use tasty_ui_widgets::RemoteRowState as S;
        match self.row_states.get(&workspace_id).copied() {
            Some("connected") => S::Connected,
            Some("connecting") => S::Connecting,
            Some("reconnecting") => S::Reconnecting,
            Some("disconnected") => S::Disconnected,
            _ => S::NotConnected,
        }
    }

    /// 저장된 원격 행의 사용자 끊음·다른 곳에서 닫힘·시도 시작 시각. 저장 행이 아니면 기본값이다.
    pub(crate) fn remote_row_view(&self, workspace_id: u32) -> crate::remote::state::RowView {
        self.row_views
            .get(&workspace_id)
            .copied()
            .unwrap_or_default()
    }

    /// surface 가 든 mirror workspace 의 원격 위치. 로컬 surface 이거나 연결 정보가 없으면 None.
    pub(crate) fn mirror_location_of(
        &self,
        surface_id: u32,
    ) -> Option<&crate::remote::state::MirrorLocation> {
        self.mirror_workspace_of(surface_id)
            .and_then(|ws| self.mirror_location_in(ws))
    }

    /// 명시된 원격 대상은 같은 프로필의 유일한 mirror로만 옮긴다. 프로필이 없으면 자기 연결만 안다.
    #[cfg(feature = "gui")]
    pub(crate) fn graph_mirror_target(&self, origin: u32, remote: u32) -> Option<u32> {
        if self.mirror_workspace_ids.get(&origin) == Some(&remote) {
            return Some(origin);
        }
        let profile = &self.mirror_locations.get(&origin)?.host;
        if profile.is_empty() {
            return None;
        }
        let mut matches = self
            .mirror_workspace_ids
            .iter()
            .filter_map(|(&local, &server)| {
                (server == remote
                    && self
                        .mirror_locations
                        .get(&local)
                        .is_some_and(|loc| loc.host == *profile))
                .then_some(local)
            });
        let only = matches.next()?;
        matches.next().is_none().then_some(only)
    }

    /// mirror workspace 의 원격 위치. 연결 정보가 없으면 None.
    pub(crate) fn mirror_location_in(
        &self,
        workspace_id: u32,
    ) -> Option<&crate::remote::state::MirrorLocation> {
        self.mirror_locations.get(&workspace_id)
    }

    /// 원격 위치 표시(링크 툴팁, 원격 picker·다운로드 대화상자 경로 줄 앞 표지)의 호스트 글자
    /// ([원격 위치 표시](../../docs/features/remote-attach/index.md#원격-위치-표시)).
    /// 연결 정보가 아직 없으면 빈 글자이고 화면은 `Remote` 낱말을 쓴다.
    pub(crate) fn mirror_host_text(&self, surface_id: u32) -> String {
        self.mirror_location_of(surface_id)
            .map(|location| location.host.clone())
            .unwrap_or_default()
    }

    /// 이 mirror workspace에 아직 붙여넣을 수 있는 스크린샷 기록.
    #[cfg(feature = "gui")]
    pub(crate) fn mirror_capture_paste(
        &self,
        workspace: u32,
    ) -> Option<&crate::remote::state::MirrorCapturePaste> {
        self.mirror_capture_pastes.get(&workspace)
    }

    /// 원격 창의 연결 정보가 아직 없더라도 로컬 문법으로 돌아가지 않는다.
    pub(crate) fn picker_syntax(
        &self,
        mirror: Option<u32>,
    ) -> Option<tasty_remote::remote_path_syntax::RemoteSyntax> {
        mirror.map(|ws| {
            self.explorer_hosts.get(&ws).map_or(
                tasty_remote::remote_path_syntax::RemoteSyntax::Unknown,
                |host| host.syntax,
            )
        })
    }

    pub(crate) fn favorites_for(
        &self,
        mirror: Option<u32>,
    ) -> &[crate::core::explorer_favorites::ExplorerFavorite] {
        match mirror {
            None => self.explorer_favorites,
            Some(ws) => self.remote_favorites.get(&ws).map_or(&[], Vec::as_slice),
        }
    }

    pub(crate) fn explorer_syntax(
        &self,
        surface: u32,
        path: &std::path::Path,
    ) -> Option<tasty_utils::host_path::PathSyntax> {
        let ws = self.mirror_workspace_of(surface)?;
        let syntax = self.explorer_hosts.get(&ws).map_or(
            tasty_remote::remote_path_syntax::RemoteSyntax::Unknown,
            |host| host.syntax,
        );
        Some(syntax.for_path(&path.to_string_lossy()))
    }

    pub(crate) fn favorite_host(
        &self,
        ws: u32,
    ) -> Option<&crate::remote::state::ExplorerRemoteHost> {
        self.explorer_hosts
            .get(&ws)
            .filter(|host| host.favorites_allowed)
    }

    /// 이 explorer 칸의 파일을 바꿀 수 없는가. 원격 칸인데 그 연결의 서버가 원격 쓰기를 알리지 않았거나
    /// 연결이 끊긴 때다. 로컬 칸은 false 다.
    pub(crate) fn blocks_explorer_write(&self, surface_id: u32) -> bool {
        self.mirror_workspace_of(surface_id)
            .is_some_and(|ws| !self.explorer_writable.contains(&ws))
    }

    /// 이 explorer 칸의 쓰기를 거절하는 이유. 쓸 수 있는 칸이면 None 이다.
    pub(crate) fn explorer_write_refusal(&self, surface_id: u32) -> Option<String> {
        if !self.blocks_explorer_write(surface_id) {
            return None;
        }
        let host = self
            .mirror_workspace_of(surface_id)
            .and_then(|ws| self.explorer_hosts.get(&ws));
        Some(crate::remote::state::explorer_write_refusal(host))
    }
}

impl Deref for EngineRead<'_> {
    type Target = CoreState;
    fn deref(&self) -> &CoreState {
        self.core
    }
}
impl<'a> EngineRead<'a> {
    #[cfg(feature = "gui")]
    pub(crate) fn html_entry_available(&self, workspace: u32) -> bool {
        self.html_entry_hosts.contains(&workspace)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn html_receive(
        &self,
        sid: u32,
    ) -> Option<crate::runtime::surfaces::html_receive::ReceiveSnapshot> {
        let remote = self
            .core
            .leaf_object(sid)?
            .as_any()
            .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()?;
        let target = crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(self, sid)?;
        crate::runtime::surfaces::html_receive::snapshot(remote, target)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn html_script(
        &self,
        sid: u32,
    ) -> Option<crate::runtime::surfaces::html_script::HtmlSnapshot> {
        let remote = self
            .core
            .leaf_object(sid)?
            .as_any()
            .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()?;
        if !remote.capabilities.script_gate {
            return None;
        }
        let target = crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(self, sid)?;
        Some(crate::runtime::surfaces::html_script::snapshot(
            remote, target,
        ))
    }
    #[cfg(feature = "gui")]
    pub(crate) fn as_ref(&self) -> Self {
        self.clone()
    }
    /// A routed editor identified this concrete leaf while walking the event branch.
    #[cfg(feature = "gui")]
    pub(crate) fn read_surface_key(&self, key: tasty_model::NodeKey) -> Option<SurfaceRead<'a>> {
        let index = self.core.tree_snapshot();
        let address = index.address_of(key)?;
        let inner = self.core.surface_at(address, key)?.object()?;
        Some(SurfaceRead { inner })
    }
    pub(crate) fn find_surface_by_id(&self, id: u32) -> Option<SurfaceRead<'a>> {
        let unplaced = self.unplaced_mirror_objects;
        self.core
            .leaf_object(id)
            .or_else(|| super::super::surfaces::surface_objects::unplaced_object(unplaced, id))
            .map(|surface| SurfaceRead { inner: surface })
    }
    #[cfg(feature = "gui")]
    pub(crate) fn find_terminal_by_id(&self, id: u32) -> Option<&'a tasty_terminal::Terminal> {
        self.terminals.get(id)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn visible_terminal(&self, id: u32) -> Option<&'a tasty_terminal::Terminal> {
        if self.live.occupancy.is_hard_occupied(id) {
            self.readonly.get(&id)
        } else {
            self.terminals.get(id)
        }
    }
    #[cfg(feature = "gui")]
    pub(crate) fn tab_display_name(&self, tab: &Tab, surface: Option<u32>) -> String {
        tab.display_name(surface.and_then(|id| self.live.surface_titles.get(&id)))
    }
    pub(crate) fn observed_presentation<'b>(
        &'b self,
        selection: &'b dyn StructurePresentation,
    ) -> ObservedPresentation<'b> {
        ObservedPresentation::new(selection, &self.live.surface_titles)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn surface_display_path(
        &self,
        id: u32,
        selection: &dyn StructurePresentation,
    ) -> Option<tasty_core::SurfaceDisplayPath> {
        self.core
            .surface_display_path(id, &self.observed_presentation(selection))
    }
    pub(crate) fn surface_cwd(&self, id: u32) -> Option<crate::core::state::SurfaceCwd> {
        use crate::core::state::{RemoteCwd, SurfaceCwd};
        if let Some(cwd) = self.mirror_cwd.get(&id) {
            return Some(SurfaceCwd::Remote(cwd.clone()));
        }
        let surface = self.find_surface_by_id(id)?;
        let cwd = if surface.kind() == "terminal" {
            self.terminals.cwd(id)
        } else {
            surface.source_cwd()
        }?;
        Some(if self.is_mirror_surface(id) {
            SurfaceCwd::Remote(RemoteCwd::new(cwd.to_string_lossy().into_owned()))
        } else {
            SurfaceCwd::Local(cwd)
        })
    }
    pub(crate) fn local_surface_cwd(&self, id: u32) -> Option<std::path::PathBuf> {
        self.surface_cwd(id)
            .and_then(crate::core::state::SurfaceCwd::into_local)
    }
    pub(crate) fn is_surface_busy(&self, id: u32) -> bool {
        self.live.busy_surfaces.contains(&id)
            || self.live.busy_reports.contains(id)
            || self.mirror_busy.contains(&id)
    }
    pub(crate) fn busy_count(&self, ids: &[u32]) -> usize {
        ids.iter().filter(|id| self.is_surface_busy(**id)).count()
    }
    /// 로컬 폴링 값이 없으면 원격 mirror가 받은 값을 돌려준다.
    #[cfg(feature = "gui")]
    pub(crate) fn foreground_name(&self, id: u32) -> Option<&str> {
        self.live
            .foreground_names
            .get(&id)
            .map(String::as_str)
            .or_else(|| self.mirror_foreground.name(id))
    }
    /// mirror는 로컬 PTY가 없어 1Hz 캐시 값만 있다. 로컬은 PTY를 직접 조회한다.
    #[cfg(feature = "gui")]
    pub(crate) fn foreground_process_name_now(&self, id: u32) -> Option<String> {
        self.terminals
            .foreground_process_name(id)
            .or_else(|| self.mirror_foreground.name(id).map(str::to_owned))
    }
    #[cfg(feature = "gui")]
    pub(crate) fn foreground_generation(&self, id: u32) -> u64 {
        self.live
            .foreground_generation
            .get(&id)
            .copied()
            .or_else(|| self.mirror_foreground.generation(id))
            .unwrap_or(0)
    }
    pub(crate) fn is_surface_mouse_capture_disabled(&self, id: u32) -> bool {
        self.live.mouse_capture_disabled_surfaces.contains(&id)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn request_workflows(
        &self,
        workspaces: Vec<u32>,
    ) -> super::super::workflow_query::WorkflowQuery {
        let (remote, local): (Vec<_>, Vec<_>) = workspaces.into_iter().partition(|id| {
            self.find_workspace_index_for_id(*id)
                .and_then(|i| self.workspace_at(i))
                .is_some_and(|ws| ws.mirror)
        });
        if remote.is_empty() {
            self.workflow_source.request(local)
        } else {
            self.workflow_source.request_with_mirrors(local, remote)
        }
    }
    /// 이 호스트의 workflow workspace id. 모든 task 가 그 workspace 에서 돈다.
    #[cfg(feature = "gui")]
    pub(crate) fn workflow_workspace(&self) -> Option<u32> {
        self.workflow_workspace
    }
    /// 이 호스트의 workflow 전체와, `workspaces` 가운데 mirror 가 보여 주는 원격 workflow 를 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) fn request_host_workflows(
        &self,
        workspaces: Vec<u32>,
    ) -> super::super::workflow_query::WorkflowQuery {
        let (remote, local): (Vec<_>, Vec<_>) = workspaces.into_iter().partition(|id| {
            self.find_workspace_index_for_id(*id)
                .and_then(|i| self.workspace_at(i))
                .is_some_and(|ws| ws.mirror)
        });
        self.workflow_source.request_host(local, remote)
    }
    #[cfg(feature = "gui")]
    pub(crate) fn workflow_source(&self) -> super::super::workflow_query::WorkflowSource<'_> {
        self.workflow_source
    }
}

#[cfg(feature = "gui")]
#[derive(Clone, Copy)]
pub(crate) struct HandlerCatalog<'a>(&'a crate::file::handler::FileHandlerRegistry);
#[cfg(feature = "gui")]
impl HandlerCatalog<'_> {
    pub(crate) fn handler(
        &self,
        id: &tasty_file_handler::HandlerId,
    ) -> Option<tasty_file_handler::FileHandler> {
        self.0.handler(id)
    }

    pub(crate) fn all_handlers(&self) -> Vec<tasty_file_handler::FileHandler> {
        self.0.all_handlers()
    }
}

/// Borrowed display capability. No Any cast or runtime object reference escapes this wrapper.
#[derive(Clone, Copy)]
pub(crate) struct SurfaceRead<'a> {
    inner: &'a dyn Surface,
}
impl<'a> SurfaceRead<'a> {
    pub(crate) fn kind(&self) -> &'static str {
        self.inner.kind()
    }
    pub(crate) fn source_cwd(&self) -> Option<std::path::PathBuf> {
        self.inner.source_cwd()
    }
    pub(crate) fn to_tree_json(self) -> serde_json::Value {
        self.inner.to_tree_json()
    }
    // These builtin models contain ordinary values; their mutation requires &mut ownership.
    #[cfg(feature = "gui")]
    pub(crate) fn held_document(&self) -> Option<(std::path::PathBuf, u64)> {
        let remote = self.remote_webview()?;
        if !remote.capabilities().mirror_content {
            return None;
        }
        Some((
            self.inner.attach_content_info()?.2?,
            remote
                .inner
                .document_revision
                .load(std::sync::atomic::Ordering::Acquire),
        ))
    }
    pub(crate) fn empty(&self) -> Option<&'a tasty_model::EmptySurface> {
        self.inner.as_any().downcast_ref()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn explorer(&self) -> Option<&'a tasty_model::ExplorerPanel> {
        self.inner.as_any().downcast_ref()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn child_graph(&self) -> Option<&'a tasty_model::ChildGraphSurface> {
        self.inner.as_any().downcast_ref()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn workflow(&self) -> Option<&'a tasty_model::WorkflowGraphSurface> {
        self.inner.as_any().downcast_ref()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn mesh(
        &self,
    ) -> Option<&'a super::super::surfaces::egui_mesh_surface::EguiMeshSurface> {
        self.inner.as_any().downcast_ref()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn attach_mesh(&self) -> Option<&'a tasty_model::AttachMeshSurface> {
        self.inner.as_any().downcast_ref()
    }
    #[cfg(feature = "gui")]
    pub(crate) fn remote_webview(&self) -> Option<WebviewRead<'a>> {
        self.inner
            .as_any()
            .downcast_ref()
            .map(|inner| WebviewRead { inner })
    }
}
#[cfg(feature = "gui")]
#[derive(Clone, Copy)]
pub(crate) struct WebviewRead<'a> {
    inner: &'a crate::plugin_bridge::remote_surface::RemoteSurface,
}
#[cfg(feature = "gui")]
impl WebviewRead<'_> {
    pub(crate) fn viewed_for_receive_notice(&self) -> bool {
        self.inner
            .with_html_script(|state| state.viewed_for_receive_notice())
    }

    pub(crate) fn plugin_id(&self) -> &str {
        &self.inner.plugin_id
    }
    pub(crate) fn kind(&self) -> &'static str {
        self.inner.kind_static
    }
    pub(crate) fn capabilities(
        &self,
    ) -> crate::runtime::surfaces::surface_registry::KindCapabilities {
        self.inner.capabilities
    }
    pub(crate) fn url(&self) -> Option<String> {
        self.inner.webview_url()
    }
    pub(crate) fn label(&self) -> Option<String> {
        self.inner.webview_label()
    }
    pub(crate) fn nav_state(&self) -> tasty_model::NavState {
        self.inner.nav_state()
    }
    /// backend가 관측한 commit 주소와 히스토리 이동 가능 여부의 사본.
    pub(crate) fn nav_info(&self) -> tasty_model::WebViewNavInfo {
        self.inner.webview_nav()
    }
}

#[cfg(all(test, feature = "gui"))]
mod tests {
    /// 클릭 커서 이동의 셸 판정: mirror 는 로컬 PTY 가 없어 서버가 보낸 이름을 쓴다.
    #[test]
    fn foreground_process_name_now_falls_back_to_the_mirror_name() {
        let (_, mut session) = crate::state::tests::test_state();
        let mut e = session.borrow_mut();
        assert_eq!(e.read().foreground_process_name_now(4242), None);
        e.set_mirror_surface_foreground(4242, Some("zsh".into()));
        assert_eq!(
            e.read().foreground_process_name_now(4242).as_deref(),
            Some("zsh")
        );
        e.set_mirror_surface_foreground(4242, None);
        assert_eq!(e.read().foreground_process_name_now(4242), None);
    }
}

#[cfg(all(test, feature = "gui"))]
#[test]
fn remote_graph_targets_never_fall_back_to_an_unrelated_workspace() {
    let (_, mut session) = crate::state::tests::test_state();
    let e = session.borrow_mut();
    let location = |name: &str| crate::remote::state::MirrorLocation {
        guess_paths: false,
        host: name.to_owned(),
        stopped: false,
        reconnecting: false,
    };
    for (local, remote, profile) in [(10, 1, "A"), (11, 2, "A"), (12, 2, "B"), (13, 4, "")] {
        e.remote.client.mirror_workspace_ids.insert(local, remote);
        e.remote
            .client
            .mirror_locations
            .insert(local, location(profile));
    }
    assert_eq!(e.read().graph_mirror_target(10, 2), Some(11));
    assert_eq!(e.read().graph_mirror_target(10, 1), Some(10));
    assert_eq!(e.read().graph_mirror_target(10, 3), None);
    assert_eq!(e.read().graph_mirror_target(13, 2), None);
    e.remote.client.mirror_locations.remove(&11);
    assert_eq!(e.read().graph_mirror_target(10, 2), None);
}
