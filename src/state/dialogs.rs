//! GUI 대화상자·팝업의 임시 입력 상태.

use super::selection;

/// 링크 우클릭 시점의 대상. 출력·스크롤·크기가 바뀌어도 같은 대상을 처리하도록
/// 표시 문자열과 선택 좌표를 저장하며 렌더 캐시를 참조하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalLinkMenu {
    pub(crate) external_uri: Option<String>,
    pub(crate) surface_id: u32,
    /// 첫 세그먼트의 시작 셀(포함).
    pub(crate) start: selection::SelectionPoint,
    /// 마지막 세그먼트의 끝 셀(포함).
    pub(crate) end: selection::SelectionPoint,
    /// 우클릭 시점에 그 범위에서 추출한 화면 텍스트. OSC 8 이면 URI 가 아니라 라벨이다.
    pub(crate) text: String,
    /// "연결 동작" 이 picker 에 넘길 대상. `None` 이면 항목을 노출하지 않는다
    /// (mailto 등 핸들러로 열 곳이 없는 scheme).
    pub(crate) open_with: Option<crate::file::dispatch::DispatchTarget>,
    /// 원격(mirror) surface 의 경로 링크 — 원격에 열 수 있는 핸들러만 picker 에 싣는다.
    pub(crate) remote_path: bool,
}

/// A pending native context menu request. 화면을 제출한 뒤에 처리하며 그 사이 다른 요청이 대상을 닫거나 옮길 수 있어
/// 순번이 아니라 ID를 담는다.
#[derive(Clone)]
pub enum PendingNativeMenu {
    Tab {
        tab_id: u32,
        x: f32,
        y: f32,
    },
    Pane {
        pane_id: u32,
        x: f32,
        y: f32,
    },
    Workspace {
        workspace_id: u32,
        x: f32,
        y: f32,
    },
    /// 터미널 메뉴 위치는 논리 픽셀이다.
    TerminalSurface {
        surface_id: u32,
        x: f32,
        y: f32,
    },
    /// 링크 선택·복사·연결 메뉴. 위치는 논리 픽셀이다.
    TerminalLink {
        link: TerminalLinkMenu,
        x: f32,
        y: f32,
    },
    /// 터미널 외 surface의 메뉴. 위치는 논리 픽셀이다.
    Surface {
        surface_id: u32,
        x: f32,
        y: f32,
    },
    /// 파일·다중 선택·빈 영역의 파일 메뉴. 빈 paths는 cwd를 뜻한다.
    /// single_is_dir는 paths가 하나일 때만 유효하며 위치는 논리 픽셀이다.
    Explorer {
        surface_id: u32,
        paths: Vec<std::path::PathBuf>,
        cwd: std::path::PathBuf,
        single_is_dir: bool,
        x: f32,
        y: f32,
    },
    /// 즐겨찾기의 폴더를 현재 explorer에 적용할 수 있도록 surface_id를 보관한다.
    ExplorerFavorite {
        surface_id: u32,
        path: std::path::PathBuf,
        x: f32,
        y: f32,
    },
    /// 좁은 explorer 칸에서 접은 툴바 명령 메뉴. 위치는 논리 픽셀이다.
    ExplorerMore {
        surface_id: u32,
        x: f32,
        y: f32,
    },
    NewWorkspaceButton {
        x: f32,
        y: f32,
    },
    WorkspaceCategoryHeader {
        cat_id: tasty_model::WorkspaceCategoryId,
        x: f32,
        y: f32,
    },
    SidebarBackground {
        x: f32,
        y: f32,
    },
    NewTabButton {
        pane_id: u32,
        x: f32,
        y: f32,
    },
}

/// 원격 이름 변경 요청 하나를 기다리는 이름 변경 팝업.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RenameWaiting {
    /// 파일 작업 대기열이 준 요청 번호.
    pub(crate) request: u64,
    /// 대기 줄에 적을 원격 이름.
    pub(crate) host: String,
    /// 원격이 성공을 알렸다. 팝업이 다음 프레임에 닫힌다.
    pub(crate) done: bool,
}

/// 큐 팝업의 항목 하나와 그 항목을 넣은 요청의 출처. 앞 항목이 닫히면 다음 항목은 자기 출처로 열린다.
/// 사용자 출처가 아니면 포커스 없이 passive로 열린다.
#[derive(Debug, Clone)]
pub(crate) struct Queued<T> {
    pub(crate) item: T,
    pub(crate) origin: crate::core::origin::IntentOrigin,
}

/// 시험용: 사용자 출처로 넣은 항목.
#[cfg(test)]
impl<T> From<T> for Queued<T> {
    fn from(item: T) -> Self {
        Self {
            item,
            origin: crate::core::origin::IntentOrigin::User {
                source: crate::core::origin::UserSource::Menu("test"),
            },
        }
    }
}

impl<T> std::ops::Deref for Queued<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.item
    }
}

impl<T> std::ops::DerefMut for Queued<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.item
    }
}

/// 대화상자·팝업의 임시 상태. 새 항목은 RequestContext 최상위 대신 여기에 둔다.
pub struct DialogState {
    #[cfg(feature = "gui")]
    pub(crate) capture_queue: crate::adapters::ui::overlays::capture_queue::Panel,
    #[cfg(feature = "gui")]
    pub(crate) plugin_window_requests: Vec<(String, String, bool)>,
    #[cfg(feature = "gui")]
    pub(crate) surface_menus: crate::view::main::menus::plugin_menu::Catalog,
    #[cfg(feature = "gui")]
    pub(crate) fallback_menu: Option<crate::adapters::ui::menus::fallback_menu::Menu>,
    pub(crate) pending_native_menu: Option<PendingNativeMenu>,
    pub(crate) tab_drag: Option<TabDragState>,
    pub(crate) ws_drag: Option<WsDragState>,
    /// 안내 모달의 [권한 설정 열기]가 눌렸는지 나타낸다. 팝업을 그리는 코드는 winit
    /// 이벤트 루프에 접근할 수 없어 여기에 표시만 하고, App 계층이 프레임 시작에 읽어
    /// 처리한다.
    pub(crate) permission_settings_requested: bool,
    /// 닫힌 파일 처리기 선택. 선택 데이터는 인스턴스에 있고, 닫을 때 결과와 함께 여기로 옮겨
    /// App이 프레임 끝에 실행한다.
    pub(crate) finished_handler_pickers: Vec<FileHandlerPickerData>,
    /// 닫힌 파일 피커의 결과. 피커 데이터는 인스턴스에 있고, 닫을 때 결과를 여기로 옮겨
    /// App이 프레임 끝에 호출자에게 넘긴다.
    pub(crate) finished_file_pickers: Vec<FinishedFilePicker>,
    /// 피커를 연 본체 호출자가 보관하는 요청 정보. 결과의 의미는 각 호출자가 정한다.
    pub(crate) file_picker_callers: FilePickerCallers,
    pub(crate) pending_open_setup_wizard: bool,
    /// 프리셋 창 열기 요청. App이 처리한 뒤 지운다.
    pub(crate) displays: crate::state::display::DisplayList,
    pub(crate) pending_open_preset_window: bool,
    pub(crate) pending_open_network_window: bool,
    /// 프리셋 창을 열 때 선택할 항목.
    pub(crate) pending_preset_window_selection: Option<(tasty_presets::PresetKind, String)>,
    /// 프리셋 적용 팝업마다의 선택. 탭·pane 팝업이 함께 열릴 수 있어 종류별로 둔다.
    pub(crate) preset_picker_selection:
        crate::adapters::ui::popup::kinds::preset_apply::PresetPickerSelection,
    /// 복사 모드 진입 요청. 후속 단축키 처리에서 포커스를 확인한다.
    pub(crate) pending_enter_copy_mode: bool,
    /// 워크스페이스 프리셋 적용 대상 카테고리. 적용할 때 소비하고 닫을 때 지운다.
    pub(crate) preset_apply_target_category: Option<tasty_model::WorkspaceCategoryId>,
    /// 탭·pane 프리셋 적용 대상. 팝업마다 열 때 정하고 그 팝업이 닫힐 때 지운다.
    #[cfg(feature = "gui")]
    pub(crate) preset_apply_targets:
        crate::adapters::ui::popup::kinds::preset_apply::PresetApplyTargets,
    /// 이 창에 보이는 저장된 원격 행 연결 팝업. 매 프레임 활성 workspace 에 맞춰 연다.
    pub(crate) remote_row_popup: crate::adapters::ui::popup::kinds::remote_row::RemoteRowPopupState,
    /// 실행하기로 확인한 변경된 Lua 스크립트. 확인 팝업이 닫힐 때 옮기고 App이 프레임 시작에 처리한다.
    pub(crate) approved_script: Option<PendingScriptConfirm>,
    /// "다운로드 후 실행" 대화상자·큰 파일 확인과 이 창에서 시작한 다운로드.
    pub(crate) download_run: crate::adapters::ui::popup::kinds::download_run::DownloadRunState,
}

/// 변경된 Lua 소스를 실행하기 전 사용자 확인에 사용하는 상태.
#[derive(Debug, Clone)]
pub struct PendingScriptConfirm {
    pub(crate) script_id: String,
    pub(crate) name: String,
    /// 확인할 때 다시 읽지 않고 실행할 파일 소스.
    pub(crate) source: String,
    /// 승인 시 등록할 현재 소스의 SHA256.
    pub(crate) new_hash: String,
    /// Some(true)는 실행, Some(false)는 취소다.
    pub(crate) result: Option<bool>,
    /// 직전 프레임에 잰 popup 콘텐츠 높이. 본문이 줄바꿈되면 popup 높이를 이 값에 맞춘다.
    pub(crate) content_height: Option<tasty_type_geometry::length::LogicalPx>,
}

/// Tab drag-and-drop state (UI-only, not persisted).
#[derive(Clone)]
pub struct TabDragState {
    pub(crate) pane_id: u32,
    /// 끄는 동안 앞 탭이 닫힐 수 있어 순번이 아니라 ID를 담는다.
    pub(crate) tab_id: u32,
    /// Current mouse x in logical pixels (for insert position calculation).
    pub(crate) current_x: f32,
}

#[cfg(feature = "gui")]
impl TabDragState {
    /// 끄는 탭이 그 pane에서 지금 놓인 순번. 닫혔거나 다른 pane으로 옮겨졌으면 None이다.
    pub(crate) fn tab_index(
        &self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) -> Option<usize> {
        let pane = engine.find_pane_by_id(self.pane_id)?;
        pane.tabs.iter().position(|tab| tab.id == self.tab_id)
    }
}

/// Workspace drag-and-drop state (UI-only, not persisted).
#[derive(Clone)]
pub struct WsDragState {
    /// 끄는 동안 앞 워크스페이스가 닫힐 수 있어 순번이 아니라 ID를 담는다.
    pub(crate) workspace_id: u32,
    /// Current mouse y in logical pixels (for insert position calculation).
    pub(crate) current_y: f32,
    /// 드래그를 시작한 사이드바의 변. 그 변의 워크스페이스 위젯만 드래그를 받는다.
    pub(crate) side: tasty_bay_layout::BaySide,
}

impl DialogState {
    pub fn new() -> Self {
        Self {
            #[cfg(feature = "gui")]
            plugin_window_requests: Vec::new(),
            surface_menus: Default::default(),
            #[cfg(feature = "gui")]
            fallback_menu: None,
            pending_native_menu: None,
            tab_drag: None,
            ws_drag: None,
            permission_settings_requested: false,
            finished_handler_pickers: Vec::new(),
            finished_file_pickers: Vec::new(),
            file_picker_callers: FilePickerCallers::default(),
            pending_preset_window_selection: None,
            pending_open_setup_wizard: false,
            displays: Default::default(),
            #[cfg(feature = "gui")]
            capture_queue: Default::default(),
            pending_open_preset_window: false,
            pending_open_network_window: false,
            preset_picker_selection: Default::default(),
            pending_enter_copy_mode: false,
            preset_apply_target_category: None,
            #[cfg(feature = "gui")]
            preset_apply_targets: Default::default(),
            remote_row_popup: Default::default(),
            approved_script: None,
            download_run: Default::default(),
        }
    }
}

/// 파일 핸들러 선택 행에 필요한 표시 정보.
#[derive(Debug, Clone)]
pub struct PickerHandlerSummary {
    pub(crate) id: crate::file::handler::HandlerId,
    /// 번역한 표시명. 없으면 id의 마지막 조각을 고정폭 글꼴로 표시한다.
    pub(crate) display_name: Option<String>,
    /// 내장·사용자·플러그인 출처.
    pub(crate) owner: crate::file::handler::HandlerOwner,
    /// `OpenSurface` 가 여는 surface kind. 행 글리프의 출처이고, `Ipc`/`System` 은 `None`.
    pub(crate) surface_kind: Option<String>,
    /// Recent 행의 마지막 사용 시각(unix epoch 초). 후보 행은 `None`.
    pub(crate) last_used_at: Option<i64>,
}

/// 파일 처리기 선택 인스턴스의 데이터. 닫히면 결과와 함께 App이 프레임 끝에 실행하고 최근 선택을 기록한다.
#[derive(Debug, Clone)]
pub struct FileHandlerPickerData {
    /// Explicit dispatch owner, retained through picker selection and cancellation.
    pub(crate) origin_surface_id: Option<u32>,
    /// 선택 후 실행까지 유지할 원래 요청 출처. 사용자 요청일 때만 결과를 선택한다.
    pub(crate) dispatch_origin: crate::file::dispatch::FileDispatchOrigin,
    /// 실행에 쓸 원본 대상. 표시용 target_display는 축약돼 있을 수 있어 대신 사용하지 않는다.
    pub(crate) target: crate::file::dispatch::DispatchTarget,
    /// 표시용 — picker 헤더에 보일 대상 (예: 파일 경로).
    pub(crate) target_display: String,
    /// 탐지된 detector — 없을 수도 있음 ($unknown 등 unmatched).
    pub(crate) detector: Option<crate::file::format::DetectorId>,
    /// 목록의 첫 그룹(`Suggested` / fallback 이면 전체 핸들러) — handler id 사전순.
    pub(crate) candidates: Vec<PickerHandlerSummary>,
    /// 일치한 핸들러가 없어 전체 목록을 표시하는지 나타낸다.
    /// 여기서 고른 항목은 한 번만 실행하며 detector의 기본 핸들러로 저장하지 않는다.
    pub(crate) candidates_are_fallback: bool,
    /// 같은 목록의 둘째 그룹(`Recent`) — 현재 등록된 것만, 저장 파일 순서.
    pub(crate) recent: Vec<PickerHandlerSummary>,
    /// 이 형식의 기본 핸들러. fallback 목록에서는 None이다.
    pub(crate) default_handler: Option<crate::file::handler::HandlerId>,
    /// 현재 선택된 handler. 더블클릭/[열기]로 dispatch.
    pub(crate) selected: Option<crate::file::handler::HandlerId>,
    /// dispatch 결과. host 본체 layer 가 frame 끝에서 소비.
    pub(crate) result: Option<FileHandlerPickerResult>,
    /// 원래 요청의 크기 제한 우회 설정. 선택 후 실행까지 유지한다.
    pub(crate) ignore_size_limit: bool,
    /// 원래 요청이 정한 결과 탭 자리. 선택 후 실행까지 유지한다.
    pub(crate) result_place: crate::file::dispatch::FileResultPlace,
    /// 최종 결과를 기다리는 요청의 run. 선택 없이 사라지면 `cancelled`로 끝난다.
    pub(crate) run: Option<crate::request_runs::RunGuard>,
    /// 대상이 mirror 원격 호스트의 경로이면 그 호스트 글자(비면 `Remote` 낱말). 로컬 대상은 None.
    /// 열 때 그 mirror 의 위치 값으로 시작하고, 재연결 여부처럼 그릴 때마다
    /// [`FileHandlerPickerData::follow_location`] 이 갱신한다. 위치 값이 없으면 마지막으로 본 값을 쓴다.
    pub(crate) remote_host: Option<String>,
    /// 원격 표지가 마지막으로 본 재연결 여부. 열 때 그 mirror 의 위치 값으로 시작하고 그릴 때마다
    /// [`FileHandlerPickerData::follow_location`] 이 갱신한다.
    pub(crate) remote_reconnecting: bool,
    /// picker 를 연 요청의 출처 workspace. 사용자 조작은 그때의 활성 workspace, 출처 surface 가 있는
    /// 요청(IPC `file_handler.dispatch` 등)은 그 surface 의 workspace 다. 저장된 원격 행이 끊기면 그 행에서
    /// 연 picker 만 닫는다.
    pub(crate) opened_in: Option<u32>,
    /// `opened_in` 이 저장된 원격 행이면 그 행과 마지막으로 본 연결 여부. 열 때 기록해, 첫 그리기 전에
    /// 끊긴 행에서 연 선택도 끊기는 순간 닫는다.
    pub(crate) row_link: Option<(u32, bool)>,
}

impl FileHandlerPickerData {
    /// 원격 표지를 picker 를 연 mirror workspace(`opened_in`)의 지금 위치 값(`location`)에 맞추고, 재연결
    /// 형태로 그리는지 돌려준다. 값이 있으면 그 호스트 글자와 재연결 여부를 기록해 쓰고, 없으면(동기화 전,
    /// 세션이 목록에서 빠진 회차 등) 마지막으로 기록한 값을 쓴다. 로컬 대상은 바꾸지 않는다. 저장된 원격
    /// 행에서 연 picker(`row_link`)는 호스트 글자만 따라가고 늘 평소 표지다 — 저장 행이 끊기면 picker 가
    /// 닫히고, 이미 끊긴 행에는 재연결 형태가 없다.
    pub(crate) fn follow_location(
        &mut self,
        location: Option<&crate::remote::state::MirrorLocation>,
    ) -> bool {
        let Some(host) = self.remote_host.as_mut() else {
            return false;
        };
        if let Some(location) = location
            && *host != location.host
        {
            host.clone_from(&location.host);
        }
        if self.row_link.is_some() {
            return false;
        }
        if let Some(location) = location {
            self.remote_reconnecting = location.reconnecting;
        }
        self.remote_reconnecting
    }
}

/// picker 의 닫기 사유.
#[derive(Debug, Clone)]
pub enum FileHandlerPickerResult {
    /// 사용자가 handler 선택. host 본체 layer 가 실행 + recent 기록.
    Selected(crate::file::handler::HandlerId),
    /// 취소 또는 ESC — dispatch 없음.
    Cancelled,
    /// 등록된 핸들러가 없을 때 설정 열기 선택. App이 파일 핸들러 설정 모달을 연다.
    OpenSettings,
}

/// 파일 피커의 조회 상태. ErrorConn은 원격 연결·응답 오류에 사용한다.
#[derive(Debug, Clone)]
pub(crate) enum FpLoadState {
    /// 원격 응답 대기. wrapper가 sent_at으로 soft timeout을 확인한다.
    Loading {
        request_id: u64,
        sent_at: std::time::Instant,
    },
    /// 엔트리 로드 완료(`FilePickerData::entries` 참조, 비어있지 않음).
    Loaded,
    /// 로드 완료했으나 디렉토리가 비어있음.
    Empty,
    /// 권한 거부(로컬/원격 공통 — 파일시스템 자체의 read 실패).
    ErrorPerm(String),
    /// 원격 연결 오류(원격 전용). 출처 mirror workspace 가 사라졌을 때와 응답 기한(soft timeout)을 넘겼을 때
    /// (`file_picker::refresh_remote`), 그리고 `list_dir_result` 실패 응답의 사유가 `"permission denied"` 가
    /// 아닐 때(`attach_client::output::list_dir::apply_result`) 세운다.
    ErrorConn(String),
}

/// 파일 피커 요청 하나의 식별자. 열 때마다 새 값이며 플러그인 요청이면 wire의 request_id와 같다.
/// 호출자는 보관한 값과 같은 결과만 적용한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FilePickerRequestId(pub(crate) u64);

impl FilePickerRequestId {
    pub(crate) fn next() -> Self {
        Self(crate::core::next_file_picker_request_id())
    }
}

/// 피커가 둘러볼 위치. 호출자가 열기 전에 정해 넘기고 결과를 해석할 때 다시 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FilePickerLocation {
    /// 로컬 디스크. `dir`이 절대 디렉터리가 아니면 홈에서 출발한다.
    Local { dir: Option<String> },
    /// mirror workspace가 보여 주는 원격 목록. `surface_id`는 그 workspace의 surface이며
    /// 결과로 원격 파일을 열 때 출발 surface로 쓴다. `dir`이 없으면 서버가 홈으로 해석한다.
    Remote {
        mirror_ws_id: u32,
        surface_id: Option<u32>,
        dir: Option<String>,
    },
}

/// 결과 이벤트를 요청한 플러그인에만 보낼 때 사용하는 정보.
#[derive(Debug, Clone)]
pub(crate) struct FilePickerRequester {
    pub(crate) plugin_id: String,
    /// 피커 호출 ID. 디렉터리 조회의 Loading.request_id와는 별개다.
    pub(crate) request_id: u64,
    /// 플러그인이 부모로 지정한 팝업 인스턴스. 피커 상태와 함께 보관하고 제거한다.
    pub(crate) owner_popup_instance: Option<u64>,
    /// 피커를 띄운 surface. 사용자가 다른 surface에서 누른 입력으로 이 피커에 포커스를 주지 않게 비교한다.
    pub(crate) origin_surface_id: Option<u32>,
}

/// 파일 피커 목록의 행 포커스. 키보드가 목록에서 서 있는 행과 그 링 표시, 다음 프레임에 걸 스크롤 위치다.
/// 메인 피커(`FilePickerData`)와 별도 창 선택기가 같이 쓴다. 규칙은 tasty-page spec `row-focus-and-list-keys`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FpRowFocus {
    /// 행 포커스 이름(현재 디렉터리 기준).
    pub(crate) row: Option<String>,
    /// 링을 보인다. 행 키가 켜고 목록 클릭이 끈다.
    pub(crate) ring: bool,
    /// 다음 프레임 목록 스크롤 위치. 그리면서 꺼낸다.
    pub(crate) scroll_to: Option<tasty_type_geometry::length::LogicalPx>,
}

impl FpRowFocus {
    /// 행 포커스를 `row` 에 두고 링 표시를 정한다. `scroll` 이 있으면 다음 프레임에 그 위치로 스크롤한다.
    pub(crate) fn place(
        &mut self,
        row: String,
        ring: bool,
        scroll: Option<tasty_type_geometry::length::LogicalPx>,
    ) {
        self.row = Some(row);
        self.ring = ring;
        if scroll.is_some() {
            self.scroll_to = scroll;
        }
    }

    /// 행 포커스가 있으면 링을 켜고 `scroll` 로 스크롤한다. 없으면 아무것도 하지 않는다.
    pub(crate) fn show_ring(&mut self, scroll: tasty_type_geometry::length::LogicalPx) {
        if self.row.is_some() {
            self.ring = true;
            self.scroll_to = Some(scroll);
        }
    }
}

/// 파일 피커의 탐색·선택 상태. 피커는 경로를 고르는 데서 끝나며 결과로 무엇을 할지 모른다.
pub(crate) struct FilePickerData {
    /// None opens existing files; Some edits a single save name without writing.
    pub(crate) save_name: Option<String>,
    /// 폴더 하나를 고른다. 확정 대상은 고른 하위 폴더, 없으면 현재 폴더이고 파일 행은 고를 수 없다.
    pub(crate) folder: bool,
    /// 이 요청의 식별자. 결과와 함께 호출자에게 간다.
    pub(crate) request_id: FilePickerRequestId,
    /// 원격 탐색 대상인 로컬 mirror workspace ID. None이면 로컬 탐색이다.
    pub(crate) mirror_ws_id: Option<u32>,
    /// 헤더 host 배지 문자열(`mirror_ws_id.is_some()` 일 때만 유효). 열 때 mirror 위치에서 읽고, 그리는 프레임마다
    /// 그 mirror 의 위치 값으로 다시 맞춘다. 위치 값이 없으면 마지막 값을 두고, 처음부터 없으면 None으로 두어
    /// 첫 목록 응답이 채울 수 있다. 배지는 None이어도 그린다(낱말 Remote).
    pub(crate) remote_host: Option<String>,
    /// 현재 표시 중인 디렉토리(로컬: 절대경로, 원격: 원격 경로 문자열).
    pub(crate) current_dir: String,
    pub(crate) load: FpLoadState,
    pub(crate) local_query: Option<crate::ports::directory::DirectoryRead>,
    /// 이 폴더의 디스크는 대소문자만 다른 이름을 같은 파일로 본다. 원격 폴더는 알 수 없어 거짓이다.
    pub(crate) folds_case: bool,
    /// 현재 디렉토리의 엔트리(`load` 가 `Loaded`/`Empty` 일 때만 최신).
    pub(crate) entries: Vec<crate::core::fs_list::DirEntryInfo>,
    /// 현재 디렉터리에서 선택한 이름. Select는 단일 선택으로 교체한다.
    pub(crate) selected: Vec<String>,
    /// 행 포커스·링·예약 스크롤. 디렉터리를 옮기면 선택과 같이 지운다.
    pub(crate) row_focus: FpRowFocus,
    /// Confirm/Cancel 결과. 피커가 닫힐 때 출력함으로 옮겨 App이 호출자에게 넘긴다.
    pub(crate) result: Option<FilePickerResult>,
    /// `Some` 이면 `file_picker.trigger` IPC 로 이 popup 을 연 plugin.
    /// 결과 전달 대상이면서 부모 popup 범위·숨김 판정에도 쓴다. 본체 호출자는 `None`.
    pub(crate) requester: Option<FilePickerRequester>,
    /// 점 없는 확장자 필터. 비어 있으면 제한하지 않으며 디렉터리는 항상 표시한다.
    pub(crate) filters: Vec<String>,
}

/// 닫힌 피커 하나의 결과와 그 결과를 받을 쪽.
#[derive(Debug, Clone)]
pub(crate) struct FinishedFilePicker {
    /// 피커가 열려 있던 범위. 결과를 넘기기 전까지 같은 범위의 새 피커를 막는다.
    pub(crate) scope: tasty_model::popup_kind::PopupScope,
    pub(crate) request_id: FilePickerRequestId,
    pub(crate) result: FilePickerResult,
    pub(crate) requester: Option<FilePickerRequester>,
}

/// 파일 피커가 남기는 결과. 경로 문자열만 담는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FilePickerResult {
    /// 취소, ESC, 결과 없이 닫힘.
    Cancelled,
    /// 사용자가 [열기]로 고른 절대 경로(로컬) 또는 원격 경로 문자열.
    Confirmed { paths: Vec<String> },
}

/// 호출자에게 넘기는 결과. 취소면 `paths`가 비고 `cancelled`가 참이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilePickerOutcome {
    pub(crate) request_id: FilePickerRequestId,
    pub(crate) paths: Vec<String>,
    pub(crate) cancelled: bool,
}

impl FilePickerOutcome {
    pub(crate) fn new(request_id: FilePickerRequestId, result: FilePickerResult) -> Self {
        match result {
            FilePickerResult::Cancelled => Self {
                request_id,
                paths: Vec::new(),
                cancelled: true,
            },
            FilePickerResult::Confirmed { paths } => Self {
                request_id,
                paths,
                cancelled: false,
            },
        }
    }
}

/// 본체 호출자별로 기다리는 요청. 호출자는 열 때 자기 칸을 채우고, 같은 식별자의 결과를 받으면 비운다.
/// 플러그인 요청은 [`FilePickerData::requester`]가 대신한다.
#[derive(Debug, Default)]
pub(crate) struct FilePickerCallers {
    /// Tools 메뉴·단축키의 파일 열기.
    pub(crate) open_file: Option<OpenFilePickerRequest>,
    /// 탭 스트립 메뉴의 "새 HTML..." 같은 탭 생성. pane마다 피커가 따로 열리므로 요청마다 하나다.
    pub(crate) new_tab: Vec<NewTabPickerRequest>,
}

/// Tools 메뉴·단축키가 연 피커. 둘러보게 한 위치로 로컬 열기와 원격 열기를 고른다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenFilePickerRequest {
    pub(crate) request_id: FilePickerRequestId,
    pub(crate) location: FilePickerLocation,
    /// 피커를 연 때의 대상 pane. 고른 로컬 파일의 결과 탭을 여기에 연다.
    pub(crate) pane: Option<u32>,
}

/// 고른 파일로 `pane_id` pane에 `kind` 탭을 만들고 경로를 `param_key` 파라미터로 넘긴다.
/// pane은 ID로 고정하므로 피커가 열린 동안 활성 pane이 바뀌어도 대상은 그대로다.
#[derive(Debug, Clone)]
pub(crate) struct NewTabPickerRequest {
    pub(crate) mirror: Option<(u32, std::sync::Weak<()>)>,
    pub(crate) request_id: FilePickerRequestId,
    pub(crate) pane_id: u32,
    /// 메뉴를 고른 때 그 pane 에서 선택된 surface. 만들 탭의 cwd 상속 원본이다.
    pub(crate) cwd_source: Option<u32>,
    pub(crate) kind: String,
    pub(crate) param_key: String,
}

impl PartialEq for NewTabPickerRequest {
    fn eq(&self, other: &Self) -> bool {
        self.request_id == other.request_id
            && self.pane_id == other.pane_id
            && self.cwd_source == other.cwd_source
            && self.kind == other.kind
            && self.param_key == other.param_key
            && match (&self.mirror, &other.mirror) {
                (None, None) => true,
                (Some((a, x)), Some((b, y))) => a == b && x.ptr_eq(y),
                _ => false,
            }
    }
}
impl Eq for NewTabPickerRequest {}

/// workspace·탭 대상은 ID로 고정한다. 팝업이 열린 동안 에이전트가 닫기·이동으로
/// 인덱스를 바꿔도 사용자가 고른 대상에만 적용되고, 대상이 사라지면 팝업을 닫는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameTarget {
    WorkspaceName {
        workspace_id: u32,
    },
    WorkspaceSubtitle {
        workspace_id: u32,
    },
    TabName {
        tab_id: u32,
    },
    /// 이름을 바꿀 파일·폴더와 explorer surface. `binding`은 메뉴를 연 시점의 surface 세대다.
    ExplorerEntry {
        surface_id: u32,
        path: std::path::PathBuf,
        binding: crate::runtime::surfaces::surface_binding::SurfaceBinding,
    },
    /// 확인할 때까지 처음 선택한 explorer 세대를 고정한다.
    ExplorerAddFavorite {
        binding: crate::runtime::surfaces::surface_binding::SurfaceBinding,
        path: std::path::PathBuf,
    },
    NewCategory,
    CategoryName {
        cat_id: tasty_model::WorkspaceCategoryId,
    },
}

impl RenameTarget {
    pub fn heading_key(&self) -> &'static str {
        match self {
            Self::WorkspaceName { .. } => "rename_dialog.title_heading",
            Self::WorkspaceSubtitle { .. } => "rename_dialog.subtitle_heading",
            Self::TabName { .. } => "rename_dialog.tab_heading",
            Self::ExplorerEntry { .. } => "explorer.popup.rename.title",
            Self::ExplorerAddFavorite { .. } => "explorer.popup.add_favorite.title",
            Self::NewCategory => "rename_dialog.new_category_heading",
            Self::CategoryName { .. } => "rename_dialog.category_heading",
        }
    }

    /// 대상 ID로 표시 범위를 정한다. 요소 자체의 이름은 그 요소가 보이는 상위 자리에서 바꾼다.
    /// workspace는 창, 탭은 그 탭이 든 pane 범위다. workspace·탭 대상을 찾지 못하면 None이다(열지 않는다).
    pub fn popup_scope(
        &self,
        engine: &crate::core::CoreState,
    ) -> Option<tasty_model::popup_kind::PopupScope> {
        use tasty_model::popup_kind::PopupScope;
        match self {
            Self::WorkspaceName { workspace_id } | Self::WorkspaceSubtitle { workspace_id } => {
                engine
                    .find_workspace_index_for_id(*workspace_id)
                    .map(|_| PopupScope::Window)
            }
            Self::TabName { tab_id } => engine.find_pane_for_tab(*tab_id).map(PopupScope::Pane),
            Self::ExplorerEntry { surface_id, .. } => Some(PopupScope::Surface(*surface_id)),
            Self::ExplorerAddFavorite { .. } | Self::NewCategory | Self::CategoryName { .. } => {
                Some(PopupScope::Window)
            }
        }
    }
}
