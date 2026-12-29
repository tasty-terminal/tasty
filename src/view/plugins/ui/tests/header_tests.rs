//! 헤더의 닫기(X)는 OS 제목 줄에 닫기 버튼이 없는 창에서만 보인다. 네 탭이 같은 규칙을 따른다.
//! 글리프는 이미지 로더가 없으면 그려지지 않으므로 누름을 받는 영역으로 잰다.

use super::tests::{draw_window, run_window};
use super::*;

const TABS: [PluginsTab; 4] = [
    PluginsTab::List,
    PluginsTab::Attention,
    PluginsTab::Hub,
    PluginsTab::Add,
];

/// 헤더 안에서 누름을 받는 영역을 왼쪽부터. 앞의 넷은 세그먼트 탭이다. 글자를 끌어 고를 수 있는 제목도
/// 누름을 받지만 버튼이 아니므로 뺀다.
fn header_targets(os_close: bool, tab: PluginsTab) -> (theme::Theme, Vec<egui::Rect>) {
    crate::i18n::init("en");
    let th = theme::theme().clone();
    let ctx = tasty_egui_theme::new_context();
    let mut state = PluginsUiState {
        active_tab: tab,
        os_close,
        ..Default::default()
    };
    let mut actions = Vec::new();
    for _ in 0..2 {
        drop(draw_window(
            &ctx,
            &PluginsSnapshot::default(),
            &mut state,
            &mut actions,
        ));
    }
    assert!(actions.is_empty(), "{actions:?}");
    let band = th.plugins_header_height().value();
    let mut targets: Vec<egui::Rect> = ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .layers()
            .flat_map(|(_, widgets)| widgets.iter())
            .filter(|w| w.sense.senses_click() && w.interact_rect.bottom() <= band)
            .map(|w| w.rect)
            .collect()
    });
    targets.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert!(targets.len() >= 5, "the title and four tabs: {targets:?}");
    targets.remove(0);
    (th, targets)
}

/// 헤더 오른쪽 끝에 선 것의 오른쪽 변이 있어야 할 x. 창 폭은 `draw_window` 의 720 이다.
fn right_edge(th: &theme::Theme) -> f32 {
    720.0 - (th.plugins_header_pad_right() + th.border_width).value()
}

#[test]
fn no_header_close_button_when_the_os_title_bar_has_one() {
    for tab in [PluginsTab::Attention, PluginsTab::Hub, PluginsTab::Add] {
        let (_, targets) = header_targets(true, tab);
        assert_eq!(targets.len(), 4, "{tab:?}: only the tabs, {targets:?}");
    }
}

/// X가 없으면 검색 입력이 헤더 오른쪽 여백에 붙고, 창 최소 폭에서도 탭과 겹치지 않는다.
#[test]
fn the_filter_ends_the_header_when_the_os_title_bar_has_the_close_button() {
    let (th, targets) = header_targets(true, PluginsTab::List);
    assert_eq!(targets.len(), 5, "tabs and the filter: {targets:?}");
    let filter = targets[4];
    assert!(
        (filter.right() - right_edge(&th)).abs() < 0.5,
        "{filter:?} does not end at {}",
        right_edge(&th)
    );
    assert!(filter.left() > targets[3].right(), "{targets:?}");
}

/// OS 닫기 버튼이 없으면 네 탭 모두 오른쪽 끝에 X가 있고 누르면 닫기를 보낸다.
#[test]
fn the_header_close_button_closes_the_window_on_every_tab() {
    for tab in TABS {
        let (th, targets) = header_targets(false, tab);
        let others = if tab == PluginsTab::List { 5 } else { 4 };
        assert_eq!(targets.len(), others + 1, "{tab:?}: {targets:?}");
        let close = targets[others];
        assert!(
            (close.right() - right_edge(&th)).abs() < 0.5,
            "{tab:?}: {close:?}"
        );
        if tab == PluginsTab::List {
            // 가로 item_spacing 과 추가 간격이 검색 입력과 X 사이에 있다.
            let gap = close.left() - targets[4].right();
            let want = egui::Style::default().spacing.item_spacing.x + th.spacing_sm.value();
            assert!((gap - want).abs() < 0.5, "filter to button {gap} != {want}");
        }

        let ctx = tasty_egui_theme::new_context();
        let mut state = PluginsUiState {
            active_tab: tab,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let button = |pressed| egui::Event::PointerButton {
            pos: close.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(close.center())],
            vec![button(true)],
            vec![button(false)],
        ] {
            run_window(
                &ctx,
                &PluginsSnapshot::default(),
                &mut state,
                &mut actions,
                events,
            );
        }
        assert!(
            matches!(actions[..], [PluginsAction::Close]),
            "{tab:?}: {actions:?}"
        );
    }
}

fn tab_key() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Tab 을 거듭 눌러 헤더 안에서 포커스를 받은 위젯의 자리를 받은 순서대로 모은다.
fn header_focus_order(mut state: PluginsUiState) -> Vec<egui::Rect> {
    crate::i18n::init("en");
    let band = theme::theme().plugins_header_height().value();
    let ctx = tasty_egui_theme::new_context();
    let mut actions = Vec::new();
    let mut pass = |events| {
        run_window(
            &ctx,
            &PluginsSnapshot::default(),
            &mut state,
            &mut actions,
            events,
        );
        ctx.memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .map(|r| r.rect)
    };
    pass(vec![]);
    let mut order = Vec::new();
    for _ in 0..8 {
        pass(vec![tab_key()]);
        match pass(vec![]) {
            Some(rect) if rect.bottom() <= band && !order.contains(&rect) => order.push(rect),
            _ => break,
        }
    }
    order
}

/// 세그먼트 탭 넷, 검색 입력(설치 탭), X(OS 닫기 버튼이 없을 때) 순서로 화면처럼 왼쪽부터 포커스를 받는다.
#[test]
fn tab_moves_through_the_header_from_left_to_right() {
    for (tab, os_close) in TABS.into_iter().flat_map(|t| [(t, false), (t, true)]) {
        let order = header_focus_order(PluginsUiState {
            active_tab: tab,
            os_close,
            ..Default::default()
        });
        let want = 4 + usize::from(tab == PluginsTab::List) + usize::from(!os_close);
        assert_eq!(order.len(), want, "{tab:?} {os_close}: {order:?}");
        assert!(
            order.windows(2).all(|w| w[0].right() <= w[1].left()),
            "{tab:?} {os_close}: {order:?}"
        );
    }
}
