//! 탐색기 안 탭 줄의 닫기 버튼.

use super::*;

/// 탭 둘 가운데 첫째가 활성인 줄.
struct Strip {
    ctx: egui::Context,
    theme: Theme,
    panel: ExplorerPanel,
    scope: egui::Id,
}

impl Strip {
    fn new() -> Self {
        let tabs = ["/tasty-test-first", "/tasty-test-second"]
            .map(|root| tasty_model::ExplorerTab::new(root.into()));
        let panel = ExplorerPanel::from_tabs(1, tabs.into(), 0);
        assert_eq!((panel.tabs.len(), panel.active), (2, 0));
        let mut strip = Self {
            ctx: tasty_egui_theme::new_context(),
            theme: tasty_themes::mocha_fallback(),
            panel,
            scope: egui::Id::NULL,
        };
        strip.frame(Vec::new());
        strip.frame(Vec::new());
        strip
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Option<ExplorerAction> {
        let mut action = None;
        let mut scope = self.scope;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 200.0),
            )),
            events,
            ..Default::default()
        };
        self.ctx
            .run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            scope = ui.scope_id();
                            tab_strip(ui, &self.theme, &self.panel, &mut action);
                        })
                });
            })
            .textures_delta
            .clear();
        self.scope = scope;
        action
    }

    /// 직전 패스에 그린 위젯의 가운데.
    fn center(&self, name: &str, tab: usize) -> Option<egui::Pos2> {
        let drawn = self.ctx.read_response(self.scope.with((name, tab)))?;
        Some(drawn.rect.center())
    }
}

/// 비활성 탭의 닫기 버튼은 포인터가 그 위에 머물거나 누르는 동안 계속 보이고, 떼면 그 탭을 닫는다.
#[test]
fn an_inactive_tabs_close_button_stays_until_its_click_is_taken() {
    let mut strip = Strip::new();
    assert!(strip.center("explorer_tab_close", 1).is_none());
    let tab = strip.center("explorer_tab", 1).expect("the tab");
    strip.frame(vec![egui::Event::PointerMoved(tab)]);
    strip.frame(Vec::new());
    let at = strip
        .center("explorer_tab_close", 1)
        .expect("the pointer is on the tab");
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(at)],
        Vec::new(),
        Vec::new(),
        vec![button(true)],
        Vec::new(),
        Vec::new(),
    ] {
        assert!(strip.frame(events).is_none());
        assert!(strip.center("explorer_tab_close", 1).is_some());
    }
    let released = strip.frame(vec![button(false)]);
    assert!(matches!(released, Some(ExplorerAction::CloseTab(1))));
    strip.frame(vec![egui::Event::PointerMoved(egui::pos2(300.0, 150.0))]);
    strip.frame(Vec::new());
    assert!(strip.center("explorer_tab_close", 1).is_none());
}
