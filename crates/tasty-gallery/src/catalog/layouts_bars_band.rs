//! Layouts › Bars and widgets의 위젯 표본이 함께 쓰는 틀. 정본 키트 `bay.jsx`의 가로 바(`Bar` side top·bottom)와
//! 세로 사이드바 열(`WidgetColumn`·`Bar` side left·right), 정본 `DEFAULT_TOOLBAR`·`collapseItem`의 항목, 정본
//! `NOTIFS`·`NO_NOTIFS`의 알림 요약을 만든다.
//!
//! 가로 바의 안쪽은 본체와 같은 `tasty_sidebar::draw_bar_view`가, 세로 사이드바의 안쪽은 본체
//! `draw_full_sidebar_view`와 같은 위젯 목록 그리기에 위젯 길이·도구 모음 항목을 더한
//! `tasty_sidebar::SidebarFullProps::draw_with`가 그린다. 바탕·구분선은 `show_bay`·`paint_bay_separator`다.
//! 정본에서 길이를 주지 않은 위젯은 내용 길이다. 공용 뷰는 길이를 받으므로, 표본은 같은 공용 뷰를 보이지 않는
//! UI에 한 번 그려 내용 길이를 잰다.

use tasty_bay_layout::BaySide;
use tasty_sidebar::{
    BarProps, BarWidgetKind, BarWidgetSpec, BayWidget, ItemAction, SidebarAnchor, SidebarScope,
    ToolbarItemSpec, WorkAreaSide, bar_content_width, draw_bar_view, paint_bay_separator, show_bay,
};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{NotificationSummary, NotificationTone, TooltipPlacement};

use crate::catalog::components::chrome::sidebar::{self, SidebarSample};
use crate::i18n::t;

/// 정본 `NOTIFS.counts`(error 2, warning 1, info 14)와 `NOTIFS.latest`.
pub(crate) const COUNTS: [usize; 3] = [2, 1, 14];
pub(crate) const NONE_UNREAD: [usize; 3] = [0, 0, 0];
const LATEST_TITLE: &str = "Build failed: tasty-core";
const LATEST_TIME: &str = "2m";

/// 내용 길이를 잴 때 위젯에 주는 길이. 어느 표본 위젯보다 길어 라벨이 줄지 않는다.
const PROBE_LEN: LogicalPx = LogicalPx(2000.0);
/// 첫 프레임의 열 높이 어림. 다음 프레임부터는 위젯을 쌓은 내용의 끝을 잰 값을 쓴다.
pub(crate) const COLUMN_H_GUESS: LogicalPx = LogicalPx(300.0);

const PROBE_SCOPE: SidebarScope = SidebarScope("gallery.bars.probe");
const PROBE_BAR: &str = "probe";

/// 알림 요약 표본. `latest`면 정본 `NOTIFS.latest`(error, 제목, 2m)를 싣는다.
pub(crate) fn summary(
    counts: [usize; 3],
    latest: bool,
    open: bool,
) -> NotificationSummary<'static> {
    let any = counts.iter().any(|n| *n > 0);
    NotificationSummary {
        counts,
        label: t("notification_panel.window_title"),
        tooltip: if any {
            "Unread notifications by level"
        } else {
            t("notification_panel.no_unread")
        },
        level_labels: [
            t("notification_panel.errors"),
            t("notification_panel.warnings"),
            t("notification_panel.info"),
        ],
        latest: latest.then_some((NotificationTone::Error, LATEST_TITLE, LATEST_TIME)),
        open,
        hover: false,
    }
}

fn item(
    action: ItemAction,
    icon: tasty_icons::Icon,
    label: &'static str,
    dropdown: bool,
) -> ToolbarItemSpec<'static> {
    ToolbarItemSpec {
        action,
        icon,
        label,
        dropdown,
        count: 0,
        icon_only: false,
        look: None,
        unknown: false,
    }
}

/// 정본 `DEFAULT_TOOLBAR`의 Tools(드롭다운).
pub(crate) fn tools() -> ToolbarItemSpec<'static> {
    item(
        ItemAction::Tools,
        tasty_icons::TOOLS,
        t("sidebar.tools_button"),
        true,
    )
}

/// 정본 `DEFAULT_TOOLBAR`의 Plugins. `count`가 0보다 크면 danger Badge를 단다.
pub(crate) fn plugins(count: usize) -> ToolbarItemSpec<'static> {
    ToolbarItemSpec {
        count,
        ..item(
            ItemAction::Plugins,
            tasty_icons::PLUG,
            t("button.plugins"),
            false,
        )
    }
}

/// 정본 `DEFAULT_TOOLBAR`의 Accounts.
pub(crate) fn accounts() -> ToolbarItemSpec<'static> {
    item(
        ItemAction::Accounts,
        tasty_icons::USER,
        t("accounts_window.title"),
        false,
    )
}

/// 정본 `DEFAULT_TOOLBAR`의 Settings.
pub(crate) fn settings() -> ToolbarItemSpec<'static> {
    item(
        ItemAction::Settings,
        tasty_icons::SETTINGS,
        t("button.settings"),
        false,
    )
}

/// 정본 `collapseItem(side)`: 아이콘만 있는 항목. 글리프는 바가 접히는 변을 가리킨다.
pub(crate) fn collapse(side: BaySide) -> ToolbarItemSpec<'static> {
    ToolbarItemSpec {
        icon_only: true,
        ..item(
            ItemAction::Collapse,
            WorkAreaSide::facing(side).collapse_glyph(),
            t("sidebar.collapse_button"),
            false,
        )
    }
}

/// 정본 표본 항목 Git(드롭다운, gitBranch). 누름이 동작으로 이어지지 않는다.
pub(crate) fn git() -> ToolbarItemSpec<'static> {
    item(ItemAction::None, tasty_icons::GIT_BRANCH, "Git", true)
}

/// 정본 표본 항목 Palette(동작, search).
pub(crate) fn palette() -> ToolbarItemSpec<'static> {
    item(ItemAction::None, tasty_icons::SEARCH, "Palette", false)
}

/// 정본 `DEFAULT_TOOLBAR`(Tools·Plugins·Accounts·Settings).
pub(crate) fn default_toolbar(plugins_count: usize) -> [ToolbarItemSpec<'static>; 4] {
    [tools(), plugins(plugins_count), accounts(), settings()]
}

/// 가로 바에 놓을 위젯 하나. `length`가 `None`이면 정본 `Widget`처럼 내용 길이다. 길이는 UI 배율 안쪽 값이다.
#[derive(Clone, Copy)]
pub(crate) struct Slot<'a> {
    pub(crate) kind: BarWidgetKind,
    pub(crate) length: Option<LogicalPx>,
    pub(crate) items: &'a [ToolbarItemSpec<'a>],
}

impl<'a> Slot<'a> {
    pub(crate) const fn logo() -> Self {
        Self {
            kind: BarWidgetKind::Logo,
            length: None,
            items: &[],
        }
    }

    pub(crate) const fn notifications() -> Self {
        Self {
            kind: BarWidgetKind::Notifications,
            length: None,
            items: &[],
        }
    }

    pub(crate) const fn toolbar(items: &'a [ToolbarItemSpec<'a>]) -> Self {
        Self {
            kind: BarWidgetKind::Toolbar,
            length: None,
            items,
        }
    }

    pub(crate) const fn at(self, length: LogicalPx) -> Self {
        Self {
            length: Some(length),
            ..self
        }
    }
}

/// 보이지 않는 자식 UI. 공용 뷰를 그려 크기만 읽는다.
fn probe_ui(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    size: egui::Vec2,
) -> egui::Ui {
    let rect = egui::Rect::from_min_size(ui.max_rect().min, size);
    let mut probe = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("gallery.bars.probe", salt))
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center))
            .invisible(),
    );
    probe.set_clip_rect(rect);
    probe
}

/// 도구 모음 항목 하나의 폭. 항목 하나만 든 도구 모음을 보이지 않게 그려 앵커 사각형을 읽는다.
fn item_width(
    ui: &mut egui::Ui,
    th: &Theme,
    summary: &NotificationSummary<'_>,
    salt: (usize, usize),
    item: &ToolbarItemSpec<'_>,
) -> f32 {
    // 앵커는 동작별로 남으므로 재는 동안만 Settings 동작으로 바꾼다. 폭은 동작과 무관하다.
    let probe_item = [ToolbarItemSpec {
        action: ItemAction::Settings,
        ..*item
    }];
    let widgets = [BarWidgetSpec {
        kind: BarWidgetKind::Toolbar,
        length: PROBE_LEN.value(),
        items: &probe_item,
    }];
    let size = egui::vec2(bar_content_width(th, &widgets), th.band_height().value());
    let mut probe = probe_ui(ui, salt, size);
    drop(draw_bar_view(
        &mut probe,
        &BarProps {
            theme: th,
            scope: PROBE_SCOPE,
            bar: PROBE_BAR,
            work_area: WorkAreaSide::Below,
            widgets: &widgets,
            notifications: summary,
            open_tools: None,
        },
    ));
    SidebarAnchor::Settings
        .bar_rect(ui.ctx(), PROBE_SCOPE, PROBE_BAR, 0)
        .map_or(0.0, |r| r.width())
}

/// 위젯의 내용 길이(정본 `Widget`에 length가 없을 때). 공용 뷰가 위젯 안에 두는 여백까지 더한다.
pub(crate) fn content_length(
    ui: &mut egui::Ui,
    th: &Theme,
    summary: &NotificationSummary<'_>,
    index: usize,
    slot: &Slot<'_>,
) -> f32 {
    match slot.kind {
        // 로고: 가로 여백 space-sm 양쪽과 마크·워드마크.
        BarWidgetKind::Logo => {
            tasty_ui_widgets::brand::wordmark_size(
                ui,
                th,
                th.sidebar_logo_size,
                th.sidebar_wordmark_font_size,
                th.sidebar_wordmark_tracking(th.sidebar_wordmark_font_size),
            )
            .x + th.spacing_sm.value() * 2.0
        }
        // 알림: 위젯 여백 space-xs 양쪽과 1행 요약의 내용 폭.
        BarWidgetKind::Notifications => {
            let size = egui::vec2(PROBE_LEN.value(), th.band_height().value());
            let mut probe = probe_ui(ui, (index, usize::MAX), size);
            let (response, _) = tasty_ui_widgets::notification_summary_across(
                &mut probe,
                th,
                summary,
                TooltipPlacement::Bottom,
            );
            response.rect.width() + th.spacing_xs.value() * 2.0
        }
        // 도구 모음: 여백 space-xs 양쪽, 항목 폭, 항목 사이 toolbar-item-gap-inline.
        BarWidgetKind::Toolbar => {
            let widths: f32 = slot
                .items
                .iter()
                .enumerate()
                .map(|(j, it)| item_width(ui, th, summary, (index, j), it))
                .sum();
            let gaps = slot.items.len().saturating_sub(1) as f32;
            widths + gaps * th.toolbar_item_gap_inline().value() + th.spacing_xs.value() * 2.0
        }
    }
}

/// 위젯 목록의 길이를 정한다. 길이를 준 위젯은 UI 배율을 곱하고, 주지 않은 위젯은 내용 길이를 잰다.
pub(crate) fn resolve<'a>(
    ui: &mut egui::Ui,
    th: &Theme,
    summary: &NotificationSummary<'_>,
    slots: &[Slot<'a>],
) -> Vec<BarWidgetSpec<'a>> {
    slots
        .iter()
        .enumerate()
        .map(|(i, slot)| BarWidgetSpec {
            kind: slot.kind,
            length: slot.length.map_or_else(
                || content_length(ui, th, summary, i, slot),
                |l| l.value() * th.ui_zoom,
            ),
            items: slot.items,
        })
        .collect()
}

/// 가로 바 한 줄의 입력.
pub(crate) struct Band<'a> {
    pub(crate) scope: SidebarScope,
    /// 바 이름. 위젯 자식 id·스크롤 상태·앵커를 나눈다.
    pub(crate) bar: &'static str,
    /// 바가 선 변(Top·Bottom). 구분선과 툴팁은 작업 영역 쪽이다.
    pub(crate) side: BaySide,
    pub(crate) slots: &'a [Slot<'a>],
    pub(crate) summary: &'a NotificationSummary<'a>,
    /// 메뉴가 열린 Tools 항목을 든 위젯의 목록 위치.
    pub(crate) open_tools: Option<usize>,
}

/// `rect`에 가로 바를 그린다: 바탕 `bg-sidebar`, 작업 영역 쪽 1px 구분선, 공용 뷰가 그리는 위젯.
pub(crate) fn paint_band(
    ui: &mut egui::Ui,
    th: &Theme,
    rect: egui::Rect,
    band: &Band<'_>,
) -> tasty_sidebar::BarDrawResult {
    let widgets = resolve(ui, th, band.summary, band.slots);
    let props = BarProps {
        theme: th,
        scope: band.scope,
        bar: band.bar,
        work_area: WorkAreaSide::facing(band.side),
        widgets: &widgets,
        notifications: band.summary,
        open_tools: band.open_tools,
    };
    let result = show_bay(
        ui,
        egui::Id::unique(("gallery.bars.band", band.scope, band.bar)),
        None,
        rect,
        th.bg_sidebar().to_egui(),
        |ui| draw_bar_view(ui, &props),
    );
    paint_bay_separator(
        &ui.painter_at(rect),
        egui::emath::GuiRounding::round_ui(rect),
        WorkAreaSide::facing(band.side),
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
    result
}

/// 정본 `<div style={{ width, border: border-frame }}><Bar side=…/></div>`: 폭 `width`의 테두리 안에 가로 바 하나.
/// 바 사각형을 돌려준다.
pub(crate) fn framed_band(
    ui: &mut egui::Ui,
    th: &Theme,
    width: LogicalPx,
    band: &Band<'_>,
) -> egui::Rect {
    let border = th.border_width.value();
    let (frame, _) = ui.allocate_exact_size(
        egui::vec2(width.value(), th.band_height().value()) + egui::vec2(border, border) * 2.0,
        egui::Sense::hover(),
    );
    let bar = frame.shrink(border);
    drop(paint_band(ui, th, bar, band));
    frame_stroke(ui, th, frame);
    bar
}

/// 표본 액자의 1px `border-frame` 테두리.
pub(crate) fn frame_stroke(ui: &egui::Ui, th: &Theme, frame: egui::Rect) {
    ui.painter().rect_stroke(
        frame,
        0.0,
        egui::Stroke::new(th.border_width.value(), th.border_frame().to_egui()),
        egui::StrokeKind::Inside,
    );
}

/// 정본 `WidgetRow`: 바 높이 한 줄, 좌우 `band-pad-x`, 바탕 `bg-sidebar`, 테두리 `separator`. 폭은 내용이다.
/// 위젯 하나를 공용 가로 바 뷰로 그린다.
pub(crate) fn widget_row(
    ui: &mut egui::Ui,
    th: &Theme,
    scope: SidebarScope,
    bar: &'static str,
    slot: Slot<'_>,
    summary: &NotificationSummary<'_>,
) -> egui::Rect {
    let widgets = resolve(ui, th, summary, &[slot]);
    let border = th.border_width.value();
    let (frame, _) = ui.allocate_exact_size(
        egui::vec2(bar_content_width(th, &widgets), th.band_height().value())
            + egui::vec2(border, border) * 2.0,
        egui::Sense::hover(),
    );
    let inner = frame.shrink(border);
    let props = BarProps {
        theme: th,
        scope,
        bar,
        work_area: WorkAreaSide::Below,
        widgets: &widgets,
        notifications: summary,
        open_tools: None,
    };
    drop(show_bay(
        ui,
        egui::Id::unique(("gallery.bars.widget_row", scope, bar)),
        None,
        inner,
        th.bg_sidebar().to_egui(),
        |ui| draw_bar_view(ui, &props),
    ));
    ui.painter().rect_stroke(
        frame,
        0.0,
        egui::Stroke::new(border, th.separator.to_egui_premultiplied()),
        egui::StrokeKind::Inside,
    );
    inner
}

/// 세로 사이드바 열의 입력.
pub(crate) struct Column<'a> {
    pub(crate) scope: SidebarScope,
    pub(crate) side: BaySide,
    pub(crate) width: LogicalPx,
    pub(crate) widgets: &'a [BayWidget],
    /// `widgets`와 같은 순서의 위젯 길이(정본 값, UI 배율 안쪽). `None`이면 위젯이 제 길이를 쓴다.
    pub(crate) lengths: &'a [Option<LogicalPx>],
    /// 도구 모음 위젯의 항목. `None`이면 기본 세 항목이다.
    pub(crate) items: Option<&'a [ToolbarItemSpec<'a>]>,
    pub(crate) summary: &'a NotificationSummary<'a>,
    pub(crate) plugin_alert: usize,
    pub(crate) tools_open: bool,
}

/// `rect`에 세로 사이드바의 위젯을 위에서부터 그린다. 위젯을 쌓은 내용의 사각형을 돌려준다.
pub(crate) fn paint_column(
    ui: &mut egui::Ui,
    th: &Theme,
    rect: egui::Rect,
    column: &Column<'_>,
) -> egui::Rect {
    paint_column_scrolls(ui, th, rect, column).0
}

/// [`paint_column`]에 바가 세로로 스크롤하는지를 더해 돌려준다.
pub(crate) fn paint_column_scrolls(
    ui: &mut egui::Ui,
    th: &Theme,
    rect: egui::Rect,
    column: &Column<'_>,
) -> (egui::Rect, bool) {
    let workspaces = sidebar::flat_entries();
    // 정본 길이는 UI 배율 안쪽 값이라 배율을 곱해 공용 뷰에 준다(가로 바의 `resolve`와 같다).
    let lengths: Vec<Option<f32>> = column
        .lengths
        .iter()
        .map(|length| length.map(|l| l.value() * th.ui_zoom))
        .collect();
    let sample = SidebarSample {
        specs: None,
        widgets: column.widgets,
        lengths: &lengths,
        toolbar: column.items,
        notifications: column.summary,
        plugin_alert: column.plugin_alert,
        tools_open: column.tools_open,
    };
    let (result, content) = sidebar::sidebar_contents_with(
        ui,
        th,
        column.scope,
        column.side,
        rect,
        &workspaces,
        None,
        &sample,
    );
    (content, result.scrolls)
}

/// 위젯을 쌓은 내용 높이. 직전 프레임에 잰 값이고 첫 프레임은 어림이다.
pub(crate) fn column_height(ui: &egui::Ui, scope: SidebarScope) -> f32 {
    ui.data(|d| d.get_temp::<f32>(column_key(scope)))
        .unwrap_or(COLUMN_H_GUESS.value())
}

/// 이번 프레임에 잰 내용 높이를 다음 프레임의 [`column_height`]로 남긴다.
pub(crate) fn store_column_height(ui: &egui::Ui, scope: SidebarScope, height: f32) {
    ui.data_mut(|d| d.insert_temp(column_key(scope), height));
}

fn column_key(scope: SidebarScope) -> egui::Id {
    egui::Id::unique(("gallery.bars.column_h", scope))
}

/// 정본 `WidgetColumn`: 폭 `width`, 바탕 `bg-sidebar`, 테두리 `separator`, 높이는 위젯을 쌓은 내용이다.
/// 안쪽 사각형을 돌려준다.
pub(crate) fn widget_column(ui: &mut egui::Ui, th: &Theme, column: &Column<'_>) -> egui::Rect {
    let border = th.border_width.value();
    let height = column_height(ui, column.scope);
    let (frame, _) = ui.allocate_exact_size(
        egui::vec2(column.width.value(), height) + egui::vec2(border, border) * 2.0,
        egui::Sense::hover(),
    );
    let inner = frame.shrink(border);
    ui.painter()
        .rect_filled(inner, 0.0, th.bg_sidebar().to_egui());
    let content = paint_column(ui, th, inner, column);
    store_column_height(ui, column.scope, content.height());
    ui.painter().rect_stroke(
        frame,
        0.0,
        egui::Stroke::new(border, th.separator.to_egui_premultiplied()),
        egui::StrokeKind::Inside,
    );
    inner
}

/// 정본 `<div style={{ height, border: border-frame }}><Bar side=left·right width=…/></div>`: 높이 `height`의 테두리
/// 안에 세로 사이드바 하나. 구분선은 작업 영역 쪽이다. 바 사각형과 바가 세로로 스크롤하는지를 돌려준다.
pub(crate) fn framed_column(
    ui: &mut egui::Ui,
    th: &Theme,
    height: LogicalPx,
    column: &Column<'_>,
) -> (egui::Rect, bool) {
    let border = th.border_width.value();
    let (frame, _) = ui.allocate_exact_size(
        egui::vec2(column.width.value(), height.value()) + egui::vec2(border, border) * 2.0,
        egui::Sense::hover(),
    );
    let bar = frame.shrink(border);
    ui.painter()
        .rect_filled(bar, 0.0, th.bg_sidebar().to_egui());
    let (_, scrolls) = paint_column_scrolls(ui, th, bar, column);
    paint_bay_separator(
        &ui.painter_at(bar),
        bar,
        WorkAreaSide::facing(column.side),
        egui::Stroke::new(border, th.separator.to_egui_premultiplied()),
    );
    frame_stroke(ui, th, frame);
    (bar, scrolls)
}

/// 표본 캡션(정본 `cap`): mono micro, `text-muted`.
pub(crate) fn caption(ui: &mut egui::Ui, th: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .monospace()
            .size(th.font_size_micro.value())
            .color(th.text_muted()),
    );
}

/// 정본 View 하나: 세로 Stage 안에 이름과 표본 묶음. 묶음은 Stage 안쪽 여백과 테두리를 뺀 폭에서 줄을 바꾼다
/// (정본처럼 Stage 상자가 문서 칸을 넘지 않는다).
pub(crate) fn view(ui: &mut egui::Ui, th: &Theme, name: &str, body: impl FnOnce(&mut egui::Ui)) {
    use crate::catalog::spec;
    let key = spec::body_column_width_id();
    let saved: Option<f32> = ui.data(|d| d.get_temp(key));
    let inset = 2.0 * (th.spacing_xl.value() + th.border_width.value());
    let inner = (spec::body_column_width(ui) - inset).max(0.0);
    ui.data_mut(|d| d.insert_temp(key, inner));
    spec::stage(ui, th, spec::StageVariant::Column, |ui| {
        spec::column_cluster(ui, th, name, body);
    });
    ui.data_mut(|d| match saved {
        Some(width) => {
            d.insert_temp(key, width);
        }
        None => d.remove::<f32>(key),
    });
}
