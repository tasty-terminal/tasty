//! Appearance › Bars. 그리기는 공용 크레이트(`tasty_sidebar::bars_editor`)가 하고, 이 모듈은 초안 ↔ 그림 값 변환과
//! 조작 적용만 맡는다. 섹션은 초안을 해석 함수로 읽어 그리고, 사용자가 조작한 순간에만 그 조작을 초안의
//! `[bars]`에 쓴다. 조작하지 않으면 초안의 `[bars]`는 연 값 그대로다(R9).

use tasty_settings::{BarEdge, BarsSettings, LengthChoice, WidgetKind, WidgetLength};
use tasty_sidebar::bars_editor::{
    BarsAction, BarsFrame, BarsPaneProps, BarsPaneState, BarsView, draw_bars_pane,
};
use tasty_sidebar::{BarWidgetKind, WorkAreaSide};

use crate::i18n::t;
use crate::settings::Settings;

/// 상·하 바에 놓거나 옮긴 위젯의 내용 길이를 이 창의 글꼴과 지금 언어, UI 배율 1로 잰다.
fn across_content(ctx: &egui::Context, kind: WidgetKind, items: &[String]) -> f32 {
    let unzoomed = crate::theme::Theme::with_colors_and_zoom(
        crate::theme::mocha_fallback_colors(),
        false,
        1.0,
    );
    let bar_kind = match kind {
        WidgetKind::Logo => BarWidgetKind::Logo,
        WidgetKind::Notifications => BarWidgetKind::Notifications,
        WidgetKind::Toolbar => BarWidgetKind::Toolbar,
        WidgetKind::Workspaces => return 0.0,
    };
    let specs = crate::adapters::ui::bars::toolbar_items(items, WorkAreaSide::Below, 0);
    // 재기만 하므로 화면 밖 Ui에서 글꼴만 쓴다.
    let ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::new("bars-measure"),
        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(f32::INFINITY, f32::INFINITY),
        )),
    );
    tasty_sidebar::across_content_length(
        &ui,
        &unzoomed,
        bar_kind,
        &specs,
        t("notification_panel.window_title"),
    )
}

/// 섹션 조작 하나를 초안에 적용한다. `edge`는 섹션이 고른 변이다.
fn apply_bars_action(
    bars: &mut BarsSettings,
    edge: BarEdge,
    action: BarsAction,
    content: tasty_settings::ContentLength<'_>,
) {
    match action {
        BarsAction::GiveCorner(corner, to) => bars.set_corner(corner, to),
        BarsAction::SetOn(on) => bars.set_bar_on(edge, on),
        BarsAction::SetWidth(step) => bars.set_sidebar_width(edge, step),
        BarsAction::ChooseLength { row, fill } => {
            let choice = if fill {
                LengthChoice::Fill
            } else {
                LengthChoice::Fixed
            };
            bars.choose_widget_length(edge, row, choice, content);
        }
        BarsAction::SetLength { row, px } => {
            bars.set_widget_length(edge, row, WidgetLength::Px(px));
        }
        BarsAction::Swap { row, with } => bars.swap_widgets(edge, row, with),
        BarsAction::MoveTo { row, to } => {
            bars.move_widget_to(edge, row, to, content);
        }
        BarsAction::Remove { row } => bars.remove_widget(edge, row),
        BarsAction::Add(Some(kind)) => {
            bars.add_widget(edge, kind, content);
        }
        BarsAction::Add(None) => {}
    }
}

/// Appearance › Bars를 그린다.
pub fn draw_bars_tab(ui: &mut egui::Ui, settings: &mut Settings, state: &mut BarsPaneState) {
    let th = crate::theme::theme();
    tasty_ui_widgets::vspace(ui, th.spacing_sm);
    let view = BarsView::from_settings(&settings.bars);
    let copy = |key: &str| t(key).to_string();
    let props = BarsPaneProps {
        view: &view,
        copy: &copy,
        lang: crate::i18n::current_language(),
        plugin_widgets: &[],
        frame: BarsFrame::default(),
    };
    let edge = state.chosen();
    let actions = draw_bars_pane(ui, &th, &props, state);
    let ctx = ui.ctx().clone();
    let content = |kind: WidgetKind, items: &[String]| across_content(&ctx, kind, items);
    for action in actions {
        apply_bars_action(&mut settings.bars, edge, action, &content);
    }
}
