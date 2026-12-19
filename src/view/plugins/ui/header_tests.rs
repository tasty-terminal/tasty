//! 헤더 오른쪽 묶음(검색 입력, X)의 키보드 순서.

use super::tests::run_window;
use super::*;

const TABS: [PluginsTab; 3] = [PluginsTab::List, PluginsTab::Attention, PluginsTab::Add];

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
    let ctx = egui::Context::default();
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

/// 세그먼트 탭 셋, 검색 입력(설치 탭), X 순서로 화면처럼 왼쪽부터 포커스를 받는다.
#[test]
fn tab_moves_through_the_header_from_left_to_right() {
    for tab in TABS {
        let order = header_focus_order(PluginsUiState {
            active_tab: tab,
            ..Default::default()
        });
        let filter = usize::from(tab == PluginsTab::List);
        assert_eq!(order.len(), 3 + filter + 1, "{tab:?}: {order:?}");
        assert!(
            order.windows(2).all(|w| w[0].right() <= w[1].left()),
            "{tab:?}: {order:?}"
        );
    }
}
