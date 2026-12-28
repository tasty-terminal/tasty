//! 상단바·하단바의 공용 뷰: 위젯을 바 길이 방향(가로)으로 한 줄에 놓는다.
//!
//! 정본 키트 `bay.jsx`의 `Bar`(가로)·`BarSplit`·`Widget`·`LogoWidget`·`NotificationsWidget`·`Toolbar`·`ToolbarItem`을
//! 옮긴다. 바는 자기가 선 변을 모르고, 작업 영역 쪽 방향([`WorkAreaSide`])과 위젯 목록만 받는다. 앱 상태를 모르고
//! 사용자 동작을 돌려준다. 본체와 갤러리가 같은 함수를 쓴다.
//!
//! 바와 위젯은 키보드 포커스를 받지 않는다(포인터만, 정본 `bay.jsx` 머리).

use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::ControlSize;

use super::view::{SidebarScope, WorkAreaSide};

/// 가로 바에 놓을 수 있는 위젯. 워크스페이스 목록은 사이드바에만 놓는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarWidgetKind {
    Logo,
    Notifications,
    Toolbar,
}

impl BarWidgetKind {
    fn salt(self) -> &'static str {
        match self {
            Self::Logo => "tasty.logo",
            Self::Notifications => "tasty.notifications",
            Self::Toolbar => "tasty.toolbar",
        }
    }
}

/// 도구 모음 항목이 누르면 하는 일. 호출부가 동작으로 바꾼다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemAction {
    /// 도구 메뉴를 연다(드롭다운).
    Tools,
    Plugins,
    Accounts,
    Settings,
    /// 이 바를 접는다(아이콘만 있는 항목).
    Collapse,
    /// 앱이 모르는 항목과 표본 항목. 누름이 동작으로 이어지지 않는다.
    None,
}

/// 항목을 고정 상태로 그린다(갤러리의 상태 프레임). 본체는 쓰지 않고 실제 입력에서 상태가 나온다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemLook {
    Rest,
    Hover,
    Press,
    Open,
}

/// 도구 모음 항목 하나(정본 `ToolbarItem`).
#[derive(Debug, Clone, Copy)]
pub struct ToolbarItemSpec<'a> {
    pub action: ItemAction,
    pub icon: icons::Icon,
    pub label: &'a str,
    /// 드롭다운 항목이면 라벨 뒤에 `chevronDown`을 그린다.
    pub dropdown: bool,
    /// 0보다 크면 항목 끝(드롭다운 chevron 앞)에 danger Badge로 그린다.
    pub count: usize,
    /// 아이콘만 그리는 sm IconButton(Collapse). 라벨은 툴팁이다.
    pub icon_only: bool,
    /// 고정 상태. `None`이면 입력에서 정한다.
    pub look: Option<ItemLook>,
    /// 앱이 모르는 항목 id(정본 `unknown`): `unknownItem` 글리프의 아이콘 항목이고 라벨(툴팁)은 id다. 세로 바에서는
    /// 행 시작에 선다.
    pub unknown: bool,
}

/// 가로 바의 위젯 하나. `length`는 바 길이 방향의 논리 px(UI 배율을 곱한 값)이다.
#[derive(Debug, Clone, Copy)]
pub struct BarWidgetSpec<'a> {
    pub kind: BarWidgetKind,
    pub length: f32,
    /// 도구 모음 위젯의 항목. 다른 위젯은 비운다.
    pub items: &'a [ToolbarItemSpec<'a>],
}

/// 가로 바의 입력.
pub struct BarProps<'a> {
    pub theme: &'a Theme,
    /// 컨텍스트 상태의 ID 범위.
    pub scope: SidebarScope,
    /// 이 바의 이름(`"top"`·`"bottom"`). 위젯 자식 id, 스크롤 상태, 앵커 id를 바마다 나눈다.
    pub bar: &'static str,
    /// 작업 영역 쪽. 툴팁 방향과 구분선 자리를 정한다.
    pub work_area: WorkAreaSide,
    pub widgets: &'a [BarWidgetSpec<'a>],
    pub notifications: &'a tasty_ui_widgets::NotificationSummary<'a>,
    /// 메뉴가 열린 Tools 항목을 담은 위젯의 목록 위치. 그 항목만 열린 모양으로 그린다.
    pub open_tools: Option<usize>,
}

/// 가로 바가 돌려주는 사용자 동작.
#[derive(Debug, Clone, PartialEq)]
pub enum BarAction {
    About,
    Collapse,
    Plugins,
    Accounts,
    Settings,
    /// Tools 항목을 눌렀다. `widget`은 그 도구 모음의 목록 위치, `rect`는 항목 사각형이다.
    Tools {
        widget: usize,
        rect: egui::Rect,
    },
    /// 알림 요약을 눌렀다.
    Notifications(egui::Rect),
}

/// [`draw_bar_view`]의 결과.
#[derive(Debug, Default)]
pub struct BarDrawResult {
    pub actions: Vec<BarAction>,
    /// 실제 조작부(항목·알림 요약·스크롤바) 위에 포인터가 있는지. 창 가장자리 리사이즈보다 조작을 앞세운다.
    pub resize_priority_hovered: bool,
    /// 이번 패스에 작업 영역 쪽으로 띄워 보인 툴팁 사각형.
    pub tooltips: Vec<egui::Rect>,
    /// 위젯이 바보다 길어 가로 스크롤 영역을 만들었는지.
    pub scrolls: bool,
    /// 이번 패스에 보이게 그린 알림 요약의 사각형. 요약이 없거나 스크롤로 가려졌으면 `None`이다. 단축키가 요약을
    /// 누른 것과 같은 자리에 팝업을 열도록 호출부가 적어 둔다.
    pub notifications: Option<egui::Rect>,
}

/// 양 끝 여백과 위젯 사이 선을 포함한 내용 폭. 바보다 길면 바가 가로로 스크롤한다.
pub fn bar_content_width(th: &Theme, widgets: &[BarWidgetSpec<'_>]) -> f32 {
    let lengths: f32 = widgets.iter().map(|w| w.length).sum();
    let splits = widgets.len().saturating_sub(1) as f32 * th.border_width.value();
    th.band_pad_x().value() * 2.0 + lengths + splits
}

/// 위젯 목록의 자리(바 왼쪽 끝 기준 x 구간)와 위젯 사이 선의 x. 정본 `Bar`(가로)의 배치다.
pub fn bar_slots(th: &Theme, widgets: &[BarWidgetSpec<'_>]) -> (Vec<(f32, f32)>, Vec<f32>) {
    let split = th.border_width.value();
    let mut x = th.band_pad_x().value();
    let mut slots = Vec::with_capacity(widgets.len());
    let mut splits = Vec::new();
    for (i, widget) in widgets.iter().enumerate() {
        if i > 0 {
            splits.push(x);
            x += split;
        }
        slots.push((x, x + widget.length));
        x += widget.length;
    }
    (slots, splits)
}

/// 가로 바 위젯 하나가 말줄임 없이 그리는 내용 길이(이 Theme의 px). 상·하 바에 위젯을 새로 놓거나 옮길 때 시작
/// 길이를 정하는 쪽이 UI 배율 1 Theme으로 잰다. 도구 모음은 `items`를, 알림은 라벨 `notifications_label`과
/// 수준별 미확인 개수 `unread`(오류·경고·정보, 본체가 그리는 배지)를 잰다.
pub fn across_content_length(
    ui: &egui::Ui,
    th: &Theme,
    kind: BarWidgetKind,
    items: &[ToolbarItemSpec<'_>],
    notifications_label: &str,
    unread: [usize; 3],
) -> f32 {
    match kind {
        BarWidgetKind::Logo => {
            let mark = tasty_ui_widgets::brand::wordmark_size(
                ui,
                th,
                th.sidebar_logo_size,
                th.sidebar_wordmark_font_size,
                th.sidebar_wordmark_tracking(th.sidebar_wordmark_font_size),
            );
            th.spacing_sm.value() + mark.x
        }
        BarWidgetKind::Notifications => {
            th.spacing_xs.value() * 2.0
                + tasty_ui_widgets::notification_summary_across_width(
                    ui,
                    th,
                    notifications_label,
                    unread,
                )
        }
        BarWidgetKind::Toolbar => {
            let gap = th.toolbar_item_gap_inline().value();
            let natural: f32 = items
                .iter()
                .map(|item| {
                    let part = item_parts(ui, th, item);
                    part.fixed + part.label
                })
                .sum::<f32>()
                + gap * items.len().saturating_sub(1) as f32;
            th.spacing_xs.value() * 2.0 + natural
        }
    }
}

/// 가로 바의 안쪽을 그린다. `ui`의 남은 영역이 바 사각형이다(바탕·구분선은 [`crate::show_bay`]·
/// [`crate::paint_bay_separator`]가 그린다).
///
/// 위젯은 바 시작에서부터 놓고 내용 폭이 바보다 길면 가로로 스크롤한다. 위젯 사이 1px 선은 위아래로
/// `band-separator-inset`만큼 들인다. 위젯 안 내용이 길이보다 길면 위젯 끝에서 자른다.
pub fn draw_bar_view(ui: &mut egui::Ui, props: &BarProps<'_>) -> BarDrawResult {
    let th = props.theme;
    let bar = ui.available_rect_before_wrap();
    let content = bar_content_width(th, props.widgets);
    let mut result = BarDrawResult::default();
    let draw_at = |ui: &mut egui::Ui, origin: egui::Pos2, result: &mut BarDrawResult| {
        let content_rect =
            egui::Rect::from_min_size(origin, egui::vec2(content.max(bar.width()), bar.height()));
        ui.advance_cursor_after_rect(content_rect);
        draw_widgets(ui, props, origin, bar.height(), result);
    };
    if content > bar.width() {
        result.scrolls = true;
        // `ScrollArea`가 상태를 두는 id와 같다(`id_salt`의 값을 `IdSalt`로 감싼 뒤 `make_persistent_id`).
        let salt = egui::IdSalt::new(("bar_scroll", props.bar));
        let scroll_id = ui.make_persistent_id(salt);
        // egui 스크롤바는 키보드 포커스를 받는(`Sense::click_and_drag`) 위젯이라 숨기고, 포인터만 받는 손잡이를
        // 따로 그린다(R5). 휠 스크롤은 egui가 그대로 처리한다.
        egui::ScrollArea::horizontal()
            .id_salt(("bar_scroll", props.bar))
            .auto_shrink([false, false])
            .min_scrolled_width(0.0)
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                let origin = ui.max_rect().min;
                draw_at(ui, origin, &mut result);
            });
        let track = scroll_track(ui, scroll_id, bar, content);
        // 손잡이·트랙 위의 누름은 스크롤이다. 창 가장자리 리사이즈보다 앞세운다.
        result.resize_priority_hovered |= track.hovered() || track.dragged();
    } else {
        draw_at(ui, bar.min, &mut result);
    }
    result
}

/// 설정 창 Toolbars 미리보기: 상단바처럼 도구 모음 하나를 놓은 바의 안쪽을 그린다. 도구 모음 길이는 항목의 내용
/// 길이다. 앵커를 적지 않고 동작을 버린다(입력을 받지 않는 층에 그리는 것은 호출부다).
pub(crate) fn draw_preview_across(ui: &mut egui::Ui, th: &Theme, items: &[ToolbarItemSpec<'_>]) {
    let notifications = tasty_ui_widgets::NotificationSummary {
        counts: [0; 3],
        label: "",
        tooltip: "",
        level_labels: ["", "", ""],
        latest: None,
        open: false,
        hover: false,
    };
    let widgets = [preview_widget(ui, th, items)];
    let props = BarProps {
        theme: th,
        scope: SidebarScope::PREVIEW,
        bar: "preview",
        work_area: WorkAreaSide::Below,
        widgets: &widgets,
        notifications: &notifications,
        open_tools: None,
    };
    drop(draw_bar_view(ui, &props));
}

/// 미리보기 바의 도구 모음 위젯: 항목의 내용 길이.
fn preview_widget<'a>(
    ui: &egui::Ui,
    th: &Theme,
    items: &'a [ToolbarItemSpec<'a>],
) -> BarWidgetSpec<'a> {
    BarWidgetSpec {
        kind: BarWidgetKind::Toolbar,
        length: across_content_length(ui, th, BarWidgetKind::Toolbar, items, "", [0; 3]),
        items,
    }
}

/// 미리보기 바의 내용 폭(양 끝 여백 포함).
pub(crate) fn preview_across_width(
    ui: &egui::Ui,
    th: &Theme,
    items: &[ToolbarItemSpec<'_>],
) -> f32 {
    bar_content_width(th, &[preview_widget(ui, th, items)])
}

/// 넘친 가로 바의 스크롤 트랙과 손잡이(바 아래 끝 띠). 포인터만 받는다(키보드 포커스 없음). 손잡이를 끌면 잡은 점을
/// 포인터에 붙인 채 끈 만큼, 트랙을 누르면 그 자리가 손잡이 가운데가 되게 스크롤한다. 모양은 egui 스크롤바 스타일(`spacing.scroll`,
/// `visuals.widgets`)을 따른다. 새 위치는 다음 패스의 스크롤 영역이 읽는다.
fn scroll_track(
    ui: &mut egui::Ui,
    scroll_id: egui::Id,
    bar: egui::Rect,
    content: f32,
) -> egui::Response {
    let style = ui.spacing().scroll;
    let reach = style.bar_width + style.bar_outer_margin;
    let track = egui::Rect::from_min_max(egui::pos2(bar.left(), bar.bottom() - reach), bar.max);
    let response = ui.interact(
        track,
        scroll_id.with("track"),
        egui::Sense::CLICK | egui::Sense::DRAG,
    );
    let max_offset = (content - bar.width()).max(0.0);
    let mut state = egui::scroll_area::State::load(ui.ctx(), scroll_id).unwrap_or_default();
    let handle_w = (bar.width() / content * track.width())
        .max(style.handle_min_length)
        .min(track.width());
    let travel = (track.width() - handle_w).max(1.0);
    let handle_left = |offset: f32| track.left() + offset / max_offset.max(1.0) * travel;
    let mut offset = state.unclamped_offset().x.clamp(0.0, max_offset);
    // 손잡이를 잡은 점(손잡이 왼쪽 끝에서 잰 거리). 누른 점으로 판정한다. 드래그가 성립한 패스의 포인터는 이미
    // 움직였으므로 손잡이 끝을 잡고 조금 끌어도 트랙 누름으로 읽힐 수 있다.
    let grab_id = scroll_id.with("grab");
    let offset_at = |x: f32, grab: f32| {
        ((x - grab - track.left()) / travel * max_offset).clamp(0.0, max_offset)
    };
    if response.drag_started() || response.clicked() {
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(response.interact_pointer_pos());
        if let Some(origin) = origin {
            let left = handle_left(offset);
            let grab = if (left..=left + handle_w).contains(&origin.x) {
                origin.x - left
            } else {
                // 트랙을 눌렀다: 누른 자리가 손잡이 가운데가 되게 스크롤하고, 이어 끌면 가운데를 잡은 것으로 본다.
                offset = offset_at(origin.x, handle_w / 2.0);
                handle_w / 2.0
            };
            ui.data_mut(|d| d.insert_temp(grab_id, grab));
        }
    }
    if response.dragged()
        && let Some(pos) = response.interact_pointer_pos()
    {
        let grab = ui
            .data(|d| d.get_temp::<f32>(grab_id))
            .unwrap_or(handle_w / 2.0);
        offset = offset_at(pos.x, grab);
    }
    if offset != state.unclamped_offset().x {
        state.set_offset(egui::vec2(offset, state.unclamped_offset().y));
        state.store(ui.ctx(), scroll_id);
        ui.ctx().request_repaint();
    }
    let active = response.hovered() || response.dragged();
    let thickness = if active {
        style.bar_width
    } else {
        style.floating_width
    };
    let visuals = if response.is_pointer_button_down_on() {
        &ui.visuals().widgets.active
    } else if active {
        &ui.visuals().widgets.hovered
    } else {
        &ui.visuals().widgets.inactive
    };
    let bottom = bar.bottom() - style.bar_outer_margin;
    let handle = egui::Rect::from_min_max(
        egui::pos2(handle_left(offset), bottom - thickness),
        egui::pos2(handle_left(offset) + handle_w, bottom),
    );
    let opacity = if active {
        style.interact_handle_opacity
    } else {
        style.active_handle_opacity
    };
    let color = if style.foreground_color {
        visuals.fg_stroke.color
    } else {
        visuals.bg_fill
    };
    ui.painter()
        .rect_filled(handle, visuals.corner_radius, color.gamma_multiply(opacity));
    response
}

fn draw_widgets(
    ui: &mut egui::Ui,
    props: &BarProps<'_>,
    origin: egui::Pos2,
    height: f32,
    result: &mut BarDrawResult,
) {
    let th = props.theme;
    let (slots, splits) = bar_slots(th, props.widgets);
    let inset = th.band_separator_inset().value();
    let stroke = egui::Stroke::new(
        th.border_width.value(),
        th.separator.to_egui_premultiplied(),
    );
    for x in splits {
        let x = origin.x + x + th.border_width.value() / 2.0;
        ui.painter().vline(
            x,
            egui::Rangef::new(origin.y + inset, origin.y + height - inset),
            stroke,
        );
    }
    for (index, (widget, (start, end))) in props.widgets.iter().zip(slots).enumerate() {
        let slot = egui::Rect::from_min_max(
            egui::pos2(origin.x + start, origin.y),
            egui::pos2(origin.x + end, origin.y + height),
        );
        let slot = egui::emath::GuiRounding::round_ui(slot);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((props.bar, index, widget.kind.salt()))
                .max_rect(slot)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.set_clip_rect(slot.intersect(ui.clip_rect()));
        match widget.kind {
            BarWidgetKind::Logo => draw_logo(&mut child, th, result),
            BarWidgetKind::Notifications => draw_notifications(&mut child, props, result),
            BarWidgetKind::Toolbar => draw_toolbar(&mut child, props, index, widget.items, result),
        }
    }
}

/// 로고: 마크와 워드마크 한 줄, 가로 여백 `space-sm`, 바 높이 가운데(정본 `LogoWidget` 가로).
fn draw_logo(ui: &mut egui::Ui, th: &Theme, result: &mut BarDrawResult) {
    tasty_ui_widgets::hspace(ui, th.spacing_sm);
    let response = tasty_ui_widgets::brand::wordmark_button(ui, th);
    result.resize_priority_hovered |= response.hovered();
    if response.clicked() {
        result.actions.push(BarAction::About);
    }
}

/// 알림: 1행 요약, 위젯 여백 `space-xs`, 요약 자체의 가로선 없음(정본 `NotificationsWidget` 가로).
fn draw_notifications(ui: &mut egui::Ui, props: &BarProps<'_>, result: &mut BarDrawResult) {
    let th = props.theme;
    ui.spacing_mut().item_spacing.x = 0.0;
    tasty_ui_widgets::hspace(ui, th.spacing_xs);
    let room = (ui.available_width() - th.spacing_xs.value()).max(0.0);
    let (response, tip) = ui
        .allocate_ui_with_layout(
            egui::vec2(room, ui.available_height()),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                tasty_ui_widgets::notification_summary_across(
                    ui,
                    th,
                    props.notifications,
                    props.work_area.tooltip_placement(),
                )
            },
        )
        .inner;
    result.tooltips.extend(tip);
    result.resize_priority_hovered |= response.hovered();
    if ui.is_rect_visible(response.rect) {
        result.notifications = Some(response.rect);
    }
    if response.clicked() {
        result.actions.push(BarAction::Notifications(response.rect));
    }
}

/// 항목 하나의 고정 부분(아이콘·여백·꼬리)과 라벨 폭.
struct ItemParts {
    fixed: f32,
    label: f32,
    badge: egui::Vec2,
}

fn item_parts(ui: &egui::Ui, th: &Theme, item: &ToolbarItemSpec<'_>) -> ItemParts {
    if item.icon_only {
        return ItemParts {
            fixed: ControlSize::Sm.height(th),
            label: 0.0,
            badge: egui::Vec2::ZERO,
        };
    }
    let pad = ControlSize::Sm.pad_x(th);
    let gap = th.button_gap().value();
    let icon = th.icon_glyph_size_md.value();
    let label = label_galley(ui, th, item.label, f32::INFINITY).size().x;
    let badge = if item.count > 0 {
        tasty_ui_widgets::badge_size(ui.painter(), th, &item.count.to_string())
    } else {
        egui::Vec2::ZERO
    };
    let glyph = th.toolbar_dropdown_glyph_size().value();
    let tail = match (item.count > 0, item.dropdown) {
        (true, true) => badge.x + th.spacing_xs.value() + glyph,
        (true, false) => badge.x,
        (false, true) => glyph,
        (false, false) => 0.0,
    };
    let tail = if tail > 0.0 { gap + tail } else { 0.0 };
    ItemParts {
        fixed: pad * 2.0 + icon + gap + tail,
        label,
        badge,
    }
}

fn label_galley(
    ui: &egui::Ui,
    th: &Theme,
    label: &str,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        label.to_owned(),
        egui::TextFormat::simple(
            egui::FontId::proportional(ControlSize::Sm.font_size(th)),
            egui::Color32::PLACEHOLDER,
        ),
    );
    job.wrap = egui::text::TextWrapping {
        max_width,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

/// 도구 모음: 항목을 가로로 놓는다. 간격 `toolbar-item-gap-inline`, 여백 `space-xs`(정본 `Toolbar` 가로).
/// 모자라면 라벨이 먼저 줄어 말줄임되고 아이콘·개수·chevron은 크기를 지킨다. 그래도 넘치면 위젯 끝에서 잘린다.
fn draw_toolbar(
    ui: &mut egui::Ui,
    props: &BarProps<'_>,
    widget: usize,
    items: &[ToolbarItemSpec<'_>],
    result: &mut BarDrawResult,
) {
    let th = props.theme;
    let gap = th.toolbar_item_gap_inline().value();
    let pad = th.spacing_xs.value();
    let parts: Vec<ItemParts> = items.iter().map(|item| item_parts(ui, th, item)).collect();
    let natural: f32 = parts.iter().map(|p| p.fixed + p.label).sum::<f32>()
        + gap * items.len().saturating_sub(1) as f32;
    let room = ui.available_width() - pad * 2.0;
    // 넘친 만큼을 라벨 폭에 비례해 나눠 줄인다(정본 flex-shrink, 라벨만 줄어든다).
    let labels: f32 = parts.iter().map(|p| p.label).sum();
    let deficit = (natural - room).max(0.0);
    let rect = ui.available_rect_before_wrap();
    let mut x = rect.left() + pad;
    let y = rect.center().y;
    let height = ControlSize::Sm.height(th);
    for (item, part) in items.iter().zip(&parts) {
        let label = if labels > 0.0 {
            (part.label - deficit * part.label / labels).max(0.0)
        } else {
            0.0
        };
        let item_rect = egui::Rect::from_min_size(
            egui::pos2(x, y - height / 2.0),
            egui::vec2(part.fixed + label, height),
        );
        let open = item.action == ItemAction::Tools && props.open_tools == Some(widget);
        let response = draw_item(ui, props, item, part, item_rect, label, open, result);
        if let Some(anchor) = anchor_of(item.action) {
            anchor.record_in_bar(ui, props.scope, props.bar, widget, response.rect);
        }
        result.resize_priority_hovered |= response.hovered();
        if response.clicked() {
            match item.action {
                ItemAction::Tools => result.actions.push(BarAction::Tools {
                    widget,
                    rect: response.rect,
                }),
                ItemAction::Plugins => result.actions.push(BarAction::Plugins),
                ItemAction::Accounts => result.actions.push(BarAction::Accounts),
                ItemAction::Settings => result.actions.push(BarAction::Settings),
                ItemAction::Collapse => result.actions.push(BarAction::Collapse),
                ItemAction::None => {}
            }
        }
        x = item_rect.right() + gap;
    }
}

fn anchor_of(action: ItemAction) -> Option<crate::SidebarAnchor> {
    match action {
        ItemAction::Tools => Some(crate::SidebarAnchor::Tools),
        ItemAction::Plugins => Some(crate::SidebarAnchor::Plugins),
        ItemAction::Accounts => Some(crate::SidebarAnchor::Accounts),
        ItemAction::Settings => Some(crate::SidebarAnchor::Settings),
        ItemAction::Collapse => Some(crate::SidebarAnchor::Collapse),
        ItemAction::None => None,
    }
}

/// 항목 하나를 그린다. 포인터만 받는다(`Sense::CLICK`, 키보드 포커스 없음).
#[allow(clippy::too_many_arguments)] // 이유: 한 항목을 그릴 때 draw_toolbar가 이미 잰 몫(부분 폭·라벨 폭·열림)을 다시 재지 않고 넘긴다
fn draw_item(
    ui: &mut egui::Ui,
    props: &BarProps<'_>,
    item: &ToolbarItemSpec<'_>,
    part: &ItemParts,
    rect: egui::Rect,
    label_width: f32,
    open: bool,
    result: &mut BarDrawResult,
) -> egui::Response {
    let th = props.theme;
    // 미리보기는 그림이라 툴팁을 띄우지 않는다. 모르는 항목만은 미리보기에서도 hover에 id를 보인다(누름·포커스·앵커는
    // 미리보기 영역이 받지 않는다).
    let tip = props.scope != SidebarScope::PREVIEW || item.unknown;
    let response = ui.allocate_rect(rect, egui::Sense::CLICK);
    let look = item.look.unwrap_or(if open {
        ItemLook::Open
    } else if response.is_pointer_button_down_on() {
        ItemLook::Press
    } else if response.hovered() {
        ItemLook::Hover
    } else {
        ItemLook::Rest
    });
    if item.icon_only {
        let color = tasty_ui_widgets::paint_icon_button_state(
            ui.painter(),
            th,
            rect,
            tasty_ui_widgets::IconButtonState::ghost(
                look != ItemLook::Rest,
                matches!(look, ItemLook::Press | ItemLook::Open),
            ),
        );
        let glyph = ControlSize::Sm.icon_glyph(th);
        let icon = egui::Rect::from_center_size(rect.center(), egui::vec2(glyph, glyph));
        item.icon.image(glyph, color).paint_at(ui, icon);
        if tip {
            result
                .tooltips
                .extend(tasty_ui_widgets::hover_tooltip_toward(
                    ui,
                    th,
                    &response,
                    item.label,
                    props.work_area.tooltip_placement(),
                ));
        }
        return response;
    }
    let radius = th.button_radius().value();
    match look {
        ItemLook::Press | ItemLook::Open => {
            ui.painter()
                .rect_filled(rect, radius, th.active_overlay.to_egui_premultiplied());
        }
        ItemLook::Hover => {
            ui.painter()
                .rect_filled(rect, radius, th.hover_overlay.to_egui_premultiplied());
        }
        ItemLook::Rest => {}
    }
    let ink: egui::Color32 = if look == ItemLook::Rest {
        th.button_ghost_fg().into()
    } else {
        th.button_ghost_fg_hover().into()
    };
    let pad = ControlSize::Sm.pad_x(th);
    let gap = th.button_gap().value();
    let icon_size = th.icon_glyph_size_md.value();
    let icon = egui::Rect::from_min_size(
        egui::pos2(rect.left() + pad, rect.center().y - icon_size / 2.0),
        egui::vec2(icon_size, icon_size),
    );
    item.icon.image(icon_size, ink).paint_at(ui, icon);
    let text_x = icon.right() + gap;
    if label_width > 0.5 {
        let galley = label_galley(ui, th, item.label, label_width);
        ui.painter().galley(
            egui::pos2(text_x, rect.center().y - galley.size().y / 2.0),
            galley,
            ink,
        );
    }
    let mut tail_x = text_x + label_width + gap;
    if item.count > 0 {
        let badge = egui::Rect::from_min_size(
            egui::pos2(tail_x, rect.center().y - part.badge.y / 2.0),
            part.badge,
        );
        tasty_ui_widgets::paint_badge_at(
            ui.painter(),
            th,
            badge.min,
            &item.count.to_string(),
            tasty_ui_widgets::BadgeVariant::Danger,
        );
        tail_x = badge.right() + th.spacing_xs.value();
    }
    if item.dropdown {
        let size = th.toolbar_dropdown_glyph_size().value();
        let glyph = egui::Rect::from_min_size(
            egui::pos2(tail_x, rect.center().y - size / 2.0),
            egui::vec2(size, size),
        );
        icons::CHEVRON_DOWN.image(size, ink).paint_at(ui, glyph);
    }
    // 라벨이 줄어 말줄임되어도 이름을 읽을 수 있게, 아이콘 전용 항목처럼 작업 영역 쪽에 라벨 툴팁을 띄운다.
    if tip {
        result
            .tooltips
            .extend(tasty_ui_widgets::hover_tooltip_toward(
                ui,
                th,
                &response,
                item.label,
                props.work_area.tooltip_placement(),
            ));
    }
    response
}

#[cfg(test)]
#[path = "tests/bar_tests.rs"]
mod tests;
