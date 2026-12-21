//! 한 engine이 소유하는 실제 Terminal·PTY 원본 컬렉션. surface kind 객체는 `CoreState` 트리 잎 칸에 있다.
//! CoreState의 논리 세션 사실(workspace 트리·설정 등)과 구별해 한곳에 모은다.

use crate::runtime::surfaces::surface_registry::SurfaceKindRegistry;
use std::sync::Arc;
use tasty_terminal::Waker;

use crate::runtime::terminals::child_terminal::ChildTerminalRegistry;
use crate::runtime::terminals::terminal_store::TerminalStore;

/// Kind instances retire before terminal/Pty owners: `EngineSession`'s Drop moves them into
/// `retiring_objects`, declared before the terminal store. Shared service references do not cancel
/// tasks.
pub(crate) struct EngineRuntime {
    #[cfg(feature = "gui")]
    pub(crate) workflow_reads: super::super::workflow_query::WorkflowReadQueue,
    /// Actual registered native window/backend readiness; parked/headless engines cannot render HTTP.
    #[cfg(feature = "gui")]
    pub(crate) http_viewer_available: bool,
    pub(crate) settings: crate::settings::Settings,
    pub(crate) default_cols: usize,
    pub(crate) default_rows: usize,
    #[cfg(all(feature = "gui", debug_assertions))]
    pub(crate) input_simulation_enabled: bool,

    pub(crate) ids: crate::runtime::journaling::id_reservations::IdReservations,
    #[cfg(feature = "gui")]
    pub(crate) counters: super::super::engine::counters::RuntimeCounters,
    pub(crate) waker: Waker,
    pub(crate) pending_host_events: Vec<crate::core::host_event::PendingHostEvent>,
    pub(crate) pending_lifecycle_events: Vec<crate::core::host_event::PendingSurfaceClosed>,
    /// 닫기 알림 없이 이 engine을 떠난 surface(다른 engine으로 옮겼거나 원격이 없앴다). 발행이 이 surface의 조합
    /// 이벤트를 버리지 않는다. 모든 창의 조합을 확인한 발행 뒤에 비운다.
    #[cfg(feature = "gui")]
    pub(crate) departed_surfaces: Vec<u32>,
    #[cfg(feature = "gui")]
    pub(crate) input_target_changes:
        super::super::surfaces::input_target_changes::InputTargetChanges,
    /// 그린 surface마다 마지막으로 알린 크기와 미룬 크기.
    #[cfg(feature = "gui")]
    pub(crate) surface_sizes: super::super::surfaces::surface_sizes::SurfaceSizes,
    #[cfg(feature = "gui")]
    pub(crate) pending_plugin_retirements: Vec<(u32, tasty_host_plugin::host_cmd::SurfaceBinding)>,
    /// 대상별 출력 알림을 만드는 인터페이스. 도메인은 winit EventLoopProxy를 직접 보유하지 않는다.
    pub(crate) waker_factory: Option<crate::waker::SharedWakerFactory>,
    /// surface 종류와 생성·복원 동작의 등록부.
    pub(crate) surface_registry: Arc<SurfaceKindRegistry>,
    /// 내장 키 외에 plugin이 선언한 hook 키를 검증할 때 사용한다.
    pub(crate) plugin_hook_events: Arc<crate::core::hook_event_registry::PluginHookEventRegistry>,
    /// 기본·plugin·사용자 파일 형식 등록부. PluginManager와 같은 Arc를 쓴다.
    pub(crate) file_format: Arc<crate::file::format::FileFormatRegistry>,
    /// PluginManager와 공유하는 파일 처리기 등록부.
    pub(crate) file_handler: Arc<crate::file::handler::FileHandlerRegistry>,
    /// App이 GUI 이벤트 루프를 준비한 뒤 주입하는 파일 식별 worker 인터페이스.
    #[cfg(feature = "gui")]
    pub(crate) identify_worker:
        Option<std::sync::Arc<dyn crate::core::identify_port::IdentifySpawner>>,
    /// 프로세스 원본에서 복사한 Explorer 즐겨찾기. 변경은 `change` 로 원본에 한다.
    #[cfg(feature = "gui")]
    pub(crate) explorer_favorites:
        crate::core::shared_list::Replica<crate::core::explorer_favorites::ExplorerFavorites>,
    /// 프로세스 원본에서 복사한 주소·포트 즐겨찾기. 변경은 `change` 로 원본에 한다.
    #[cfg(feature = "gui")]
    pub(crate) port_favorites:
        crate::core::shared_list::Replica<crate::core::port_favorites::PortFavorites>,
    /// memory.db 요청 핸들. 제품은 호스트의 memory writer로 보내고 시험 구성은 바로 실행한다.
    pub(crate) memory_access: tasty_memory::writer::MemoryAccess,

    /// engine 해제 중에만 쓰는 칸. `EngineSession`의 Drop이 잎 칸의 kind 객체를 여기로 옮겨, 객체가
    /// 이 자리(이전 객체 맵의 자리)의 순서로 해제되게 한다. kind 객체의 소유자는 `CoreState` 잎 칸이다.
    pub(crate) retiring_objects: Vec<Box<dyn crate::model::Surface>>,
    /// 트리에 잎이 없지만 engine 철거까지 살려 둘 kind 객체. 매핑 밖이라 attach 호출이 해제할 live 문서
    /// mirror(`RemoteSurface`, plugin 쪽 surface가 있다)와, 포획이 꺼내지 않은 채 닫힌 잎에 남은 객체가
    /// 온다. 이전 객체 맵에 남던 자리라, engine 철거와 종료 순회가 잎 칸 다음에 읽는다.
    pub(crate) orphan_objects: Vec<Box<dyn crate::model::Surface>>,
    /// 트리에 잎이 없지만 이 engine의 attach 세션 매핑(`remote_to_local` 값)에 든 id의 mirror 객체. 원격
    /// 구조 delta가 잎만 빼고 descriptor를 남긴 생존자 등이다. 이전 객체 맵에 남던 자리라 engine 조회
    /// (`surface_object`)·종료 순회·engine 철거가 잎 칸 다음에 읽는다. 뒤 attach 호출에서 그 id 잎이
    /// 생기면 잎 칸으로 옮기고, 그 id가 매핑에서 빠지거나 세션 정리가 이 engine에서 그 workspace를 지울 때
    /// 해제한다. 정리가 이 engine에서 workspace를 찾지 못하면 engine 철거까지 남는다(이전 맵과 같다).
    pub(crate) unplaced_mirror_objects: Vec<Box<dyn crate::model::Surface>>,
    /// 실제 Terminal과 scrollback 저장 ID. 레이아웃 트리의 TerminalSurface는 ID만 참조한다.
    pub(crate) terminals: TerminalStore,
    pub(crate) pending_submits: Vec<super::super::terminals::pending_submit::PendingSubmit>,
    pub(crate) pending_scrollback_inject:
        std::collections::HashMap<u32, Vec<tasty_terminal::ScrollbackLine>>,

    /// 자식 terminal surface의 부모·번호·상태 기록. 파일에서 읽으며 저장은 호출자가 요청한다.
    pub(crate) child_terminals: ChildTerminalRegistry,
    /// Local display content while the source PTY is hard-occupied. No remote transport ownership.
    #[cfg(feature = "gui")]
    pub(crate) readonly_views: std::collections::HashMap<u32, tasty_terminal::Terminal>,
    /// 사본에 마지막으로 적용한 원본의 기준. 같으면 사본을 다시 만들지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) readonly_sources:
        std::collections::HashMap<u32, crate::remote::readonly::ReadonlySource>,
}

impl EngineRuntime {
    #[cfg(feature = "gui")]
    pub(crate) fn has_pending_delivery(&self) -> bool {
        !self.pending_host_events.is_empty()
            || !self.pending_lifecycle_events.is_empty()
            || !self.pending_plugin_retirements.is_empty()
    }

    /// 시험 전용. 생성 뒤 다른 핸들(writer 경유 등)로 바꾼다.
    #[cfg(test)]
    pub(crate) fn use_memory_writer(&mut self, access: tasty_memory::writer::MemoryAccess) {
        self.memory_access = access;
    }

    /// PTY ID 발급기는 같은 프로세스의 engine들이 공유해야 ID가 겹치지 않는다.
    pub(crate) fn new(
        counters: super::super::engine::counters::RuntimeCounters,
        waker: Waker,
        memory_access: tasty_memory::writer::MemoryAccess,
        settings: crate::settings::Settings,
        cols: usize,
        rows: usize,
        registries: super::super::engine::registries::RuntimeRegistries,
    ) -> Self {
        Self {
            #[cfg(feature = "gui")]
            workflow_reads: Default::default(),
            #[cfg(feature = "gui")]
            http_viewer_available: false,
            settings,
            default_cols: cols,
            default_rows: rows,
            #[cfg(all(feature = "gui", debug_assertions))]
            input_simulation_enabled: false,
            ids: Default::default(),
            #[cfg(feature = "gui")]
            counters: counters.clone(),
            waker: waker.clone(),
            pending_host_events: Vec::new(),
            pending_lifecycle_events: Vec::new(),
            #[cfg(feature = "gui")]
            departed_surfaces: Vec::new(),
            #[cfg(feature = "gui")]
            input_target_changes: Default::default(),
            #[cfg(feature = "gui")]
            surface_sizes: Default::default(),
            #[cfg(feature = "gui")]
            pending_plugin_retirements: Vec::new(),
            waker_factory: None,
            surface_registry: registries.surface_registry,
            plugin_hook_events: registries.plugin_hook_events,
            file_format: registries.file_format,
            file_handler: registries.file_handler,
            #[cfg(feature = "gui")]
            identify_worker: None,
            #[cfg(feature = "gui")]
            explorer_favorites: crate::core::shared_list::Replica::new(
                registries.explorer_favorites,
            ),
            #[cfg(feature = "gui")]
            port_favorites: crate::core::shared_list::Replica::new(registries.port_favorites),
            memory_access,

            retiring_objects: Vec::new(),
            orphan_objects: Vec::new(),
            unplaced_mirror_objects: Vec::new(),
            pending_submits: Vec::new(),
            terminals: TerminalStore::new(counters.pty_counter()),
            pending_scrollback_inject: Default::default(),
            child_terminals: ChildTerminalRegistry::from_hub(&registries.child_terminals),
            #[cfg(feature = "gui")]
            readonly_views: Default::default(),
            #[cfg(feature = "gui")]
            readonly_sources: Default::default(),
        }
    }

    /// 다른 윈도우가 바꾼 공용 목록을 받아 온다. 하나라도 바뀌었으면 true.
    #[cfg(feature = "gui")]
    pub(crate) fn sync_shared_lists(&mut self) -> bool {
        let explorer = self.explorer_favorites.sync();
        let port = self.port_favorites.sync();
        explorer || port
    }
}
