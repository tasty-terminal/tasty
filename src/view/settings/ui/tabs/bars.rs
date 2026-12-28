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

/// 본체 바가 지금 그리는 배지: Plugins 항목의 배지 수와 알림 요약의 수준별 미확인 개수(오류·경고·정보). App이 설정
/// 창에 넣고, Bars가 가로 시작 길이를 잴 때 쓴다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BarBadges {
    pub plugins: usize,
    pub unread: [usize; 3],
}

/// 상·하 바에 놓거나 옮긴 위젯의 내용 길이를 이 창의 글꼴과 지금 언어, UI 배율 1로 잰다. 본체가 그리는 배지
/// (`badges`) 폭까지 넣어 재야 놓은 첫 프레임부터 라벨이 줄지 않는다.
fn across_content(
    ctx: &egui::Context,
    kind: WidgetKind,
    items: &[String],
    badges: BarBadges,
) -> f32 {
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
    let specs = crate::adapters::ui::chrome::bars::toolbar_items(
        items,
        WorkAreaSide::Below,
        badges.plugins,
    );
    // 재기만 하므로 화면 밖 Ui에서 글꼴만 쓴다.
    let ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::unique("bars-measure"),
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
        badges.unread,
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

/// Appearance › Bars를 그린다. `badges`는 본체 바가 지금 그리는 배지다(가로 시작 길이를 잴 때 쓴다).
pub fn draw_bars_tab(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    state: &mut BarsPaneState,
    badges: BarBadges,
) {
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
    let content = |kind: WidgetKind, items: &[String]| across_content(&ctx, kind, items, badges);
    for action in actions {
        apply_bars_action(&mut settings.bars, edge, action, &content);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLUGINS: BarBadges = BarBadges {
        plugins: 3,
        unread: [0; 3],
    };
    const UNREAD: BarBadges = BarBadges {
        plugins: 0,
        // 배지 글자가 가장 넓은 꼴(표시 상한을 넘는 개수)이다.
        unread: [usize::MAX; 3],
    };

    /// 기본 왼쪽 사이드바의 `kind` 위젯을 켠 위 바로 옮기고 위 바에서 받은 길이.
    fn moved_length(kind: WidgetKind, badges: BarBadges) -> WidgetLength {
        let mut bars = BarsSettings::default();
        bars.set_bar_on(BarEdge::Top, true);
        let row = bars
            .resolve()
            .edge(BarEdge::Left)
            .iter()
            .position(|w| w.kind == kind)
            .expect("the default left sidebar holds the widget");
        let ctx = tasty_egui_theme::new_context();
        // 글꼴은 패스 안에서만 잴 수 있다. 출력 도형은 읽지 않는다.
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            let content =
                |kind: WidgetKind, items: &[String]| across_content(ctx, kind, items, badges);
            apply_bars_action(
                &mut bars,
                BarEdge::Left,
                BarsAction::MoveTo {
                    row,
                    to: BarEdge::Top,
                },
                &content,
            );
        })
        .textures_delta
        .clear();
        bars.resolve()
            .edge(BarEdge::Top)
            .iter()
            .find(|w| w.kind == kind)
            .map(|w| w.length)
            .expect("the widget moved to the top bar")
    }

    /// 위젯의 내용 길이(배지 포함, UI 배율 1).
    fn content_of(kind: WidgetKind, items: &[String], badges: BarBadges) -> f32 {
        let ctx = tasty_egui_theme::new_context();
        let mut out = 0.0;
        // 글꼴은 패스 안에서만 잴 수 있다. 출력 도형은 읽지 않는다.
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            out = across_content(ctx, kind, items, badges);
        })
        .textures_delta
        .clear();
        out
    }

    /// 위 바에서 내용 길이가 `content`인 위젯이 시작하는 길이.
    fn start_length(kind: WidgetKind, content: f32) -> WidgetLength {
        match kind.start_length(false) {
            WidgetLength::Px(px) => WidgetLength::Px(px.max((content / 4.0).ceil() as i64 * 4)),
            WidgetLength::Fill => WidgetLength::Fill,
        }
    }

    /// 본체 Plugins 항목이 배지를 그리고 있으면 도구 모음의 내용 길이가 그만큼 길고, 위 바로 옮긴 도구 모음은 그 길이
    /// (4로 올림)와 표의 시작 길이 중 큰 값에서 시작한다.
    #[test]
    fn a_toolbar_moved_under_a_plugins_badge_starts_from_its_width() {
        let items = BarsSettings::default().resolve().items(1).to_vec();
        let content = |badges: BarBadges| content_of(WidgetKind::Toolbar, &items, badges);
        let (plain, badged) = (content(BarBadges::default()), content(PLUGINS));
        assert!(
            badged > plain,
            "the badge widens the content: {plain} -> {badged}"
        );
        for (badges, content) in [(BarBadges::default(), plain), (PLUGINS, badged)] {
            assert_eq!(
                moved_length(WidgetKind::Toolbar, badges),
                start_length(WidgetKind::Toolbar, content)
            );
        }
    }

    /// 알림 요약이 미확인 배지를 그리고 있으면 그 폭까지 재고, 위 바로 옮긴 알림은 그 길이(4로 올림)와 표의 시작 길이
    /// 중 큰 값에서 시작한다. 배지 폭이 표 길이를 넘으면 배지 없을 때보다 길게 시작한다.
    #[test]
    fn notifications_moved_under_unread_badges_start_from_their_width() {
        let plain = content_of(WidgetKind::Notifications, &[], BarBadges::default());
        let badged = content_of(WidgetKind::Notifications, &[], UNREAD);
        assert!(
            badged > plain,
            "the badges widen the content: {plain} -> {badged}"
        );
        let start = |content| start_length(WidgetKind::Notifications, content);
        assert_eq!(
            moved_length(WidgetKind::Notifications, BarBadges::default()),
            start(plain)
        );
        let badged_start = moved_length(WidgetKind::Notifications, UNREAD);
        assert_eq!(badged_start, start(badged));
        assert_ne!(
            badged_start,
            start(plain),
            "the badges ({badged}) pass the table length and start it longer than without ({plain})"
        );
    }
}
