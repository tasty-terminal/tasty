//! 앱 상태 없이 사이드바를 그려 사용자 동작을 반환한다. 호출부가 상태를 읽고 결과를 반영한다.

pub(super) mod card_status;

use super::widgets;
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;

/// 사이드바의 워크스페이스 행 입력.
#[derive(Debug, Clone)]
pub struct WorkspaceEntryView {
    /// 워크스페이스 ID. 카드의 위젯 id를 만든다.
    pub id: u32,
    /// Skip painting this row while keeping the engine index for later rows.
    pub closing: bool,
    pub loading_since: Option<std::time::Instant>,
    pub name: String,
    pub subtitle: String,
    pub description: String,
    pub busy_count: usize,
    /// 이 워크스페이스에서 `Completion` kind 로 attention 중인 surface 개수. 우측(기존 자리)
    /// 파란 숫자 배지로 표현한다.
    pub completion_count: usize,
    /// 이 워크스페이스에서 `NeedsInput` kind 로 attention 중인 surface 개수. 좌측(Completion
    /// 배지가 있으면 그 왼쪽, 없으면 단독으로 우측) 숫자 배지로 표현한다.
    pub needs_input_count: usize,
    /// 다른 클라이언트가 점유 중인지. 점으로 표시한다.
    pub attached: bool,
    /// 이 워크스페이스가 원격을 attach 한 client mirror 인지 (하늘색 인디케이터, 항상 켜짐).
    pub is_mirror: bool,
    pub is_active: bool,
    /// 이동 대기 대상이 이 워크스페이스 안에 있고 화면에 보이지 않는지. move 글리프로 표시한다.
    pub move_source: bool,
    /// 저장된 원격 행을 연결하지 못했으면 행 끝 경고 표지의 툴팁(무엇인지, 프로필 → 원격 workspace, 이유).
    pub attach_refusal: Option<String>,
    /// 저장된 원격 행이면 그 연결 상태. REMOTE 줄의 Tag·상태어를 정한다.
    pub row_state: Option<tasty_ui_widgets::RemoteRowState>,
}

/// 카테고리별 행과 전역 인덱스. 클릭·드래그 동작이 같은 워크스페이스를 가리키도록 전역 인덱스를 유지한다.
#[derive(Debug, Clone)]
pub struct CategorySectionView {
    pub id: tasty_utils::id::WorkspaceCategoryId,
    /// 표시 라벨 — normal(예약) 은 "워크스페이스" heading, 그 외 카테고리 이름.
    pub label: String,
    pub collapsed: bool,
    /// (전역 인덱스, 행 뷰) 목록.
    pub entries: Vec<(usize, WorkspaceEntryView)>,
}

/// 사이드바가 컨텍스트에 남기는 상태(카드 hover 응답, 활성 행 추적, 앵커, 키캡 페이드)를 나누는 ID 범위.
/// 한 화면에 사이드바를 여러 번 그리면 범위를 서로 다르게 준다. 본체는 변과 관계없이 [`SidebarScope::MAIN`]을 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SidebarScope(pub &'static str);

impl SidebarScope {
    /// 본체 메인 창 사이드바의 범위.
    pub const MAIN: Self = Self("main");

    /// 설정 창 Toolbars 미리보기의 범위. 그림이라 앵커를 적지 않는다.
    pub const PREVIEW: Self = Self("preview");

    pub(crate) fn id(self) -> egui::Id {
        egui::Id::unique(("tasty_sidebar_scope", self.0))
    }

    /// 워크스페이스 카드의 응답 id. egui는 누를 때의 id를 기억했다가 뗄 때 찾으므로 순번으로 만들지 않는다.
    /// 순번이면 누른 사이 앞 카드가 닫혔을 때 다음 카드가 클릭된다.
    pub fn card_id(self, workspace_id: u32) -> egui::Id {
        self.id().with(("ws_card", workspace_id))
    }

    /// 카테고리 헤더의 응답 id. 카드와 같은 이유로 카테고리 ID로 만든다.
    pub(crate) fn category_header_id(
        self,
        category: tasty_utils::id::WorkspaceCategoryId,
    ) -> egui::Id {
        self.id().with(("category_header", category))
    }
}

/// 작업 영역이 바의 어느 쪽에 있는지. 바는 자기가 선 변을 모르고 이 방향으로 접기 글리프와 툴팁 방향을 정한다.
/// 왼쪽 변의 사이드바는 `Right`, 오른쪽 변의 사이드바는 `Left`, 상단바는 `Below`, 하단바는 `Above`다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkAreaSide {
    Left,
    #[default]
    Right,
    /// 작업 영역이 바 위에 있다(하단바).
    Above,
    /// 작업 영역이 바 아래에 있다(상단바).
    Below,
}

impl WorkAreaSide {
    /// `side` 변에 선 바에서 본 작업 영역의 방향.
    pub fn facing(side: tasty_bay_layout::BaySide) -> Self {
        match side {
            tasty_bay_layout::BaySide::Left => Self::Right,
            tasty_bay_layout::BaySide::Right => Self::Left,
            tasty_bay_layout::BaySide::Top => Self::Below,
            tasty_bay_layout::BaySide::Bottom => Self::Above,
        }
    }

    /// 바 항목의 툴팁 방향. 모든 변에서 작업 영역 쪽이다. 사이드바 행 안 작은 표시의 툴팁은 이 방향을 따르지 않는다
    /// (표시 위, 끝 맞춤).
    pub fn tooltip_placement(self) -> tasty_ui_widgets::TooltipPlacement {
        match self {
            Self::Left => tasty_ui_widgets::TooltipPlacement::Left,
            Self::Right => tasty_ui_widgets::TooltipPlacement::Right,
            Self::Above => tasty_ui_widgets::TooltipPlacement::Top,
            Self::Below => tasty_ui_widgets::TooltipPlacement::Bottom,
        }
    }

    /// 접기 글리프. 바가 접히는 창 변(작업 영역의 반대쪽)을 가리킨다(정본 `COLLAPSE_GLYPH`).
    pub fn collapse_glyph(self) -> icons::Icon {
        match self {
            Self::Left => icons::CHEVRONS_RIGHT,
            Self::Right => icons::CHEVRONS_LEFT,
            Self::Above => icons::CHEVRON_DOWN,
            Self::Below => icons::CHEVRON_UP,
        }
    }
}

/// Full sidebar 의 view 입력. labels 는 사전 번역.
pub struct SidebarFullProps<'a> {
    pub theme: &'a Theme,
    /// 컨텍스트 상태의 ID 범위.
    pub scope: SidebarScope,
    /// 작업 영역이 놓인 쪽. 접기 글리프와 툴팁 방향을 정한다.
    pub work_area: WorkAreaSide,
    /// 위에서 아래로 그릴 위젯 목록. 본체는 [`crate::DEFAULT_STACK`]에서 다른 바에 놓인 위젯을 뺀 목록을 넘긴다.
    pub widgets: &'a [crate::BayWidget],
    /// 워크스페이스 slot 키캡 문자를 읽을 키바인딩 설정 (switch-number overlay).
    pub kb: &'a tasty_settings::KeybindingSettings,
    pub workspaces: &'a [WorkspaceEntryView],
    /// `Some` 이면 카테고리 섹션으로 그룹 렌더(토글 on), `None` 이면 기존 평면 렌더.
    pub categories: Option<&'a [CategorySectionView]>,
    pub drag: Option<DragSnapshot>,
    /// 알림 위젯이 그리는 요약. 알림이 없어도 위젯은 같은 자리를 차지한다.
    pub notifications: &'a tasty_ui_widgets::NotificationSummary<'a>,
    pub tools_label: &'a str,
    pub collapse_label: &'a str,
    pub plugins_label: &'a str,
    pub accounts_label: &'a str,
    pub settings_label: &'a str,
    pub new_workspace_label: &'a str,
    pub workspaces_heading: &'a str,
    pub occupied_hover: &'a str,
    /// mirror(원격 워크스페이스 로컬 mirror) pill 의 hover tooltip.
    pub mirror_hover: &'a str,
    /// mirror pill 라벨 텍스트(예: "Remote") — 표시 시 `.to_uppercase()` 적용.
    pub mirror_pill_label: &'a str,
    /// "확인 필요" plugin 개수. >0 이면 Plugins 버튼에 danger 배지를 그린다.
    pub plugin_alert: usize,
    /// 이 사이드바의 Tools 항목이 연 메뉴가 열려 있는지. 열린 동안 그 항목을 누름 바탕으로 그린다.
    /// [`draw_full_sidebar_view`]·[`SidebarFullProps::draw_with`]만 읽고, [`SidebarFullProps::draw_specs`]는 위젯마다의
    /// [`crate::SidebarWidgetSpec::tools_open`]을 읽는다.
    pub tools_open: bool,
    /// 워크스페이스 전환 modifier가 눌렸는지. 상태 점 대신 설정된 슬롯 키캡을 표시한다.
    pub workspace_switch_held: bool,
    /// 카테고리 전환 modifier가 눌렸는지. 헤더에 해당 슬롯 키캡을 표시한다.
    pub category_switch_held: bool,
}

/// 진행 중인 workspace drag-and-drop 의 스냅샷. 호출처가 매 프레임 view 에 전달.
#[derive(Debug, Clone, Copy)]
pub struct DragSnapshot {
    pub ws_idx: usize,
    pub current_y: f32,
}

/// Full sidebar view 가 보고하는 사용자 의도. wrapper 가 state mutation 으로 변환.
#[derive(Debug, Clone)]
pub enum SidebarFullAction {
    About,
    Collapse,
    Plugins,
    Accounts,
    Settings,
    /// Tools 항목을 눌렀다: 항목 사각형과 그 도구 모음의 위젯 목록 위치.
    ToolsClicked(egui::Rect, usize),
    NotificationsClicked(egui::Rect),
    WorkspaceClicked(usize),
    WorkspaceContextMenu {
        ws_idx: usize,
        x: f32,
        y: f32,
    },
    DragStart {
        ws_idx: usize,
        y: f32,
    },
    DragUpdate {
        y: f32,
    },
    /// 마우스 떼짐 — drop_target은 이동 후 전역 인덱스이며 자기 앞뒤 슬롯은 None.
    /// `target_category` 는 그룹 모드에서 드롭 위치가 속한 카테고리 id(평면 모드는 None).
    /// 소속이 다르면 카테고리 이동, 같으면 순서 변경.
    DragReleased {
        drop_target: Option<usize>,
        target_category: Option<tasty_utils::id::WorkspaceCategoryId>,
    },
    NewWorkspace,
    /// "New workspace" 버튼 우클릭 — 프리셋으로 새 워크스페이스 생성 진입점.
    NewWorkspaceContextMenu {
        x: f32,
        y: f32,
    },
    /// 카테고리 헤더 클릭 — 접힘/펼침 토글.
    CategoryHeaderToggle(tasty_utils::id::WorkspaceCategoryId),
    /// 카테고리 헤더 우클릭 — 카테고리 컨텍스트 메뉴(이름변경/삭제/새 카테고리).
    CategoryHeaderContextMenu {
        cat_id: tasty_utils::id::WorkspaceCategoryId,
        x: f32,
        y: f32,
    },
    /// 사이드바 빈 배경 우클릭 — 새 카테고리 · 원격 워크스페이스 추가.
    BackgroundContextMenu {
        x: f32,
        y: f32,
    },
}

/// [`draw_full_sidebar_view`] 의 반환값 — 사용자 액션 + 가장자리 리사이즈 우선권 판정.
pub struct SidebarFullDrawResult {
    pub actions: Vec<SidebarFullAction>,
    /// 실제 버튼·행 위에서는 창 가장자리 리사이즈보다 위젯 조작을 우선한다.
    /// 빈 배경의 우클릭 영역은 제외해 리사이즈가 가능하게 한다.
    pub resize_priority_hovered: bool,
    /// 이번 패스에 작업 영역 쪽으로 정해 띄워 실제로 보인 툴팁의 사각형. 작업 영역의 네이티브 콘텐츠(WebView)가
    /// 그 자리를 비우도록 호출부가 넘긴다.
    pub tooltips: Vec<egui::Rect>,
    /// 위젯이 사이드바보다 길어 세로 스크롤 영역을 만들었는지.
    pub scrolls: bool,
    /// 이번 패스에 보이게 그린 알림 요약의 사각형. 요약이 없거나 스크롤로 가려졌으면 `None`이다. 단축키가 요약을
    /// 누른 것과 같은 자리에 팝업을 열도록 호출부가 적어 둔다.
    pub notifications: Option<egui::Rect>,
    /// 이번 패스에 워크스페이스 위젯이 받은 자리. 위젯이 없으면 `None`이고, 고정 위젯이 자리를 다 차지하면 높이가 0이다.
    pub workspaces: Option<egui::Rect>,
}

/// 위젯이 그리는 동안 모으는 결과.
#[derive(Default)]
pub(crate) struct DrawSink {
    pub(crate) actions: Vec<SidebarFullAction>,
    pub(crate) resize_priority_hovered: bool,
    pub(crate) tooltips: Vec<egui::Rect>,
    pub(crate) notifications: Option<egui::Rect>,
    pub(crate) workspaces: Option<egui::Rect>,
}

// 배율이 필요한 치수는 Theme에서 읽는다.
pub(super) fn btn_height(th: &Theme) -> f32 {
    th.item_height_tab.value()
}

/// Plugins 버튼의 "확인 필요" danger 배지. 버튼 우측 가장자리 세로 중앙에 공용 Badge를 그린다.
pub(super) fn paint_plugin_alert(ui: &egui::Ui, th: &Theme, btn_rect: egui::Rect, count: usize) {
    let label = count.to_string();
    let size = tasty_ui_widgets::badge_size(ui.painter(), th, &label);
    let min = egui::pos2(
        btn_rect.right() - size.x - 10.0,
        btn_rect.center().y - size.y / 2.0,
    );
    tasty_ui_widgets::paint_badge_at(
        ui.painter(),
        th,
        min,
        &label,
        tasty_ui_widgets::BadgeVariant::Danger,
    );
}

/// 펼친 사이드바의 안쪽(호출처가 사이드바 사각형에 연 `ui`, 본체는 [`crate::show_bay`])을 위젯 목록으로 그리고
/// 사용자 동작을 돌려준다. `side`는 호출처가 사이드바를 놓은 변이며 그 변에 놓을 수 없는 위젯을 거른다.
pub fn draw_full_sidebar_view(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    side: tasty_bay_layout::BaySide,
) -> SidebarFullDrawResult {
    props.draw_with(ui, side, &[], None)
}

impl SidebarFullProps<'_> {
    /// [`draw_full_sidebar_view`]에 위젯마다의 길이와 도구 모음 항목을 더해 그린다(정본 키트 `Widget length`·
    /// `Toolbar items`).
    ///
    /// `lengths`는 `widgets`와 같은 순서의 위젯 길이다. 세로 길이의 논리 px(UI 배율을 곱한 값)이고, `None`이거나
    /// 목록보다 짧으면 그 위젯은 제 길이를 쓴다. 길이를 받은 위젯은 그 길이를 차지하고 내용이 더 길면 위젯 끝에서
    /// 잘린다. `toolbar`가 있으면 도구 모음 위젯이 기본 세 항목 대신 그 항목을 위에서부터 그리고, 항목의 `look`이
    /// 있으면 그 상태로 고정해 그린다.
    pub fn draw_with(
        &self,
        ui: &mut egui::Ui,
        side: tasty_bay_layout::BaySide,
        lengths: &[Option<f32>],
        toolbar: Option<&[crate::ToolbarItemSpec<'_>]>,
    ) -> SidebarFullDrawResult {
        let specs: Vec<crate::SidebarWidgetSpec<'_>> = self
            .widgets
            .iter()
            .enumerate()
            .map(|(i, kind)| crate::SidebarWidgetSpec {
                kind: *kind,
                length: lengths.get(i).copied().flatten().map(|px| {
                    tasty_bay_layout::StackLength::Fixed(tasty_type_geometry::length::LogicalPx(px))
                }),
                items: toolbar,
                n: None,
                tools_open: self.tools_open,
            })
            .collect();
        self.draw_stack(ui, side, &specs, true)
    }

    /// 위젯 한 건씩의 입력(종류·길이·도구 모음 항목·번호·열린 Tools)으로 그린다. `self.widgets`와 `self.tools_open`은
    /// 읽지 않는다. 머리 행의 접기 버튼은 어느 도구 모음에도 Collapse 항목이 없을 때만 그린다(Collapse 항목이 그
    /// 사이드바의 접기 버튼이 된다).
    pub fn draw_specs(
        &self,
        ui: &mut egui::Ui,
        side: tasty_bay_layout::BaySide,
        specs: &[crate::SidebarWidgetSpec<'_>],
    ) -> SidebarFullDrawResult {
        let collapse_item = specs.iter().any(|spec| {
            spec.kind == crate::BayWidget::Toolbar
                && spec.items.is_some_and(|items| {
                    items
                        .iter()
                        .any(|i| i.action == crate::ItemAction::Collapse)
                })
        });
        self.draw_stack(ui, side, specs, !collapse_item)
    }

    /// 개별 위젯과 머리 행의 접기 버튼을 지정해 그린다. 로고만 놓는 바는 버튼을 끈다.
    pub fn draw_stack(
        &self,
        ui: &mut egui::Ui,
        side: tasty_bay_layout::BaySide,
        specs: &[crate::SidebarWidgetSpec<'_>],
        header_collapse: bool,
    ) -> SidebarFullDrawResult {
        let mut sink = DrawSink::default();
        let scrolls = widgets::draw_stack(ui, side, self, specs, header_collapse, &mut sink);
        SidebarFullDrawResult {
            actions: sink.actions,
            resize_priority_hovered: sink.resize_priority_hovered,
            tooltips: sink.tooltips,
            scrolls,
            notifications: sink.notifications,
            workspaces: sink.workspaces,
        }
    }
}

/// 디자인의 ghost variant block button — 사이드바 좌측 정렬 버튼 공통 (Full
/// New Workspace / Tools / Plugins / Settings). 평소 subtext1 (text-secondary),
/// hover 시 text (text-primary) + overlay_hover 배경, pressed 시 overlay_active.
pub(super) fn draw_ghost_block_button(
    ui: &mut egui::Ui,
    th: &Theme,
    leading_icon: Option<icons::Icon>,
    label: &str,
) -> egui::Response {
    draw_ghost_block_item(ui, th, leading_icon, label, None)
}

/// 드롭다운 항목의 꼬리: 라벨 뒤 `chevronDown`과, 메뉴가 열렸는지.
#[derive(Debug, Clone, Copy)]
pub(super) struct DropdownTail {
    pub(super) open: bool,
}

/// [`draw_ghost_block_button`]에 드롭다운 꼬리를 더한 것. 꼬리가 있으면 행 끝에 `chevronDown`
/// (`toolbar-dropdown-glyph-size`)을 그리고, 메뉴가 열린 동안 누름 바탕과 hover 잉크로 그린다.
pub(super) fn draw_ghost_block_item(
    ui: &mut egui::Ui,
    th: &Theme,
    leading_icon: Option<icons::Icon>,
    label: &str,
    dropdown: Option<DropdownTail>,
) -> egui::Response {
    draw_ghost_block_item_with(ui, th, leading_icon, label, dropdown, None, 0)
}

/// [`draw_ghost_block_item`]에 고정 상태와 개수 배지를 더한 것. `look`이 있으면 포인터와 관계없이 그 상태의
/// 바탕과 잉크로 그린다. `count`가 0보다 크면 항목 끝(드롭다운이면 chevron 앞, `space-xs` 띄워)에 danger 배지를
/// 그린다.
pub(super) fn draw_ghost_block_item_with(
    ui: &mut egui::Ui,
    th: &Theme,
    leading_icon: Option<icons::Icon>,
    label: &str,
    dropdown: Option<DropdownTail>,
    look: Option<crate::ItemLook>,
    count: usize,
) -> egui::Response {
    use crate::ItemLook;
    let full_width = ui.available_width();
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(full_width, btn_height(th)), egui::Sense::CLICK);
    let open = dropdown.is_some_and(|tail| tail.open);
    let look = look.unwrap_or(if resp.is_pointer_button_down_on() || open {
        ItemLook::Press
    } else if resp.hovered() {
        ItemLook::Hover
    } else {
        ItemLook::Rest
    });
    match look {
        ItemLook::Press | ItemLook::Open => {
            ui.painter()
                .rect_filled(rect, 4.0, th.active_overlay.to_egui_premultiplied());
        }
        ItemLook::Hover => {
            ui.painter()
                .rect_filled(rect, 4.0, th.hover_overlay.to_egui_premultiplied());
        }
        ItemLook::Rest => {}
    }
    let color: egui::Color32 = if look == ItemLook::Rest {
        th.text_secondary().into()
    } else {
        th.text_primary().into()
    };
    let mut text_x = rect.min.x + 10.0;
    if let Some(icon) = leading_icon {
        let icon_size = 16.0;
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(text_x, rect.center().y - icon_size / 2.0),
            egui::vec2(icon_size, icon_size),
        );
        icon.image(icon_size, color).paint_at(ui, icon_rect);
        text_x = icon_rect.max.x + 8.0;
    }
    ui.painter().text(
        egui::pos2(text_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(th.sidebar_button_label_font_size.value()),
        color,
    );
    let chevron = dropdown.map(|_| paint_dropdown_chevron(ui, th, rect, color));
    if count > 0 {
        match chevron {
            Some(glyph) => {
                let label = count.to_string();
                let size = tasty_ui_widgets::badge_size(ui.painter(), th, &label);
                let min = egui::pos2(
                    glyph.left() - th.spacing_xs.value() - size.x,
                    rect.center().y - size.y / 2.0,
                );
                tasty_ui_widgets::paint_badge_at(
                    ui.painter(),
                    th,
                    min,
                    &label,
                    tasty_ui_widgets::BadgeVariant::Danger,
                );
            }
            None => paint_plugin_alert(ui, th, rect, count),
        }
    }
    resp
}

/// 드롭다운 항목 끝의 `chevronDown`. 항목 오른쪽 끝에서 sm 버튼의 가로 여백만큼 들여 세로 가운데에 그린다.
pub(super) fn paint_dropdown_chevron(
    ui: &egui::Ui,
    th: &Theme,
    item: egui::Rect,
    color: egui::Color32,
) -> egui::Rect {
    let size = th.toolbar_dropdown_glyph_size().value();
    let right = item.right() - tasty_ui_widgets::ControlSize::Sm.pad_x(th);
    let glyph = egui::Rect::from_min_size(
        egui::pos2(right - size, item.center().y - size / 2.0),
        egui::vec2(size, size),
    );
    icons::CHEVRON_DOWN.image(size, color).paint_at(ui, glyph);
    glyph
}

#[cfg(test)]
mod tests {
    /// 미확인 알림이 없는 요약.
    const NO_NOTIFICATIONS: tasty_ui_widgets::NotificationSummary<'static> =
        tasty_ui_widgets::NotificationSummary {
            counts: [0, 0, 0],
            label: "Notifications",
            tooltip: "Notifications",
            level_labels: ["Errors", "Warnings", "Info"],
            latest: None,
            open: false,
            hover: false,
        };

    use super::widgets::workspaces::{
        SectionSpan, resolve_drop_section, resolve_workspace_drop,
        should_scroll_to_active_workspace,
    };
    use super::*;

    fn test_theme() -> Theme {
        tasty_themes::mocha_fallback()
    }

    fn mock_ws(name: &str, is_active: bool) -> WorkspaceEntryView {
        WorkspaceEntryView {
            id: crate::test_id(name),
            closing: false,
            loading_since: None,
            name: name.to_string(),
            subtitle: String::new(),
            description: String::new(),
            busy_count: 0,
            completion_count: 0,
            needs_input_count: 0,
            attached: false,
            is_mirror: false,
            row_state: None,
            move_source: false,
            attach_refusal: None,
            is_active,
        }
    }

    fn mock_span(id: u32, end_y: f32, has_visible_rows: bool) -> SectionSpan {
        SectionSpan {
            id,
            end_y,
            header_rect: egui::Rect::from_min_size(
                egui::pos2(0.0, end_y - 26.0),
                egui::vec2(180.0, 26.0),
            ),
            card_range: 0..usize::from(has_visible_rows),
        }
    }

    #[test]
    fn resolve_drop_section_maps_cursor_to_sections() {
        // normal(행 있음, ~100) / Services(빈, ~150) / Archived(접힘, ~200).
        let spans = vec![
            mock_span(0, 100.0, true),
            mock_span(1, 150.0, false),
            mock_span(2, 200.0, false),
        ];
        assert_eq!(resolve_drop_section(&spans, 50.0).map(|s| s.id), Some(0));
        assert_eq!(resolve_drop_section(&spans, 120.0).map(|s| s.id), Some(1));
        assert_eq!(resolve_drop_section(&spans, 160.0).map(|s| s.id), Some(2));
        assert_eq!(resolve_drop_section(&spans, -10.0).map(|s| s.id), Some(0));
        assert_eq!(resolve_drop_section(&spans, 999.0).map(|s| s.id), Some(2));
        // 경계값: 섹션 간 gap 은 end_y 연속으로 다음 섹션에 귀속 (y == 이전 end_y).
        assert_eq!(resolve_drop_section(&spans, 100.0).map(|s| s.id), Some(1));
        assert!(
            !resolve_drop_section(&spans, 50.0)
                .unwrap()
                .card_range
                .is_empty()
        );
        assert!(
            resolve_drop_section(&spans, 120.0)
                .unwrap()
                .card_range
                .is_empty()
        );
    }

    #[test]
    fn resolve_drop_section_empty_spans_yields_none() {
        assert!(resolve_drop_section(&[], 42.0).is_none());
    }

    fn mock_cards(indices: &[usize]) -> Vec<(usize, egui::Rect)> {
        indices
            .iter()
            .enumerate()
            .map(|(row, &index)| {
                (
                    index,
                    egui::Rect::from_min_size(
                        egui::pos2(0.0, row as f32 * 20.0),
                        egui::vec2(180.0, 20.0),
                    ),
                )
            })
            .collect()
    }

    #[test]
    fn workspace_drop_downward_matches_guide_slot() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        let drop = resolve_workspace_drop(&cards, &[], 60.0);
        assert_eq!(drop.slot, Some(3));
        assert_eq!(drop.marker.unwrap().top(), cards[3].1.top() - 1.0);
        assert_eq!(drop.reorder_target(0), Some(2));
    }

    #[test]
    fn workspace_drop_own_adjacent_slots_are_noop() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 20.0).reorder_target(0),
            None
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 5.0).reorder_target(0),
            None
        );
    }

    #[test]
    fn workspace_drop_upward_first_and_last_controls() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 20.0).reorder_target(3),
            Some(1)
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 999.0).reorder_target(0),
            Some(3)
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], -5.0).reorder_target(2),
            Some(0)
        );
    }

    #[test]
    fn workspace_drop_every_guide_slot_matches_resulting_neighbors() {
        for count in 1..=8 {
            let ids: Vec<_> = (0..count).collect();
            let cards = mock_cards(&ids);
            for y in -5..=(count as i32 * 20 + 5) {
                let drop = resolve_workspace_drop(&cards, &[], y as f32);
                let slot = drop.slot.unwrap();
                let marker_y = if slot < count {
                    cards[slot].1.top() - 1.0
                } else {
                    cards[count - 1].1.bottom() + 1.0
                };
                assert_eq!(drop.marker.unwrap().top(), marker_y);
                for from in 0..count {
                    let mut actual = ids.clone();
                    if let Some(to) = drop.reorder_target(from) {
                        actual.remove(from);
                        actual.insert(to, from);
                    }
                    // Build the expected list by inserting at the guide's original gap,
                    // independently of the remove/insert final-index calculation.
                    let mut expected = Vec::new();
                    for gap in 0..=count {
                        if gap == slot {
                            expected.push(from);
                        }
                        if gap < count && gap != from {
                            expected.push(gap);
                        }
                    }
                    assert_eq!(actual, expected, "count={count} y={y} from={from}");
                }
            }
        }
    }

    #[test]
    fn workspace_drop_category_end_uses_only_its_section_cards() {
        let cards = mock_cards(&[0, 1, 2, 3]);
        let mut normal = mock_span(0, 50.0, true);
        normal.card_range = 0..2;
        let mut other = mock_span(1, 100.0, true);
        other.card_range = 2..4;
        let spans = [normal, other];
        let drop = resolve_workspace_drop(&cards, &spans, 45.0);
        assert_eq!(drop.category, Some(0));
        assert_eq!(drop.slot, Some(2));
        assert_eq!(drop.marker.unwrap().top(), cards[1].1.bottom() + 1.0);
        assert_eq!(drop.reorder_target(0), Some(1));
        assert!(drop.marker.unwrap().bottom() < spans[0].end_y);
    }

    #[test]
    fn workspace_drop_interleaved_global_indices_keep_local_adjacent_slots_noop() {
        let cards = mock_cards(&[0, 2, 4]);
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 20.0).reorder_target(0),
            None
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 40.0).reorder_target(2),
            None
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 60.0).reorder_target(0),
            Some(4)
        );
        assert_eq!(
            resolve_workspace_drop(&cards, &[], 0.0).reorder_target(4),
            Some(0)
        );
    }

    #[test]
    fn workspace_drop_empty_or_collapsed_section_anchors_to_its_header() {
        let cards = mock_cards(&[0, 1]);
        let mut visible = mock_span(0, 50.0, true);
        visible.card_range = 0..2;
        let mut empty = mock_span(1, 85.0, false);
        empty.card_range = 2..2;
        let spans = [visible, empty];
        let drop = resolve_workspace_drop(&cards, &spans, 60.0);
        assert_eq!(drop.category, Some(1));
        assert_eq!(drop.reorder_target(0), None);
        assert_eq!(
            drop.marker.unwrap().top(),
            spans[1].header_rect.bottom() + 1.0
        );
        let flat_empty = resolve_workspace_drop(&[], &[], 0.0);
        assert_eq!(flat_empty.reorder_target(0), None);
        assert!(flat_empty.marker.is_none());
    }

    #[test]
    fn should_scroll_to_active_workspace_skips_first_frame() {
        assert!(!should_scroll_to_active_workspace(None, Some(3)));
        assert!(!should_scroll_to_active_workspace(None, None));
    }

    #[test]
    fn should_scroll_to_active_workspace_skips_when_unchanged() {
        assert!(!should_scroll_to_active_workspace(Some(Some(3)), Some(3)));
        assert!(!should_scroll_to_active_workspace(Some(None), None));
    }

    #[test]
    fn should_scroll_to_active_workspace_triggers_on_change() {
        assert!(should_scroll_to_active_workspace(Some(Some(3)), Some(7)));
        assert!(should_scroll_to_active_workspace(Some(Some(3)), None));
        assert!(should_scroll_to_active_workspace(Some(None), Some(0)));
    }

    fn run_full(workspaces: Vec<WorkspaceEntryView>, switch_held: bool) -> Vec<SidebarFullAction> {
        let ctx = tasty_egui_theme::new_context();
        let mut out: Vec<SidebarFullAction> = Vec::new();
        let theme = test_theme();
        let kb = tasty_settings::KeybindingSettings::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::Panel::left("test_full").show(root_ui, |ui| {
                    let props = SidebarFullProps {
                        scope: crate::SidebarScope::MAIN,
                        work_area: crate::view::WorkAreaSide::Right,
                        widgets: &crate::DEFAULT_STACK,
                        theme: &theme,
                        kb: &kb,
                        workspaces: &workspaces,
                        categories: None,
                        drag: None,
                        notifications: &NO_NOTIFICATIONS,
                        tools_label: "Tools",
                        collapse_label: "Collapse",
                        plugins_label: "Plugins",
                        accounts_label: "Accounts",
                        settings_label: "Settings",
                        new_workspace_label: "New Workspace",
                        workspaces_heading: "WORKSPACES",
                        occupied_hover: "Held by another client",
                        mirror_hover: "Mirror of a remote workspace",
                        mirror_pill_label: "REMOTE",
                        plugin_alert: 0,
                        tools_open: false,
                        workspace_switch_held: switch_held,
                        category_switch_held: false,
                    };
                    out =
                        draw_full_sidebar_view(ui, &props, tasty_bay_layout::BaySide::Left).actions;
                })
            });
        })
        .textures_delta
        .clear();
        out
    }

    /// 로딩 중인 워크스페이스 "build-farm"을 둘째 행으로 그린 출력. 모션 감소로 키캡 페이드를 건너뛴다.
    fn loading_sidebar(switch_held: bool, active: bool) -> (egui::FullOutput, Theme) {
        let mut ws = mock_ws("build-farm", active);
        ws.loading_since = Some(tasty_utils::test_wait::ago(std::time::Duration::from_secs(
            1,
        )));
        let workspaces = vec![mock_ws("main", !active), ws];
        let theme = loading_theme();
        let output = loading_sidebar_frame(
            &tasty_egui_theme::new_context(),
            &theme,
            &workspaces,
            switch_held,
            egui::RawInput::default(),
        );
        (output, theme)
    }

    fn loading_theme() -> Theme {
        let mut theme = test_theme();
        theme.reduced_motion = true;
        theme
    }

    /// 같은 context 로 한 프레임을 그린다. 포인터를 실은 입력을 여러 번 넣어 hover 를 재현한다.
    fn loading_sidebar_frame(
        ctx: &egui::Context,
        theme: &Theme,
        workspaces: &[WorkspaceEntryView],
        switch_held: bool,
        input: egui::RawInput,
    ) -> egui::FullOutput {
        let kb = tasty_settings::KeybindingSettings::default();
        {
            let mut output = ctx.run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::Panel::left("test_loading_keycap").show(root_ui, |ui| {
                        let props = SidebarFullProps {
                            scope: crate::SidebarScope::MAIN,
                            work_area: crate::view::WorkAreaSide::Right,
                            widgets: &crate::DEFAULT_STACK,
                            theme,
                            kb: &kb,
                            workspaces,
                            categories: None,
                            drag: None,
                            notifications: &NO_NOTIFICATIONS,
                            tools_label: "Tools",
                            collapse_label: "Collapse",
                            plugins_label: "Plugins",
                            accounts_label: "Accounts",
                            settings_label: "Settings",
                            new_workspace_label: "New Workspace",
                            workspaces_heading: "WORKSPACES",
                            occupied_hover: "Held by another client",
                            mirror_hover: "Mirror of a remote workspace",
                            mirror_pill_label: "REMOTE",
                            plugin_alert: 0,
                            tools_open: false,
                            workspace_switch_held: switch_held,
                            category_switch_held: false,
                        };
                        let _view =
                            draw_full_sidebar_view(ui, &props, tasty_bay_layout::BaySide::Left);
                    })
                });
            });
            output.textures_delta.clear();
            output
        }
    }

    /// 시안 우선순위: 전환 키캡은 같은 칸의 스피너 위에 그린다(카드 점 칸).
    #[test]
    fn switch_keycap_paints_above_the_loading_spinner() {
        let (output, theme) = loading_sidebar(true, false);
        let (spinner, keycap) = tasty_ui_widgets::paint_order::spinner_and_keycap(&output, &theme);
        let (spinner, keycap) = (spinner.expect("spinner"), keycap.expect("keycap"));
        assert!(keycap > spinner, "{keycap} <= {spinner}");
    }

    /// 시안 LNB 받침은 bg-sidebar 위에 현재 행 채움을 겹친 색이다. 활성 카드의 점 칸은 사이드바 배경을
    /// 깐 뒤 같은 칸을 surface-active로 다시 칠한다. 비활성 카드는 투명 채움이라 사이드바 배경만 남는다.
    #[test]
    fn lnb_loading_bed_layers_the_row_fill_over_the_sidebar_background() {
        let slot = test_theme().workspace_dot_slot().value();
        for active in [true, false] {
            let (output, theme) = loading_sidebar(false, active);
            let shapes = tasty_ui_widgets::paint_order::flatten(&output);
            let beds: Vec<egui::Color32> = shapes
                .iter()
                .filter(|(_, r)| r.is_some_and(|r| (r.width() - slot).abs() < 0.01))
                .map(|(c, _)| *c)
                .collect();
            let sidebar = theme.bg_sidebar().to_egui();
            let row = theme.surface_active().to_egui();
            let at = beds
                .iter()
                .position(|c| *c == sidebar)
                .expect("sidebar bed");
            let next = beds.get(at + 1).copied();
            if active {
                assert_eq!(next, Some(row), "{beds:?}");
            } else {
                assert_eq!(next, Some(egui::Color32::TRANSPARENT), "{beds:?}");
            }
        }
    }

    /// 비활성 로딩 카드를 hover 하는 프레임. 첫 프레임에서 점 칸 받침 위치를 찾고, 그 가운데에 포인터를
    /// 둔 두 프레임을 더 그린다(egui 는 직전 프레임의 위젯 위치로 hover 를 정한다).
    fn hovered_loading_card(attached: bool) -> (egui::Context, egui::FullOutput, Theme) {
        let ctx = tasty_egui_theme::new_context();
        let theme = loading_theme();
        let mut ws = mock_ws("build-farm", false);
        ws.loading_since = Some(tasty_utils::test_wait::ago(std::time::Duration::from_secs(
            1,
        )));
        ws.attached = attached;
        let workspaces = vec![mock_ws("main", true), ws];
        let first =
            loading_sidebar_frame(&ctx, &theme, &workspaces, false, egui::RawInput::default());
        let slot = theme.workspace_dot_slot().value();
        let sidebar = theme.bg_sidebar().to_egui();
        let bed = tasty_ui_widgets::paint_order::flatten(&first)
            .into_iter()
            .find_map(|(c, r)| r.filter(|r| c == sidebar && (r.width() - slot).abs() < 0.01))
            .expect("loading bed");
        let mut output = first;
        for _ in 0..2 {
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(bed.center())],
                ..Default::default()
            };
            output = loading_sidebar_frame(&ctx, &theme, &workspaces, false, input);
        }
        (ctx, output, theme)
    }

    /// 시안 LNB 받침: hover 한 비활성 카드는 bg-sidebar 위에 overlay-hover 를 겹친 받침 위에 스피너를 그린다.
    /// hover 채움을 스피너 뒤에 카드 전체로 덮으면 스피너 호까지 흐려진다.
    #[test]
    fn hovered_inactive_card_puts_the_hover_fill_under_the_loading_spinner() {
        let (_ctx, output, theme) = hovered_loading_card(false);
        let shapes = tasty_ui_widgets::paint_order::flatten(&output);
        let slot = theme.workspace_dot_slot().value();
        let sidebar = theme.bg_sidebar().to_egui();
        let hover = theme.hover_overlay.to_egui_premultiplied();
        let beds: Vec<egui::Color32> = shapes
            .iter()
            .filter(|(_, r)| r.is_some_and(|r| (r.width() - slot).abs() < 0.01))
            .map(|(c, _)| *c)
            .collect();
        let at = beds
            .iter()
            .position(|c| *c == sidebar)
            .expect("sidebar bed");
        assert_eq!(beds.get(at + 1).copied(), Some(hover), "{beds:?}");
        let (spinner, _) = tasty_ui_widgets::paint_order::spinner_and_keycap(&output, &theme);
        let spinner = spinner.expect("spinner");
        let bed = shapes
            .iter()
            .find_map(|(c, r)| r.filter(|r| *c == sidebar && (r.width() - slot).abs() < 0.01))
            .expect("bed rect");
        // 같은 색의 1px 구분선 등은 제외하고 스피너 칸을 덮는 hover 채움만 본다.
        let over_slot = shapes
            .iter()
            .rposition(|(c, r)| *c == hover && r.is_some_and(|r| r.contains(bed.center())))
            .expect("hover fill");
        assert!(
            over_slot < spinner,
            "hover fill {over_slot} >= spinner {spinner}"
        );
    }

    /// 카드 전체가 클릭 위젯이므로 점유 점 툴팁 영역은 카드 응답 뒤에 등록해야 hover 된다.
    #[test]
    fn the_occupied_dot_tooltip_area_is_hovered_on_a_card() {
        let (ctx, _output, _theme) = hovered_loading_card(true);
        let card = crate::SidebarScope::MAIN.card_id(crate::test_id("build-farm"));
        assert!(ctx.read_response(card).is_some_and(|r| r.hovered()));
        assert!(
            ctx.read_response(card.with("occupied_dot"))
                .is_some_and(|r| r.hovered())
        );
    }

    /// 그려진 글자와 왼쪽 x. 숫자와 이름의 위치를 비교한다.
    fn painted_texts(output: &egui::FullOutput) -> Vec<(String, f32)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.pos.x)),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    fn x_of(texts: &[(String, f32)], text: &str) -> f32 {
        texts
            .iter()
            .find(|(t, _)| t == text)
            .unwrap_or_else(|| panic!("{text} not painted: {texts:?}"))
            .1
    }

    #[test]
    fn a_retiring_row_does_not_paint_over_its_live_neighbor() {
        let mut retiring = mock_ws("retiring", false);
        retiring.closing = true;
        let rows = [retiring, mock_ws("neighbor", true)];
        let output = counted_frame(
            &tasty_egui_theme::new_context(),
            &rows,
            egui::RawInput::default(),
        );
        let labels = painted_texts(&output);
        assert!(labels.iter().any(|(text, _)| text == "neighbor"));
        assert!(!labels.iter().any(|(text, _)| text == "retiring"));
    }

    fn counted_ws(name: &str, busy_count: usize) -> WorkspaceEntryView {
        WorkspaceEntryView {
            busy_count,
            subtitle: format!("{name}-sub"),
            description: format!("{name}-desc"),
            is_mirror: true,
            row_state: None,
            ..mock_ws(name, false)
        }
    }

    fn counted_frame(
        ctx: &egui::Context,
        workspaces: &[WorkspaceEntryView],
        input: egui::RawInput,
    ) -> egui::FullOutput {
        loading_sidebar_frame(ctx, &test_theme(), workspaces, false, input)
    }

    #[test]
    fn a_zero_row_paints_no_numeral_and_a_counted_row_paints_it_before_the_name() {
        let workspaces = [counted_ws("quiet", 0), counted_ws("busy", 3)];
        let ctx = tasty_egui_theme::new_context();
        let output = counted_frame(&ctx, &workspaces, egui::RawInput::default());
        let texts = painted_texts(&output);
        for quiet in ["0", "1"] {
            assert!(!texts.iter().any(|(t, _)| t == quiet), "{texts:?}");
        }
        let theme = test_theme();
        let card = ctx
            .read_response(crate::SidebarScope::MAIN.card_id(workspaces[1].id))
            .expect("card");
        let numeral = x_of(&texts, "3");
        assert_eq!(
            numeral,
            card.rect.min.x
                + theme.workspace_row_padding_x().value()
                + theme.workspace_dot_slot().value()
                + theme.workspace_running_count_gap().value()
        );
        assert!(numeral < x_of(&texts, "busy"));
    }

    #[test]
    fn body_lines_share_the_name_x_and_only_an_overflow_row_moves() {
        let workspaces = [
            counted_ws("zero", 0),
            counted_ws("one", 1),
            counted_ws("nine", 99),
            counted_ws("over", 100),
        ];
        let output = counted_frame(
            &tasty_egui_theme::new_context(),
            &workspaces,
            egui::RawInput::default(),
        );
        let texts = painted_texts(&output);
        for name in ["zero", "one", "nine", "over"] {
            let x = x_of(&texts, name);
            assert_eq!(x, x_of(&texts, &format!("{name}-sub")), "{name} subtitle");
            assert_eq!(
                x,
                x_of(&texts, &format!("{name}-desc")),
                "{name} description"
            );
        }
        assert_eq!(x_of(&texts, "zero"), x_of(&texts, "one"));
        assert_eq!(x_of(&texts, "zero"), x_of(&texts, "nine"));
        assert!(x_of(&texts, "over") > x_of(&texts, "zero"), "{texts:?}");
        assert_eq!(x_of(&texts, "99+"), x_of(&texts, "99"));
    }

    /// 숫자 칸 위에 포인터를 두고 눌렀다 뗀다. 칸 위치는 첫 프레임의 글자 위치로 찾는다.
    fn on_the_numeral(
        workspaces: &[WorkspaceEntryView],
        press: bool,
    ) -> (egui::Context, Vec<SidebarFullAction>) {
        let ctx = tasty_egui_theme::new_context();
        let first = counted_frame(&ctx, workspaces, egui::RawInput::default());
        let texts = painted_texts(&first);
        let (_, x) = texts
            .iter()
            .find(|(t, _)| t == "3")
            .expect("numeral painted");
        let card = ctx
            .read_response(crate::SidebarScope::MAIN.card_id(workspaces[0].id))
            .expect("card");
        let at = egui::pos2(*x + 1.0, card.rect.min.y + 6.0);
        let mut events = vec![vec![egui::Event::PointerMoved(at)], vec![]];
        if press {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            events.push(vec![button(true)]);
            events.push(vec![button(false)]);
        }
        let theme = test_theme();
        let kb = tasty_settings::KeybindingSettings::default();
        let mut actions = Vec::new();
        for events in events {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::Panel::left("test_loading_keycap").show(root_ui, |ui| {
                        let props = counted_props(&theme, &kb, workspaces, None);
                        actions.extend(
                            draw_full_sidebar_view(ui, &props, tasty_bay_layout::BaySide::Left)
                                .actions,
                        );
                    })
                });
            })
            .textures_delta
            .clear();
        }
        (ctx, actions)
    }

    fn counted_props<'a>(
        theme: &'a Theme,
        kb: &'a tasty_settings::KeybindingSettings,
        workspaces: &'a [WorkspaceEntryView],
        drag: Option<DragSnapshot>,
    ) -> SidebarFullProps<'a> {
        SidebarFullProps {
            scope: crate::SidebarScope::MAIN,
            work_area: crate::view::WorkAreaSide::Right,
            widgets: &crate::DEFAULT_STACK,
            theme,
            kb,
            workspaces,
            categories: None,
            drag,
            notifications: &NO_NOTIFICATIONS,
            tools_label: "Tools",
            collapse_label: "Collapse",
            plugins_label: "Plugins",
            accounts_label: "Accounts",
            settings_label: "Settings",
            new_workspace_label: "New Workspace",
            workspaces_heading: "WORKSPACES",
            occupied_hover: "Held by another client",
            mirror_hover: "Mirror of a remote workspace",
            mirror_pill_label: "REMOTE",
            plugin_alert: 0,
            tools_open: false,
            workspace_switch_held: false,
            category_switch_held: false,
        }
    }

    #[test]
    fn the_drag_ghost_paints_the_name_without_the_numeral() {
        let workspaces = [counted_ws("busy", 3)];
        let (theme, kb) = (test_theme(), tasty_settings::KeybindingSettings::default());
        let ctx = tasty_egui_theme::new_context();
        let at = egui::pos2(40.0, 120.0);
        let mut output = None;
        let frames = [
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        ];
        for events in frames {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            output = Some({
                let mut output = ctx.run_pass(input, |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::Panel::left("test_drag_ghost").show(root_ui, |ui| {
                            let drag = DragSnapshot {
                                ws_idx: 0,
                                current_y: at.y,
                            };
                            let props = counted_props(&theme, &kb, &workspaces, Some(drag));
                            drop(draw_full_sidebar_view(
                                ui,
                                &props,
                                tasty_bay_layout::BaySide::Left,
                            ));
                        })
                    });
                });
                output.textures_delta.clear();
                output
            });
        }
        let texts = painted_texts(&output.expect("frame ran"));
        let count = |text: &str| texts.iter().filter(|(t, _)| t == text).count();
        assert_eq!(count("busy"), 2, "card and ghost: {texts:?}");
        assert_eq!(count("3"), 1, "card only: {texts:?}");
    }

    #[test]
    fn the_numeral_ink_follows_the_row_state() {
        let theme = test_theme();
        let workspaces = [
            counted_ws("rest", 3),
            WorkspaceEntryView {
                is_active: true,
                ..counted_ws("selected", 4)
            },
        ];
        let output = counted_frame(
            &tasty_egui_theme::new_context(),
            &workspaces,
            egui::RawInput::default(),
        );
        assert_eq!(painted_color(&output, "3"), theme.text_muted().to_egui());
        assert_eq!(
            painted_color(&output, "4"),
            theme.text_on_active().to_egui()
        );
    }

    fn painted_color(output: &egui::FullOutput, wanted: &str) -> egui::Color32 {
        fn walk(shape: &egui::Shape, wanted: &str) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == wanted => {
                    Some(text.fallback_color)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, wanted)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|c| walk(&c.shape, wanted))
            .unwrap_or_else(|| panic!("{wanted} not painted"))
    }

    #[test]
    fn the_tooltip_states_the_exact_count_past_the_overflow_notation() {
        let text = card_status::running_count_tooltip(128);
        assert!(text.contains("128"), "{text}");
        assert!(!text.contains("99+"), "{text}");
    }

    #[test]
    fn the_tooltip_zone_covers_the_numeral_and_leaves_the_row_click_alone() {
        let workspaces = [mock_ws_busy("busy", 3)];
        let (ctx, _) = on_the_numeral(&workspaces, false);
        let card = crate::SidebarScope::MAIN.card_id(workspaces[0].id);
        assert!(ctx.read_response(card).is_some_and(|r| r.hovered()));
        assert!(
            ctx.read_response(card.with("running_count"))
                .is_some_and(|r| r.hovered())
        );
        let (_, actions) = on_the_numeral(&workspaces, true);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, SidebarFullAction::WorkspaceClicked(0))),
            "click on the numeral must still switch the workspace"
        );
    }

    #[test]
    fn a_zero_row_registers_no_tooltip_zone() {
        let ctx = tasty_egui_theme::new_context();
        let workspaces = [mock_ws_busy("quiet", 0)];
        drop(counted_frame(&ctx, &workspaces, egui::RawInput::default()));
        let card = crate::SidebarScope::MAIN.card_id(workspaces[0].id);
        assert!(ctx.read_response(card).is_some());
        assert!(ctx.read_response(card.with("running_count")).is_none());
    }

    fn mock_ws_busy(name: &str, busy_count: usize) -> WorkspaceEntryView {
        WorkspaceEntryView {
            busy_count,
            ..mock_ws(name, false)
        }
    }

    #[test]
    fn full_view_no_input_yields_no_actions() {
        let ws = vec![mock_ws("Default", true)];
        let actions = run_full(ws, false);
        assert!(actions.is_empty(), "expected no actions, got {actions:?}");
    }

    #[test]
    fn full_view_renders_many_without_panic() {
        let ws: Vec<_> = (0..10)
            .map(|i| mock_ws(&format!("ws-{i}"), i == 0))
            .collect();
        let actions = run_full(ws, false);
        assert!(actions.is_empty());
    }

    #[test]
    fn mirror_indicator_renders_without_panic() {
        // mirror·점유·알림이 함께 있는 행도 렌더링한다.
        let mut mirror = mock_ws("infra", false);
        mirror.is_mirror = true;
        let mut mirror_busy = mock_ws("data-pipeline", true);
        mirror_busy.is_mirror = true;
        mirror_busy.busy_count = 2;
        mirror_busy.completion_count = 3;
        mirror_busy.needs_input_count = 1;
        mirror_busy.attached = true;
        let ws = vec![mock_ws("main", false), mirror, mirror_busy];
        assert!(run_full(ws, false).is_empty());
    }

    #[test]
    fn full_view_switch_overlay_held_renders_keycaps_without_panic() {
        // 설정 슬롯을 넘는 워크스페이스까지 포함해 키캡·기본 표시를 함께 확인한다.
        let ws: Vec<_> = (0..11)
            .map(|i| mock_ws(&format!("ws-{i}"), i == 1))
            .collect();
        let actions = run_full(ws, true);
        assert!(actions.is_empty());
    }

    #[test]
    fn full_view_renders_subtitle_and_description_hierarchy_without_panic() {
        // title + subtitle + description (long, to exercise the 2-line clamp +
        // single-line ellipsis paths) must lay out without panicking.
        let long_desc = "This is a deliberately long workspace description that \
            should wrap onto multiple lines and then be clamped to at most two \
            rows with a trailing ellipsis by the description renderer.";
        let ws = vec![
            WorkspaceEntryView {
                id: 1,
                closing: false,
                loading_since: None,
                name: "A workspace name long enough to require single-line ellipsis".into(),
                subtitle: "a subtitle label that is also fairly long for ellipsis".into(),
                description: long_desc.into(),
                busy_count: 0,
                completion_count: 150,
                needs_input_count: 0,
                attached: false,
                is_mirror: false,
                row_state: None,
                move_source: false,
                attach_refusal: None,
                is_active: true,
            },
            WorkspaceEntryView {
                id: 2,
                closing: false,
                loading_since: None,
                name: "title only".into(),
                subtitle: String::new(),
                description: String::new(),
                busy_count: 0,
                completion_count: 0,
                needs_input_count: 0,
                attached: false,
                is_mirror: false,
                row_state: None,
                move_source: false,
                attach_refusal: None,
                is_active: false,
            },
            WorkspaceEntryView {
                id: 3,
                closing: false,
                loading_since: None,
                name: "title + description".into(),
                subtitle: String::new(),
                description: "short desc".into(),
                busy_count: 0,
                completion_count: 0,
                needs_input_count: 0,
                attached: false,
                is_mirror: false,
                row_state: None,
                move_source: false,
                attach_refusal: None,
                is_active: false,
            },
        ];
        let actions = run_full(ws, false);
        assert!(actions.is_empty());
    }

    fn run_full_grouped(
        sections: Vec<CategorySectionView>,
        workspaces: Vec<WorkspaceEntryView>,
        switch_held: bool,
    ) -> Vec<SidebarFullAction> {
        let ctx = tasty_egui_theme::new_context();
        let mut out: Vec<SidebarFullAction> = Vec::new();
        let theme = test_theme();
        let kb = tasty_settings::KeybindingSettings::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::Panel::left("test_full_grouped").show(root_ui, |ui| {
                    let props = SidebarFullProps {
                        scope: crate::SidebarScope::MAIN,
                        work_area: crate::view::WorkAreaSide::Right,
                        widgets: &crate::DEFAULT_STACK,
                        theme: &theme,
                        kb: &kb,
                        workspaces: &workspaces,
                        categories: Some(&sections),
                        drag: None,
                        notifications: &NO_NOTIFICATIONS,
                        tools_label: "Tools",
                        collapse_label: "Collapse",
                        plugins_label: "Plugins",
                        accounts_label: "Accounts",
                        settings_label: "Settings",
                        new_workspace_label: "New Workspace",
                        workspaces_heading: "WORKSPACES",
                        occupied_hover: "Held by another client",
                        mirror_hover: "Mirror of a remote workspace",
                        mirror_pill_label: "REMOTE",
                        plugin_alert: 0,
                        tools_open: false,
                        workspace_switch_held: switch_held,
                        category_switch_held: false,
                    };
                    out =
                        draw_full_sidebar_view(ui, &props, tasty_bay_layout::BaySide::Left).actions;
                })
            });
        })
        .textures_delta
        .clear();
        out
    }

    #[test]
    fn full_view_grouped_renders_sections_without_panic() {
        let workspaces = vec![mock_ws("a", true), mock_ws("b", false), mock_ws("c", false)];
        let sections = vec![
            CategorySectionView {
                id: 0,
                label: "WORKSPACES".into(),
                collapsed: false,
                entries: vec![(0, mock_ws("a", true)), (1, mock_ws("b", false))],
            },
            CategorySectionView {
                id: 1,
                label: "Services".into(),
                collapsed: true,
                entries: vec![(2, mock_ws("c", false))],
            },
            CategorySectionView {
                id: 2,
                label: "Archived".into(),
                collapsed: false,
                entries: vec![],
            },
        ];
        let actions = run_full_grouped(sections, workspaces, false);
        assert!(actions.is_empty(), "expected no actions, got {actions:?}");
    }

    #[test]
    fn grouped_switch_overlay_local_index_paths_do_not_panic() {
        // 활성 카테고리의 로컬 인덱스로만 키캡을 표시한다.
        let workspaces = vec![
            mock_ws("a", false),
            mock_ws("b", false),
            mock_ws("c", false),
            mock_ws("d", true),
        ];
        let sections = vec![
            CategorySectionView {
                id: 0,
                label: "WORKSPACES".into(),
                collapsed: false,
                entries: vec![(0, mock_ws("a", false)), (1, mock_ws("b", false))],
            },
            CategorySectionView {
                id: 1,
                label: "Services".into(),
                collapsed: false,
                entries: vec![(2, mock_ws("c", false)), (3, mock_ws("d", true))],
            },
        ];
        let full = run_full_grouped(sections, workspaces, true);
        assert!(full.is_empty(), "expected no actions, got {full:?}");
    }

    /// 같은 패스에 범위가 다른 사이드바 둘을 나란히 그리면 카드 hover, 활성 행 추적, 앵커가 섞이지 않는다.
    #[test]
    fn two_scopes_in_one_pass_keep_their_own_hover_active_track_and_anchors() {
        let (theme, kb) = (test_theme(), tasty_settings::KeybindingSettings::default());
        let first = [mock_ws("a", true), mock_ws("b", false)];
        let second = [mock_ws("a", false), mock_ws("b", true)];
        let scopes = [crate::SidebarScope("left"), crate::SidebarScope("right")];
        let ctx = tasty_egui_theme::new_context();
        let frame = |ctx: &egui::Context, pointer: Option<egui::Pos2>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events: pointer
                    .map(|at| vec![egui::Event::PointerMoved(at)])
                    .unwrap_or_default(),
                ..Default::default()
            };
            // 앵커는 그린 패스 안에서만 읽힌다. 두 범위와 본체 범위의 접기 버튼 자리를 돌려준다.
            let mut anchors = [None; 3];
            ctx.run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        for (x, (scope, ws)) in [
                            (0.0, (scopes[0], &first[..])),
                            (400.0, (scopes[1], &second[..])),
                        ] {
                            let rect = egui::Rect::from_min_size(
                                egui::pos2(x, 0.0),
                                egui::vec2(212.0, 600.0),
                            );
                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                            let props = SidebarFullProps {
                                scope,
                                ..counted_props(&theme, &kb, ws, None)
                            };
                            let _view = draw_full_sidebar_view(
                                &mut child,
                                &props,
                                tasty_bay_layout::BaySide::Left,
                            );
                        }
                    })
                });
                anchors = [
                    crate::SidebarAnchor::Collapse.rect_in(ctx, scopes[0]),
                    crate::SidebarAnchor::Collapse.rect_in(ctx, scopes[1]),
                    crate::SidebarAnchor::Collapse.rect(ctx),
                ];
            })
            .textures_delta
            .clear();
            anchors
        };
        frame(&ctx, None);
        let left_card = ctx
            .read_response(scopes[0].card_id(first[0].id))
            .expect("left card")
            .rect;
        frame(&ctx, Some(left_card.center()));
        let anchors = frame(&ctx, Some(left_card.center()));
        let hovered = |scope: crate::SidebarScope| {
            ctx.read_response(scope.card_id(first[0].id))
                .is_some_and(|r| r.hovered())
        };
        assert!(hovered(scopes[0]));
        assert!(
            !hovered(scopes[1]),
            "the same workspace in the other scope is not hovered"
        );

        let track = |scope: crate::SidebarScope| {
            ctx.data(|d| {
                d.get_temp::<Option<usize>>(
                    scope.id().with("sidebar_workspace_active_scroll_track"),
                )
            })
        };
        assert_eq!(track(scopes[0]), Some(Some(0)));
        assert_eq!(track(scopes[1]), Some(Some(1)));

        let (left, right) = (anchors[0].expect("left"), anchors[1].expect("right"));
        assert!(left.max.x <= 212.0, "{left:?}");
        assert!(right.min.x >= 400.0, "{right:?}");
        assert!(anchors[2].is_none());
    }
}
