//! TCP 포트 조회. Tasty 프로세스 트리 또는 시스템 전체를 조회하고 상태·검색어로 거른다.
//! 처음 열기·범위 변경·새로고침 때 백그라운드 조회를 시작한다.
//! 행을 선택하면 주소를 복사할 수 있고 즐겨찾기는 별도 시스템 조회 결과와 함께 표시한다.
//! 화면 함수는 앱 상태 없이 입력을 받아 사용자 동작을 반환한다.

use crate::runtime::engine::engine_read::EngineRead;
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::{Arc, Weak};
use tasty_type_geometry::length::LogicalPx;

use crate::adapters::ui::chrome::icons;
#[cfg(test)]
use crate::adapters::ui::popup::PopupAction;
#[cfg(test)]
use crate::core::port_favorites::PortFavorites;
use crate::core::state::SurfaceDisplayPath;
use crate::i18n::{t, t_count_template};
#[cfg(test)]
use crate::state::MainViewState;
use crate::theme;
use crate::theme::Theme;
use tasty_portscan::PortState;
use tasty_ui_widgets::tokens::STRUCT_GAP_2;
use tasty_ui_widgets::{
    Button, ButtonVariant, PortsColumn, StatusKind, TableAlign, TableColumn, TableColumnWidth,
    TableSortDir, checkbox, hspace, in_selected_table_row, ports_favorite_detail_and_state,
    ports_process_cell, ports_star_column_width, ports_table, status_dot, table_cell_ink, vspace,
};

/// popup 좌우 안쪽 여백(정본 `--tasty-ports-pad-x`). 헤더·필터·즐겨찾기 캡션·푸터가 같은 세로선에 선다.
/// `egui::Margin` 필드가 `i8`이라 타입을 맞춘다.
fn panel_pad_x(th: &Theme) -> i8 {
    th.ports_pad_x().value() as i8
}

pub const PORT_SCANNER_POPUP_ID: &str = "port_scanner";

/// 조회 범위: Tasty 프로세스 트리 또는 호스트 전체 TCP 소켓.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanScope {
    Tasty,
    System,
}

/// Which workspace/tab a row belongs to. `External` means the listening
/// process is not part of any Tasty shell tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceTag {
    Tasty {
        workspace_name: String,
        tab_name: Option<String>,
    },
    External,
}

/// 소속 워크스페이스·탭 정보를 포함한 포트 행.
#[derive(Clone, Debug)]
pub struct PortRowView {
    pub port: u16,
    pub addr_display: String,
    pub pid: Option<u32>,
    pub process_name: Option<String>,
    pub source: SourceTag,
    /// TCP connection state, drives the STATE column dot color/pulse + label.
    pub state: PortState,
    /// Whether `(addr_display, port)` is in `engine.port_favorites`. Filled by
    /// the wrapper after the background scan returns (`run_scan` has no
    /// `CoreState` access) — always `false` fresh off the scan thread.
    pub favorited: bool,
}

/// 즐겨찾기 한 항목과 시스템 전체 조회로 판정한 상태.
#[derive(Clone, Debug)]
pub struct FavoriteRowView {
    /// `None`이면 번호만 지정한 항목이다.
    pub addr_display: Option<String>,
    pub port: u16,
    pub probe: FavoriteProbe,
}

/// 즐겨찾기 판정. 조회 중·실패는 조회에 성공했지만 일치하는 소켓이 없는 것과 구분한다.
#[derive(Clone, Debug)]
pub enum FavoriteProbe {
    Pending,
    Failed,
    /// 조회 성공. 번호만 지정한 항목은 `Some`이 열림, `None`이 닫힘이다.
    Observed(Option<FavoriteMatch>),
}

/// 즐겨찾기 판정에 쓰는 시스템 전체 조회의 상태.
#[derive(Clone, Copy)]
enum FavoriteScan<'a> {
    Pending,
    Failed,
    Ready(&'a [PortRowView]),
}

/// The system-wide scan row a favorite currently matches, projected down to
/// what the favorites row needs (full `PortRowView` carries scope/source
/// details the summary row doesn't show).
#[derive(Clone, Debug)]
pub struct FavoriteMatch {
    pub process_name: Option<String>,
    pub pid: Option<u32>,
    /// `Some` only when the matched socket belongs to a Tasty process tree.
    pub workspace_name: Option<String>,
    pub state: PortState,
}

/// 비동기 조회 상태. 내부 Close 버튼은 Idle로 초기화하지만 바깥 클릭으로 닫으면 유지한다.
pub enum PortScanState {
    Idle,
    Loading {
        ticket: Arc<()>,
        request: Option<ScanSnapshot>,
        scope: ScanScope,
    },
    Ready {
        rows: Vec<PortRowView>,
        scope: ScanScope,
    },
    Failed(String),
}

/// Send-safe snapshot consumed by the background scan worker. Built on the
/// main thread from the current workspace tree; the worker reads it without
/// touching `CoreState`.
pub struct ScanSnapshot {
    pub surfaces: Vec<(u32, u32, SurfaceDisplayPath)>,
    pub show_all_system: bool,
}

/// 정렬 열. Proto와 State는 정렬하지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Port,
    Address,
    Process,
    Workspace,
    Tab,
}

/// 정렬 방향.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    Desc,
}

/// One of the seven table columns. Drives column visibility (chooser) and width
/// computation. The order here is the table's left-to-right order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnId {
    Port,
    Proto,
    Address,
    Process,
    Workspace,
    Tab,
    State,
}

impl ColumnId {
    /// Left-to-right table order. Also the bit order of [`ColumnVisibility`].
    pub const ALL: [ColumnId; 7] = [
        ColumnId::Port,
        ColumnId::Proto,
        ColumnId::Address,
        ColumnId::Process,
        ColumnId::Workspace,
        ColumnId::Tab,
        ColumnId::State,
    ];

    /// Bit index in [`ColumnVisibility`].
    fn bit(self) -> u8 {
        match self {
            ColumnId::Port => 0,
            ColumnId::Proto => 1,
            ColumnId::Address => 2,
            ColumnId::Process => 3,
            ColumnId::Workspace => 4,
            ColumnId::Tab => 5,
            ColumnId::State => 6,
        }
    }

    /// The shared ports table column with the same meaning.
    fn shared(self) -> PortsColumn {
        match self {
            ColumnId::Port => PortsColumn::Port,
            ColumnId::Proto => PortsColumn::Proto,
            ColumnId::Address => PortsColumn::Address,
            ColumnId::Process => PortsColumn::Process,
            ColumnId::Workspace => PortsColumn::Workspace,
            ColumnId::Tab => PortsColumn::Tab,
            ColumnId::State => PortsColumn::State,
        }
    }

    /// Port is the identity / default sort column and is always shown (its
    /// chooser checkbox is locked). This also guarantees ≥1 visible column, so
    /// no extra "can't hide the last column" rule is needed.
    fn mandatory(self) -> bool {
        matches!(self, ColumnId::Port)
    }
}

/// Per-column show/hide state, persisted in [`FilterState`]. Bit `i` set =
/// column `ColumnId::ALL[i]` visible. `Default` shows every column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnVisibility(u8);

impl Default for ColumnVisibility {
    fn default() -> Self {
        Self(0b0111_1111)
    }
}

impl ColumnVisibility {
    /// Whether `col` is currently shown. Mandatory columns are always shown.
    pub fn is_visible(self, col: ColumnId) -> bool {
        col.mandatory() || (self.0 & (1 << col.bit())) != 0
    }

    /// Show/hide `col`. Mandatory columns ignore a hide request (stay shown).
    pub fn set(&mut self, col: ColumnId, visible: bool) {
        if col.mandatory() {
            self.0 |= 1 << col.bit();
            return;
        }
        if visible {
            self.0 |= 1 << col.bit();
        } else {
            self.0 &= !(1 << col.bit());
        }
    }
}

/// User-controlled view state. `MainViewState::port_filter` keeps it after the popup closes
/// and while the window is gone.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterState {
    pub show_all_system: bool,
    pub query: String,
    pub sort_key: SortKey,
    pub sort_dir: SortDir,
    /// Port number of the currently selected row (design `selectedKey`), or
    /// `None` when nothing is selected. Drives the row highlight + footer
    /// "Copy address" enablement.
    pub selected_port: Option<u16>,
    /// Per-column show/hide state (column chooser). Default shows all columns.
    pub columns: ColumnVisibility,
    /// TCP states to **show** in the table (a shown set, not a hidden set).
    /// Default is `{Listen}` (LISTEN-only) — the backend scans every TCP state,
    /// but the viewer surfaces only listening sockets until the user widens it.
    /// A shown set keeps the default a single entry and stays robust as new
    /// `PortState` variants are added (a hidden set would have to enumerate all
    /// the others).
    pub visible_states: HashSet<PortState>,
}

impl Default for FilterState {
    fn default() -> Self {
        Self {
            show_all_system: false,
            query: String::new(),
            sort_key: SortKey::Port,
            sort_dir: SortDir::Asc,
            selected_port: None,
            columns: ColumnVisibility::default(),
            visible_states: HashSet::from([PortState::Listen]),
        }
    }
}

/// 조회 상태와 표시 행. total은 상태 필터 적용 후·검색 전 개수이며
/// listening은 상태 필터·검색과 무관한 조회 범위 전체의 LISTEN 개수다.
#[derive(Clone, Copy)]
pub enum PortScannerViewState<'a> {
    Loading,
    Ready {
        rows: &'a [PortRowView],
        /// 상태 필터를 적용하고 검색은 적용하기 전의 개수.
        total: usize,
        /// Count of LISTEN-state ports in the current scope, before the search
        /// filter. Feeds the header tag (`{listening} listening`).
        listening: usize,
    },
    Failed {
        message: &'a str,
    },
}

/// Filter inputs handed to the view (read-only projection of [`FilterState`]).
pub struct PortScannerFilter<'a> {
    pub show_all_system: bool,
    pub query: &'a str,
    pub sort_key: SortKey,
    pub sort_dir: SortDir,
    /// Currently selected row's port (design `selectedKey`). `None` = no
    /// selection.
    pub selected_port: Option<u16>,
    /// Per-column show/hide state (column chooser projection).
    pub columns: ColumnVisibility,
    /// TCP states currently shown (shown set; default `{Listen}`). Drives the
    /// state-filter button's active styling + the dropdown checkbox seeding.
    pub visible_states: &'a HashSet<PortState>,
    /// True when the scope has rows but the state filter (not the search query)
    /// hid them all. Lets the empty body distinguish "no LISTEN ports" from
    /// "no ports at all".
    pub hidden_by_state: bool,
}

/// Pure inputs to `draw_port_scanner_view`. Contains no `MainViewState` /
/// `CoreState` — every value is read-only. All user-facing strings are
/// pre-resolved by the wrapper so the view is i18n-agnostic.
pub struct PortScannerProps<'a> {
    /// 자식 드롭다운을 등록할 팝업 인스턴스.
    pub instance: super::super::PopupInstanceId,
    pub theme: &'a Theme,
    pub view_state: PortScannerViewState<'a>,
    pub filter: PortScannerFilter<'a>,
    /// Pinned favorites, rendered by the always-visible section above the
    /// table regardless of the table's scope/search/state filter. LISTEN/NONE
    /// judgment here is system-wide (see `probe` on each row).
    pub favorites: &'a [FavoriteRowView],
    /// TCP states present in the current scope (before any filter), for the
    /// state-filter dropdown list + select-all / apply intersection. LISTEN
    /// first, then `label()` alphabetical.
    pub present_states: &'a [PortState],
    /// When true, the LISTEN state dot is drawn static (no pulse ring).
    pub reduced_motion: bool,
    pub label_heading: &'a str,
    pub label_search_placeholder: &'a str,
    pub label_filter_show_all_system: &'a str,
    pub label_loading: &'a str,
    pub label_failed: &'a str,
    pub label_close: &'a str,
    pub label_refresh: &'a str,
    pub label_copy_address: &'a str,
    pub label_external_dash: &'a str,
    pub label_no_ports_tasty_empty: &'a str,
    pub label_no_ports_system_empty: &'a str,
    pub label_no_ports_search_zero: &'a str,
    pub label_footer_loading: &'a str,
    pub label_header_tag_scanning: &'a str,
    /// Format string with `{n}` placeholder, e.g. `"{n} listening"`.
    pub label_header_tag_count: &'a str,
    /// `{shown}`·`{total}` 자리를 받는 카운터. 호출자가 total 에 맞는 템플릿(단수 규칙)을 넘긴다.
    pub label_footer_counter: &'a str,
    pub label_column_port: &'a str,
    pub label_column_proto: &'a str,
    pub label_column_address: &'a str,
    pub label_column_process: &'a str,
    pub label_column_workspace: &'a str,
    pub label_column_tab: &'a str,
    pub label_column_state: &'a str,
    /// Column-chooser trigger tooltip (header IconButton).
    pub label_columns_button: &'a str,
    /// Column-chooser popup title.
    pub label_columns_menu_title: &'a str,
    /// State-filter button base label (e.g. `State`).
    pub label_state_filter: &'a str,
    /// State-filter dropdown title (e.g. `Filter by state`).
    pub label_state_filter_title: &'a str,
    /// State-filter dropdown "select all present states" action.
    pub label_state_filter_select_all: &'a str,
    /// State-filter dropdown "deselect all" action.
    pub label_state_filter_deselect_all: &'a str,
    /// State-filter dropdown "reset to LISTEN-only" action.
    pub label_state_filter_reset: &'a str,
    /// State-filter dropdown "apply draft" action.
    pub label_state_filter_apply: &'a str,
    /// Empty-body message when the state filter hid every scope row.
    pub label_no_ports_state_filtered: &'a str,
    /// Favorites section caption when the list is empty (no count suffix).
    pub label_favorites_heading: &'a str,
    /// Favorites section caption format string with `{n}`, e.g. `"Favorites · {n}"`.
    pub label_favorites_count: &'a str,
    /// Favorites section caption's right-aligned "system-wide" hint.
    pub label_favorites_system_wide: &'a str,
    /// Favorites section empty-state hint line.
    pub label_favorites_empty: &'a str,
    /// Favorites row detail text when the target has no system-wide match.
    pub label_favorites_not_running: &'a str,
    /// Status label for a favorite with no system-wide match (`StatusKind::Idle`).
    pub label_state_none: &'a str,
    /// Star tooltip format string with `{key}` (the `addr:port` string), shown
    /// when the row is not yet favorited.
    pub label_favorite_add: &'a str,
    /// Star tooltip format string with `{key}`, shown when the row is already
    /// favorited (click removes it).
    pub label_favorite_remove: &'a str,
    /// PID Tag 툴팁 형식 문자열(`{pid}`). Tag 는 kit 처럼 숫자만 보이므로 뜻은 호버로 알린다.
    pub label_pid_tooltip: &'a str,
}

/// 화면에서 요청한 동작. 호출부가 설정·클립보드·조회에 반영한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortScannerAction {
    None,
    Close,
    Refresh,
    /// Row clicked → toggle selection of the given port (design `onRowClick`).
    Select(u16),
    /// Footer "Copy address" clicked → copy this address string to clipboard.
    CopyAddress(String),
    SetShowAllSystem(bool),
    SetQuery(String),
    /// Emitted by header click → toggle sort.
    SetSort(SortKey),
    /// Column chooser toggled a column's visibility.
    SetColumnVisible(ColumnId, bool),
    /// State filter Apply → replace the shown TCP-state set.
    SetVisibleStates(HashSet<PortState>),
    /// Star icon clicked (main table row or favorites section) → toggle
    /// favorite status for this `(addr, port)`. `addr` is the row's
    /// display-form address string (round-trips through `str::parse`).
    ToggleFavorite(String, u16),
    /// Star icon clicked on a favorite registered by port number only → remove it.
    RemoveNumberFavorite(u16),
}

/// egui temp-memory id for the state-filter dropdown's editing buffer
/// (apply-on-confirm draft). Seeded from `visible_states` when the dropdown
/// opens; committed via `SetVisibleStates` on Apply.
const STATE_FILTER_DRAFT_ID: &str = "port_scanner.state_filter_draft";
/// egui popup id for the state-filter dropdown. Used to open/toggle the
/// `popup_below_widget_unfocused` popover, and read by the Escape guard's and
/// `hover_text`'s open checks.
const STATE_FILTER_POPUP_ID: &str = "port_scanner.state_filter_popup";
/// egui popup id for the column-chooser dropdown (`draw_column_chooser`).
const COLUMN_CHOOSER_POPUP_ID: &str = "port_scanner.columns_chooser";

/// 열려 있는 상태 필터 드롭다운에서 고르는 중인 선택. 드롭다운이 닫혀 있으면 `None`이다.
/// egui 메모리는 창과 함께 사라지므로, 창을 없앴다가 다시 열 때 드롭다운을 되살릴 값을 인스턴스에 둔다.
pub type OpenStateFilter = Option<HashSet<PortState>>;

/// 이 egui 컨텍스트에서 처음 그리면 고르던 상태 필터 드롭다운을 다시 연다.
fn restore_state_filter(
    ctx: &egui::Context,
    instance: super::super::PopupInstanceId,
    payload: &super::super::PopupPayload,
) {
    if super::super::child_popup_ids::first_draw_in_context(ctx, PORT_SCANNER_POPUP_ID, instance)
        && let super::super::PopupPayload::PortScanner(Some(draft)) = payload
    {
        write_state_draft(ctx, draft.clone());
        egui::Popup::open_id(ctx, egui::Id::unique(STATE_FILTER_POPUP_ID));
    }
}

/// 드롭다운이 열려 있으면 고르는 중인 선택을 인스턴스에 남긴다.
fn keep_state_filter(ctx: &egui::Context, payload: &mut super::super::PopupPayload) {
    let open = egui::Popup::is_id_open(ctx, egui::Id::unique(STATE_FILTER_POPUP_ID));
    *payload = super::super::PopupPayload::PortScanner(open.then(|| read_state_draft(ctx)));
}

pub(in super::super) fn draw_port_scanner_popup(
    ui: &mut egui::Ui,
    (scan, favorites_scan): (&mut PortScanState, &mut PortScanState),
    filter: &mut FilterState,
    navigation: &dyn tasty_model::StructurePresentation,
    engine: &EngineRead<'_>,
    instance: super::super::PopupInstanceId,
    payload: &mut super::super::PopupPayload,
) -> super::super::PopupChoice<crate::intent::DispatchedIntent> {
    let th = theme::theme();
    let ctx = ui.ctx().clone();

    restore_state_filter(&ctx, instance, payload);

    let mut filter_state = filter.clone();
    let target_show_all_system = filter_state.show_all_system;

    let need_kick = match &*scan {
        PortScanState::Idle => true,
        PortScanState::Ready { scope, .. } => *scope != scope_from_flag(target_show_all_system),
        _ => false,
    };
    if need_kick {
        kick_off_scan(scan, navigation, engine, &ctx, target_show_all_system);
    }

    // 즐겨찾기는 메인 범위와 별개로 시스템 전체를 조회한다. 항목이 없으면 조회하지 않는다.
    let has_favorites = !engine.port_favorites.is_empty();
    if has_favorites && matches!(favorites_scan, PortScanState::Idle) {
        kick_off_scan(favorites_scan, navigation, engine, &ctx, true);
    }

    // 푸터 total은 상태 필터 적용 후·검색 전 개수다. 선택은 포트 번호로 유지한다.
    let (filtered_rows, state_total): (Vec<PortRowView>, usize) = match &*scan {
        PortScanState::Ready { rows, .. } => {
            let state_rows: Vec<&PortRowView> = rows
                .iter()
                .filter(|r| filter_state.visible_states.contains(&r.state))
                .collect();
            let state_total = state_rows.len();
            let mut v: Vec<PortRowView> = state_rows
                .into_iter()
                .filter(|r| matches_query(r, &filter_state.query))
                .cloned()
                .collect();
            sort_rows(&mut v, filter_state.sort_key, filter_state.sort_dir);
            for row in &mut v {
                if let Ok(addr) = row.addr_display.parse::<IpAddr>() {
                    row.favorited = engine
                        .port_favorites
                        .iter()
                        .any(|favorite| favorite.addr == Some(addr) && favorite.port == row.port);
                }
            }
            (v, state_total)
        }
        _ => (Vec::new(), 0),
    };

    let favorite_scan = match &*favorites_scan {
        PortScanState::Idle | PortScanState::Loading { .. } => FavoriteScan::Pending,
        PortScanState::Failed(_) => FavoriteScan::Failed,
        PortScanState::Ready { rows, .. } => FavoriteScan::Ready(rows),
    };
    let favorite_rows = build_favorite_rows(engine.port_favorites, favorite_scan);

    let present_states: Vec<PortState> = match &*scan {
        PortScanState::Ready { rows, .. } => present_states(rows),
        _ => Vec::new(),
    };

    // 검색어가 없고 상태 필터가 모든 행을 가렸으면 포트 없음과 구분해 안내한다.
    let hidden_by_state = match &*scan {
        PortScanState::Ready { rows, .. } => {
            !rows.is_empty() && filtered_rows.is_empty() && filter_state.query.trim().is_empty()
        }
        _ => false,
    };

    let view_state = match &*scan {
        PortScanState::Idle | PortScanState::Loading { .. } => PortScannerViewState::Loading,
        // Scope counts are search-independent: `total` = state-filtered count
        // (state pass, before search — per design), `listening` = scope-wide
        // LISTEN-only count for the header tag (independent of the state filter).
        PortScanState::Ready { rows, .. } => PortScannerViewState::Ready {
            rows: &filtered_rows,
            total: state_total,
            listening: rows.iter().filter(|r| r.state.is_listen()).count(),
        },
        PortScanState::Failed(msg) => PortScannerViewState::Failed { message: msg },
    };

    let props = PortScannerProps {
        instance,
        theme: &th,
        view_state,
        present_states: &present_states,
        reduced_motion: engine.settings.accessibility.reduced_motion,
        favorites: &favorite_rows,
        filter: PortScannerFilter {
            show_all_system: filter_state.show_all_system,
            query: &filter_state.query,
            sort_key: filter_state.sort_key,
            sort_dir: filter_state.sort_dir,
            selected_port: filter_state.selected_port,
            columns: filter_state.columns,
            visible_states: &filter_state.visible_states,
            hidden_by_state,
        },
        label_heading: t("port_scanner.heading"),
        label_search_placeholder: t("port_scanner.search_placeholder"),
        label_filter_show_all_system: t("port_scanner.filter_show_all_system"),
        label_loading: t("port_scanner.loading"),
        label_failed: t("port_scanner.failed_label"),
        label_close: t("port_scanner.close"),
        label_refresh: t("port_scanner.refresh"),
        label_copy_address: t("port_scanner.copy_address"),
        label_external_dash: t("port_scanner.external_dash"),
        label_no_ports_tasty_empty: t("port_scanner.no_ports_tasty_empty"),
        label_no_ports_system_empty: t("port_scanner.no_ports_system_empty"),
        label_no_ports_search_zero: t("port_scanner.no_ports_search_zero"),
        label_footer_loading: t("port_scanner.footer_loading"),
        label_header_tag_scanning: t("port_scanner.header_tag_scanning"),
        label_header_tag_count: t("port_scanner.header_tag_count"),
        label_footer_counter: t_count_template("port_scanner.footer_counter", state_total as u64),
        label_column_port: t("port_scanner.column_port"),
        label_column_proto: t("port_scanner.column_proto"),
        label_column_address: t("port_scanner.column_address"),
        label_column_process: t("port_scanner.column_process"),
        label_column_workspace: t("port_scanner.column_workspace"),
        label_column_tab: t("port_scanner.column_tab"),
        label_column_state: t("port_scanner.column_state"),
        label_columns_button: t("port_scanner.columns_button"),
        label_columns_menu_title: t("port_scanner.columns_menu_title"),
        label_state_filter: t("port_scanner.state_filter"),
        label_state_filter_title: t("port_scanner.state_filter_title"),
        label_state_filter_select_all: t("port_scanner.state_filter_select_all"),
        label_state_filter_deselect_all: t("port_scanner.state_filter_deselect_all"),
        label_state_filter_reset: t("port_scanner.state_filter_reset"),
        label_state_filter_apply: t("port_scanner.state_filter_apply"),
        label_no_ports_state_filtered: t("port_scanner.no_ports_state_filtered"),
        label_favorites_heading: t("port_scanner.favorites_heading"),
        label_favorites_count: t("port_scanner.favorites_count"),
        label_favorites_system_wide: t("port_scanner.favorites_system_wide"),
        label_favorites_empty: t("port_scanner.favorites_empty"),
        label_favorites_not_running: t("port_scanner.favorites_not_running"),
        label_state_none: t("port_scanner.state_none_label"),
        label_favorite_add: t("port_scanner.favorite_add_tooltip"),
        label_pid_tooltip: t("port_scanner.pid_tooltip"),
        label_favorite_remove: t("port_scanner.favorite_remove_tooltip"),
    };

    let action = draw_port_scanner_view(ui, &props);
    keep_state_filter(&ctx, payload);

    match action {
        PortScannerAction::None => super::super::PopupChoice::Stay,
        // 스캔 상태는 닫기 훅이 사유를 보고 정리한다.
        PortScannerAction::Close => super::super::PopupChoice::Close,
        PortScannerAction::Refresh => {
            kick_off_scan(scan, navigation, engine, &ctx, target_show_all_system);
            if has_favorites {
                kick_off_scan(favorites_scan, navigation, engine, &ctx, true);
            }
            super::super::PopupChoice::Stay
        }
        PortScannerAction::Select(port) => {
            filter_state.selected_port = if filter_state.selected_port == Some(port) {
                None
            } else {
                Some(port)
            };
            *filter = filter_state;
            super::super::PopupChoice::Stay
        }
        PortScannerAction::CopyAddress(addr) => {
            ui.ctx().copy_text(addr);
            super::super::PopupChoice::Stay
        }
        PortScannerAction::SetShowAllSystem(v) => {
            filter_state.show_all_system = v;
            *filter = filter_state;
            super::super::PopupChoice::Stay
        }
        PortScannerAction::SetQuery(q) => {
            filter_state.query = q;
            *filter = filter_state;
            super::super::PopupChoice::Stay
        }
        PortScannerAction::SetColumnVisible(col, visible) => {
            // 열을 숨겨도 정렬과 선택은 유지한다.
            filter_state.columns.set(col, visible);
            *filter = filter_state;
            super::super::PopupChoice::Stay
        }
        PortScannerAction::SetSort(key) => {
            if filter_state.sort_key == key {
                filter_state.sort_dir = match filter_state.sort_dir {
                    SortDir::Asc => SortDir::Desc,
                    SortDir::Desc => SortDir::Asc,
                };
            } else {
                filter_state.sort_key = key;
                filter_state.sort_dir = SortDir::Asc;
            }
            *filter = filter_state;
            super::super::PopupChoice::Stay
        }
        PortScannerAction::SetVisibleStates(set) => {
            // 필터는 창 상태에 보관해 같은 실행 중 다시 열 때 유지한다.
            filter_state.visible_states = set;
            *filter = filter_state;
            super::super::PopupChoice::Stay
        }
        PortScannerAction::ToggleFavorite(addr_display, port) => {
            if let Ok(addr) = addr_display.parse::<IpAddr>() {
                return super::super::PopupChoice::Update(
                    crate::intent::Intent::Engine(
                        crate::app::engine_action::EngineAction::TogglePortFavorite {
                            address: addr,
                            port,
                            label: format_host_port(&addr_display, port),
                        },
                    )
                    .from_user_context_menu(),
                );
            }
            super::super::PopupChoice::Stay
        }
        PortScannerAction::RemoveNumberFavorite(port) => super::super::PopupChoice::Update(
            crate::intent::Intent::Engine(
                crate::app::engine_action::EngineAction::RemovePortNumberFavorite { port },
            )
            .from_user_context_menu(),
        ),
    }
}

#[cfg(test)]
fn draw_for_test(
    ui: &mut egui::Ui,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    instance: super::super::PopupInstanceId,
) -> PopupAction {
    draw_port_scanner_popup(
        ui,
        (&mut state.port_scan, &mut state.port_favorites_scan),
        &mut state.port_filter,
        &state.navigation,
        engine,
        instance,
        &mut super::super::PopupPayload::None,
    )
    .finish(|intent| state.dispatch_intent(intent))
}

/// Sort rows in place by the given key + direction. `None` values are always
/// placed at the tail, regardless of direction (per design — None ≈ "no info,
/// don't surface").
pub fn sort_rows(rows: &mut [PortRowView], key: SortKey, dir: SortDir) {
    rows.sort_by(|a, b| compare_rows(key, dir, a, b));
}

/// Two-row comparator used by [`sort_rows`]. None-or-empty values for the
/// active key bubble to the tail regardless of `dir`.
pub fn compare_rows(
    key: SortKey,
    dir: SortDir,
    a: &PortRowView,
    b: &PortRowView,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a_missing, b_missing) = (value_missing(a, key), value_missing(b, key));
    match (a_missing, b_missing) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    let ord = match key {
        SortKey::Port => a.port.cmp(&b.port),
        SortKey::Address => a.addr_display.cmp(&b.addr_display),
        SortKey::Process => a
            .process_name
            .as_deref()
            .unwrap_or("")
            .cmp(b.process_name.as_deref().unwrap_or("")),
        SortKey::Workspace => workspace_name(a).cmp(workspace_name(b)),
        SortKey::Tab => tab_name(a).unwrap_or("").cmp(tab_name(b).unwrap_or("")),
    };
    match dir {
        SortDir::Asc => ord,
        SortDir::Desc => ord.reverse(),
    }
}

/// "Missing" for sort purposes: None pid / no process_name / External source
/// (for workspace/tab) / Tasty source with no tab_name (for tab only).
fn value_missing(row: &PortRowView, key: SortKey) -> bool {
    match key {
        SortKey::Port | SortKey::Address => false,
        SortKey::Process => row.process_name.is_none(),
        SortKey::Workspace => matches!(row.source, SourceTag::External),
        SortKey::Tab => tab_name(row).is_none(),
    }
}

fn workspace_name(row: &PortRowView) -> &str {
    match &row.source {
        SourceTag::Tasty { workspace_name, .. } => workspace_name.as_str(),
        SourceTag::External => "",
    }
}

fn tab_name(row: &PortRowView) -> Option<&str> {
    match &row.source {
        SourceTag::Tasty {
            tab_name: Some(t), ..
        } => Some(t.as_str()),
        _ => None,
    }
}

/// 포트·주소·PID·프로세스·워크스페이스·탭을 대소문자 없이 검색한다. 열 표시 여부와는 무관하다.
pub fn matches_query(row: &PortRowView, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let q_lower = q.to_lowercase();
    let port_str = row.port.to_string();
    let pid_str = row.pid.map(|p| p.to_string()).unwrap_or_default();
    let process = row.process_name.as_deref().unwrap_or("");
    let (ws, tab) = match &row.source {
        SourceTag::Tasty {
            workspace_name,
            tab_name,
        } => (workspace_name.as_str(), tab_name.as_deref().unwrap_or("")),
        SourceTag::External => ("", ""),
    };
    let haystacks: [&str; 6] = [
        port_str.as_str(),
        row.addr_display.as_str(),
        pid_str.as_str(),
        process,
        ws,
        tab,
    ];
    haystacks
        .iter()
        .any(|h| h.to_lowercase().contains(&q_lower))
}

/// TCP states actually present in the scope `rows` (before state/search
/// filtering). Display order: LISTEN first, then `label()` alphabetical.
/// Derived from the full scope so a toggled-off state can still be re-enabled
/// (a state filtered out of the *visible* rows would otherwise vanish from the
/// dropdown). Deduplicated.
pub fn present_states(rows: &[PortRowView]) -> Vec<PortState> {
    let mut seen: Vec<PortState> = Vec::new();
    for r in rows {
        if !seen.contains(&r.state) {
            seen.push(r.state);
        }
    }
    seen.sort_by_key(|s| (!s.is_listen(), s.label()));
    seen
}

fn scope_from_flag(show_all_system: bool) -> ScanScope {
    if show_all_system {
        ScanScope::System
    } else {
        ScanScope::Tasty
    }
}

/// Snapshot every Tasty surface that has a live shell PID, paired with its
/// workspace/tab display path. The background worker can run without any
/// CoreState reference.
fn build_snapshot(
    engine: &EngineRead<'_>,
    presentation: &dyn tasty_model::StructurePresentation,
    show_all_system: bool,
) -> ScanSnapshot {
    let mut surfaces: Vec<(u32, u32, SurfaceDisplayPath)> = Vec::new();
    for ws in &engine.workspaces() {
        for pane_id in ws.pane_layout().all_pane_ids() {
            if let Some(pane) = ws.pane_layout().find_pane(pane_id) {
                for tab in &pane.tabs {
                    for sid in tab.all_surface_ids() {
                        let Some(shell_pid) = engine.terminals.process_id(sid) else {
                            continue;
                        };
                        let Some(path) = engine.surface_display_path(sid, presentation) else {
                            continue;
                        };
                        surfaces.push((sid, shell_pid, path));
                    }
                }
            }
        }
    }
    ScanSnapshot {
        surfaces,
        show_all_system,
    }
}

/// 원 표시 요청의 snapshot을 App에 넘긴다. worker와 결과 채널은 App이 소유한다.
/// 메인 조회와 즐겨찾기 조회는 각각 독립된 상태를 사용한다.
pub fn kick_off_scan(
    slot: &mut PortScanState,
    presentation: &dyn tasty_model::StructurePresentation,
    engine: &EngineRead<'_>,
    ctx: &egui::Context,
    show_all_system: bool,
) {
    let snapshot = build_snapshot(engine, presentation, show_all_system);
    let scope = scope_from_flag(show_all_system);
    *slot = PortScanState::Loading {
        ticket: Arc::new(()),
        request: Some(snapshot),
        scope,
    };
    ctx.request_repaint();
}

/// 즐겨찾기를 시스템 전체 조회 `scan`으로 판정해 표시 행으로 바꾼다.
/// 주소 지정 항목은 주소·포트가 같은 소켓을 찾고 여럿이면 LISTEN을 우선한다.
/// 번호만 지정한 항목은 주소와 무관하게 그 번호의 LISTEN 소켓만 찾는다.
fn build_favorite_rows(
    favorites: &[crate::core::port_favorites::PortFavorite],
    scan: FavoriteScan<'_>,
) -> Vec<FavoriteRowView> {
    favorites
        .iter()
        .map(|fav| {
            let addr_display = fav.addr.map(format_addr);
            let probe = match scan {
                FavoriteScan::Pending => FavoriteProbe::Pending,
                FavoriteScan::Failed => FavoriteProbe::Failed,
                FavoriteScan::Ready(rows) => {
                    let mut same_port = rows.iter().filter(|r| r.port == fav.port);
                    let matched = match &addr_display {
                        Some(addr) => same_port
                            .filter(|r| r.addr_display == *addr)
                            .max_by_key(|r| r.state.is_listen()),
                        None => same_port.find(|r| r.state.is_listen()),
                    };
                    FavoriteProbe::Observed(matched.map(favorite_match))
                }
            };
            FavoriteRowView {
                addr_display,
                port: fav.port,
                probe,
            }
        })
        .collect()
}

fn favorite_match(row: &PortRowView) -> FavoriteMatch {
    FavoriteMatch {
        process_name: row.process_name.clone(),
        pid: row.pid,
        workspace_name: match &row.source {
            SourceTag::Tasty { workspace_name, .. } => Some(workspace_name.clone()),
            SourceTag::External => None,
        },
        state: row.state,
    }
}

/// Drain a pending result from the channel for both scan slots (main +
impl PortScanState {
    pub(crate) fn take_request(&mut self) -> Option<(Weak<()>, ScanSnapshot)> {
        match self {
            Self::Loading {
                ticket, request, ..
            } => request
                .take()
                .map(|request| (Arc::downgrade(ticket), request)),
            _ => None,
        }
    }

    pub(crate) fn accept(
        &mut self,
        request: &Weak<()>,
        result: Result<Vec<PortRowView>, String>,
    ) -> bool {
        let Self::Loading { ticket, scope, .. } = self else {
            return false;
        };
        if !Arc::downgrade(ticket).ptr_eq(request) {
            return false;
        }
        *self = match result {
            Ok(rows) => Self::Ready {
                rows,
                scope: *scope,
            },
            Err(error) => Self::Failed(error),
        };
        true
    }
}

/// Pure view: draws the popup body from `props` and reports intent.
///
/// No `MainViewState` / `CoreState` / global `theme::theme()` access. Safe to call
/// from a gallery with mock props.
pub fn draw_port_scanner_view(
    ui: &mut egui::Ui,
    props: &PortScannerProps<'_>,
) -> PortScannerAction {
    let mut action = PortScannerAction::None;

    // 공통 내부 여백 없이 구역마다 여백을 주고 구역 사이 간격은 없앤다.
    let full = ui.max_rect();
    let sep = egui::Stroke::new(
        props.theme.border_width.value(),
        props.theme.border_strong(),
    );
    let saved_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 0.0;

    let h_ir = egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: panel_pad_x(props.theme),
            right: panel_pad_x(props.theme),
            top: props.theme.spacing_md.value() as i8,
            bottom: props.theme.spacing_md.value() as i8,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = saved_spacing;
            draw_header_row(ui, props)
        });
    if let Some(a) = h_ir.inner {
        action = a;
    }
    ui.painter()
        .hline(full.x_range(), h_ir.response.rect.bottom(), sep);
    // 실제 헤더 전체를 이동 영역으로 보고한다.
    super::super::report_header_drag_rect(
        ui.ctx(),
        PORT_SCANNER_POPUP_ID,
        egui::Rect::from_x_y_ranges(full.x_range(), full.top()..=h_ir.response.rect.bottom()),
    );

    let f_ir = egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: panel_pad_x(props.theme),
            right: panel_pad_x(props.theme),
            top: props.theme.spacing_sm.value() as i8,
            bottom: props.theme.spacing_sm.value() as i8,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = saved_spacing;
            draw_filter_row(ui, props)
        });
    if let Some(a) = f_ir.inner {
        action = a;
    }
    ui.painter()
        .hline(full.x_range(), f_ir.response.rect.bottom(), sep);

    // 즐겨찾기 높이는 위에서, 푸터는 아래에서 먼저 확보하고 나머지를 본문에 준다.
    if let Some(a) = draw_favorites_section(ui, props) {
        action = a;
    }

    // 푸터 공간을 먼저 확보하도록 CentralPanel보다 먼저 만든다.
    let mut footer_action: Option<PortScannerAction> = None;
    let footer = egui::Panel::bottom("port_scanner.footer")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: panel_pad_x(props.theme),
            right: panel_pad_x(props.theme),
            top: props.theme.spacing_sm.value() as i8,
            bottom: props.theme.spacing_sm.value() as i8,
        }))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = saved_spacing;
            draw_footer(ui, props)
        });
    if let Some(a) = footer.inner {
        footer_action = Some(a);
    }
    ui.painter()
        .hline(full.x_range(), footer.response.rect.top(), sep);

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| match &props.view_state {
            PortScannerViewState::Loading => draw_loading_body(ui, props),
            PortScannerViewState::Failed { message } => draw_failed_body(ui, props, message),
            PortScannerViewState::Ready { rows, .. } => {
                if let Some(a) = draw_ready_body(ui, props, rows) {
                    action = a;
                }
            }
        });

    if let Some(a) = footer_action {
        action = a;
    }

    action
}

/// `host:port` string, bracketing bare IPv6 literals (e.g. `[::]:8080`,
/// `127.0.0.1:3000`). Shared by the footer "Copy address" button, the star
/// tooltip's `{key}`, and the favorites section's address cell.
fn format_host_port(addr_display: &str, port: u16) -> String {
    let host = if addr_display.contains(':') {
        format!("[{addr_display}]")
    } else {
        addr_display.to_string()
    };
    format!("{host}:{port}")
}

/// Address string copied by the footer "Copy address" button.
fn row_copy_address(row: &PortRowView) -> String {
    format_host_port(&row.addr_display, row.port)
}

/// footer: 좌측 카운터 + 우측 `Copy address`(선택 없으면 disabled) + `Close`.
fn draw_footer(ui: &mut egui::Ui, props: &PortScannerProps<'_>) -> Option<PortScannerAction> {
    let th = props.theme;
    let mut out: Option<PortScannerAction> = None;
    let counter = match &props.view_state {
        PortScannerViewState::Loading => Some(props.label_footer_loading.to_string()),
        PortScannerViewState::Ready { rows, total, .. } => Some(
            props
                .label_footer_counter
                .replace("{shown}", &rows.len().to_string())
                .replace("{total}", &total.to_string()),
        ),
        PortScannerViewState::Failed { .. } => None,
    };
    let selected_addr = match &props.view_state {
        PortScannerViewState::Ready { rows, .. } => props
            .filter
            .selected_port
            .and_then(|p| rows.iter().find(|r| r.port == p))
            .map(row_copy_address),
        _ => None,
    };
    ui.horizontal(|ui| {
        if let Some(s) = &counter {
            ui.label(
                egui::RichText::new(s)
                    .color(th.text_disabled())
                    .size(th.font_size_caption.value()),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if Button::new(props.label_close)
                .variant(ButtonVariant::Secondary)
                .show(ui, th)
                .clicked()
            {
                out = Some(PortScannerAction::Close);
            }
            if Button::new(props.label_copy_address)
                .variant(ButtonVariant::Ghost)
                .enabled(selected_addr.is_some())
                .show(ui, th)
                .clicked()
                && let Some(addr) = &selected_addr
            {
                out = Some(PortScannerAction::CopyAddress(addr.clone()));
            }
        });
    });
    out
}

/// 헤더 accent Tag pill 텍스트: Loading → `scanning…`, Ready → `{n} listening`
/// (LISTEN-only scope count, search-independent), Failed → 없음.
fn header_tag_text(props: &PortScannerProps<'_>) -> Option<String> {
    match &props.view_state {
        PortScannerViewState::Loading => Some(props.label_header_tag_scanning.to_string()),
        PortScannerViewState::Ready { listening, .. } => Some(
            props
                .label_header_tag_count
                .replace("{n}", &listening.to_string()),
        ),
        PortScannerViewState::Failed { .. } => None,
    }
}

/// egui 팝업처럼 열 선택기나 상태 필터가 열린 동안은 같은 레이어(포트 창)의 tooltip 을 붙이지 않는다. 두 팝오버의
/// 도우미는 egui 의 레이어 팝업 목록에 오르지 못하므로 머리 버튼과 본문 tooltip 이 모두 이 함수로 붙인다. 선택기 id 는
/// 창 레이어로 정해 본문에서도 같은 id 를 읽는다.
fn hover_text(resp: egui::Response, text: impl Into<egui::WidgetText>) -> egui::Response {
    let chooser = egui::Id::unique(COLUMN_CHOOSER_POPUP_ID).with(resp.layer_id);
    let state_filter = egui::Id::unique(STATE_FILTER_POPUP_ID);
    let open = egui::Popup::is_id_open(&resp.ctx, chooser)
        || egui::Popup::is_id_open(&resp.ctx, state_filter);
    if open { resp } else { resp.on_hover_text(text) }
}

fn draw_header_row(ui: &mut egui::Ui, props: &PortScannerProps<'_>) -> Option<PortScannerAction> {
    use tasty_ui_widgets::{PortsHeader, PortsHeaderButton};
    let mut out = None;
    let mut buf = props.filter.query.to_string();
    let changed = PortsHeader {
        heading: props.label_heading,
        tag: header_tag_text(props).as_deref(),
        placeholder: props.label_search_placeholder,
    }
    .show(ui, props.theme, &mut buf, |ui, button, resp| match button {
        PortsHeaderButton::Columns => {
            let popup_id = egui::Id::unique(COLUMN_CHOOSER_POPUP_ID).with(ui.layer_id());
            let columns = hover_text(resp, props.label_columns_button);
            out = draw_column_chooser(ui, props, &columns, popup_id);
        }
        PortsHeaderButton::Refresh => {
            if hover_text(resp, props.label_refresh).clicked() {
                out = Some(PortScannerAction::Refresh)
            }
        }
        PortsHeaderButton::Close => {
            if hover_text(resp, props.label_close).clicked() {
                out = Some(PortScannerAction::Close)
            }
        }
    });
    out.or_else(|| {
        (changed && buf != props.filter.query).then_some(PortScannerAction::SetQuery(buf))
    })
}

/// 컬럼별 표시 라벨 (props 의 i18n 컬럼 라벨로 투영).
fn column_label<'a>(col: ColumnId, props: &PortScannerProps<'a>) -> &'a str {
    match col {
        ColumnId::Port => props.label_column_port,
        ColumnId::Proto => props.label_column_proto,
        ColumnId::Address => props.label_column_address,
        ColumnId::Process => props.label_column_process,
        ColumnId::Workspace => props.label_column_workspace,
        ColumnId::Tab => props.label_column_tab,
        ColumnId::State => props.label_column_state,
    }
}

/// 헤더 우측 COLUMNS 버튼(`resp`)에 붙는 컬럼 표시/숨김 chooser 팝업.
///
/// 팝업 본문은 컬럼별 [`checkbox`] 목록(전체폭). Port 는 식별/기본 정렬 컬럼이라
/// 항상 표시(checkbox disabled). 토글 시 `SetColumnVisible` 액션을 반환한다. 팝업은
/// `CloseOnClickOutside` 라 한 번 열어 여러 컬럼을 연속 토글할 수 있다.
fn draw_column_chooser(
    ui: &mut egui::Ui,
    props: &PortScannerProps<'_>,
    resp: &egui::Response,
    popup_id: egui::Id,
) -> Option<PortScannerAction> {
    let th = props.theme;
    let mut out: Option<PortScannerAction> = None;
    if resp.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }

    // 선택기 Area 는 Tab 대상이 아니다. Columns 다음 Tab 이 바로 첫 활성 체크박스로 간다. 첫 Esc 는 선택기만 닫고
    // 포커스를 Columns 로 돌린다. 다음 Esc 가 창을 닫는다.
    tasty_egui_theme::with_popover_frame(ui, th, |ui| {
        tasty_egui_theme::popup_below_widget_unfocused(
            ui,
            popup_id,
            resp,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(th.port_columns_menu_min_width().value());
                ui.label(
                    egui::RichText::new(props.label_columns_menu_title)
                        .color(th.text_muted_raised())
                        .size(th.font_size_caption.value())
                        .strong(),
                );
                ui.add_space(th.spacing_xs.value());
                for col in ColumnId::ALL {
                    let mut checked = props.filter.columns.is_visible(col);
                    let enabled = !col.mandatory();
                    if checkbox(
                        ui,
                        th,
                        &mut checked,
                        column_label(col, props),
                        enabled,
                        tasty_ui_widgets::Ground::Raised,
                    )
                    .changed()
                    {
                        out = Some(PortScannerAction::SetColumnVisible(col, checked));
                    }
                }
            },
        )
    });
    // 팝업 밖으로 나온 드롭다운도 안쪽 클릭으로 인식하도록 영역을 보고한다.
    super::super::report_dropdown_overlay(ui, props.instance, COLUMN_CHOOSER_POPUP_ID, popup_id);

    out
}

fn read_state_draft(ctx: &egui::Context) -> HashSet<PortState> {
    ctx.memory(|m| {
        m.data
            .get_temp::<HashSet<PortState>>(egui::Id::unique(STATE_FILTER_DRAFT_ID))
            .unwrap_or_default()
    })
}

fn write_state_draft(ctx: &egui::Context, draft: HashSet<PortState>) {
    ctx.memory_mut(|m| {
        m.data
            .insert_temp(egui::Id::unique(STATE_FILTER_DRAFT_ID), draft);
    });
}

/// 일부 상태만 표시 중이면 강조하는 상태 필터 버튼.
fn state_filter_button(
    ui: &mut egui::Ui,
    th: &Theme,
    label: &str,
    filtered: bool,
) -> egui::Response {
    let text_col: egui::Color32 = if filtered {
        th.text_on_accent().into()
    } else {
        th.text_primary().into()
    };
    let fill: egui::Color32 = if filtered {
        th.accent_primary().into()
    } else {
        th.surface_raised().into()
    };
    let stroke = if filtered {
        egui::Stroke::NONE
    } else {
        egui::Stroke::new(th.border_width.value(), th.border_strong())
    };
    ui.add(
        egui::Button::image_and_text(
            icons::FUNNEL.image(th.icon_glyph_size_sm.value(), text_col),
            egui::RichText::new(label)
                .color(text_col)
                .size(th.font_size_body.value()),
        )
        .fill(fill)
        .stroke(stroke),
    )
}

/// 드롭다운 내부 구분선.
fn state_filter_hsep(ui: &mut egui::Ui, th: &Theme) {
    vspace(ui, STRUCT_GAP_2);
    let r = ui.max_rect();
    ui.painter().hline(
        r.x_range(),
        ui.cursor().top(),
        egui::Stroke::new(th.border_width.value(), th.border_strong()),
    );
    vspace(ui, STRUCT_GAP_2);
}

/// 상태 필터. 편집은 임시 값에 반영하고 적용 버튼으로 확정한다.
/// 체크한 상태를 표시하며 초기화는 LISTEN만 선택한다.
fn draw_state_filter(ui: &mut egui::Ui, props: &PortScannerProps<'_>) -> Option<PortScannerAction> {
    let th = props.theme;
    let present = props.present_states;
    let popup_id = egui::Id::unique(STATE_FILTER_POPUP_ID);

    let total = present.len();
    let selected = present
        .iter()
        .filter(|s| props.filter.visible_states.contains(*s))
        .count();
    let filtered = selected < total;
    let label = if filtered {
        format!("{} · {}/{}", props.label_state_filter, selected, total)
    } else {
        props.label_state_filter.to_string()
    };

    let btn = state_filter_button(ui, th, &label, filtered);
    if btn.clicked() {
        if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
            write_state_draft(ui.ctx(), props.filter.visible_states.clone());
        }
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }

    let mut applied: Option<PortScannerAction> = None;
    // 필터 Area 는 Tab 대상이 아니다. 버튼 다음 Tab 이 바로 첫 상태 체크박스로 간다. 열린 동안 창의 tooltip 은
    // `hover_text` 가 숨긴다.
    tasty_egui_theme::with_popover_frame(ui, th, |ui| {
        tasty_egui_theme::popup_below_widget_unfocused(
            ui,
            popup_id,
            &btn,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(th.port_state_menu_min_width().value());
                ui.label(
                    egui::RichText::new(props.label_state_filter_title)
                        .color(th.text_muted())
                        .size(th.font_size_caption.value())
                        .family(tasty_ui_widgets::label_font_family()),
                );
                ui.add_space(th.spacing_xs.value());

                let mut draft = read_state_draft(ui.ctx());
                let mut draft_changed = false;
                egui::ScrollArea::vertical()
                    .max_height(th.port_state_menu_max_height().value())
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .show(ui, |ui| {
                        for st in present {
                            let mut checked = draft.contains(st);
                            if checkbox(
                                ui,
                                th,
                                &mut checked,
                                st.label(),
                                true,
                                tasty_ui_widgets::Ground::Raised,
                            )
                            .changed()
                            {
                                if checked {
                                    draft.insert(*st);
                                } else {
                                    draft.remove(st);
                                }
                                draft_changed = true;
                            }
                        }
                    });
                if draft_changed {
                    write_state_draft(ui.ctx(), draft);
                }

                state_filter_hsep(ui, th);
                ui.horizontal(|ui| {
                    if Button::new(props.label_state_filter_select_all)
                        .variant(ButtonVariant::Ghost)
                        .show(ui, th)
                        .clicked()
                    {
                        write_state_draft(ui.ctx(), present.iter().copied().collect());
                    }
                    if Button::new(props.label_state_filter_deselect_all)
                        .variant(ButtonVariant::Ghost)
                        .show(ui, th)
                        .clicked()
                    {
                        write_state_draft(ui.ctx(), HashSet::new());
                    }
                });
                ui.horizontal(|ui| {
                    if Button::new(props.label_state_filter_reset)
                        .variant(ButtonVariant::Ghost)
                        .show(ui, th)
                        .clicked()
                    {
                        write_state_draft(ui.ctx(), HashSet::from([PortState::Listen]));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Button::new(props.label_state_filter_apply)
                            .variant(ButtonVariant::Primary)
                            .show(ui, th)
                            .clicked()
                        {
                            // Apply = draft ∩ present (사라진 상태가 묻어 들어가지 않게 보정).
                            let set: HashSet<PortState> = read_state_draft(ui.ctx())
                                .into_iter()
                                .filter(|s| present.contains(s))
                                .collect();
                            applied = Some(PortScannerAction::SetVisibleStates(set));
                        }
                    });
                });
            },
        )
    });
    super::super::report_dropdown_overlay(ui, props.instance, STATE_FILTER_POPUP_ID, popup_id);
    if applied.is_some() {
        egui::Popup::close_all(ui.ctx());
    }
    applied
}

/// 2줄 헤더(필터 줄): 좌측 "전체 보기" 체크박스 + 우측 상태 필터 버튼.
fn draw_filter_row(ui: &mut egui::Ui, props: &PortScannerProps<'_>) -> Option<PortScannerAction> {
    let mut out: Option<PortScannerAction> = None;
    ui.horizontal(|ui| {
        let mut checked = props.filter.show_all_system;
        if checkbox(
            ui,
            props.theme,
            &mut checked,
            props.label_filter_show_all_system,
            true,
            tasty_ui_widgets::Ground::Panel,
        )
        .changed()
        {
            out = Some(PortScannerAction::SetShowAllSystem(checked));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(a) = draw_state_filter(ui, props) {
                out = Some(a);
            }
        });
    });
    out
}

/// 즐겨찾기 리스트 스크롤 cap(design "5행 × 22px = 110 ≤ 112 cap") — 5행이 꽉 채워도
/// 스크롤 시작 전 여유 2px 를 남겨 스크롤 가능함을 암시한다.
const FAVORITES_LIST_MAX_H: LogicalPx = LogicalPx(112.0);

/// `PortStar` (design `PortStar`) — 22×22(`item_height_tree`) 별 토글. `on` 이면 채운
/// `STAR_FILL` + accent-warning(Explorer 즐겨찾기와 동일 골드), 아니면 outline `STAR`
/// 와 text-muted. hover 배경 = overlay-hover. 클릭 시 즉시 토글(확인 절차 없음) — 호출
/// 측이 `clicked()` 를 보고 액션을 emit 한다.
fn draw_port_star(ui: &mut egui::Ui, th: &Theme, on: bool) -> egui::Response {
    let side = th.item_height_tree.value();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            rect,
            th.corner_radius_sm.value(),
            th.overlay_hover().to_egui_premultiplied(),
        );
    }
    let glyph = th.icon_glyph_size_sm.value();
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(glyph, glyph));
    let selected = in_selected_table_row(ui);
    if on {
        let fg = if selected {
            th.port_star_on_active()
        } else {
            th.port_star_on()
        };
        icons::STAR_FILL
            .image(glyph, fg.into())
            .paint_at(ui, icon_rect);
    } else {
        let fg = if selected {
            th.port_star_off_active()
        } else {
            th.port_star_off()
        };
        icons::STAR.image(glyph, fg.into()).paint_at(ui, icon_rect);
    }
    resp
}

/// 별 열(`port_star_col_width`) 안 가운데에 별을 둔다. 디자인 표의 tight 열과 즐겨찾기 행의
/// 별 칸이 모두 가운데 정렬이라 두 영역의 별이 같은 세로선에 선다.
fn draw_port_star_centered(ui: &mut egui::Ui, th: &Theme, on: bool) -> egui::Response {
    let side = th.item_height_tree.value();
    ui.add_space(((ui.available_width() - side) * 0.5).max(0.0));
    draw_port_star(ui, th, on)
}

/// `FavoritesSection` (design `FavoritesSection`) — 상단 즐겨찾기 섹션. 항상 노출되는
/// 캡션(22px: "Favorites"(+개수) · 우측 "system-wide") + 빈 상태(37% 투명 별 + 안내
/// 22px) 또는 스크롤 리스트(최대 112px, 행 22px). 배경 bg-sidebar + 하단 separator.
fn draw_favorites_section(
    ui: &mut egui::Ui,
    props: &PortScannerProps<'_>,
) -> Option<PortScannerAction> {
    let th = props.theme;
    let mut out: Option<PortScannerAction> = None;
    let row_h = th.item_height_tree.value();
    let full = ui.max_rect();

    let ir = egui::Frame::NONE
        .fill(th.bg_sidebar().into())
        // 디자인 즐겨찾기 행은 왼쪽 여백 없이 별 칸(28)부터 시작해 표의 별 열과 맞는다.
        // 캡션과 빈 안내 줄만 popup 좌우 여백을 둔다.
        .inner_margin(egui::Margin {
            left: 0,
            right: panel_pad_x(th),
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add_space(th.ports_pad_x().value());
                    let heading = if props.favorites.is_empty() {
                        props.label_favorites_heading.to_string()
                    } else {
                        props
                            .label_favorites_count
                            .replace("{n}", &props.favorites.len().to_string())
                    };
                    ui.label(
                        egui::RichText::new(heading)
                            .color(th.text_muted())
                            .size(th.font_size_caption.value())
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(props.label_favorites_system_wide)
                                .color(th.text_muted())
                                .size(th.font_size_caption.value()),
                        );
                    });
                },
            );

            if props.favorites.is_empty() {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), row_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add_space(th.ports_pad_x().value());
                        ui.spacing_mut().item_spacing.x = th.spacing_xs.value();
                        let sz = th.icon_glyph_size_sm.value();
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(sz, sz), egui::Sense::hover());
                        // 빈 즐겨찾기 별은 탐색기 빈 별과 같은 물러나는 글리프 역할이다.
                        icons::STAR
                            .image(sz, th.glyph_dim().to_egui())
                            .paint_at(ui, r);
                        ui.label(
                            egui::RichText::new(props.label_favorites_empty)
                                .color(th.text_muted())
                                .italics()
                                .size(th.font_size_caption.value()),
                        );
                    },
                );
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("port_scanner.favorites_scroll")
                    .max_height(FAVORITES_LIST_MAX_H.value())
                    .auto_shrink([false, true])
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .show(ui, |ui| {
                        for fav in props.favorites {
                            if let Some(a) = draw_favorite_row(ui, props, fav, row_h) {
                                out = Some(a);
                            }
                        }
                    });
            }
        });

    ui.painter().hline(
        full.x_range(),
        ir.response.rect.bottom(),
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
    out
}

/// 즐겨찾기 리스트 1행(요약형) — 별(항상 on, 클릭 시 제거) · `{addr}:{port}` 또는 번호만(mono) ·
/// 매칭 있으면 `{process} · {pid}`(+workspace) 없으면 "not running" · 우측 상태 배지
/// (LISTEN → running+pulse, 그 외 매칭 → waiting, 매칭 없음(NONE) → idle+"NONE").
fn draw_favorite_row(
    ui: &mut egui::Ui,
    props: &PortScannerProps<'_>,
    fav: &FavoriteRowView,
    row_h: f32,
) -> Option<PortScannerAction> {
    let th = props.theme;
    let mut out: Option<PortScannerAction> = None;
    let key = match &fav.addr_display {
        Some(addr) => format_host_port(addr, fav.port),
        None => fav.port.to_string(),
    };

    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            // 디자인 행은 별 칸·주소·상세·상태를 간격 없이 잇는다. 상세 앞 간격은 위젯이 둔다.
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(th.port_star_col_width().value(), row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let tip = props.label_favorite_remove.replace("{key}", &key);
                    let resp = hover_text(draw_port_star_centered(ui, th, true), tip);
                    if resp.clicked() {
                        out = Some(match &fav.addr_display {
                            Some(addr) => PortScannerAction::ToggleFavorite(addr.clone(), fav.port),
                            None => PortScannerAction::RemoveNumberFavorite(fav.port),
                        });
                    }
                },
            );
            ui.label(
                egui::RichText::new(&key)
                    .monospace()
                    .color(th.text_primary())
                    .size(th.font_size_caption.value()),
            );
            // 디자인에 조회 중·실패 표시가 없어 일치하는 소켓이 없을 때와 같게 그린다.
            let matched = match &fav.probe {
                FavoriteProbe::Observed(matched) => matched.as_ref(),
                FavoriteProbe::Pending | FavoriteProbe::Failed => None,
            };
            let (kind, state, pulse) = match matched {
                Some(m) if m.state.is_listen() => (StatusKind::Running, m.state.label(), true),
                Some(m) => (StatusKind::Waiting, m.state.label(), false),
                None => (StatusKind::Idle, props.label_state_none, false),
            };
            let detail = match matched {
                Some(m) => {
                    let proc = m.process_name.as_deref().unwrap_or("—");
                    let mut s = match m.pid {
                        Some(pid) => format!("{proc} · {pid}"),
                        None => proc.to_string(),
                    };
                    if let Some(ws) = &m.workspace_name {
                        s.push_str(" · ");
                        s.push_str(ws);
                    }
                    s
                }
                None => props.label_favorites_not_running.to_string(),
            };
            let (detail, _) = ports_favorite_detail_and_state(
                ui,
                th,
                &detail,
                kind,
                state,
                pulse,
                props.reduced_motion,
            );
            detail.on_elided(hover_text);
        },
    );
    out
}

/// 콘텐츠 중앙 horizontal: Spinner + "Collecting…" 텍스트.
fn draw_loading_body(ui: &mut egui::Ui, props: &PortScannerProps<'_>) {
    let th = props.theme;
    ui.vertical_centered(|ui| {
        // 로딩·실패·빈 목록 메시지의 시작 높이를 맞춘다.
        vspace(ui, th.spacing_xl * 2.0);
        ui.horizontal(|ui| {
            tasty_ui_widgets::Spinner::new().show(ui, th);
            ui.label(
                egui::RichText::new(props.label_loading)
                    .color(th.text_muted())
                    .size(th.font_size_body.value()),
            );
        });
    });
}

/// Failed: 에러 메시지만. Refresh 는 헤더 우측 버튼(상시 노출)에서 처리한다.
fn draw_failed_body(ui: &mut egui::Ui, props: &PortScannerProps<'_>, message: &str) {
    let th = props.theme;
    ui.vertical_centered(|ui| {
        vspace(ui, th.spacing_xl * 2.0);
        ui.label(
            egui::RichText::new(props.label_failed)
                .color(th.accent_danger_raised())
                .size(th.font_size_body.value())
                .strong(),
        );
        ui.label(
            egui::RichText::new(message)
                .color(th.text_muted())
                .size(th.font_size_caption.value()),
        );
    });
}

/// Ready: 빈 결과 분기 4종 OR TableBuilder 7컬럼.
fn draw_ready_body(
    ui: &mut egui::Ui,
    props: &PortScannerProps<'_>,
    rows: &[PortRowView],
) -> Option<PortScannerAction> {
    let th = props.theme;
    if rows.is_empty() {
        // hidden_by_state 는 검색이 빈 상태에서만 wrapper 가 세우므로 search-zero 보다
        // 뒤에서 본다(검색 결과 0 이 우선). scope 에 행은 있으나 상태 필터가 전부 가렸을 때.
        let empty_label = if !props.filter.query.trim().is_empty() {
            props.label_no_ports_search_zero
        } else if props.filter.hidden_by_state {
            props.label_no_ports_state_filtered
        } else if props.filter.show_all_system {
            props.label_no_ports_system_empty
        } else {
            props.label_no_ports_tasty_empty
        };
        ui.vertical_centered(|ui| {
            vspace(ui, th.spacing_xl * 2.0);
            ui.label(
                egui::RichText::new(empty_label)
                    .color(th.text_muted())
                    .italics()
                    .size(th.font_size_body.value()),
            );
        });
        return None;
    }
    draw_table(ui, props, rows)
}

/// 디자인 Table td/th `padding: 0 12` — 좌측 정렬 셀. 콘텐츠를 좌측 12 들여쓴다.
fn cell_l(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let th = crate::theme::theme();
    hspace(ui, th.spacing_md);
    content(ui);
}

/// 7컬럼 공용 [`Table`] 위젯. 컬럼 폭은 [`column_widths`]가 정한다.
fn draw_table(
    ui: &mut egui::Ui,
    props: &PortScannerProps<'_>,
    rows: &[PortRowView],
) -> Option<PortScannerAction> {
    let th = props.theme;
    // 헤더와 본문 행은 공용 Table 기본값(`table-cell-height`)을 쓴다.
    let cell_h = th.table_cell_height();

    // 본문 높이에서 고정 헤더와 간격만 뺀다. 푸터는 바깥 패널이 이미 확보했다.
    // 본문은 최소 한 행 높이를 남긴다.
    let gap = LogicalPx(ui.spacing().item_spacing.y);
    let max_scroll = (LogicalPx(ui.available_height()) - cell_h - gap).max(cell_h);

    // 열 폭은 공용 포트 표 정의를 따른다. 고정 열(Address 포함)은 하한 폭을 유지하고 Process가 남는
    // 폭을 모두 받는다. 하한의 합이 가용 폭을 넘으면 열을 줄이지 않고 본문만 가로 스크롤한다.
    let visible: Vec<ColumnId> = ColumnId::ALL
        .into_iter()
        .filter(|c| props.filter.columns.is_visible(*c))
        .collect();
    let widths = column_widths(&visible, th);

    let mut columns: Vec<TableColumn<SortKey>> = Vec::with_capacity(visible.len() + 1);
    columns.push(TableColumn {
        title: "",
        width: ports_star_column_width(th),
        align: TableAlign::Left,
        sort_id: None,
    });
    columns.extend(visible.iter().zip(widths).map(|(id, width)| TableColumn {
        title: column_label(*id, props),
        width,
        align: id.shared().align(),
        sort_id: sort_key(*id),
    }));

    let sort_dir = match props.filter.sort_dir {
        SortDir::Asc => TableSortDir::Asc,
        SortDir::Desc => TableSortDir::Desc,
    };
    let selected_port = props.filter.selected_port;

    // 별 클릭과 행 클릭이 겹치므로 별을 누른 프레임에는 즐겨찾기만 바꾼다.
    let mut fav_click: Option<(String, u16)> = None;

    let output = ports_table(columns, th)
        .id_salt("port_scanner.table")
        .active_sort(props.filter.sort_key, sort_dir)
        .max_scroll_height(max_scroll)
        .show(
            ui,
            th,
            rows,
            |row: &PortRowView| selected_port == Some(row.port),
            // 첫 열은 별이며 나머지는 숨긴 열을 제외한 ColumnId 순서로 찾는다.
            |ui, th, row, col_index| {
                if col_index == 0 {
                    let key = format_host_port(&row.addr_display, row.port);
                    let tooltip = if row.favorited {
                        props.label_favorite_remove.replace("{key}", &key)
                    } else {
                        props.label_favorite_add.replace("{key}", &key)
                    };
                    let resp = hover_text(draw_port_star_centered(ui, th, row.favorited), tooltip);
                    if resp.clicked() {
                        fav_click = Some((row.addr_display.clone(), row.port));
                    }
                    return;
                }
                // kit 의 mono 열(Port·Proto·Address)은 font-mono 이고, strong 열(Process)은 UI 글꼴이다.
                // 둘 다 text-primary 다.
                // Workspace·Tab 은 색을 두지 않아 표의 행 글자색을 따른다.
                let value_fg = table_cell_ink(ui, th, th.text_primary());
                match visible[col_index - 1] {
                    ColumnId::Port => {
                        hspace(ui, th.spacing_md);
                        ui.label(
                            egui::RichText::new(row.port.to_string())
                                .color(value_fg)
                                .size(th.font_size_body.value())
                                .monospace(),
                        );
                    }
                    ColumnId::Proto => cell_l(ui, |ui| {
                        // Proto derived from the address family: IPv6 displays
                        // (always containing a colon) → `tcp6`, IPv4 → `tcp`.
                        let proto = if row.addr_display.contains(':') {
                            "tcp6"
                        } else {
                            "tcp"
                        };
                        ui.label(
                            egui::RichText::new(proto)
                                .color(value_fg)
                                .size(th.font_size_body.value())
                                .monospace(),
                        );
                    }),
                    ColumnId::Address => cell_l(ui, |ui| {
                        ui.label(
                            egui::RichText::new(&row.addr_display)
                                .color(value_fg)
                                .size(th.font_size_body.value())
                                .monospace(),
                        );
                    }),
                    ColumnId::Process => cell_l(ui, |ui| {
                        draw_process_cell(ui, th, row, props.label_pid_tooltip)
                    }),
                    ColumnId::Workspace => cell_l(ui, |ui| {
                        draw_workspace_cell(ui, th, row, props.label_external_dash)
                    }),
                    ColumnId::Tab => cell_l(ui, |ui| {
                        draw_tab_cell(ui, th, row, props.label_external_dash)
                    }),
                    ColumnId::State => cell_l(ui, |ui| {
                        draw_state_cell(ui, th, props.reduced_motion, row.state)
                    }),
                }
            },
        );

    if let Some((addr, port)) = fav_click {
        return Some(PortScannerAction::ToggleFavorite(addr, port));
    }
    if let Some(i) = output.clicked_row {
        return Some(PortScannerAction::Select(rows[i].port));
    }
    if let Some(k) = output.clicked_sort {
        return Some(PortScannerAction::SetSort(k));
    }
    None
}

/// 정렬할 수 있는 열의 정렬 키. Proto·State는 정렬하지 않는다.
fn sort_key(col: ColumnId) -> Option<SortKey> {
    match col {
        ColumnId::Port => Some(SortKey::Port),
        ColumnId::Address => Some(SortKey::Address),
        ColumnId::Process => Some(SortKey::Process),
        ColumnId::Workspace => Some(SortKey::Workspace),
        ColumnId::Tab => Some(SortKey::Tab),
        ColumnId::Proto | ColumnId::State => None,
    }
}

/// 보이는 열의 Table 폭. Process가 숨겨져 있으면 마지막 열이 남는 폭을 받는다.
fn column_widths(visible: &[ColumnId], th: &Theme) -> Vec<TableColumnWidth> {
    let mut widths: Vec<TableColumnWidth> = visible.iter().map(|c| c.shared().width(th)).collect();
    if !visible.iter().any(|c| c.shared().flex())
        && let (Some(last), Some(col)) = (widths.last_mut(), visible.last())
    {
        *last = TableColumnWidth::Flex {
            min_width: col.shared().floor(th),
        };
    }
    widths
}

/// Process 셀: process_name + PID 배지. 좁으면 이름만 말줄임하고 배지는 유지한다.
fn draw_process_cell(ui: &mut egui::Ui, th: &Theme, row: &PortRowView, pid_tooltip: &str) {
    let name = row.process_name.as_deref().unwrap_or("—");
    let pid = row.pid.map(|p| p.to_string());
    let (name, tag) = ports_process_cell(ui, th, name, pid.as_deref());
    name.on_elided(hover_text);
    if let (Some(resp), Some(pid)) = (tag, &pid) {
        hover_text(resp, pid_tooltip.replace("{pid}", pid));
    }
}

/// Workspace 셀: Tasty → workspace_name, External → dash.
fn draw_workspace_cell(ui: &mut egui::Ui, th: &Theme, row: &PortRowView, dash: &str) {
    match &row.source {
        // 글자색은 표가 정한다(쉬는 행 table-row-fg, hover 행 text-primary, 선택 행 table-row-fg-selected).
        SourceTag::Tasty { workspace_name, .. } => {
            ui.label(egui::RichText::new(workspace_name).size(th.font_size_body.value()));
        }
        SourceTag::External => {
            ui.colored_label(table_cell_ink(ui, th, th.text_muted()), dash);
        }
    }
}

/// Tab 셀: Tasty → tab_name (Some), 없거나 External → dash.
fn draw_tab_cell(ui: &mut egui::Ui, th: &Theme, row: &PortRowView, dash: &str) {
    let tab_name = match &row.source {
        SourceTag::Tasty {
            tab_name: Some(t), ..
        } => Some(t.as_str()),
        _ => None,
    };
    match tab_name {
        // 글자색은 표가 정한다(쉬는 행 table-row-fg, hover 행 text-primary, 선택 행 table-row-fg-selected).
        Some(name) => {
            ui.label(egui::RichText::new(name).size(th.font_size_body.value()));
        }
        None => {
            ui.colored_label(table_cell_ink(ui, th, th.text_muted()), dash);
        }
    }
}

/// State 셀: 공용 StatusDot 위젯 (디자인 `StatusDot status pulse label`).
///
/// `LISTEN` → running + pulse, 그 외 → waiting(정적). `reduced_motion` 이면
/// pulse 생략. 위젯이 디자인 pulse(scale 0.6→1.8, opacity 0.5→0, 1.6s)와
/// 라벨을 그린다.
fn draw_state_cell(ui: &mut egui::Ui, th: &Theme, reduced_motion: bool, state: PortState) {
    let is_listen = state.is_listen();
    let kind = if is_listen {
        StatusKind::Running
    } else {
        StatusKind::Waiting
    };
    status_dot(
        ui,
        th,
        kind,
        state.label(),
        is_listen,
        reduced_motion,
        tasty_ui_widgets::Ground::Panel,
    );
}

/// Bracketless display form. IPv6 is shown bare (e.g. wildcard `::`) per the
/// design table; brackets are added later in [`row_copy_address`] when building
/// the copyable `host:port` string.
pub(crate) fn format_addr(addr: IpAddr) -> String {
    match addr {
        IpAddr::V4(v4) if v4.is_unspecified() => "0.0.0.0".to_string(),
        IpAddr::V6(v6) if v6.is_unspecified() => "::".to_string(),
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => v6.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_theme() -> Theme {
        tasty_themes::mocha_fallback()
    }

    fn dummy_row(port: u16) -> PortRowView {
        PortRowView {
            port,
            addr_display: "127.0.0.1".into(),
            pid: Some(42),
            process_name: None,
            source: SourceTag::External,
            state: PortState::Listen,
            favorited: false,
        }
    }

    /// LISTEN-only shown set referenced by the test props (matches the runtime
    /// default). A static lets `default_props` hand out a `&'a` without owning.
    static TEST_VISIBLE_STATES: std::sync::LazyLock<HashSet<PortState>> =
        std::sync::LazyLock::new(|| HashSet::from([PortState::Listen]));

    fn default_props<'a>(
        theme: &'a Theme,
        view_state: PortScannerViewState<'a>,
        query: &'a str,
        show_all_system: bool,
    ) -> PortScannerProps<'a> {
        PortScannerProps {
            instance: crate::adapters::ui::popup::PopupInstanceId(1),
            theme,
            view_state,
            present_states: &[],
            reduced_motion: false,
            favorites: &[],
            filter: PortScannerFilter {
                show_all_system,
                query,
                sort_key: SortKey::Port,
                sort_dir: SortDir::Asc,
                selected_port: None,
                columns: ColumnVisibility::default(),
                visible_states: &TEST_VISIBLE_STATES,
                hidden_by_state: false,
            },
            label_heading: "Listening ports",
            label_search_placeholder: "Search…",
            label_filter_show_all_system: "Show all system ports",
            label_loading: "Scanning…",
            label_failed: "Scan failed",
            label_close: "Close",
            label_refresh: "Refresh",
            label_copy_address: "Copy address",
            label_external_dash: "—",
            label_no_ports_tasty_empty: "No Tasty ports.",
            label_no_ports_system_empty: "No system ports.",
            label_no_ports_search_zero: "No matches.",
            label_footer_loading: "Scanning…",
            label_header_tag_scanning: "scanning…",
            label_header_tag_count: "{n} listening",
            label_footer_counter: "{shown} of {total} ports",
            label_column_port: "Port",
            label_column_proto: "Proto",
            label_column_address: "Address",
            label_column_process: "Process",
            label_column_workspace: "Workspace",
            label_column_tab: "Tab",
            label_column_state: "State",
            label_columns_button: "Columns",
            label_columns_menu_title: "Show columns",
            label_state_filter: "State",
            label_state_filter_title: "Filter by state",
            label_state_filter_select_all: "Select all",
            label_state_filter_deselect_all: "Deselect all",
            label_state_filter_reset: "Reset (LISTEN only)",
            label_state_filter_apply: "Apply",
            label_no_ports_state_filtered: "No ports match the state filter.",
            label_favorites_heading: "Favorites",
            label_favorites_count: "Favorites · {n}",
            label_favorites_system_wide: "system-wide",
            label_favorites_empty: "No favorites yet — click a star in the list below to pin a port.",
            label_favorites_not_running: "not running",
            label_state_none: "NONE",
            label_favorite_add: "Add {key} to favorites",
            label_pid_tooltip: "PID {pid}",
            label_favorite_remove: "Remove {key} from favorites",
        }
    }

    fn run_view(raw: egui::RawInput, rows: &[PortRowView]) -> PortScannerAction {
        let ctx = tasty_egui_theme::new_context();
        let mut out = PortScannerAction::None;
        let theme = test_theme();
        ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let view_state = PortScannerViewState::Ready {
                        rows,
                        total: rows.len(),
                        listening: rows.iter().filter(|r| r.state.is_listen()).count(),
                    };
                    let props = default_props(&theme, view_state, "", false);
                    out = draw_port_scanner_view(ui, &props);
                })
            });
        })
        .textures_delta
        .clear();
        out
    }

    #[test]
    fn view_returns_none_on_empty_input() {
        let action = run_view(egui::RawInput::default(), &[]);
        assert_eq!(action, PortScannerAction::None);
    }

    #[test]
    fn the_view_does_not_read_escape() {
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let action = run_view(raw, &[]);
        assert_eq!(action, PortScannerAction::None);
    }

    /// 팝업 그리기 함수는 Esc 를 읽지 않는다. 사유 Escape 닫기는 팝업 층 중앙 단계가 정한다(T-4a3-25).
    #[test]
    fn the_popup_body_does_not_read_escape() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let ctx = tasty_egui_theme::new_context();
        let mut action = None;
        ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    action = Some(draw_for_test(
                        ui,
                        &mut state,
                        &engine.read(),
                        crate::adapters::ui::popup::PopupInstanceId(1),
                    ));
                })
            });
        })
        .textures_delta
        .clear();
        assert!(matches!(action, Some(PopupAction::None)));
    }

    /// 닫힌 경로마다 사유가 다르고, 콘텐츠 닫기·Esc만 스캔 상태를 버린다. 바깥 클릭·명령으로
    /// 닫으면 상태가 남는다.
    #[test]
    fn the_close_hook_keeps_the_scan_unless_the_popup_closed_itself() {
        use crate::adapters::ui::popup::{ClosedPopup, PopupCloseReason, PopupScope};
        let cases = [
            (PopupCloseReason::Escape, true),
            (PopupCloseReason::Content, true),
            (PopupCloseReason::OutsideClick, false),
            (PopupCloseReason::Command, false),
            (PopupCloseReason::CloseButton, false),
        ];
        for (reason, resets) in cases {
            let (mut state, mut session) = crate::state::tests::test_state();
            let engine = session.borrow_mut();
            state.port_scan = PortScanState::Failed("kept".into());
            state.popups.open(PORT_SCANNER_POPUP_ID, PopupScope::Window);
            state.popups.close_with(PORT_SCANNER_POPUP_ID, reason);
            let closed: Vec<ClosedPopup> = state.popups.take_closed_queue();
            assert_eq!(closed.len(), 1, "{reason:?}");
            assert_eq!(closed[0].reason, reason);
            super::super::super::kinds::port_scanner_close::on_close_port_scanner_popup(
                &tasty_egui_theme::new_context(),
                &mut state,
                &engine.read(),
                &closed[0],
            );
            assert_eq!(
                matches!(state.port_scan, PortScanState::Idle),
                resets,
                "{reason:?}"
            );
        }
    }

    #[test]
    fn only_the_current_scan_can_replace_the_displayed_result() {
        let ticket = Arc::new(());
        let token = Arc::downgrade(&ticket);
        let mut state = PortScanState::Loading {
            ticket,
            request: None,
            scope: ScanScope::Tasty,
        };
        let stale = Arc::new(());
        assert!(!state.accept(&Arc::downgrade(&stale), Ok(vec![dummy_row(1)])));
        assert!(state.accept(&token, Ok(vec![dummy_row(3000)])));
        assert!(matches!(&state, PortScanState::Ready { rows, .. } if rows.len() == 1));
        assert!(!state.accept(&token, Err("late failure".into())));
    }

    #[test]
    fn scope_change_triggers_reload_decision() {
        // Trigger ②: when state is Ready with a different scope, the popup
        // should choose to kick a new scan. Mirrors `need_kick` logic in
        // `draw_port_scanner_popup`.
        let state = PortScanState::Ready {
            rows: Vec::new(),
            scope: ScanScope::System,
        };
        let target = scope_from_flag(false);
        let need_kick = match &state {
            PortScanState::Idle => true,
            PortScanState::Ready { scope, .. } => *scope != target,
            _ => false,
        };
        assert!(need_kick, "scope change should force reload");
    }

    #[test]
    fn view_renders_with_entries_without_panic() {
        let rows = vec![dummy_row(3000), dummy_row(8080)];
        let action = run_view(egui::RawInput::default(), &rows);
        assert_eq!(action, PortScannerAction::None);
    }

    fn tasty_row(port: u16, ws: &str, tab: Option<&str>) -> PortRowView {
        PortRowView {
            port,
            addr_display: "0.0.0.0".into(),
            pid: Some(7),
            process_name: Some("node".into()),
            source: SourceTag::Tasty {
                workspace_name: ws.to_string(),
                tab_name: tab.map(str::to_string),
            },
            state: PortState::Listen,
            favorited: false,
        }
    }

    #[test]
    fn query_filter_matches_any_column_case_insensitive() {
        let row = tasty_row(3000, "frontend", Some("dev-server"));
        assert!(matches_query(&row, "3000"));
        assert!(matches_query(&row, "0.0.0.0"));
        assert!(matches_query(&row, "NODE"));
        assert!(matches_query(&row, "frontend"));
        assert!(matches_query(&row, "dev-server"));
        assert!(matches_query(&row, "7"));
        assert!(!matches_query(&row, "xyzzy"));
    }

    #[test]
    fn query_filter_empty_matches_everything() {
        let row = tasty_row(3000, "ws", Some("tab"));
        assert!(matches_query(&row, ""));
        assert!(matches_query(&row, "   "));
    }

    #[test]
    fn query_filter_external_row_skips_workspace_match() {
        let row = dummy_row(80);
        assert!(!matches_query(&row, "workspace"));
        assert!(matches_query(&row, "80"));
        assert!(matches_query(&row, "127.0.0.1"));
    }

    fn run_view_state(
        view_state: PortScannerViewState<'_>,
        query: &str,
        show_all_system: bool,
    ) -> PortScannerAction {
        let ctx = tasty_egui_theme::new_context();
        let mut out = PortScannerAction::None;
        let theme = test_theme();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let props = default_props(&theme, view_state, query, show_all_system);
                    out = draw_port_scanner_view(ui, &props);
                })
            });
        })
        .textures_delta
        .clear();
        out
    }

    #[test]
    fn empty_ready_renders_tasty_empty_message() {
        let rows: Vec<PortRowView> = Vec::new();
        let action = run_view_state(
            PortScannerViewState::Ready {
                rows: &rows,
                total: 0,
                listening: 0,
            },
            "",
            false,
        );
        assert_eq!(action, PortScannerAction::None);
    }

    #[test]
    fn empty_ready_renders_system_empty_message() {
        let rows: Vec<PortRowView> = Vec::new();
        let action = run_view_state(
            PortScannerViewState::Ready {
                rows: &rows,
                total: 0,
                listening: 0,
            },
            "",
            true,
        );
        assert_eq!(action, PortScannerAction::None);
    }

    #[test]
    fn empty_ready_with_query_renders_search_zero_message() {
        let rows: Vec<PortRowView> = Vec::new();
        let action = run_view_state(
            PortScannerViewState::Ready {
                rows: &rows,
                total: 0,
                listening: 0,
            },
            "nginx",
            false,
        );
        assert_eq!(action, PortScannerAction::None);
    }

    #[test]
    fn loading_state_renders_without_panic() {
        let action = run_view_state(PortScannerViewState::Loading, "", false);
        assert_eq!(action, PortScannerAction::None);
    }

    fn row_with(port: u16, pid: Option<u32>, process: Option<&str>) -> PortRowView {
        PortRowView {
            port,
            addr_display: "127.0.0.1".into(),
            pid,
            process_name: process.map(str::to_string),
            source: SourceTag::External,
            state: PortState::Listen,
            favorited: false,
        }
    }

    #[test]
    fn sort_toggle_same_column_flips_direction() {
        // Mirrors the wrapper's SetSort logic — same key → flip dir.
        let mut fs = FilterState {
            sort_key: SortKey::Port,
            sort_dir: SortDir::Asc,
            ..FilterState::default()
        };
        let key = SortKey::Port;
        if fs.sort_key == key {
            fs.sort_dir = match fs.sort_dir {
                SortDir::Asc => SortDir::Desc,
                SortDir::Desc => SortDir::Asc,
            };
        } else {
            fs.sort_key = key;
            fs.sort_dir = SortDir::Asc;
        }
        assert_eq!(fs.sort_key, SortKey::Port);
        assert_eq!(fs.sort_dir, SortDir::Desc);

        let key = SortKey::Address;
        if fs.sort_key == key {
            fs.sort_dir = match fs.sort_dir {
                SortDir::Asc => SortDir::Desc,
                SortDir::Desc => SortDir::Asc,
            };
        } else {
            fs.sort_key = key;
            fs.sort_dir = SortDir::Asc;
        }
        assert_eq!(fs.sort_key, SortKey::Address);
        assert_eq!(fs.sort_dir, SortDir::Asc);
    }

    #[test]
    fn sort_puts_none_last_for_both_directions() {
        let some = row_with(3000, None, Some("nginx"));
        let none = row_with(3000, None, None);
        assert_eq!(
            compare_rows(SortKey::Process, SortDir::Asc, &some, &none),
            std::cmp::Ordering::Less,
        );
        assert_eq!(
            compare_rows(SortKey::Process, SortDir::Desc, &some, &none),
            std::cmp::Ordering::Less,
        );

        assert_eq!(
            compare_rows(SortKey::Process, SortDir::Asc, &none, &some),
            std::cmp::Ordering::Greater,
        );
        assert_eq!(
            compare_rows(SortKey::Process, SortDir::Desc, &none, &some),
            std::cmp::Ordering::Greater,
        );
    }

    #[test]
    fn sort_port_asc_then_desc() {
        let mut rows = vec![row_with(8080, None, None), row_with(80, None, None)];
        sort_rows(&mut rows, SortKey::Port, SortDir::Asc);
        assert_eq!(rows[0].port, 80);
        assert_eq!(rows[1].port, 8080);
        sort_rows(&mut rows, SortKey::Port, SortDir::Desc);
        assert_eq!(rows[0].port, 8080);
        assert_eq!(rows[1].port, 80);
    }

    #[test]
    fn sort_process_keeps_none_at_tail_with_desc() {
        let mut rows = vec![
            row_with(1, Some(1), None),
            row_with(2, Some(2), Some("alpha")),
            row_with(3, Some(3), Some("zulu")),
        ];
        sort_rows(&mut rows, SortKey::Process, SortDir::Desc);
        assert_eq!(rows[0].process_name.as_deref(), Some("zulu"));
        assert_eq!(rows[1].process_name.as_deref(), Some("alpha"));
        assert_eq!(rows[2].process_name, None);
    }

    #[test]
    fn sort_workspace_treats_external_as_missing() {
        let tasty = tasty_row(3000, "frontend", Some("tab1"));
        let external = dummy_row(3000);
        assert_eq!(
            compare_rows(SortKey::Workspace, SortDir::Asc, &tasty, &external),
            std::cmp::Ordering::Less,
        );
        assert_eq!(
            compare_rows(SortKey::Workspace, SortDir::Desc, &tasty, &external),
            std::cmp::Ordering::Less,
        );
    }

    #[test]
    fn failed_state_renders_without_panic() {
        let action = run_view_state(PortScannerViewState::Failed { message: "boom" }, "", false);
        assert_eq!(action, PortScannerAction::None);
    }

    #[test]
    fn copy_address_formats_ipv4_host_port() {
        let mut row = dummy_row(3000);
        row.addr_display = "127.0.0.1".into();
        assert_eq!(row_copy_address(&row), "127.0.0.1:3000");
    }

    #[test]
    fn copy_address_brackets_ipv6_literal() {
        let mut row = dummy_row(8080);
        row.addr_display = "::".into();
        assert_eq!(row_copy_address(&row), "[::]:8080");
    }

    #[test]
    fn header_tag_reflects_listen_count_not_total() {
        let rows = vec![dummy_row(3000)];
        let theme = test_theme();
        // Ready: tag uses the search-independent LISTEN count, not rows.len().
        let ready = default_props(
            &theme,
            PortScannerViewState::Ready {
                rows: &rows,
                total: 5,
                listening: 3,
            },
            "",
            false,
        );
        assert_eq!(header_tag_text(&ready).as_deref(), Some("3 listening"));
        let loading = default_props(&theme, PortScannerViewState::Loading, "", false);
        assert_eq!(header_tag_text(&loading).as_deref(), Some("scanning…"));
        let failed = default_props(
            &theme,
            PortScannerViewState::Failed { message: "boom" },
            "",
            false,
        );
        assert_eq!(header_tag_text(&failed), None);
    }

    #[test]
    fn column_visibility_default_shows_all() {
        let vis = ColumnVisibility::default();
        for col in ColumnId::ALL {
            assert!(vis.is_visible(col), "{col:?} should be visible by default");
        }
    }

    #[test]
    fn column_visibility_hide_then_show() {
        let mut vis = ColumnVisibility::default();
        vis.set(ColumnId::Workspace, false);
        assert!(!vis.is_visible(ColumnId::Workspace));
        assert!(vis.is_visible(ColumnId::Tab));
        assert!(vis.is_visible(ColumnId::Port));
        vis.set(ColumnId::Workspace, true);
        assert!(vis.is_visible(ColumnId::Workspace));
    }

    #[test]
    fn column_visibility_port_is_mandatory() {
        let mut vis = ColumnVisibility::default();
        vis.set(ColumnId::Port, false);
        assert!(vis.is_visible(ColumnId::Port));
        assert!(FilterState::default().columns.is_visible(ColumnId::Port));
    }

    #[test]
    fn column_widths_make_only_process_flex_and_fix_address_at_its_token() {
        let th = test_theme();
        let visible: Vec<ColumnId> = ColumnId::ALL.to_vec();
        let widths = column_widths(&visible, &th);
        for (id, w) in visible.iter().zip(&widths) {
            match (id, *w) {
                (ColumnId::Process, TableColumnWidth::Flex { min_width }) => {
                    assert_eq!(min_width, th.port_process_col_min_width());
                }
                (ColumnId::Process, _) => panic!("Process should take the spare width"),
                (ColumnId::Address, TableColumnWidth::Exact(v)) => {
                    assert_eq!(
                        v,
                        th.port_addr_col_min_width(),
                        "Address stays at its floor"
                    );
                }
                (_, TableColumnWidth::Exact(v)) => {
                    assert_eq!(v, id.shared().floor(&th), "{id:?} keeps its floor")
                }
                _ => panic!("fixed column {id:?} should have an exact width"),
            }
        }
    }

    #[test]
    fn column_widths_without_flex_columns_let_the_last_column_fill() {
        // Process가 숨겨져도 표가 가용 폭을 채우도록 마지막 열이 남는 폭을 받는다. Address는 늘지 않는다.
        let th = test_theme();
        let visible = vec![ColumnId::Port, ColumnId::Address, ColumnId::State];
        let widths = column_widths(&visible, &th);
        assert!(matches!(widths[0], TableColumnWidth::Exact(_)));
        assert!(
            matches!(widths[1], TableColumnWidth::Exact(v) if v == th.port_addr_col_min_width()),
            "Address stays at its floor"
        );
        match widths[2] {
            TableColumnWidth::Flex { min_width } => {
                assert_eq!(min_width, ColumnId::State.shared().floor(&th))
            }
            _ => panic!("the last column should take the spare width"),
        }
    }

    #[test]
    fn set_column_visible_action_round_trips_filter_state() {
        let mut fs = FilterState::default();
        fs.columns.set(ColumnId::Tab, false);
        assert!(!fs.columns.is_visible(ColumnId::Tab));
        fs.columns.set(ColumnId::Tab, true);
        assert!(fs.columns.is_visible(ColumnId::Tab));
    }

    #[test]
    fn selection_toggle_clears_on_same_port() {
        // Mirrors the wrapper's Select handling — re-selecting the same port
        // clears it; a different port replaces the selection.
        let mut fs = FilterState::default();
        assert_eq!(fs.selected_port, None);

        let toggle = |fs: &mut FilterState, port: u16| {
            fs.selected_port = if fs.selected_port == Some(port) {
                None
            } else {
                Some(port)
            };
        };

        toggle(&mut fs, 3000);
        assert_eq!(fs.selected_port, Some(3000));
        toggle(&mut fs, 3000);
        assert_eq!(fs.selected_port, None);
        toggle(&mut fs, 8080);
        assert_eq!(fs.selected_port, Some(8080));
    }

    fn row_with_state(port: u16, state: PortState) -> PortRowView {
        PortRowView {
            port,
            addr_display: "127.0.0.1".into(),
            pid: Some(1),
            process_name: None,
            source: SourceTag::External,
            state,
            favorited: false,
        }
    }

    #[test]
    fn state_filter_default_is_listen_only() {
        let fs = FilterState::default();
        assert_eq!(fs.visible_states, HashSet::from([PortState::Listen]));
    }

    #[test]
    fn state_filter_predicate_passes_only_shown_states() {
        // The wrapper filters rows with `visible_states.contains(&row.state)`.
        let listen = row_with_state(3000, PortState::Listen);
        let established = row_with_state(3001, PortState::Established);

        let default_set = HashSet::from([PortState::Listen]);
        assert!(default_set.contains(&listen.state));
        assert!(!default_set.contains(&established.state));

        let widened = HashSet::from([PortState::Listen, PortState::Established]);
        assert!(widened.contains(&listen.state));
        assert!(widened.contains(&established.state));
    }

    #[test]
    fn present_states_listen_first_then_alphabetical_deduped() {
        // Mixed + duplicated states across rows. Expected order: LISTEN first,
        // then the rest by label() alphabetical (CLOSE_WAIT < ESTABLISHED).
        let rows = vec![
            row_with_state(1, PortState::Established),
            row_with_state(2, PortState::CloseWait),
            row_with_state(3, PortState::Listen),
            row_with_state(4, PortState::Established), // dup
            row_with_state(5, PortState::Listen),      // dup
        ];
        let present = present_states(&rows);
        assert_eq!(
            present,
            vec![
                PortState::Listen,
                PortState::CloseWait,
                PortState::Established,
            ],
        );
    }

    #[test]
    fn present_states_empty_for_no_rows() {
        assert!(present_states(&[]).is_empty());
    }

    #[test]
    fn set_visible_states_action_round_trips_filter_state() {
        let mut fs = FilterState::default();
        assert_eq!(fs.visible_states, HashSet::from([PortState::Listen]));
        let set = HashSet::from([PortState::Listen, PortState::Established]);
        fs.visible_states = set.clone();
        assert_eq!(fs.visible_states, set);
    }

    #[test]
    fn format_host_port_brackets_ipv6_and_leaves_ipv4_bare() {
        assert_eq!(format_host_port("127.0.0.1", 3000), "127.0.0.1:3000");
        assert_eq!(format_host_port("::", 8080), "[::]:8080");
    }

    fn favorite(addr: &str, port: u16) -> crate::core::port_favorites::PortFavorite {
        crate::core::port_favorites::PortFavorite {
            label: format!("{addr}:{port}"),
            addr: Some(addr.parse().unwrap()),
            port,
        }
    }

    fn number_favorites(port: u16) -> PortFavorites {
        let mut favs = PortFavorites::default();
        favs.add_port(port);
        favs
    }

    /// 조회에 성공한 판정의 일치 소켓. 조회 중·실패면 시험이 실패한다.
    fn observed(row: &FavoriteRowView) -> Option<&FavoriteMatch> {
        match &row.probe {
            FavoriteProbe::Observed(matched) => matched.as_ref(),
            other => panic!("not observed: {other:?}"),
        }
    }

    #[test]
    fn build_favorite_rows_keeps_pending_and_failed_apart_from_no_match() {
        let mut favs = number_favorites(3000);
        favs.items.push(favorite("127.0.0.1", 3000));
        let probes = |scan| {
            build_favorite_rows(&favs.items, scan)
                .into_iter()
                .map(|r| r.probe)
        };
        assert_eq!(probes(FavoriteScan::Pending).len(), 2);
        assert!(probes(FavoriteScan::Pending).all(|p| matches!(p, FavoriteProbe::Pending)));
        assert!(probes(FavoriteScan::Failed).all(|p| matches!(p, FavoriteProbe::Failed)));
        assert!(
            probes(FavoriteScan::Ready(&[])).all(|p| matches!(p, FavoriteProbe::Observed(None)))
        );
    }

    /// 번호만 지정한 항목은 IPv4·IPv6 어느 주소에서든 그 번호가 LISTEN이면 열림이다.
    #[test]
    fn build_favorite_rows_opens_a_number_on_any_local_address() {
        let favs = number_favorites(3000);
        for addr in ["127.0.0.1", "0.0.0.0", "::1", "::"] {
            let system_rows = [PortRowView {
                addr_display: addr.into(),
                ..row_with_state(3000, PortState::Listen)
            }];
            let rows = build_favorite_rows(&favs.items, FavoriteScan::Ready(&system_rows));
            assert_eq!(rows[0].addr_display, None);
            assert!(observed(&rows[0]).is_some(), "{addr}");
        }
    }

    #[test]
    fn build_favorite_rows_judges_a_number_by_listen_sockets_only() {
        let favs = number_favorites(3000);
        let established = row_with_state(3000, PortState::Established);
        let listen = row_with_state(3000, PortState::Listen);
        let other_port = row_with_state(3001, PortState::Listen);

        let mixed = [established.clone(), listen];
        let rows = build_favorite_rows(&favs.items, FavoriteScan::Ready(&mixed));
        assert!(observed(&rows[0]).expect("open").state.is_listen());

        let closed = [established, other_port];
        let rows = build_favorite_rows(&favs.items, FavoriteScan::Ready(&closed));
        assert!(observed(&rows[0]).is_none());
    }

    #[test]
    fn build_favorite_rows_ignores_other_addresses_for_an_address_entry() {
        let favs = [favorite("127.0.0.1", 3000)];
        let system_rows = [PortRowView {
            addr_display: "0.0.0.0".into(),
            ..row_with_state(3000, PortState::Listen)
        }];
        let rows = build_favorite_rows(&favs, FavoriteScan::Ready(&system_rows));
        assert!(observed(&rows[0]).is_none());
    }

    #[test]
    fn build_favorite_rows_matches_by_addr_and_port() {
        // tasty_row() fixes addr_display to "0.0.0.0" — match on that address.
        let mut favs = PortFavorites::default();
        favs.items.push(favorite("0.0.0.0", 3000));
        favs.items.push(favorite("0.0.0.0", 9999)); // no matching scan row
        let system_rows = vec![tasty_row(3000, "frontend", Some("dev"))];
        let rows = build_favorite_rows(&favs.items, FavoriteScan::Ready(&system_rows));
        assert_eq!(rows.len(), 2);
        let matched = observed(&rows[0]).expect("3000 should match");
        assert_eq!(matched.process_name.as_deref(), Some("node"));
        assert_eq!(matched.workspace_name.as_deref(), Some("frontend"));
        assert!(matched.state.is_listen());
        assert!(observed(&rows[1]).is_none(), "9999 has no scan row → NONE");
    }

    #[test]
    fn build_favorite_rows_prefers_listen_when_multiple_matches() {
        let mut favs = PortFavorites::default();
        favs.items.push(favorite("127.0.0.1", 3000));
        let system_rows = vec![
            row_with_state(3000, PortState::Established),
            row_with_state(3000, PortState::Listen),
        ];
        let rows = build_favorite_rows(&favs.items, FavoriteScan::Ready(&system_rows));
        assert!(observed(&rows[0]).unwrap().state.is_listen());
    }

    #[test]
    fn view_renders_with_favorites_without_panic() {
        let theme = test_theme();
        let rows: Vec<PortRowView> = Vec::new();
        let view_state = PortScannerViewState::Ready {
            rows: &rows,
            total: 0,
            listening: 0,
        };
        let mut props = default_props(&theme, view_state, "", false);
        let favorites = vec![
            FavoriteRowView {
                addr_display: Some("127.0.0.1".into()),
                port: 3000,
                probe: FavoriteProbe::Observed(Some(FavoriteMatch {
                    process_name: Some("node".into()),
                    pid: Some(42),
                    workspace_name: None,
                    state: PortState::Listen,
                })),
            },
            FavoriteRowView {
                addr_display: Some("0.0.0.0".into()),
                port: 9999,
                probe: FavoriteProbe::Observed(None),
            },
            FavoriteRowView {
                addr_display: None,
                port: 47811,
                probe: FavoriteProbe::Pending,
            },
            FavoriteRowView {
                addr_display: None,
                port: 47812,
                probe: FavoriteProbe::Failed,
            },
        ];
        props.favorites = &favorites;
        let ctx = tasty_egui_theme::new_context();
        let mut out = PortScannerAction::None;
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    out = draw_port_scanner_view(ui, &props);
                })
            });
        })
        .textures_delta
        .clear();
        assert_eq!(out, PortScannerAction::None);
    }

    /// 번호만 지정한 행은 번호만 보이고, 별을 누르면 주소 지정 항목이 아니라 그 번호 항목의 삭제를 요청한다.
    #[test]
    fn the_star_of_a_number_favorite_removes_that_number() {
        let theme = test_theme();
        let row = |addr: Option<&str>| FavoriteRowView {
            addr_display: addr.map(Into::into),
            port: 47811,
            probe: FavoriteProbe::Observed(None),
        };
        for (favorite, key, expected) in [
            (
                row(None),
                "47811",
                PortScannerAction::RemoveNumberFavorite(47811),
            ),
            (
                row(Some("127.0.0.1")),
                "127.0.0.1:47811",
                PortScannerAction::ToggleFavorite("127.0.0.1".into(), 47811),
            ),
        ] {
            let favorites = [favorite];
            let mut props = default_props(
                &theme,
                PortScannerViewState::Ready {
                    rows: &[],
                    total: 0,
                    listening: 0,
                },
                "",
                false,
            );
            props.favorites = &favorites;
            let ctx = tasty_egui_theme::new_context();
            let frame = |events: Vec<egui::Event>| {
                let mut action = PortScannerAction::None;
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(720.0, 480.0),
                    )),
                    events,
                    ..Default::default()
                };
                let mut full = ctx.run_pass(raw, |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| action = draw_port_scanner_view(ui, &props));
                    })
                });
                full.textures_delta.clear();
                let mut shapes = Vec::new();
                for clipped in full.shapes {
                    flatten_shape(clipped.shape, &mut shapes);
                }
                (action, shapes)
            };
            frame(Vec::new());
            let (_, shapes) = frame(Vec::new());
            let text = text_shape(&shapes, key);
            let at = egui::pos2(
                theme.port_star_col_width().value() * 0.5,
                text.pos.y + text.galley.size().y * 0.5,
            );
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(at)]);
            frame(vec![button(true)]);
            assert_eq!(frame(vec![button(false)]).0, expected, "{key}");
        }
    }

    // ---- 팝업 층 Esc 장면(T-4a3-4·10·13·27). 창의 Esc 판정을 거친 Esc 로 팝업 층을 그린다. ----

    use crate::adapters::ui::popup::key_input::window_input_test_support::{
        layer_click as click_at, layer_escape as escape_frame, layer_frame, painted_at,
    };

    /// 결과가 있는 스캐너를 키 주인으로 연다(스캔을 새로 시작하지 않는다).
    fn ready_scanner(state: &mut MainViewState) -> crate::adapters::ui::popup::PopupInstanceId {
        crate::i18n::init("en");
        for def in crate::adapters::ui::popup::defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        state.port_scan = PortScanState::Ready {
            rows: vec![
                row_with_state(3000, PortState::Listen),
                row_with_state(3001, PortState::Established),
            ],
            scope: ScanScope::Tasty,
        };
        state
            .popups
            .open_request(
                &crate::intent::OpenRequest::new(
                    PORT_SCANNER_POPUP_ID,
                    crate::adapters::ui::popup::PopupScope::Window,
                )
                .centered()
                .focused(),
                true,
            )
            .expect("scanner opens")
    }

    fn open_state_filter(ctx: &egui::Context, state: &mut MainViewState, engine: &EngineRead<'_>) {
        layer_frame(ctx, state, engine, Vec::new());
        let texts = layer_frame(ctx, state, engine, Vec::new());
        let button = painted_at(&texts, t("port_scanner.state_filter"))
            .or_else(|| {
                texts
                    .iter()
                    .find(|(s, _)| s.starts_with(t("port_scanner.state_filter")))
                    .map(|(_, r)| *r)
            })
            .expect("상태 필터 버튼");
        let texts = click_at(ctx, state, engine, button.center());
        assert!(
            egui::Popup::is_id_open(ctx, egui::Id::unique(STATE_FILTER_POPUP_ID)),
            "상태 필터가 열렸다"
        );
        assert!(painted_at(&texts, t("port_scanner.state_filter_title")).is_some());
    }

    fn scanner_open(
        state: &MainViewState,
        iid: crate::adapters::ui::popup::PopupInstanceId,
    ) -> bool {
        state.popups.instance(iid).is_some_and(|p| p.open)
    }

    /// T-4a3-4: Given 상태 필터가 열린 키 주인 스캐너, When Esc 가 오면, Then 필터만 닫히고 스캐너는 열린 채이며 닫기 훅이
    /// 스캔 상태를 버리지 않는다.
    #[test]
    fn escape_closes_only_the_open_state_filter() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let iid = ready_scanner(&mut state);
        let ctx = tasty_egui_theme::new_context();
        open_state_filter(&ctx, &mut state, &read);
        escape_frame(&ctx, &mut state, &read);
        assert!(!egui::Popup::is_id_open(
            &ctx,
            egui::Id::unique(STATE_FILTER_POPUP_ID)
        ));
        assert!(scanner_open(&state, iid), "스캐너는 열린 채다");
        assert!(
            matches!(state.port_scan, PortScanState::Ready { .. }),
            "스캔 상태가 남는다"
        );
    }

    /// 창을 없애면 egui 컨텍스트가 함께 사라진다. 새 컨텍스트로 다시 그려도 검색어와 적용한 필터가 남고, 열려 있던
    /// 상태 필터가 고르던 선택과 함께 다시 열린다. 사용자가 닫은 뒤에는 다시 열지 않는다.
    #[test]
    fn a_new_egui_context_keeps_the_query_and_the_open_state_filter() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        ready_scanner(&mut state);
        state.port_filter.query = "30".into();
        let ctx = tasty_egui_theme::new_context();
        open_state_filter(&ctx, &mut state, &read);
        let chosen = HashSet::from([PortState::Established]);
        write_state_draft(&ctx, chosen.clone());
        layer_frame(&ctx, &mut state, &read, Vec::new());

        let again = tasty_egui_theme::new_context();
        let open = |ctx: &egui::Context| {
            egui::Popup::is_id_open(ctx, egui::Id::unique(STATE_FILTER_POPUP_ID))
        };
        layer_frame(&again, &mut state, &read, Vec::new());
        layer_frame(&again, &mut state, &read, Vec::new());
        assert!(open(&again), "고르던 필터가 다시 열린다");
        assert_eq!(read_state_draft(&again), chosen);
        assert_eq!(state.port_filter.query, "30");
        assert_eq!(
            state.port_filter.visible_states,
            FilterState::default().visible_states,
            "적용하지 않은 선택은 적용하지 않는다"
        );
        escape_frame(&again, &mut state, &read);
        layer_frame(&again, &mut state, &read, Vec::new());
        assert!(!open(&again), "닫은 필터는 닫힌 채다");
    }

    /// T-4a3-10: Given 상태 필터가 열린 키 주인 스캐너, When Esc 가 두 패스에 하나씩 오면, Then 첫 Esc 뒤 필터만 닫히고
    /// 스캐너가 계속 키를 받으며, 둘째 Esc 에 스캐너가 닫힌다.
    #[test]
    fn the_scanner_keeps_the_keys_after_escape_closes_its_filter() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let iid = ready_scanner(&mut state);
        let ctx = tasty_egui_theme::new_context();
        open_state_filter(&ctx, &mut state, &read);
        escape_frame(&ctx, &mut state, &read);
        assert!(!egui::Popup::is_id_open(
            &ctx,
            egui::Id::unique(STATE_FILTER_POPUP_ID)
        ));
        assert!(scanner_open(&state, iid));
        assert_eq!(
            state.focus_node(&read),
            crate::state::focusing::focus_node::FocusNode::Popup(
                crate::adapters::ui::popup::key_input::focus::PopupNode::Host(iid)
            ),
            "스캐너가 키를 받는다"
        );
        escape_frame(&ctx, &mut state, &read);
        assert!(!scanner_open(&state, iid), "둘째 Esc 에 닫힌다");
    }

    /// T-4a3-13: Given 열 선택기가 열린 키 주인 스캐너, When Esc 가 오면, Then 열 선택기만 닫히고 스캐너는 열린 채다.
    /// 열 선택기 버튼은 글자가 없어 검색칸 오른쪽을 차례로 눌러 찾는다(제목 글자가 칠해지면 열린 것이다).
    #[test]
    fn escape_closes_only_the_open_column_chooser() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let iid = ready_scanner(&mut state);
        let ctx = tasty_egui_theme::new_context();
        layer_frame(&ctx, &mut state, &read, Vec::new());
        let texts = layer_frame(&ctx, &mut state, &read, Vec::new());
        let search = painted_at(&texts, t("port_scanner.search_placeholder")).expect("검색칸");
        let title = t("port_scanner.columns_menu_title");
        let mut opened = false;
        let mut x = search.right();
        while x < search.right() + 400.0 && !opened {
            let texts = click_at(&ctx, &mut state, &read, egui::pos2(x, search.center().y));
            opened = painted_at(&texts, title).is_some();
            x += 4.0;
        }
        assert!(opened, "열 선택기가 열렸다");
        assert!(scanner_open(&state, iid));
        escape_frame(&ctx, &mut state, &read);
        let texts = layer_frame(&ctx, &mut state, &read, Vec::new());
        assert!(painted_at(&texts, title).is_none(), "열 선택기가 닫힌다");
        assert!(!egui::Popup::is_any_open(&ctx), "egui 팝업이 남지 않는다");
        assert!(scanner_open(&state, iid), "스캐너는 열린 채다");
    }

    /// T-4a3-27: Given 스캔 상태가 Idle 이고 대기 요청이 없으며 즐겨찾기가 있을 때, When 스캐너의 첫 패스에 Esc 가 오면,
    /// Then 본문이 그 패스에 두 스캔을 시작하고(본문 뒤·훅 전 `Loading { request: Some(_) }`) 사유 Escape 닫기 훅이 두
    /// 상태를 Idle 로 되돌린다.
    #[test]
    fn escape_on_the_scanner_leaves_both_scans_idle() {
        use crate::adapters::ui::popup::PopupCloseReason;
        let (mut state, mut session) = crate::state::tests::test_state();
        session
            .runtime
            .port_favorites
            .change(|f| f.items.push(favorite("127.0.0.1", 3000)));
        let engine = session.borrow_mut();
        let read = engine.read();
        let iid = ready_scanner(&mut state);
        state.port_scan = PortScanState::Idle;
        assert!(matches!(state.port_favorites_scan, PortScanState::Idle));
        assert!(!read.port_favorites.is_empty(), "즐겨찾기가 있다");
        let ctx = tasty_egui_theme::new_context();
        let mut events = vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        assert!(
            crate::adapters::ui::popup::key_input::window_input_test_support::window_escape_step(
                &mut state,
                &read,
                &mut events,
                false
            )
        );
        state
            .popups
            .begin_key_pass(ctx.input(|i| i.key_down(egui::Key::Escape)));
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        ctx.run_pass(raw, |ctx| {
            state.popups.prepare_frame_for_draw(ctx, None);
            state.normalize_focus(&read);
            state.decide_frame_key_owner(None);
            let mut popups =
                std::mem::replace(&mut state.popups, crate::adapters::ui::PopupManager::new());
            let mut result = popups.draw_routed(
                ctx,
                // 정의 본문은 팝업 층에서만 꺼낸다(본문 호출 가드). 이 시험은 스캐너 본문을 이름으로 부른다.
                &mut |cx, ui| {
                    if cx.instance == iid {
                        super::draw_for_test(ui, &mut state, &read, cx.instance)
                    } else {
                        PopupAction::None
                    }
                },
                None,
                &crate::adapters::ui::input::edit_key::EditBindings::default(),
                &[],
                None,
            );
            state.popups = popups;
            actions = std::mem::take(&mut result.actions);
        })
        .textures_delta
        .clear();
        let closing: Vec<PopupCloseReason> = actions
            .iter()
            .filter(|(i, _)| *i == iid)
            .filter_map(|(_, a)| match a {
                PopupAction::CloseBy(r) => Some(*r),
                _ => None,
            })
            .collect();
        assert_eq!(
            closing,
            vec![PopupCloseReason::Escape],
            "그 패스에 사유 Escape 로 닫는다"
        );
        for scan in [&state.port_scan, &state.port_favorites_scan] {
            assert!(
                matches!(
                    scan,
                    PortScanState::Loading {
                        request: Some(_),
                        ..
                    }
                ),
                "본문 뒤·훅 전: 그 패스에 시작한 스캔"
            );
        }
        state.popups.close_instance(iid, PopupCloseReason::Escape);
        for closed in state.popups.take_closed_queue() {
            super::super::super::kinds::port_scanner_close::on_close_port_scanner_popup(
                &ctx, &mut state, &read, &closed,
            );
        }
        assert!(
            matches!(state.port_scan, PortScanState::Idle),
            "닫기 훅 뒤 Idle"
        );
        assert!(
            matches!(state.port_favorites_scan, PortScanState::Idle),
            "즐겨찾기 스캔도 Idle"
        );
    }

    /// 창 크기 화면에 popup 본문을 두 번 그리고(첫 프레임은 글자 배치가 비어 있을 수 있다) 마지막 프레임의
    /// 도형을 평탄화해 돌려준다. 바깥 여백이 없는 패널에 그려 화면 아래 변이 본문 아래 변이다.
    fn painted_chrome(theme: &Theme) -> (egui::Rect, Vec<egui::epaint::Shape>) {
        let ctx = tasty_egui_theme::new_context();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
        let rows = [dummy_row(8080)];
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut full = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let view_state = PortScannerViewState::Ready {
                                    rows: &rows,
                                    total: rows.len(),
                                    listening: rows.len(),
                                };
                                let props = default_props(theme, view_state, "", false);
                                draw_port_scanner_view(ui, &props);
                            })
                    });
                },
            );
            full.textures_delta.clear();
            shapes.clear();
            for clipped in full.shapes {
                flatten_shape(clipped.shape, &mut shapes);
            }
        }
        (screen, shapes)
    }

    fn flatten_shape(shape: egui::epaint::Shape, out: &mut Vec<egui::epaint::Shape>) {
        match shape {
            egui::epaint::Shape::Vec(v) => {
                for s in v {
                    flatten_shape(s, out);
                }
            }
            other => out.push(other),
        }
    }

    /// `text` 를 그린 글자 도형. 없으면 실패한다.
    fn text_shape<'a>(
        shapes: &'a [egui::epaint::Shape],
        text: &str,
    ) -> &'a egui::epaint::TextShape {
        shapes
            .iter()
            .find_map(|s| match s {
                egui::epaint::Shape::Text(t) if t.galley.text() == text => Some(t),
                _ => None,
            })
            .unwrap_or_else(|| panic!("`{text}` 글자 도형이 없다"))
    }

    /// 푸터 Close 버튼은 푸터 위 구분선과 화면 아래 변에서 각각 `spacing_sm` 만큼 떨어져 있다.
    #[test]
    fn the_footer_pads_its_row_by_space_sm() {
        let theme = test_theme();
        let (screen, shapes) = painted_chrome(&theme);
        let label = text_shape(&shapes, "Close");
        let at = label.pos + label.galley.rect.center().to_vec2();
        let button = shapes
            .iter()
            .filter_map(|s| match s {
                egui::epaint::Shape::Rect(r) if r.rect.contains(at) => Some(r.rect),
                _ => None,
            })
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .expect("Close 버튼 사각형이 없다");
        let pad = theme.spacing_sm.value();
        assert!(
            (screen.bottom() - button.bottom() - pad).abs() < 0.5,
            "Close {button:?} 아래와 화면 아래 {} 사이가 spacing_sm {pad} 가 아니다",
            screen.bottom()
        );
        let separator = shapes
            .iter()
            .filter_map(|s| match s {
                egui::epaint::Shape::LineSegment { points, .. }
                    if (points[0].y - points[1].y).abs() < 0.01 && points[0].y <= button.top() =>
                {
                    Some(points[0].y)
                }
                _ => None,
            })
            .max_by(f32::total_cmp)
            .expect("푸터 위 구분선이 없다");
        assert!(
            (button.top() - separator - pad).abs() < 0.5,
            "푸터 구분선 {separator} 과 Close {button:?} 위 사이가 spacing_sm {pad} 가 아니다"
        );
    }

    /// 헤더 제목은 font_size_max 로 그린다.
    #[test]
    fn the_heading_is_drawn_at_font_size_max() {
        let theme = test_theme();
        let (_, shapes) = painted_chrome(&theme);
        let title = text_shape(&shapes, "Listening ports");
        let size = title.galley.job.sections[0].format.font_id.size;
        assert_eq!(
            size,
            theme.font_size_max.value(),
            "제목 글자 크기 {size} 가 font_size_max 가 아니다"
        );
    }

    /// 빈 즐겨찾기 안내 줄 앞 별 글리프의 사각형과 tint. 글리프는 SVG 그림이라 로더를 깔고 그린다.
    fn empty_favorites_star(theme: &Theme) -> (egui::Rect, egui::Color32) {
        let ctx = tasty_egui_theme::new_context();
        egui_extras::install_image_loaders(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut full = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let view_state = PortScannerViewState::Ready {
                                    rows: &[],
                                    total: 0,
                                    listening: 0,
                                };
                                let props = default_props(theme, view_state, "", false);
                                draw_port_scanner_view(ui, &props);
                            })
                    });
                },
            );
            full.textures_delta.clear();
            shapes.clear();
            for clipped in full.shapes {
                flatten_shape(clipped.shape, &mut shapes);
            }
        }
        let label = text_shape(
            &shapes,
            "No favorites yet — click a star in the list below to pin a port.",
        );
        let line = label.visual_bounding_rect();
        let sz = theme.icon_glyph_size_sm.value();
        shapes
            .iter()
            .filter_map(|s| match s {
                egui::epaint::Shape::Mesh(m) => {
                    Some((m.calc_bounds(), m.vertices.first().map(|v| v.color)?))
                }
                egui::epaint::Shape::Rect(r) if r.brush.is_some() => Some((r.rect, r.fill)),
                _ => None,
            })
            .find(|(r, _)| {
                (r.width() - sz).abs() < 0.5
                    && r.right() <= line.left()
                    && r.center().y > line.top()
                    && r.center().y < line.bottom()
            })
            .expect("빈 즐겨찾기 안내 앞 별 글리프가 없다")
    }

    /// 빈 즐겨찾기 별은 투명도 배수 없이 glyph_dim 으로 칠한다(탐색기 빈 별과 같은 역할).
    #[test]
    fn the_empty_favorites_star_is_glyph_dim_without_an_opacity_factor() {
        let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
        let (partial, is_light) = file.to_partial();
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.apply_partial(&partial);
        let latte = Theme::with_colors(colors, is_light.unwrap_or(true));
        for (name, theme) in [("mocha", test_theme()), ("latte", latte)] {
            let (rect, tint) = empty_favorites_star(&theme);
            assert_eq!(
                tint,
                theme.glyph_dim().to_egui(),
                "{name}: 빈 즐겨찾기 별 {rect:?} 의 tint 가 glyph_dim 이 아니다"
            );
        }
    }

    // ---- 좁은 폭 머리(오른쪽 묶음 먼저, 왼쪽 묶음 clip). 문구는 i18n 으로 읽는다. ----

    /// 머리와 선택기가 쓰는 문구를 i18n 값으로 바꾼 props.
    fn i18n_props<'a>(
        theme: &'a Theme,
        view_state: PortScannerViewState<'a>,
    ) -> PortScannerProps<'a> {
        crate::i18n::init("en");
        PortScannerProps {
            label_heading: t("port_scanner.heading"),
            label_search_placeholder: t("port_scanner.search_placeholder"),
            label_header_tag_scanning: t("port_scanner.header_tag_scanning"),
            label_header_tag_count: t("port_scanner.header_tag_count"),
            label_close: t("port_scanner.close"),
            label_refresh: t("port_scanner.refresh"),
            label_columns_button: t("port_scanner.columns_button"),
            label_columns_menu_title: t("port_scanner.columns_menu_title"),
            label_column_port: t("port_scanner.column_port"),
            label_column_proto: t("port_scanner.column_proto"),
            label_column_address: t("port_scanner.column_address"),
            label_column_process: t("port_scanner.column_process"),
            label_column_workspace: t("port_scanner.column_workspace"),
            label_column_tab: t("port_scanner.column_tab"),
            label_column_state: t("port_scanner.column_state"),
            label_pid_tooltip: t("port_scanner.pid_tooltip"),
            label_favorite_add: t("port_scanner.favorite_add_tooltip"),
            label_favorite_remove: t("port_scanner.favorite_remove_tooltip"),
            ..default_props(theme, view_state, "", false)
        }
    }

    /// 너비 `width` 화면에 본문을 세 번 그린 마지막 프레임의 도형(잘림 사각형과 함께). 아이콘은 SVG 그림이라
    /// 로더를 깐다.
    fn painted_header_at(theme: &Theme, width: f32) -> Vec<(egui::Rect, egui::epaint::Shape)> {
        let ctx = tasty_egui_theme::new_context();
        egui_extras::install_image_loaders(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 480.0));
        let rows = [dummy_row(8080)];
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut full = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let view_state = PortScannerViewState::Ready {
                                    rows: &rows,
                                    total: rows.len(),
                                    listening: rows.len(),
                                };
                                draw_port_scanner_view(ui, &i18n_props(theme, view_state));
                            })
                    });
                },
            );
            full.textures_delta.clear();
            shapes.clear();
            for clipped in full.shapes {
                let mut flat = Vec::new();
                flatten_shape(clipped.shape, &mut flat);
                shapes.extend(flat.into_iter().map(|s| (clipped.clip_rect, s)));
            }
        }
        shapes
    }

    /// 머리 요소의 그린 영역. 왼쪽 묶음은 잘림 사각형과 겹친 보이는 부분이다. `right` 는 오른쪽 묶음(필터·버튼)의
    /// 이름·그린 영역·잘림 사각형과 겹친 보이는 영역이다.
    struct HeaderRects {
        filter: egui::Rect,
        buttons: Vec<egui::Rect>,
        right: Vec<(&'static str, egui::Rect, egui::Rect)>,
        left: Vec<(&'static str, egui::Rect)>,
        heading_drawn: egui::Rect,
        heading_visible: egui::Rect,
        count_visible: egui::Rect,
        icon_drawn: egui::Rect,
        pill_drawn: egui::Rect,
        pill_visible: egui::Rect,
    }

    fn header_rects(theme: &Theme, width: f32) -> HeaderRects {
        let shapes = painted_header_at(theme, width);
        let text = |wanted: &str| {
            shapes
                .iter()
                .find_map(|(clip, s)| match s {
                    egui::epaint::Shape::Text(t) if t.galley.text() == wanted => {
                        Some((*clip, t.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{width}: `{wanted}` 글자 도형이 없다"))
        };
        let (_, placeholder) = text(t("port_scanner.search_placeholder"));
        let (filter_clip, filter) = shapes
            .iter()
            .filter_map(|(clip, s)| match s {
                egui::epaint::Shape::Rect(r)
                    if r.stroke.width > 0.0 && r.rect.contains_rect(placeholder) =>
                {
                    Some((*clip, r.rect))
                }
                _ => None,
            })
            .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
            .unwrap_or_else(|| panic!("{width}: 필터 칸 테두리가 없다"));
        let glyph = theme.icon_glyph_size_md.value();
        let in_row = |r: &egui::Rect| r.center().y > filter.top() && r.center().y < filter.bottom();
        let mut icons: Vec<(egui::Rect, egui::Rect)> = shapes
            .iter()
            .filter_map(|(clip, s)| match s {
                egui::epaint::Shape::Mesh(m) => Some((*clip, m.calc_bounds())),
                egui::epaint::Shape::Rect(r) if r.brush.is_some() => Some((*clip, r.rect)),
                _ => None,
            })
            .filter(|(_, r)| (r.width() - glyph).abs() < 0.5 && in_row(r))
            .collect();
        icons.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
        let button_icons: Vec<(egui::Rect, egui::Rect)> = icons
            .iter()
            .filter(|(_, r)| r.left() >= filter.right())
            .copied()
            .collect();
        let buttons: Vec<egui::Rect> = button_icons.iter().map(|(_, r)| *r).collect();
        let mut right = vec![("filter", filter, filter.intersect(filter_clip))];
        right.extend(
            ["Columns", "Refresh", "Close"]
                .into_iter()
                .zip(&button_icons)
                .map(|(name, (clip, r))| (name, *r, r.intersect(*clip))),
        );
        let (port_clip, port_icon) = *icons
            .first()
            .filter(|(_, r)| r.left() < filter.left())
            .unwrap_or_else(|| panic!("{width}: 포트 아이콘이 없다"));
        let (heading_clip, heading_drawn) = text(t("port_scanner.heading"));
        let count = t("port_scanner.header_tag_count").replace("{n}", "1");
        // 잘림 사각형 밖으로 완전히 나간 도형은 egui 가 버린다. 그때 그 요소의 보이는 영역은 없다.
        let count_visible = shapes
            .iter()
            .find_map(|(clip, s)| match s {
                egui::epaint::Shape::Text(t) if t.galley.text() == count => {
                    Some(t.visual_bounding_rect().intersect(*clip))
                }
                _ => None,
            })
            .unwrap_or(egui::Rect::NOTHING);
        let (pill_drawn, pill_visible) = shapes
            .iter()
            .find_map(|(clip, s)| match s {
                // Tag 배경은 같은 줄의 accent 채움이다. 필터와의 위치로 거르지 않아 필터 위에 그려져도 찾는다.
                egui::epaint::Shape::Rect(r)
                    if r.fill == theme.accent_primary().to_egui() && in_row(&r.rect) =>
                {
                    Some((r.rect, r.rect.intersect(*clip)))
                }
                _ => None,
            })
            .unwrap_or((egui::Rect::NOTHING, egui::Rect::NOTHING));
        let heading_visible = heading_drawn.intersect(heading_clip);
        let left = vec![
            ("port icon", port_icon.intersect(port_clip)),
            ("heading", heading_visible),
            ("count", count_visible),
            ("count pill", pill_visible),
        ];
        HeaderRects {
            filter,
            buttons,
            right,
            left,
            heading_drawn,
            heading_visible,
            count_visible,
            icon_drawn: port_icon,
            pill_drawn,
            pill_visible,
        }
    }

    fn overlaps(a: egui::Rect, b: egui::Rect) -> bool {
        let i = a.intersect(b);
        i.width() > 0.0 && i.height() > 0.0
    }

    /// 좁은 폭(390·480)에서 왼쪽 묶음이 아이콘·제목·Tag 순서로 놓이고 앞이 아닌 끝에서 잘리는지 본다. 480 에서는
    /// Tag 앞부분이 보이고 끝이 잘린다.
    fn left_group_runs_in_order_and_is_cut_at_its_end(width: f32, h: &HeaderRects) {
        if width < 600.0 {
            // 왼쪽 묶음은 왼쪽 끝부터 아이콘·제목·Tag 순서로 놓이고 끝(오른쪽)에서 잘린다. 앞은 잘리지 않는다.
            assert!(
                (h.heading_visible.left() - h.heading_drawn.left()).abs() < 0.5,
                "{width}: 제목 앞이 잘렸다(보이는 왼쪽 {} · 그린 왼쪽 {})",
                h.heading_visible.left(),
                h.heading_drawn.left()
            );
            assert!(
                h.icon_drawn.left() < h.heading_drawn.left(),
                "{width}: 아이콘 {:?} 이 제목 {:?} 왼쪽에 없다",
                h.icon_drawn,
                h.heading_drawn
            );
            if h.pill_drawn.is_positive() {
                assert!(
                    h.heading_drawn.left() < h.pill_drawn.left(),
                    "{width}: 개수 Tag {:?} 가 제목 {:?} 오른쪽에 없다",
                    h.pill_drawn,
                    h.heading_drawn
                );
            }
        }
        if (width - 480.0).abs() < 0.5 {
            assert!(
                h.pill_visible.width() > 0.0,
                "480: 개수 Tag 가 통째로 보이지 않는다(잘림이 너무 일찍 시작한다)"
            );
            assert!(
                h.pill_visible.right() < h.pill_drawn.right() - 0.5,
                "480: 개수 Tag 끝이 잘리지 않았다(보이는 {:?} · 그린 {:?})",
                h.pill_visible,
                h.pill_drawn
            );
        }
    }

    /// 좁은 폭(390·480)에서 왼쪽 묶음 요소(아이콘·제목·Tag 배경)의 보이는 영역이 서로 겹치지 않고, 오른쪽 묶음
    /// (필터·버튼)은 보이는 영역이 그린 영역과 같다(잘리지 않는다).
    fn left_parts_stay_apart_and_the_right_cluster_is_whole(width: f32, h: &HeaderRects) {
        let parts = [
            ("port icon", h.left[0].1),
            ("heading", h.heading_visible),
            ("count pill", h.pill_visible),
        ];
        for (i, (a_name, a)) in parts.iter().enumerate() {
            for (b_name, b) in &parts[i + 1..] {
                assert!(
                    !overlaps(*a, *b),
                    "{width}: 왼쪽 묶음 {a_name} {a:?} 와 {b_name} {b:?} 의 보이는 영역이 겹친다"
                );
            }
        }
        for (name, drawn, visible) in &h.right {
            let same = (visible.min - drawn.min).length() < 0.5
                && (visible.max - drawn.max).length() < 0.5;
            assert!(
                same,
                "{width}: 오른쪽 묶음 {name} 이 잘렸다(보이는 {visible:?} · 그린 {drawn:?})"
            );
        }
    }

    /// 폭 390·480 에서 머리 요소의 그린 영역이 서로 겹치지 않는다. 오른쪽 묶음(필터 200·Columns·Refresh·Close)은
    /// 크기를 지키고, 왼쪽 묶음(아이콘·제목·개수)은 아이콘·제목·Tag 순서로 놓여 남은 폭에서 끝이 잘린다(제목 앞은
    /// 남고, 480 에서는 Tag 앞부분이 보이고 끝이 잘린다). 좁은 폭에서 왼쪽 요소끼리 보이는 영역이 겹치지 않고 오른쪽
    /// 묶음은 잘리지 않는다. 넓은 폭에서는 잘리지 않는다.
    #[test]
    fn the_narrow_header_keeps_the_right_cluster_and_clips_the_left_group() {
        let theme = test_theme();
        for width in [390.0, 480.0, 660.0] {
            let h = header_rects(&theme, width);
            assert_eq!(
                h.buttons.len(),
                3,
                "{width}: 필터 오른쪽 아이콘 버튼이 셋이 아니다"
            );
            assert!(
                (h.filter.width() - 200.0).abs() < 0.5,
                "{width}: 필터 폭 {} 이 200 이 아니다",
                h.filter.width()
            );
            let mut right = vec![h.filter];
            right.extend(h.buttons.iter().copied());
            for (i, a) in right.iter().enumerate() {
                for b in &right[i + 1..] {
                    assert!(
                        !overlaps(*a, *b),
                        "{width}: 오른쪽 묶음 {a:?} 와 {b:?} 가 겹친다"
                    );
                }
            }
            for (name, rect) in &h.left {
                for r in &right {
                    assert!(
                        !overlaps(*rect, *r),
                        "{width}: 왼쪽 묶음 {name} {rect:?} 가 오른쪽 묶음 {r:?} 와 겹친다"
                    );
                }
            }
            left_group_runs_in_order_and_is_cut_at_its_end(width, &h);
            if width < 600.0 {
                left_parts_stay_apart_and_the_right_cluster_is_whole(width, &h);
            }
            let cut = h.heading_visible.width() < h.heading_drawn.width() - 0.5;
            if width < 400.0 {
                assert!(
                    cut,
                    "{width}: 제목이 잘리지 않았다(이 폭은 잘리는 경우를 잰다)"
                );
            }
            if width > 600.0 {
                assert!(!cut, "{width}: 넓은 폭에서 제목이 잘렸다");
                assert!(
                    h.count_visible.width() > 0.0,
                    "{width}: 넓은 폭에서 개수 Tag 가 보이지 않는다"
                );
            }
        }
    }

    /// 개수 Tag 배경은 정본 Tag 높이(tag-size)로 그린다. 머리 줄 높이(입력 높이)까지 늘지 않는다.
    #[test]
    fn the_count_tag_is_drawn_at_the_tag_size_height() {
        let theme = test_theme();
        let h = header_rects(&theme, 660.0);
        assert_eq!(
            h.pill_drawn.height(),
            theme.tag_size().value(),
            "개수 Tag 배경 높이가 tag-size 가 아니다(필터 높이 {})",
            h.filter.height()
        );
    }

    // ---- 머리·열 선택기 키 순서(팝업 층 하네스). 문구는 i18n 으로 읽는다. ----

    fn key_press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// 머리 컨트롤의 위젯 id. 버튼은 글자가 없어 필터 오른쪽 같은 줄의 누를 수 있는 위젯을 왼쪽부터 센다.
    struct HeaderIds {
        filter: egui::Id,
        columns: egui::Id,
        refresh: egui::Id,
        close: egui::Id,
    }

    fn header_ids(ctx: &egui::Context, texts: &[(String, egui::Rect)]) -> HeaderIds {
        let placeholder =
            painted_at(texts, t("port_scanner.search_placeholder")).expect("검색칸 안내 글자");
        let filter =
            crate::adapters::ui::popup::key_input::window_input_test_support::click_widget_at(
                ctx,
                placeholder.center(),
            );
        let (filter, mut row) = ctx.viewport(|vp| {
            let widgets = &vp.prev_pass.widgets;
            let filter = filter
                .or_else(|| {
                    widgets
                        .layers()
                        .flat_map(|(_, r)| r.iter())
                        .filter(|w| w.sense.is_focusable() && w.rect.contains(placeholder.center()))
                        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                        .map(|w| w.id)
                })
                .expect("검색칸 위젯");
            let filter_rect = widgets.get(filter).expect("검색칸 영역").rect;
            let row: Vec<(f32, egui::Id)> = widgets
                .layers()
                .flat_map(|(_, r)| r.iter())
                .filter(|w| {
                    w.sense.senses_click()
                        && w.rect.left() >= filter_rect.right()
                        && w.rect.center().y > filter_rect.top()
                        && w.rect.center().y < filter_rect.bottom()
                })
                .map(|w| (w.rect.left(), w.id))
                .collect();
            (filter, row)
        });
        row.sort_by(|a, b| a.0.total_cmp(&b.0));
        row.dedup_by(|a, b| a.1 == b.1);
        assert_eq!(row.len(), 3, "검색칸 오른쪽 버튼이 셋이 아니다: {row:?}");
        HeaderIds {
            filter,
            columns: row[0].1,
            refresh: row[1].1,
            close: row[2].1,
        }
    }

    /// 지금 포커스 위젯의 이름. 열 선택기 체크박스는 선택기 영역 안에서 그 위젯이 덮는 열 이름 글자다.
    fn focus_name(
        ctx: &egui::Context,
        ids: &HeaderIds,
        iid: crate::adapters::ui::popup::PopupInstanceId,
        texts: &[(String, egui::Rect)],
    ) -> String {
        let Some(focused) = ctx.memory(|m| m.focused()) else {
            return "(none)".into();
        };
        for (id, name) in [
            (ids.filter, "Filter"),
            (ids.columns, "Columns"),
            (ids.refresh, "Refresh"),
            (ids.close, "Close"),
        ] {
            if focused == id {
                return name.into();
            }
        }
        let chooser = super::super::super::child_popup_ids::child_layer_ids(ctx, iid);
        if chooser.contains(&focused) {
            return "(chooser area)".into();
        }
        let area = chooser
            .iter()
            .find_map(|id| ctx.memory(|m| m.area_rect(*id)));
        let rect = ctx.viewport(|vp| vp.prev_pass.widgets.get(focused).map(|w| w.rect));
        if let (Some(area), Some(rect)) = (area, rect) {
            for col in ColumnId::ALL {
                let label = t(match col {
                    ColumnId::Port => "port_scanner.column_port",
                    ColumnId::Proto => "port_scanner.column_proto",
                    ColumnId::Address => "port_scanner.column_address",
                    ColumnId::Process => "port_scanner.column_process",
                    ColumnId::Workspace => "port_scanner.column_workspace",
                    ColumnId::Tab => "port_scanner.column_tab",
                    ColumnId::State => "port_scanner.column_state",
                });
                if texts.iter().any(|(s, r)| {
                    s == label && area.contains(r.center()) && rect.contains(r.center())
                }) {
                    return label.into();
                }
            }
        }
        format!("(other {focused:?})")
    }

    /// 키 하나를 보내고 한 프레임 더 그린 뒤(Shift+Tab 은 다음 프레임에 옮겨 간다) 포커스 이름을 돌려준다.
    fn press_and_name(
        ctx: &egui::Context,
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
        ids: &HeaderIds,
        iid: crate::adapters::ui::popup::PopupInstanceId,
        event: egui::Event,
    ) -> String {
        layer_frame(ctx, state, engine, vec![event]);
        let texts = layer_frame(ctx, state, engine, Vec::new());
        focus_name(ctx, ids, iid, &texts)
    }

    /// 검색칸에서 Tab 으로 Columns 에 가서 Space 로 열 선택기를 연 키 주인 스캐너.
    fn scanner_with_chooser_opened_by_keys(
        ctx: &egui::Context,
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
    ) -> (crate::adapters::ui::popup::PopupInstanceId, HeaderIds) {
        let iid = ready_scanner(state);
        layer_frame(ctx, state, engine, Vec::new());
        let texts = layer_frame(ctx, state, engine, Vec::new());
        let ids = header_ids(ctx, &texts);
        let placeholder =
            painted_at(&texts, t("port_scanner.search_placeholder")).expect("검색칸 안내 글자");
        let texts = click_at(ctx, state, engine, placeholder.center());
        assert_eq!(
            focus_name(ctx, &ids, iid, &texts),
            "Filter",
            "검색칸을 눌러 포커스를 준다"
        );
        let tab = key_press(egui::Key::Tab, egui::Modifiers::NONE);
        assert_eq!(
            press_and_name(ctx, state, engine, &ids, iid, tab),
            "Columns"
        );
        let space = key_press(egui::Key::Space, egui::Modifiers::NONE);
        layer_frame(ctx, state, engine, vec![space]);
        let texts = layer_frame(ctx, state, engine, Vec::new());
        assert!(
            painted_at(&texts, t("port_scanner.columns_menu_title")).is_some(),
            "Space 로 열 선택기가 열린다"
        );
        assert_eq!(focus_name(ctx, &ids, iid, &texts), "Columns");
        (iid, ids)
    }

    /// 정본 키 순서: Filter → Columns → Proto → Address → Process → Workspace → Tab → State → Refresh. Port(필수)와
    /// 선택기 영역은 건너뛰고, Shift+Tab 은 정확히 반대다.
    #[test]
    fn tab_walks_the_header_and_the_column_chooser_in_screen_order() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let ctx = tasty_egui_theme::new_context();
        let (iid, ids) = scanner_with_chooser_opened_by_keys(&ctx, &mut state, &read);
        let mut forward = vec!["Filter".to_string(), "Columns".to_string()];
        for _ in 0..7 {
            let tab = key_press(egui::Key::Tab, egui::Modifiers::NONE);
            forward.push(press_and_name(&ctx, &mut state, &read, &ids, iid, tab));
        }
        let column = |k: &str| t(k).to_string();
        let expected = vec![
            "Filter".to_string(),
            "Columns".to_string(),
            column("port_scanner.column_proto"),
            column("port_scanner.column_address"),
            column("port_scanner.column_process"),
            column("port_scanner.column_workspace"),
            column("port_scanner.column_tab"),
            column("port_scanner.column_state"),
            "Refresh".to_string(),
        ];
        assert_eq!(forward, expected, "Tab 순서");
        let mut backward = vec![forward.last().cloned().expect("마지막")];
        for _ in 0..8 {
            let shift_tab = key_press(egui::Key::Tab, egui::Modifiers::SHIFT);
            backward.push(press_and_name(
                &ctx, &mut state, &read, &ids, iid, shift_tab,
            ));
        }
        let reversed: Vec<String> = expected.iter().rev().cloned().collect();
        assert_eq!(backward, reversed, "Shift+Tab 순서");
    }

    /// 첫 Esc 는 열 선택기만 닫고 포커스를 Columns 로 돌린다. 둘째 Esc 가 스캐너를 닫는다.
    #[test]
    fn the_first_escape_closes_the_chooser_onto_columns_and_the_second_closes_the_scanner() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let ctx = tasty_egui_theme::new_context();
        let (iid, ids) = scanner_with_chooser_opened_by_keys(&ctx, &mut state, &read);
        let tab = key_press(egui::Key::Tab, egui::Modifiers::NONE);
        assert_eq!(
            press_and_name(&ctx, &mut state, &read, &ids, iid, tab),
            t("port_scanner.column_proto"),
            "선택기 안에서 Esc 를 받는다"
        );
        escape_frame(&ctx, &mut state, &read);
        let texts = layer_frame(&ctx, &mut state, &read, Vec::new());
        assert!(
            painted_at(&texts, t("port_scanner.columns_menu_title")).is_none(),
            "첫 Esc 에 선택기가 닫힌다"
        );
        assert!(scanner_open(&state, iid), "첫 Esc 뒤 스캐너는 열린 채다");
        assert_eq!(
            focus_name(&ctx, &ids, iid, &texts),
            "Columns",
            "포커스가 Columns 로 돌아온다"
        );
        escape_frame(&ctx, &mut state, &read);
        assert!(!scanner_open(&state, iid), "둘째 Esc 에 스캐너가 닫힌다");
    }

    /// 지금 포커스 위젯의 이름. 상태 필터 팝오버 안의 위젯은 팝오버 영역 안에서 그 위젯이 덮는 글자다.
    fn state_filter_focus_name(
        ctx: &egui::Context,
        button: egui::Id,
        after: egui::Id,
        texts: &[(String, egui::Rect)],
    ) -> String {
        let Some(focused) = ctx.memory(|m| m.focused()) else {
            return "(none)".into();
        };
        let popup = egui::Id::unique(STATE_FILTER_POPUP_ID);
        if focused == button {
            return "Button".into();
        }
        if focused == after {
            return "After".into();
        }
        // egui 는 Area 의 누름·포커스를 레이어 id 의 "move" 위젯으로 받는다.
        if focused == popup || focused == popup.with("move") {
            return "(filter area)".into();
        }
        let area = ctx.memory(|m| m.area_rect(popup));
        let rect = ctx.viewport(|vp| vp.prev_pass.widgets.get(focused).map(|w| w.rect));
        if let (Some(area), Some(rect)) = (area, rect) {
            let labels = [
                PortState::Listen.label(),
                PortState::Established.label(),
                t("port_scanner.state_filter_select_all"),
                t("port_scanner.state_filter_deselect_all"),
                t("port_scanner.state_filter_reset"),
                t("port_scanner.state_filter_apply"),
            ];
            for label in labels {
                if texts.iter().any(|(s, r)| {
                    s == label && area.contains(r.center()) && rect.contains(r.center())
                }) {
                    return label.into();
                }
            }
        }
        format!("(other {focused:?})")
    }

    /// 상태 필터 팝오버의 위젯은 버튼 바로 뒤 Tab 순서에 만든 순서대로 든다(상태 체크박스 → Select all → Deselect
    /// all → Reset → Apply → 버튼의 다음 위젯). 팝오버 영역은 건너뛰고, Shift+Tab 은 정확히 반대다.
    #[test]
    fn tab_walks_the_state_filter_right_after_its_button() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let ctx = tasty_egui_theme::new_context();
        let (state, read) = (&mut state, &read);
        ready_scanner(state);
        layer_frame(&ctx, state, read, Vec::new());
        let texts = layer_frame(&ctx, state, read, Vec::new());
        let label = texts
            .iter()
            .find(|(s, _)| s.starts_with(t("port_scanner.state_filter")))
            .map(|(_, r)| r.center())
            .expect("상태 필터 버튼 글자");
        let button = ctx
            .viewport(|vp| {
                vp.prev_pass
                    .widgets
                    .layers()
                    .flat_map(|(_, r)| r.iter())
                    .filter(|w| w.sense.is_focusable() && w.rect.contains(label))
                    .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                    .map(|w| w.id)
            })
            .expect("상태 필터 버튼 위젯");
        let focused = |ctx: &egui::Context| ctx.memory(|m| m.focused());
        let tab = || key_press(egui::Key::Tab, egui::Modifiers::NONE);
        let shift_tab = || key_press(egui::Key::Tab, egui::Modifiers::SHIFT);
        let press = |ctx: &egui::Context, state: &mut MainViewState, event| {
            layer_frame(ctx, state, read, vec![event]);
            layer_frame(ctx, state, read, Vec::new())
        };
        let placeholder =
            painted_at(&texts, t("port_scanner.search_placeholder")).expect("검색칸 안내 글자");
        click_at(&ctx, state, read, placeholder.center());
        for _ in 0..12 {
            if focused(&ctx) == Some(button) {
                break;
            }
            press(&ctx, state, tab());
        }
        assert_eq!(
            focused(&ctx),
            Some(button),
            "Tab 으로 상태 필터 버튼에 간다"
        );
        press(&ctx, state, tab());
        let after = focused(&ctx).expect("버튼 다음 위젯");
        assert_ne!(after, button, "닫힌 상태에서 버튼 다음 위젯");
        press(&ctx, state, shift_tab());
        assert_eq!(
            focused(&ctx),
            Some(button),
            "Shift+Tab 으로 버튼에 돌아온다"
        );
        press(
            &ctx,
            state,
            key_press(egui::Key::Space, egui::Modifiers::NONE),
        );
        let texts = layer_frame(&ctx, state, read, Vec::new());
        assert!(
            egui::Popup::is_id_open(&ctx, egui::Id::unique(STATE_FILTER_POPUP_ID)),
            "Space 로 상태 필터가 열린다"
        );
        assert_eq!(
            state_filter_focus_name(&ctx, button, after, &texts),
            "Button"
        );
        let expected: Vec<String> = [
            "Button",
            PortState::Listen.label(),
            PortState::Established.label(),
            t("port_scanner.state_filter_select_all"),
            t("port_scanner.state_filter_deselect_all"),
            t("port_scanner.state_filter_reset"),
            t("port_scanner.state_filter_apply"),
            "After",
        ]
        .map(String::from)
        .to_vec();
        let mut forward = vec!["Button".to_string()];
        for _ in 1..expected.len() {
            let texts = press(&ctx, state, tab());
            forward.push(state_filter_focus_name(&ctx, button, after, &texts));
        }
        assert_eq!(forward, expected, "Tab 순서");
        let mut backward = vec!["After".to_string()];
        for _ in 1..expected.len() {
            let texts = press(&ctx, state, shift_tab());
            backward.push(state_filter_focus_name(&ctx, button, after, &texts));
        }
        let reversed: Vec<String> = expected.iter().rev().cloned().collect();
        assert_eq!(backward, reversed, "Shift+Tab 순서");
    }

    /// 본문을 `events` 한 프레임으로 그리고 그 프레임의 평탄화한 도형을 돌려준다.
    fn view_frame(
        ctx: &egui::Context,
        theme: &Theme,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::Shape> {
        view_frame_at(ctx, theme, events, None)
    }

    /// [`view_frame`] 을 입력 시각 `time`(초)에 그린다. tooltip 지연처럼 시간이 흘러야 하는 동작을 잰다.
    fn view_frame_at(
        ctx: &egui::Context,
        theme: &Theme,
        events: Vec<egui::Event>,
        time: Option<f64>,
    ) -> Vec<egui::epaint::Shape> {
        view_frame_with(ctx, theme, events, time, &[dummy_row(8080)], &[])
    }

    /// [`view_frame_at`] 을 표 행 `rows` 와 즐겨찾기 `favorites` 로 그린다.
    fn view_frame_with(
        ctx: &egui::Context,
        theme: &Theme,
        events: Vec<egui::Event>,
        time: Option<f64>,
        rows: &[PortRowView],
        favorites: &[FavoriteRowView],
    ) -> Vec<egui::epaint::Shape> {
        let mut full = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(720.0, 480.0),
                )),
                events,
                time,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            let view_state = PortScannerViewState::Ready {
                                rows,
                                total: rows.len(),
                                listening: rows.len(),
                            };
                            let props = PortScannerProps {
                                favorites,
                                ..i18n_props(theme, view_state)
                            };
                            draw_port_scanner_view(ui, &props);
                        })
                });
            },
        );
        full.textures_delta.clear();
        let mut shapes = Vec::new();
        for clipped in full.shapes {
            flatten_shape(clipped.shape, &mut shapes);
        }
        shapes
    }

    /// 열 선택기 제목은 raised 메뉴 위라 text_muted_raised 로 칠한다(Mocha·Latte).
    #[test]
    fn the_column_chooser_title_is_text_muted_raised() {
        let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
        let (partial, is_light) = file.to_partial();
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.apply_partial(&partial);
        let latte = Theme::with_colors(colors, is_light.unwrap_or(true));
        for (name, theme) in [("mocha", test_theme()), ("latte", latte)] {
            let ctx = tasty_egui_theme::new_context();
            view_frame(&ctx, &theme, Vec::new());
            let texts = {
                let shapes = view_frame(&ctx, &theme, Vec::new());
                shapes
                    .into_iter()
                    .filter_map(|s| match s {
                        egui::epaint::Shape::Text(t) => Some((
                            t.galley.text().to_owned(),
                            egui::Rect::from_min_size(t.pos, t.galley.size()),
                        )),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            let ids = header_ids(&ctx, &texts);
            let at = ctx
                .viewport(|vp| vp.prev_pass.widgets.get(ids.columns).map(|w| w.rect))
                .expect("Columns 버튼 영역")
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            view_frame(&ctx, &theme, vec![egui::Event::PointerMoved(at)]);
            view_frame(&ctx, &theme, vec![button(true)]);
            view_frame(&ctx, &theme, vec![button(false)]);
            let shapes = view_frame(&ctx, &theme, Vec::new());
            let title = text_shape(&shapes, t("port_scanner.columns_menu_title"));
            let ink = title.galley.job.sections[0].format.color;
            assert_eq!(
                ink,
                theme.text_muted_raised().to_egui(),
                "{name}: 열 선택기 제목 잉크가 text_muted_raised 가 아니다"
            );
        }
    }

    /// 표 행 프로세스 이름과 즐겨찾기 상세가 720 폭에서 잘리도록 긴 글자.
    const LONG_PROCESS: &str = "a-process-name-long-enough-to-be-cut-in-the-process-column-and-in-the-favorite-row-detail-of-the-port-window";

    /// 같은 Context 에서 tooltip 유무를 재는 하네스. egui 는 짧은 간격의 위치 기록으로 포인터 이동 시각을 정하므로
    /// 프레임 간격을 짧게 둔다. 표 행 하나(즐겨찾기, 긴 프로세스 이름)와 그 포트의 즐겨찾기 행(긴 상세)을 그린다.
    struct TooltipProbe<'t> {
        ctx: egui::Context,
        theme: &'t Theme,
        time: f64,
        rows: Vec<PortRowView>,
        favorites: Vec<FavoriteRowView>,
    }

    impl<'t> TooltipProbe<'t> {
        fn new(theme: &'t Theme) -> Self {
            let row = PortRowView {
                process_name: Some(LONG_PROCESS.into()),
                favorited: true,
                ..dummy_row(8080)
            };
            let favorite = FavoriteRowView {
                addr_display: Some("127.0.0.1".into()),
                port: 8080,
                probe: FavoriteProbe::Observed(Some(FavoriteMatch {
                    process_name: Some(LONG_PROCESS.into()),
                    pid: Some(42),
                    workspace_name: None,
                    state: PortState::Listen,
                })),
            };
            Self {
                ctx: tasty_egui_theme::new_context(),
                theme,
                time: 0.0,
                rows: vec![row],
                favorites: vec![favorite],
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<egui::epaint::Shape> {
            self.time += 0.02;
            let (rows, favorites) = (&self.rows, &self.favorites);
            view_frame_with(
                &self.ctx,
                self.theme,
                events,
                Some(self.time),
                rows,
                favorites,
            )
        }

        fn texts(&mut self) -> Vec<(String, egui::Rect)> {
            self.frame(Vec::new())
                .into_iter()
                .filter_map(|s| match s {
                    egui::epaint::Shape::Text(t) => Some((
                        t.galley.text().to_owned(),
                        egui::Rect::from_min_size(t.pos, t.galley.size()),
                    )),
                    _ => None,
                })
                .collect()
        }

        fn center(&self, id: egui::Id) -> egui::Pos2 {
            self.ctx
                .viewport(|vp| vp.prev_pass.widgets.get(id).map(|w| w.rect))
                .expect("머리 버튼 영역")
                .center()
        }

        /// `text` 왼쪽 같은 줄의 누를 수 있는 위젯 중 가장 작은 것(별)의 가운데.
        fn star_left_of(&self, text: egui::Rect) -> egui::Pos2 {
            self.ctx
                .viewport(|vp| {
                    vp.prev_pass
                        .widgets
                        .layers()
                        .flat_map(|(_, r)| r.iter())
                        .filter(|w| w.sense.senses_click() && w.rect.right() <= text.left() + 0.5)
                        .filter(|w| (w.rect.center().y - text.center().y).abs() < text.height())
                        // 표 칸도 누를 수 있으므로 그중 가장 작은 위젯(별)을 고른다.
                        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                        .map(|w| w.rect.center())
                })
                .expect("글자 왼쪽 별 칸")
        }

        /// 같은 글자가 본문(예: 바닥 Close)에도 있을 수 있어, hover 전보다 그 글자가 늘었는지로 tooltip 을 본다.
        fn tip_shown(&mut self, at: egui::Pos2, tip: &str) -> bool {
            let count = |shapes: &[egui::epaint::Shape]| {
                shapes
                    .iter()
                    .filter(|s| matches!(s, egui::epaint::Shape::Text(x) if x.galley.text() == tip))
                    .count()
            };
            // 앞 대상의 tooltip(별 두 칸은 같은 글자다)이 남은 채 세지 않도록 포인터를 빼고 그 tooltip 이 사라진 뒤
            // 센다.
            self.frame(vec![egui::Event::PointerGone]);
            for _ in 0..5 {
                self.frame(Vec::new());
            }
            let before = count(&self.frame(Vec::new()));
            // 두 걸음으로 옮겨 egui 가 포인터 이동으로 센다(누른 Columns 가운데와도 다른 점이다).
            self.frame(vec![egui::Event::PointerMoved(at + egui::vec2(3.0, 3.0))]);
            self.frame(vec![egui::Event::PointerMoved(at + egui::vec2(1.0, 1.0))]);
            (0..75).any(|_| count(&self.frame(Vec::new())) > before)
        }

        /// 머리 Columns·Refresh·Close, 본문 PID Tag, 즐겨찾기 행 별, 표 별 칸, 잘린 즐겨찾기 상세, 잘린 표 프로세스
        /// 이름의 tooltip 유무.
        fn tips_shown(&mut self) -> [bool; 8] {
            // egui 는 마지막 누름이 마지막 포인터 이동보다 0.1 초 넘게 앞서지 않으면 tooltip 을 숨긴다. 시간을 흘리고
            // 포인터를 옮겨, 그 조건이 아니라 열린 선택기 때문에 숨는지 잰다.
            for _ in 0..30 {
                self.frame(Vec::new());
            }
            let texts = self.texts();
            let ids = header_ids(&self.ctx, &texts);
            let painted = |s: &str| painted_at(&texts, s).unwrap_or_else(|| panic!("`{s}` 글자"));
            let key = format_host_port("127.0.0.1", 8080);
            let detail = format!("{LONG_PROCESS} · 42");
            let star_tip = t("port_scanner.favorite_remove_tooltip").replace("{key}", &key);
            [
                (
                    self.center(ids.columns),
                    t("port_scanner.columns_button").to_owned(),
                ),
                (
                    self.center(ids.refresh),
                    t("port_scanner.refresh").to_owned(),
                ),
                (self.center(ids.close), t("port_scanner.close").to_owned()),
                (
                    painted("42").center(),
                    t("port_scanner.pid_tooltip").replace("{pid}", "42"),
                ),
                (self.star_left_of(painted(&key)), star_tip.clone()),
                (self.star_left_of(painted("8080")), star_tip),
                (painted(&detail).center(), detail.clone()),
                (painted(LONG_PROCESS).center(), LONG_PROCESS.to_owned()),
            ]
            .map(|(at, tip)| self.tip_shown(at, &tip))
        }
    }

    /// 열 선택기가 열린 동안 같은 레이어의 tooltip(머리 Columns·Refresh·Close, 본문 PID Tag·별 두 칸·잘린 글자 두
    /// 자리)은 그리지 않는다(egui 팝업이 같은 레이어 tooltip 을 숨기는 것과 같다). 같은 Context 에서 선택기를 닫으면
    /// 같은 hover 에서 다시 그린다.
    #[test]
    fn layer_tooltips_stay_hidden_only_while_the_column_chooser_is_open() {
        let theme = test_theme();
        let mut probe = TooltipProbe::new(&theme);
        probe.frame(Vec::new());
        let texts = probe.texts();
        let at = probe.center(header_ids(&probe.ctx, &texts).columns);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        probe.frame(vec![egui::Event::PointerMoved(at)]);
        probe.frame(vec![press(true)]);
        probe.frame(vec![press(false)]);
        let open = |p: &TooltipProbe<'_>| egui::Popup::is_any_open(&p.ctx);
        assert!(open(&probe), "Columns 를 눌러 선택기가 열린다");
        assert_eq!(
            probe.tips_shown(),
            [false; 8],
            "선택기가 열린 동안 머리 버튼·PID·별·잘린 글자 tooltip 이 그려진다(순서는 tips_shown)"
        );
        assert!(open(&probe), "hover 만으로 선택기가 닫히지 않는다");
        probe.frame(vec![key_press(egui::Key::Escape, egui::Modifiers::NONE)]);
        assert!(!open(&probe), "Esc 로 선택기가 닫힌다");
        assert_eq!(
            probe.tips_shown(),
            [true; 8],
            "선택기를 닫은 뒤 머리 버튼·PID·별·잘린 글자 tooltip 이 다시 보이지 않는다(순서는 tips_shown)"
        );
    }

    /// 상태 필터가 열린 동안에도 같은 레이어의 tooltip 은 그리지 않고, 닫으면 같은 hover 에서 다시 그린다.
    #[test]
    fn layer_tooltips_stay_hidden_only_while_the_state_filter_is_open() {
        let theme = test_theme();
        let mut probe = TooltipProbe::new(&theme);
        probe.frame(Vec::new());
        let texts = probe.texts();
        let at = texts
            .iter()
            .find(|(s, _)| s.starts_with(t("port_scanner.state_filter")))
            .map(|(_, r)| r.center())
            .expect("상태 필터 버튼 글자");
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        probe.frame(vec![egui::Event::PointerMoved(at)]);
        probe.frame(vec![press(true)]);
        probe.frame(vec![press(false)]);
        let open = |p: &TooltipProbe<'_>| {
            egui::Popup::is_id_open(&p.ctx, egui::Id::unique(STATE_FILTER_POPUP_ID))
        };
        assert!(open(&probe), "상태 필터 버튼을 눌러 필터가 열린다");
        assert_eq!(
            probe.tips_shown(),
            [false; 8],
            "상태 필터가 열린 동안 머리 버튼·PID·별·잘린 글자 tooltip 은 그리지 않아야 한다(순서는 tips_shown)"
        );
        assert!(open(&probe), "hover 만으로 상태 필터가 닫히지 않는다");
        probe.frame(vec![key_press(egui::Key::Escape, egui::Modifiers::NONE)]);
        assert!(!open(&probe), "Esc 로 상태 필터가 닫힌다");
        assert_eq!(
            probe.tips_shown(),
            [true; 8],
            "상태 필터를 닫은 뒤 머리 버튼·PID·별·잘린 글자 tooltip 이 다시 보여야 한다(순서는 tips_shown)"
        );
    }
}
