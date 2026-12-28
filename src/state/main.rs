//! Main View presentation and application request state.

/// 이동 대기 중인 대상의 종류와 ID. "이곳으로 이동"은 메뉴 대상과 종류가 같을 때만 켠다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingMove {
    Workspace(u32),
    Surface(tasty_model::SurfaceId),
    Tab(tasty_model::TabId),
    Pane(tasty_model::PaneId),
}

/// Every view holds a handle to the same app-owned slot. The source survives
/// parking and reattachment without retaining any native window identity.
#[derive(Clone, Debug, Default)]
pub(crate) struct PendingMoveSlot(std::sync::Arc<std::sync::Mutex<Option<PendingMove>>>);
impl PendingMoveSlot {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<PendingMove>> {
        use std::sync::atomic::AtomicBool;
        static REPORTED: AtomicBool = AtomicBool::new(false);
        tasty_utils::poison::recover_mutex(self.0.lock(), "pending move", &REPORTED)
    }
    pub(crate) fn get(&self) -> Option<PendingMove> {
        *self.lock()
    }
    pub(crate) fn set(&self, item: Option<PendingMove>) {
        *self.lock() = item;
    }
    pub(crate) fn reconcile<'a>(
        &self,
        mut engines: impl Iterator<Item = &'a crate::core::CoreState>,
    ) {
        if let Some(item) = self.get()
            && !engines.any(|e| {
                crate::adapters::ui::overlays::move_source::workspace_of(e, item).is_some()
            })
        {
            self.set(None);
        }
    }
    #[cfg(test)]
    pub(crate) fn local(&self, engine: &crate::core::CoreState) -> Option<PendingMove> {
        self.get().filter(|item| {
            crate::adapters::ui::overlays::move_source::workspace_of(engine, *item).is_some()
        })
    }
}
use super::*;

pub struct MainViewState {
    pub(crate) move_slot: PendingMoveSlot,
    pub(crate) terminal_views: terminal_view::TerminalViewports,
    pub(crate) navigation: navigation::NavigationState,
    /// Window scope identity carried through park and restore with the View.
    #[cfg(feature = "gui")]
    pub(crate) window_key: tasty_model::OwnedNodeKey,
    /// 이 View 창의 포커스 칸. 창 루트가 같은 칸을 든다(`focus_node::WindowFocus`).
    #[cfg(feature = "gui")]
    pub(crate) window_focus: focusing::focus_node::WindowFocus,
    #[cfg(feature = "gui")]
    pub(crate) composition: Option<focusing::focus_node::Composition>,
    pub(crate) layout_previews: layout_preview::LayoutPreviews,
    pub(crate) attach_pending: attach_pending::AttachPending,
    #[cfg(feature = "gui")]
    pub(crate) closing: std::collections::BTreeSet<u32>,
    #[cfg(feature = "gui")]
    pub(crate) close_frame_pending: bool,
    #[cfg(all(feature = "gui", debug_assertions))]
    pub(crate) debug_loading: Option<super::loading::Loading>,
    pub(crate) attach_waits:
        std::collections::HashMap<u32, Vec<super::attach_pending::waits::Wait>>,
    /// 원격 프로그램의 OSC 52 쓰기 대기. 응답 대기 표시에만 들어가고 탭·LNB 로딩 표시에는 넣지 않는다.
    pub(crate) attach_copy_waits:
        std::collections::HashMap<u32, Vec<super::attach_pending::waits::Wait>>,
    /// Tab bar viewport by stable pane ID; never part of the domain layout.
    #[cfg(feature = "gui")]
    pub(crate) tab_bar_scroll: std::collections::HashMap<u32, LogicalPx>,
    /// 카테고리별로 마지막에 선택한 워크스페이스 ID. 영속화하지 않는다.
    /// 재정렬에 영향을 받지 않도록 인덱스 대신 ID를 저장하며, 찾지 못하면 첫 항목을 선택한다.
    #[cfg(any(feature = "gui", debug_assertions, test))]
    pub(crate) category_last_active: std::collections::HashMap<
        tasty_utils::id::WorkspaceCategoryId,
        tasty_utils::id::WorkspaceId,
    >,
    /// 설정 모달 열기 요청. 화면에 이미 표시됐는지는 ViewRegistry의 활성 모달로 확인한다.
    /// redraw의 dispatch_pending_modal_opens 또는 Escape 처리가 요청을 지운다.
    // release 헤드리스에는 이 요청을 읽는 경로가 없다.
    #[cfg(any(feature = "gui", debug_assertions))]
    pub(crate) settings_open_requested: bool,
    /// 플러그인 모달 열기 요청. dispatch_pending_modal_opens가 처리한 뒤 지운다.
    #[cfg(feature = "gui")]
    pub(crate) plugins_open: bool,
    /// 계정 창 열기 요청. dispatch_pending_modal_opens가 처리한 뒤 지운다.
    #[cfg(feature = "gui")]
    pub(crate) accounts_open: bool,
    #[cfg(feature = "gui")]
    pub(crate) display_window: bool,
    /// 일반 메인 윈도우 전환의 이 창 번호와 창 목록.
    #[cfg(feature = "gui")]
    pub(crate) window_switch: main_window_switch::WindowSwitch,
    /// 메인 창의 Bay 배치. 프레임을 시작할 때 사이드바의 숨김과 설정에서 다시 만든다.
    /// 프레임 사이의 입력 처리는 직전 프레임의 값을 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) bay_layout: tasty_bay_layout::BayLayout,
    /// 왼쪽(0)·오른쪽(1) 사이드바가 보이는지(창마다, 저장하지 않음). 숨기면 자리를 차지하지 않고 작업 영역 변에
    /// 다시 여는 탭만 남는다. 꺼진 사이드바(`on` 거짓)는 이 값과 무관하게 배치에 없다. 자리는
    /// `adapters::ui::bay::sidebar_slot`이 정한다.
    #[cfg(feature = "gui")]
    pub(crate) sidebar_visible: [bool; 2],
    /// 상단바·하단바가 보이는지(창마다, 저장하지 않음). 꺼진 바(`on` 거짓)는 이 값과 무관하게 배치에 없다.
    #[cfg(feature = "gui")]
    pub(crate) top_bar_visible: bool,
    #[cfg(feature = "gui")]
    pub(crate) bottom_bar_visible: bool,
    /// 지금 설정에서 왼쪽(0)·오른쪽(1) 사이드바 접기 버튼의 원천(머리 행 버튼 또는 첫 Collapse 항목). 없으면 그
    /// 사이드바의 다시 여는 탭은 기본 자리에 선다. 프레임 앞 배치 확정(`settle_bay_layout`)이 정하고, 원천이 바뀌면 그
    /// 사이드바의 `sidebar_reopen_along`을 버린다.
    #[cfg(feature = "gui")]
    pub(crate) sidebar_collapse_source:
        [Option<crate::adapters::ui::chrome::bars::CollapseSource>; 2],
    /// 직전 패스에 상단바(0)·하단바(1)의 다시 여는 탭을 보이게 그린 사각형.
    #[cfg(feature = "gui")]
    pub(crate) bar_reopen_shown: [Option<egui::Rect>; 2],
    /// 직전 패스에 상단바(0)·하단바(1) 탭의 보이는 툴팁 사각형.
    #[cfg(feature = "gui")]
    pub(crate) bar_reopen_tips: [Option<egui::Rect>; 2],
    /// 왼쪽(0)·오른쪽(1) 사이드바 다시 여는 탭의 세로 자리. 그 사이드바를 마지막으로 그린 패스에서 접기 버튼이
    /// 일부라도 보였을 때 버튼(클립 전) 위 끝을 타이틀바 아래 끝에서 잰 논리 px다. 그런 패스가 없었으면 `None`이다.
    #[cfg(feature = "gui")]
    pub(crate) sidebar_reopen_along: [Option<f32>; 2],
    /// 직전 패스에 왼쪽(0)·오른쪽(1) 사이드바의 다시 여는 탭을 보이게 그린 사각형(egui 논리 좌표). 그리지 않았거나
    /// egui가 처음 크기를 재느라 보이지 않게 그린 패스에는 `None`이다. 창 입력(리사이즈 양보)과 WebView 구멍이 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) sidebar_reopen_shown: [Option<egui::Rect>; 2],
    /// 직전 패스에 보인 왼쪽(0)·오른쪽(1) 사이드바 탭 툴팁의 사각형(egui 논리 좌표). WebView 구멍이 탭과 함께 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) sidebar_reopen_tip: [Option<egui::Rect>; 2],
    /// 직전 패스에 사이드바가 작업 영역 쪽으로 띄워 실제로 보인 툴팁의 사각형(egui 논리 좌표). 사이드바를 그리지
    /// 않은 패스에는 비어 있다. WebView 구멍이 다시 여는 탭과 함께 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) sidebar_tooltips: Vec<egui::Rect>,
    /// 직전 패스에 사이드바나 상·하 바가 보이게 그린 알림 요약의 사각형(egui 논리 좌표)과 그 바의 변. 요약을 그리지
    /// 않은 패스에는 비어 있다. 단축키가 요약을 누른 것과 같은 자리에 알림 팝업을 연다.
    #[cfg(feature = "gui")]
    pub(crate) notifications_summary: Option<(egui::Rect, tasty_bay_layout::BaySide)>,
    /// 직전 패스에 그린 상태바의 사각형(egui 논리 좌표). 요약이 보이지 않을 때 단축키가 연 알림 팝업은 그 위,
    /// 작업 영역 왼쪽 아래에 선다.
    #[cfg(feature = "gui")]
    pub(crate) status_bar_rect: Option<egui::Rect>,
    /// 단축키·명령이 알림 팝업 토글을 요청했고 아직 자리를 정하지 않았다. 팝업이 열린 첫 패스의 팝업 층이 그 패스의
    /// 바·상태바 배치로 자리를 정한다(같은 입력 처리에서 바를 접은 뒤 연 경우, 첫 그리기 전에 연 경우 포함).
    #[cfg(feature = "gui")]
    pub(crate) notifications_place_pending: bool,
    /// 바의 Tools 항목이 연 도구 메뉴의 출처. 메뉴가 열린 동안 매 프레임 그 항목 자리로 메뉴를 다시 놓는다.
    #[cfg(feature = "gui")]
    pub(crate) tools_menu_anchor:
        Option<crate::adapters::ui::chrome::sidebar::tools::ToolsMenuAnchor>,
    /// 창 가장자리의 리사이즈 방향. egui가 커서 모양을 덮어쓰므로 프레임 안에서 적용한다.
    /// Windows/Linux의 장식 없는 창에서 사용하며 콘텐츠·오버레이 위에서는 해제한다.
    #[cfg(feature = "gui")]
    pub(crate) pending_resize_cursor: Option<winit::window::ResizeDirection>,
    /// 다시 여는 탭이 포인터 아래에서 사라진 패스가 세운다. 프레임 뒤에 창이 지금 포인터 자리의 리사이즈 커서를
    /// 다시 판정한다(포인터가 움직이지 않으면 커서 이동 사건이 오지 않는다).
    #[cfg(feature = "gui")]
    pub(crate) recheck_resize_cursor: bool,
    /// 누른 수식키에 맞는 탭·워크스페이스 전환 대상. 창 포커스를 잃으면 해제한다.
    #[cfg(feature = "gui")]
    pub(crate) switch_overlay:
        Option<crate::adapters::ui::overlays::switch_overlay::SwitchOverlayState>,
    /// 단축키 안내의 누름·숨김·드래그 상태. 영속 위치·크기는 Settings::modifier_hint에 있다.
    #[cfg(feature = "gui")]
    pub(crate) modifier_hint:
        crate::adapters::ui::overlays::modifier_hint_overlay::ModifierHintRuntime,
    /// 튜토리얼의 진행 상태와 시작 요청. 사용자 입력과 렌더 경로에서 사용한다.
    #[cfg(feature = "gui")]
    pub(crate) tutorial: tasty_tutorial::TutorialRuntime,
    #[cfg(feature = "gui")]
    pub(crate) tutorial_history: crate::adapters::ui::tutorial::History,
    #[cfg(feature = "gui")]
    pub(crate) tutorial_network: crate::adapters::ui::tutorial::NetworkReader,
    /// All transient dialog/popup state.
    #[cfg(feature = "gui")]
    pub(crate) dialogs: DialogState,
    /// 측정한 탭 바 높이(물리 픽셀). 측정 전에는 0이며 논리 길이 토큰을 초기값으로 넣지 않는다.
    #[cfg(any(feature = "gui", test))]
    pub(crate) tab_bar_height: PhysicalPx,
    /// 지금 화면에 드러난 네이티브 WebView 영역(물리 픽셀). egui보다 위에 그려지므로
    /// 탭 스트립 툴팁이 이 영역을 피해 배치한다. WebView 동기화가 매 프레임 갱신한다.
    #[cfg(feature = "gui")]
    pub(crate) native_content_rects: Vec<tasty_model::PhysicalRect>,
    /// Popup manager for internal popups (notification panel, etc.).
    #[cfg(feature = "gui")]
    pub(crate) popups: crate::adapters::ui::PopupManager,
    /// 창마다 하나씩 표시하는 전체화면 무대. 영속화하지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) fullscreen_stage: Option<crate::adapters::ui::overlays::fullscreen::StageState>,
    /// 닫힌 무대의 on_close 처리 대기열. close_fullscreen_stage가 추가하고 렌더 경로가 꺼낸다.
    #[cfg(feature = "gui")]
    pub(crate) stage_closed_queue: Vec<crate::adapters::ui::overlays::fullscreen::StageId>,
    /// 무대 표시 중 미룬 기본 grid 갱신. 종료 후 첫 프레임에서 배율을 다시 맞출 때 사용한다.
    #[cfg(feature = "gui")]
    pub(crate) stage_deferred_grid_resync: bool,
    /// 이 창이 프레임을 그리는가(최소화·숨김이 아님). 창 이벤트·redraw·WebView 단축키 입구가
    /// `frames_stopped`로 갱신하고 레이아웃 스윕이 읽는다. 전송 시점 판정은 창 상태를 직접 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) window_drawn: bool,
    /// 마지막 레이아웃 스윕이 그리는 것으로 처리한 surface. 렌더가 이 밖의 터미널을 그렸으면
    /// 옛 크기로 그린 것이라 다음 redraw를 요청한다(docs/design/policies/render-on-draw.md).
    #[cfg(feature = "gui")]
    pub(crate) swept_drawn: std::collections::HashSet<u32>,
    /// Terminal text search state.
    #[cfg(feature = "gui")]
    pub(crate) search: crate::search_state::SearchState,
    /// Listening-port scanner async state machine. Driven by the port scanner
    /// popup: Idle → Loading (background thread + mpsc channel) → Ready / Failed.
    /// Reset to `Idle` when the popup closes.
    #[cfg(feature = "gui")]
    pub(crate) port_scan: crate::adapters::ui::popup::kinds::port_scanner::PortScanState,
    /// System-wide scan backing the favorites section's LISTEN/NONE badges.
    /// Independent of `port_scan`'s scope (Tasty/System) — always a full
    /// `scan_all()`, kicked only while at least one favorite is registered.
    /// Reset to `Idle` when the popup closes.
    #[cfg(feature = "gui")]
    pub(crate) port_favorites_scan: crate::adapters::ui::popup::kinds::port_scanner::PortScanState,
    /// 포트 스캐너의 검색어·정렬·열·적용한 상태 필터. 팝업을 닫거나 창을 없앴다가 다시 열어도 유지한다.
    #[cfg(feature = "gui")]
    pub(crate) port_filter: crate::adapters::ui::popup::kinds::port_scanner::FilterState,
    /// 원격 도구 프로필 목록에서 숨긴 프로토콜. 비어 있으면 모두 표시한다. `port_filter`처럼 유지한다.
    #[cfg(feature = "gui")]
    pub(crate) remote_tool_filter: std::collections::HashSet<String>,
    /// 응답을 기다리는 승인 요청. 승인 팝업이 맨 앞 요청을 보인다.
    #[cfg(feature = "gui")]
    pub(crate) approval_inbox: crate::adapters::ui::popup::kinds::approval::ApprovalInbox,
    /// Command palette UI state — query buffer, selection cursor, and a pending
    /// dispatch slot that MainView drains each frame.
    #[cfg(feature = "gui")]
    pub(crate) command_palette: crate::state::command_palette::CommandPaletteState,
    /// 토스트 표시 상태. 사용자·원격 연결 알림의 표시 규칙은 docs/design/systems/toast.md를 따른다.
    #[cfg(feature = "gui")]
    pub(crate) toasts: crate::adapters::ui::ToastManager,
    /// 공지와 조치 버튼을 표시하는 배너 관리자.
    #[cfg(feature = "gui")]
    pub(crate) banners: crate::adapters::ui::BannerManager,
    /// 상태바에 표시할 선택 surface의 Git branch 캐시. 무효화는 branch 모듈이 맡는다.
    #[cfg(feature = "gui")]
    pub(crate) branch_cache: branch::BranchCache,
    /// 연결하지 못한 저장된 원격 행의 안내 사본. 행 표지와 연결 팝업이 읽는다. 안내는 App이 넘긴다.
    #[cfg(feature = "gui")]
    pub(crate) attach_notices: crate::adapters::ui::notices::attach_notice::AttachNotices,
    /// 창 오른쪽 위 안내 열의 복원 실패·저장 멈춤 안내. 내용은 App이 넘긴다.
    #[cfg(feature = "gui")]
    pub(crate) restore_notices: crate::adapters::ui::notices::restore_notice::RestoreNotices,
    /// mirror 터미널 크기 동기화 실패의 배너 상태. 실패 목록은 App이 넘긴다.
    #[cfg(feature = "gui")]
    pub(crate) attach_size_syncs: crate::adapters::ui::notices::attach_size_sync::AttachSizeSyncs,
    /// 이 창에서 셸 통합 안내 배너를 이미 띄운 surface. 안내 요청을 한 번만 보내는 판단은 Core가 한다.
    #[cfg(feature = "gui")]
    pub(crate) shell_integration_hint_shown: std::collections::HashSet<u32>,
    /// kind별 최근 파일 목록. 읽기·저장은 RecentFilesStore가 담당한다.
    pub(crate) recent_files: crate::recent_files::RecentFiles,
    /// 현재 프레임에 보이는 플러그인 mesh 팝업이 있는지 나타낸다. WebView에 구멍으로 보이는 팝업
    /// (`PopupManager::plugin_cuts_webview_hole`)은 세지 않는다.
    /// 키·IME 처리에서 매니저 대신 이 캐시를 읽으며 draw_plugin_popups가 매번 초기화·갱신한다.
    // release 헤드리스에는 이 값을 읽는 경로가 없다.
    #[cfg(any(feature = "gui", debug_assertions))]
    pub(crate) plugin_popup_open: bool,
    /// 배너 영역의 마우스 입력을 아래로 전달하지 않도록 한다. 키보드 포커스와는 별개다.
    #[cfg(feature = "gui")]
    pub(crate) banner_hovered: bool,
    /// mirror 파일 경로 링크 위의 원격 위치 툴팁. 렌더 직전에 hover 링크에서 맞춘다.
    #[cfg(feature = "gui")]
    pub(crate) link_remote_tip:
        Option<crate::adapters::ui::notices::link_remote_tip::LinkRemoteTipState>,
    /// 현재 프레임에 그리는 호스트 팝업의 순번과 레이어. plugin 팝업과 그리기 순서를 정할 때 쓴다.
    #[cfg(feature = "gui")]
    pub(crate) popup_layers: Vec<(u64, egui::LayerId)>,
    /// 현재 프레임의 플러그인 팝업 셸 레이어. raw layer는 Area 순서에 등록되지 않아
    /// egui_bridge가 host/plugin 간 순서를 set_sublayer로 명시한다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_layers: Vec<(u64, egui::LayerId)>,
    /// native WebView 위에 뜬 egui 대상 팝업의 영역과 모드. docs/design/systems/webview.md.
    #[cfg(feature = "gui")]
    pub(crate) webview_overlay: crate::state::pointer::webview_overlay::OverlayFrame,
    /// Geometry of the last host and plugin paint, addressed to their runtime nodes.
    #[cfg(feature = "gui")]
    pub(crate) popup_paint: crate::adapters::ui::popup::key_input::occlusion::PopupPaint,
    /// 이번 프레임 창 덮개 후보의 입력(`plugin_bridge::window_covers`). 프레임마다 그리기 전에 둔다.
    #[cfg(feature = "gui")]
    pub(crate) cover_pass: crate::plugin_bridge::window_covers::CoverPass,
    /// 이번 egui 패스에 그린 plugin 창 덮개. plugin 그리기가 비우고 채우며 메인 창 패스 끝이 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_drawn_covers: Vec<crate::adapters::ui::popup::key_input::focus::WindowCover>,
    /// winit 이 누름을 처리할 때 남긴 누르기 직전 포커스. 그 누름을 처리한 egui 프레임이 끝나면 비운다.
    #[cfg(feature = "gui")]
    pub(crate) press_snapshot: Option<crate::adapters::ui::popup::key_input::route::PressSnapshot>,
    /// 이번 그리기 몫의 포커스 노드. 그 몫에 처음 든 키 사건 시점의 포커스 노드이고, 누름만 든 몫은 끊어 닫을 때의
    /// 포커스 노드다(`cut_key_frame`). 키가 들지 않고 끊기지도 않은 몫은 `None` 이고 지금 포커스 노드를 쓴다
    /// (`pass_focus_node`).
    #[cfg(feature = "gui")]
    pub(crate) segment_focus: Option<crate::state::focusing::focus_node::FocusNode>,
    /// The composing field’s node and whether focus had moved when its input arrived.
    #[cfg(feature = "gui")]
    pub(crate) segment_ime: Option<(focusing::focus_node::FocusedNode, bool)>,
    /// Concrete leaf assigned to egui during this input segment.
    #[cfg(feature = "gui")]
    pub(crate) segment_surface: Option<tasty_model::NodeKey>,
    /// 마지막으로 닫은 그리기 몫의 노드. 패스 시작이 비우고, host 팝업 층 그리기가 그 몫을 그리며 확정한 노드
    /// (`pass_focus_node`, 키 없는 몫은 그때의 포커스 노드)를 적는다. 팝업 층을 그리지 않은 패스는 닫을 때 그 몫의
    /// `segment_focus` 다(`close_input_pass`). 패스 출력 입구의 IME 허용(`ime_permission::window_ime_allowed`)이 그
    /// 몫 위젯의 IME 출력이 어느 노드의 것인지 읽는다. egui 가 내부 패스를 두 번 돌리면 최종 IME 출력을 낸 내부 패스의
    /// 값이다(`ime_output_source`).
    #[cfg(feature = "gui")]
    pub(crate) closed_segment_focus: Option<crate::state::focusing::focus_node::FocusNode>,
    /// 최종 IME 출력을 낸 egui 내부 패스의 그린 몫 노드(`InputPassState::note_pass_ime`). 패스 콜백 끝이 적고, egui 실행
    /// 뒤 `settle_ime_source` 가 꺼내 `closed_segment_focus` 로 둔다. IME 출력을 낸 내부 패스가 없으면 `None` 이다.
    #[cfg(feature = "gui")]
    pub(crate) ime_output_source: Option<Option<crate::state::focusing::focus_node::FocusNode>>,
    /// W2 회수 기록: 이번 구간에 OS 키 포커스 회수를 부른 WebView surface(`webview_sync::key_release`). 재회수를
    /// 막지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) webview_key_released: std::collections::BTreeSet<u32>,
    /// 프레임 동기화가 대기열에 남은 native 입력 때문에 OS 키 포커스 회수나 주기를 미뤘다. 대기열이 비면 동기화를 한 번
    /// 다시 예약하고(`webview_sync::key_release::key_focus_retry_due`), 그 전에 판정을 마친 동기화가 지운다.
    #[cfg(feature = "gui")]
    pub(crate) webview_key_focus_due: bool,
    /// OS 키 포커스 주기의 사건 기록(`webview_sync::key_give`).
    #[cfg(feature = "gui")]
    pub(crate) webview_key_give: crate::state::focusing::key_focus_give::KeyFocusGive,
    /// 이번 그리기 몫 키들의 사건 시점 복원 안내(안쪽 포커스를 가진 인스턴스, 없으면 `Some(None)`,
    /// `cut_key_frame`). 키가 없는 몫은 `None` 이다.
    #[cfg(feature = "gui")]
    pub(crate) segment_notice: Option<Option<crate::adapters::ui::popup::PopupInstanceId>>,
    /// 이번 그리기 몫이 열린 화면(무대 ID, 일반 화면이면 `None`). 몫을 열 때의 `fullscreen_stage_id` 다.
    #[cfg(feature = "gui")]
    pub(crate) segment_screen: Option<crate::fullscreen_stages::StageId>,
    /// 이번 그리기 몫이 그리기 중 전환 앞 화면에서 열린 몫이다(`seal_after_drawing_transition`). 그 화면이 아닌 화면을
    /// 그리면 위젯에 입력을 넣는 사건을 뺀다(`drop_input_without_its_node`).
    #[cfg(feature = "gui")]
    pub(crate) segment_before_transition: bool,
    /// 버튼별로 몫 폐기가 뺀 누름 중 아직 짝 뗌을 받지 않은 수(`egui::PointerButton` 순서). 눌려 있지 않은 버튼의 뗌이
    /// 오면 그 뗌을 빼고 하나 내린다. 그 버튼의 누름을 전달하면 0 이 된다.
    #[cfg(feature = "gui")]
    pub(crate) dropped_presses: [u8; egui::NUM_POINTER_BUTTONS],
    /// 직전 일반 화면 패스가 그린 탐색기 Find 입력칸의 egui 위젯 ID(`Id::value`). 일반 화면을 그릴 때마다 새로
    /// 채우고(`draw_egui_panels`) 무대 패스는 바꾸지 않는다. 그 칸이 받을 붙여넣기를 알아보는 데 쓴다
    /// (`HeldPastes::receive_find`).
    #[cfg(feature = "gui")]
    pub(crate) find_fields: Vec<u64>,
    /// 직전 일반 화면 패스가 그린 surface 본문 영역(egui Area id)과 그 surface id. 일반 화면을 그릴 때마다 새로
    /// 채우고(`draw_egui_panels`) 무대 패스는 바꾸지 않는다. 그리기 전 판정이 egui 포커스 위젯의 surface 를 찾는 데
    /// 쓴다(`focus_body_takes_keys`).
    #[cfg(feature = "gui")]
    pub(crate) surface_body_areas: Vec<(egui::Id, crate::input::tree::SurfacePort)>,
    /// Focus to restore when another surface has temporarily navigated its own widgets.
    #[cfg(feature = "gui")]
    pub(crate) parked_surface_focus: std::collections::HashMap<egui::Id, egui::Id>,
    /// egui 입력을 끊었을 때(`cut_key_frame`) 끊은 뒤 몫마다 그 몫의 첫 누름 스냅샷과 포커스 노드. 앞에서부터 다음
    /// 그리기들의 `press_snapshot`·`segment_focus` 가 된다.
    #[cfg(feature = "gui")]
    pub(crate) segments_after_cut:
        std::collections::VecDeque<crate::state::focusing::focus_node::SegmentAfterCut>,
    /// 이번 프레임의 키 주인. host 팝업 그리기가 이번 프레임 범위·표시 판정 뒤 한 번 정하고(`decide_frame_key_owner`),
    /// host 본문과 뒤에 그리는 plugin 팝업 렌더가 같은 값을 쓴다. 그리는 중 host 팝업이 닫혀도 바뀌지 않는다.
    /// plugin 렌더가 꺼내 비운다. `None`이면 이번 프레임에 정하지 않았다.
    #[cfg(feature = "gui")]
    pub(crate) frame_key_owner:
        Option<Option<crate::adapters::ui::popup::key_input::occlusion::PopupKeyOwner>>,
    /// 그리기 전에 만든 이번 프레임 plugin 팝업 instance id(`sync_plugin_popup_scopes`). 키 주인을
    /// 정할 때 이번 프레임 범위가 보이는 것만 plugin 후보로 삼는다. 키 주인을 정하며 꺼내 비운다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_frame_entries: Option<Vec<(u64, tasty_model::NodeKey)>>,
    /// 포커스 정규화가 마지막으로 본 엔진 포커스 surface. 바뀌었을 때만 새 경로 밖 팝업의 포커스를 푼다.
    #[cfg(feature = "gui")]
    pub(crate) focus_seen_surface: Option<Option<u32>>,
    /// 이전 프레임에 배치한 플러그인 팝업 중 그 플러그인이 편집 결과 회신을 약속한 instance. 붙여넣을 글자를 읽는
    /// 동안 기다릴지 키 시점에 정한다(`judge_plugin_popup_edit_key`).
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_replies: std::collections::HashSet<u64>,
    /// 다음 렌더에 플러그인 팝업 입력으로 보낼 편집 요청(instance id, 요청). App이 원래 키를 보류하며 넣는다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_edit_requests: Vec<(u64, tasty_plugin_protocol::RawInputEventWire)>,
    /// 이 창이 플러그인 팝업에 복사·잘라내기를 보낸 순번(instance id → 전역 순번). 팝업은 창
    /// 정보가 없고 Window 범위 팝업은 여러 창에 함께 보이므로, 복사 결과는 가장 최근에 보낸 창이
    /// 받는다(`App::deliver_plugin_copied_texts`). 팝업이 닫히면 지운다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_edit_sent: std::collections::HashMap<u64, u64>,
    /// 열린 플러그인 팝업의 소유 플러그인과 결속 범위. 그리기 전에 매 프레임 다시 만든다.
    /// 배치 결과가 아니라 선언과 결속 대상으로 정한 값이며, 파일 피커의 owner 범위를 정할 때 쓴다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_bound_scopes: crate::plugin_bridge::popup_scope::BoundPopupScopes,
    /// 현재 프레임 배너 Area의 레이어. 오버레이 그리기 순서를 정할 때 쓴다.
    #[cfg(feature = "gui")]
    pub(crate) banner_layer: Option<egui::LayerId>,
    /// 실제 클릭 가능한 창 버튼·상태 바 요소 위인지 나타낸다.
    /// 넓은 패널의 빈 여백과 구분해 가장자리 리사이즈가 우선권을 양보할지 판단한다.
    #[cfg(feature = "gui")]
    pub(crate) resize_edge_widget_hovered: bool,
    /// 직전 프레임에 그린 타이틀바 닫기 버튼 영역(논리 좌표). 없으면 OS가 버튼을 그린다.
    #[cfg(feature = "gui")]
    pub(crate) titlebar_close_rect: Option<egui::Rect>,
    /// 직전 패스에 그린 타이틀바 패널의 배치 영역(물리 좌표). 타이틀바를 그리지 않은 패스 뒤에는 없다.
    /// 좌버튼 누름을 터미널로 보낼지 정할 때 egui 판정(직전 패스의 포인터 위치)을 보완한다.
    #[cfg(feature = "gui")]
    pub(crate) titlebar_rect: Option<tasty_model::PhysicalRect>,
    /// 저장이 멈춘 동안 포인터가 받을 수 있는 영역(안내·닫기 버튼) 위에 있는지.
    #[cfg(feature = "gui")]
    pub(crate) halt_pointer_inside: bool,
    /// Core와 공유하는 프리셋 저장소 Arc. GUI 팝업이 읽으며 IPC는 AppServices 쪽 핸들을 사용한다.
    #[cfg_attr(
        not(feature = "gui"),
        expect(
            dead_code,
            reason = "headless receives the preset store copy but only gui popups read it"
        )
    )]
    pub(crate) preset_store: super::preset_catalog::PresetCatalog,
    /// Core와 공유하는 메모리 저장소. 화면 처리와 종료 정리에서도 사용한다.
    /// 선택 surface 변경(OSC 제목 갱신)을 감지할 이전 값.
    #[cfg(feature = "gui")]
    pub(crate) last_focused_surface_id: Option<u32>,
    /// 워크스페이스 전환을 감지할 이전 ID.
    #[cfg(feature = "gui")]
    pub(crate) last_active_workspace_id: Option<u32>,
    /// 탭 포커스 변경을 감지할 이전 (pane_id, tab_id).
    #[cfg(feature = "gui")]
    pub(crate) last_focused_tab: Option<(u32, u32)>,
    /// pane 간 탭 이동 감지용 tab_id → (pane_id, workspace_id, kind) 사본.
    /// 최초 조회는 비교 기준만 저장한다.
    #[cfg(feature = "gui")]

    /// Per-surface host view state for `ExplorerPanel` (directory entry cache, selection,
    /// sidebar tree expansion). `ExplorerPanel` itself only holds navigation/tab state.
    #[cfg(feature = "gui")]
    pub(crate) explorer_views: crate::adapters::ui::surface::explorer::view::ExplorerViewStore,

    /// 지금 키 사건을 받을 때 egui 가 무언가를 끄는 중이었는지(`shortcuts::egui_dragging`). 메인 창이 단계 4 앞에서
    /// 적고, 단계 4 의 탐색기 Esc 후보와 그 실행부가 같은 값을 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) key_event_dragging: bool,
    #[cfg(feature = "gui")]
    pub(crate) held_documents:
        std::collections::HashMap<u32, crate::adapters::ui::egui_panels::held_document::Preview>,

    /// 창의 누름 표: 뗌이 오지 않은 누름과 그 누름을 받은 노드, egui 적재 여부(`state::held_keys`).
    #[cfg(feature = "gui")]
    pub(crate) held_presses: super::focusing::held_keys::HeldPresses,

    /// Explorer의 파일 복사·잘라내기 목록. 앱의 모든 창이 같은 슬롯을 쓰며 로컬 경로는 OS 파일 클립보드에도 올린다. 저장하지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) explorer_clipboard: super::explorer::explorer_clipboard_slot::ExplorerClipboardSlot,
    /// OS 파일 클립보드. 시험 빌드에서는 메모리 대역이다.
    #[cfg(feature = "gui")]
    pub(crate) file_clipboard: crate::clipboard::files::Handle,
    #[cfg(feature = "gui")]
    pub(crate) explorer_file_requests: crate::app::files::explorer_files::Requests,
    pub(crate) script_reads:
        std::collections::VecDeque<crate::app::files::local_reads::PendingScript>,

    /// workflow 그래프의 조회·레이아웃 캐시와 줌·이동·선택 상태.
    #[cfg(feature = "gui")]
    pub(crate) child_graph_catalog:
        std::sync::Arc<crate::adapters::ui::surface::child_graph::catalog::Catalog>,
    pub(crate) child_graph_views:
        std::collections::HashMap<u32, crate::adapters::ui::surface::child_graph::ChildView>,
    pub(crate) workflow_graph_views:
        crate::adapters::ui::surface::workflow_graph::WorkflowGraphViewStore,

    /// 활성 플러그인의 도구 메뉴 항목. 매니저의 등록·활성 상태가 바뀔 때 갱신한다.
    #[cfg(feature = "gui")]
    pub(crate) tool_registry: crate::plugin::tool_registry::ToolRegistry,

    /// 팔레트에 표시할 플러그인 명령 사본. PopupDef의 draw는 매니저에 직접 접근할 수 없다.
    #[cfg(feature = "gui")]
    pub(crate) palette_plugin_commands: Vec<crate::plugin::command_registry::PluginCommandEntry>,

    /// 팔레트에서 선택한 플러그인 명령과 선택한 시점의 대상. App이 매니저에 전달한다.
    #[cfg(feature = "gui")]
    pub(crate) pending_plugin_command_invokes: Vec<(
        String,
        String,
        super::focusing::command_target::CommandTarget,
    )>,

    /// 도구 메뉴에서 선택한 이벤트 대기열. App이 매니저에 전달한다.
    #[cfg(feature = "gui")]
    pub(crate) pending_tool_events: Vec<(String, serde_json::Value)>,
    /// 이 창의 입력에서 생긴 호스트 이벤트. `observe_window_focus`가 engine 큐로 옮긴다.
    #[cfg(feature = "gui")]
    pub(crate) pending_host_events: Vec<crate::core::host_event::PendingHostEvent>,
    /// 이 창이 시작을 알린 IME 조합.
    #[cfg(feature = "gui")]
    pub(crate) ime_composition: crate::view::main::keys::ime_events::CompositionEvents,

    /// App이 열 플러그인 팝업 요청.
    #[cfg(feature = "gui")]
    pub(crate) pending_popup_opens: Vec<PendingPopupOpen>,

    /// 파일 핸들러의 플러그인 IPC 요청(메서드, 대상, 결과를 받을 run). App이 전달한다.
    #[cfg(feature = "gui")]
    pub(crate) pending_handler_ipc: Vec<(String, crate::file::format::FileTarget, Option<u64>)>,

    /// OS 기본 프로그램으로 열 요청. App이 worker에 넘기고 결과를 이 창에 알린다.
    #[cfg(feature = "gui")]
    pub(crate) pending_os_opens: Vec<crate::app::files::os_open::WindowOpen>,

    /// 허브 팝업에서 확인한 설치. App이 파일을 쓰고 등록까지 끝낸다.
    #[cfg(feature = "gui")]
    pub(crate) pending_hub_installs: Vec<crate::app::settings::hub_installs::HubInstall>,

    /// 사용자가 선택한 파일 처리기 이력. 창을 만들 때 공용 파일에서 읽고 선택할 때마다 저장한다.
    #[cfg(feature = "gui")]
    pub(crate) file_handler_recent: crate::file::handler::recent::RecentPicks,

    /// 외부 파일 드래그 중 경로 목록. 취소하거나 drop하면 지운다.
    #[cfg(feature = "gui")]
    pub(crate) drop_hover: Option<DropHoverState>,

    /// drop한 파일 경로. 프레임 끝에 DispatchFile 명령으로 처리한다.
    #[cfg(feature = "gui")]
    pub(crate) pending_file_drops: Vec<std::path::PathBuf>,

    /// 놓은 자리(물리 px). 끄는 동안 포인터 좌표가 없는 네이티브 Wayland drop이 함께 넘긴다.
    #[cfg(feature = "gui")]
    pub(crate) pending_drop_position: Option<(PhysicalPx, PhysicalPx)>,

    /// 렌더 중 발견한 팝업 닫기 요청. App이 매니저에 전달한다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_closes: Vec<(u64, tasty_plugin_protocol::PopupCloseReason)>,

    /// 클릭한 플러그인 팝업을 앞으로 가져올 요청. 렌더 중에는 매니저를 변경하지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_focus_bumps: Vec<u64>,

    /// 플러그인 팝업의 (instance_id, 콘텐츠 물리 rect). GPU가 z-order에 맞춰 mesh를 합성한다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_mesh_popup_regions: Vec<(u64, tasty_model::PhysicalRect)>,

    /// 이번 프레임에 포커스 띠를 칠할 leaf. 탭 바 갱신 뒤 한 번 모으고 링과 띠가 함께 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) surface_focus_edges: Vec<crate::state::focusing::surface_focus::FocusEdgeLeaf>,

    /// 프레임마다 정한 host 키 포커스 값(`state::key_focus`). 칠하기·강조 해제·mesh·plugin 통지가 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) key_focus: crate::state::focusing::key_focus::KeyFocusFrames,

    /// 화면에 낸 프레임의 키 포커스 값과 마지막으로 알린 값(`state::key_focus_exits`). plugin `surface.unfocused` 감지가 읽는다.
    #[cfg(feature = "gui")]
    pub(crate) key_focus_exits: crate::state::focusing::key_focus_exits::KeyFocusExits,

    /// 버튼마다 그 누름을 받은 곳(창 테두리·위 층·mesh leaf·아래 내용). 뗌과 누른 채 이동은 포인터 위치와 관계없이
    /// 이 표가 정한 곳으로 간다(`state::pointer_grabs`).
    #[cfg(feature = "gui")]
    pub(crate) pointer_grabs: crate::state::pointer::pointer_grabs::PointerGrabs,

    /// 키 포커스가 있는 플러그인 팝업의 IME 캐럿(창 물리 좌표).
    /// PopupPaintFrame에서 받은 값을 렌더 때 갱신하며 MainView가 OS 후보창 위치에 사용한다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_ime_cursor_area: Option<tasty_model::PhysicalRect>,

    /// 플러그인 팝업별 context 전송 상태. MeshForwardCommon을 사용한다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_mesh_popup_forward:
        std::collections::HashMap<u64, crate::plugin_bridge::MeshForwardCommon>,

    /// 플러그인 팝업 키 결속(키마다 첫 누름을 받은 인스턴스). wire 수집이 egui 입력 순서대로 읽고 고친다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_key_bindings: crate::plugin_bridge::PluginKeyBindings,

    /// 버튼·키 누름을 전달한 플러그인 팝업과 소유자. 팝업을 닫을 때 지운다.
    /// file_handler.dispatch가 사용자 요청으로 분류할 때 사용하는 기록이다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_popup_user_activated:
        crate::ipc::request_scope::popup_activations::PopupActivations,

    /// Opaque identity of the native View that produced navigation gestures.
    /// App owns the actual one-shot proof records; dropping the View invalidates this weak token.
    #[cfg(feature = "gui")]
    pub(crate) webview_identity: std::sync::Weak<()>,

    /// 사용자가 요청한 webview 탐색(주소 입력·뒤로·앞으로·새로고침). sync_webviews가 소비한다.
    #[cfg(feature = "gui")]
    pub(crate) webview_user_nav: Vec<(u32, crate::webview::WebViewUserNav)>,

    /// 에이전트가 IPC로 요청한 히스토리 이동. sync_webviews가 호스트 출처로 소비한다.
    #[cfg(feature = "gui")]
    pub(crate) webview_agent_nav: Vec<(u32, crate::webview::WebViewHistoryStep)>,

    /// debug IPC가 요청한 로드 중지. 사용자 진입점이 없는 조작이라 사용자 탐색 큐와 나눈다.
    #[cfg(all(feature = "gui", debug_assertions))]
    pub(crate) debug_webview_stop: Vec<u32>,

    /// 플러그인 배너의 (instance_id, 콘텐츠 물리 rect). 호스트 egui 뒤에 mesh를 합성한다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_mesh_banner_regions: Vec<(u64, tasty_model::PhysicalRect)>,

    /// 플러그인 배너별 context 전송 상태. MeshForwardCommon을 사용한다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_mesh_banner_forward:
        std::collections::HashMap<u64, crate::plugin_bridge::MeshForwardCommon>,

    /// 크기·입력 변경 없이 다시 그려야 할 팝업 인스턴스.
    /// 플러그인 자체 요청과 원격 조회 결과 수신이 이 집합을 채운다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_mesh_popup_pending_repaint: std::collections::HashSet<u64>,

    /// 플러그인 자체 repaint 요청을 받은 배너 인스턴스.
    #[cfg(feature = "gui")]
    pub(crate) plugin_mesh_banner_pending_repaint: std::collections::HashSet<u64>,

    /// html surface마다 주소 띠가 차지하는 높이. 패널 위쪽에서 페이지가 시작할 곳까지다.
    /// egui 패스가 다시 채우고 WebView 동기화가 이만큼 native 페이지를 내린다(docs/surfaces/html/index.md).
    #[cfg(feature = "gui")]
    pub(crate) html_content_insets:
        std::collections::HashMap<u32, tasty_type_geometry::length::LogicalPx>,

    /// html surface 주소 띠의 입력·시도 주소·파일 확인·키보드 포커스 상태.
    #[cfg(feature = "gui")]
    pub(crate) html_address: crate::adapters::ui::surface::html_address::HtmlAddressBands,

    /// UI·도메인 Intent 대기열. 처리 규칙은 docs/design/flows/action-dispatch.md를 따른다.
    pub(crate) pending_intents: Vec<crate::intent::DispatchedIntent>,
}
