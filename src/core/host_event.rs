//! 도메인과 창 상태가 쌓는 이벤트. GUI 메인 루프는 전달하고, 헤드리스는 일부만 처리하고 버린다(`src/intent/headless.rs`).
//! 도메인이 창·plugin 모듈에 의존하지 않도록 여기서 일반 데이터로 정의한다.
//! GUI 메인 루프가 plugin 프로토콜로 변환한다.

/// 사용자 설정이 들 수 있는 값. 이벤트를 Debug로 찍어도 드러나지 않는다.
#[cfg(feature = "gui")]
#[derive(Clone, PartialEq, Eq)]
pub struct Unlogged(pub String);

#[cfg(feature = "gui")]
impl std::fmt::Debug for Unlogged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<hidden>")
    }
}

/// surface 종료 통지. GUI 메인 루프가 is_user_close를 LifecycleReason으로 바꾼다.
// 헤드리스도 큐를 비우지만 닫힌 surface의 예산 정리에 surface_id만 읽는다.
#[cfg_attr(
    not(feature = "gui"),
    expect(
        dead_code,
        reason = "headless drains the queue but reads only the closed surface id"
    )
)]
#[derive(Debug, Clone)]
pub struct PendingSurfaceClosed {
    pub(crate) surface_id: u32,
    /// layout에서 이미 제거돼 kind를 모르면 None이다. 전송할 때 빈 문자열로 바꾼다.
    pub(crate) kind: Option<String>,
    pub(crate) is_user_close: bool,
}

/// plugin 이벤트와 Lua hook으로 전달할 큐 항목. 헤드리스도 큐를 비우지만 HookFired만 처리하고 나머지는 버린다.
#[cfg_attr(
    not(feature = "gui"),
    expect(
        dead_code,
        reason = "headless drains the queue but handles only HookFired"
    )
)]
#[derive(Debug, Clone)]
pub enum PendingHostEvent {
    SurfaceFocused {
        surface_id: u32,
        prev_surface_id: Option<u32>,
    },
    /// plugin surface가 키 포커스를 잃었다. 키가 간 surface가 없으면(키를 가진 팝업·무대) next는 None이다.
    SurfaceUnfocused {
        surface_id: u32,
        next_surface_id: Option<u32>,
    },
    SurfaceTitleChanged {
        surface_id: u32,
        generation: tasty_terminal::ResourceGeneration,
        title: String,
    },
    /// 그린 surface의 크기가 바뀌었다(물리 픽셀). 쓰로틀은 쌓기 전에 끝난다.
    #[cfg(feature = "gui")]
    SurfaceResized {
        surface_id: u32,
        width_px: u32,
        height_px: u32,
    },
    SurfaceCreated {
        surface_id: u32,
        kind: &'static str,
        tab_id: u32,
        pane_id: u32,
        workspace_id: u32,
        /// plugin이 생성했으면 그 ID, 사용자 생성이면 None이다.
        created_by_plugin: Option<String>,
    },
    WorkspaceActivated {
        workspace_id: u32,
        prev_workspace_id: Option<u32>,
    },
    /// 바뀐 필드만 Some이다. user_direct인 변경만 Lua workspace.change.post도 실행한다.
    /// IPC·CLI 변경은 plugin 이벤트 버스로만 전달한다.
    WorkspaceRenamed {
        workspace_id: u32,
        name: Option<String>,
        subtitle: Option<String>,
        description: Option<String>,
        user_direct: bool,
    },
    TabFocused {
        tab_id: u32,
        pane_id: u32,
        prev_tab_id: Option<u32>,
    },
    /// user_direct인 이름 변경만 Lua tab.change.post도 실행한다.
    TabRenamed {
        tab_id: u32,
        title: String,
        user_direct: bool,
    },
    /// surface에 새로 띄운 프로세스. 설치를 되돌리면 generation이 같은 항목을 큐에서 뺀다.
    #[cfg(feature = "gui")]
    ProcessStarted {
        surface_id: u32,
        generation: tasty_terminal::ResourceGeneration,
        pid: u32,
        command: Unlogged,
    },
    /// surface에서 IME 조합을 시작했다.
    #[cfg(feature = "gui")]
    ImeCompositionStart {
        surface_id: u32,
    },
    /// 조합이 끝났다. 확정했는지 취소했는지는 담지 않는다.
    #[cfg(feature = "gui")]
    ImeCompositionEnd {
        surface_id: u32,
    },
    /// 도구 메뉴 항목을 실행했다. 본체 도구면 plugin_id가 None이다.
    #[cfg(feature = "gui")]
    ToolInvoked {
        tool_id: String,
        plugin_id: Option<String>,
    },
    /// 프로세스 종료 통지. 종료 코드를 관측하지 못했으면 exit_code는 None이다.
    ProcessExited {
        surface_id: u32,
        exit_code: Option<i32>,
    },
    /// 알림 source는 host 또는 생성한 plugin ID다.
    NotificationCreated {
        id: u64,
        level: crate::notification::NotificationLevel,
        title: String,
        body: String,
        source: String,
    },
    TabCreated {
        tab_id: u32,
        pane_id: u32,
        workspace_id: u32,
        kind: String,
    },
    /// 탭 종료 통지. is_user_close의 뜻은 [`PendingSurfaceClosed`]와 같다.
    TabClosed {
        tab_id: u32,
        pane_id: u32,
        is_user_close: bool,
    },
    TabMoved {
        tab_id: u32,
        from_pane: u32,
        to_pane: u32,
    },
    /// pane 생성 통지. 전송 parent_pane_group은 현재 None이다.
    PaneCreated {
        pane_id: u32,
        workspace_id: u32,
    },
    /// pane 종료 통지. is_user_close의 뜻은 [`PendingSurfaceClosed`]와 같다.
    PaneClosed {
        pane_id: u32,
        is_user_close: bool,
    },
    /// window_id는 쌓지 않는다. 발행할 때 workspace를 가진 창을 조회해 채운다.
    WorkspaceCreated {
        workspace_id: u32,
        name: String,
    },
    /// workspace 종료 통지. is_user_close의 뜻은 [`PendingSurfaceClosed`]와 같다.
    WorkspaceClosed {
        workspace_id: u32,
        is_user_close: bool,
    },
    /// 이 인스턴스에서 커밋된 분할 비율이 바뀌었다. mirror workspace의 트리 교체로는 쌓지 않는다. in_tab이면 owner_id는 surface 배치를 가진 tab, 아니면 pane 배치를 가진
    /// workspace다. path는 분할 트리 루트에서 그 분할까지의 경로이며 false는 first, true는 second다.
    SplitRatioChanged {
        owner_id: u32,
        in_tab: bool,
        path: Vec<bool>,
        ratio: f32,
    },
    /// 폴링으로 분할 방향을 알 수 없어 분할한 호출부가 직접 쌓는다.
    PaneSplit {
        original_pane: u32,
        new_pane: u32,
        direction: crate::model::SplitDirection,
    },
    /// 실행한 hook ID와 이벤트를 전달한다. surface_id가 0이면 전역 hook이다.
    HookFired {
        hook_id: u64,
        event_kind: String,
        surface_id: u32,
        /// CommandCompleted에서 관측한 종료 코드. task 완료 판정은 0이면 성공, 그 외에는 실패로 쓴다.
        /// 다른 이벤트는 None이다.
        exit_code: Option<i32>,
        /// 관측 값. 훅 바인딩이 받는 값에서 출력 원문만 뺀 것이다.
        payload: serde_json::Value,
    },
    /// 프로세스 시작과 hello를 마친 plugin.
    PluginLoaded {
        plugin_id: String,
        version: String,
    },
    PluginEnableToggled {
        plugin_id: String,
        enabled: bool,
    },
    /// 종료 reason은 user·ipc·crash 문자열이다.
    PluginUnloaded {
        plugin_id: String,
        reason: String,
    },
    PluginError {
        plugin_id: String,
        error_kind: String,
        message: String,
    },
    /// change_kind는 installed·removed 중 하나다.
    PluginRegistryChanged {
        plugin_id: String,
        change_kind: String,
        detail: serde_json::Value,
    },
    PluginSurfaceKindRegistered {
        plugin_id: String,
        kind: String,
        rendering: String,
    },
    #[cfg(feature = "gui")]
    FileStepRequested {
        target: crate::runtime::surfaces::surface_binding::SurfaceBinding,
        kind: String,
        forward: bool,
    },
    /// 사용자가 surface 에 보낸 새로고침 요청. 전달 직전에 같은 세대·kind 인지 다시 확인한다.
    #[cfg(feature = "gui")]
    SurfaceRefreshRequested {
        target: crate::runtime::surfaces::surface_binding::SurfaceBinding,
        kind: String,
        /// `shortcut` 또는 `palette`.
        trigger: &'static str,
    },
    /// 사용자가 플러그인 surface 에 보낸 확대 요청. 전달 규칙은 새로고침 요청과 같다.
    #[cfg(feature = "gui")]
    SurfaceZoomRequested {
        target: crate::runtime::surfaces::surface_binding::SurfaceBinding,
        kind: String,
        /// `in`, `out`, `reset` 중 하나.
        change: &'static str,
        /// `shortcut` 또는 `palette`.
        trigger: &'static str,
        /// WebView kind 면 요청을 만든 시점에 해석한 요청 배율(%).
        zoom: Option<f64>,
    },
}

/// 새로고침·확대 요청 대상이 키를 누른 시점의 세대·kind 그대로인가. 닫기·변환·재생성 뒤에는 거짓이다.
#[cfg(feature = "gui")]
pub(crate) fn refresh_target_current(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    target: &crate::runtime::surfaces::surface_binding::SurfaceBinding,
    kind: &str,
) -> bool {
    target.current(engine)
        && engine
            .core
            .find_surface_by_id(target.surface_id())
            .is_some_and(|descriptor| descriptor.kind() == kind)
}
