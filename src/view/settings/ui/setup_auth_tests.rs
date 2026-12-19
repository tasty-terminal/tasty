//! 설정 창 안에서 다시 연 마법사가 설정 창의 OS 인증을 이어 쓰는지 확인한다.

use super::*;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use std::cell::Cell;
use tasty_host_plugin::install_approval::{
    AuthResult, Operation, Origin, Request, window::WindowGrant,
};

/// 일반 탭 끝의 마법사 버튼까지 스크롤 없이 보이는 크기.
const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(900.0, 3000.0),
};

pub(super) struct Window {
    ctx: egui::Context,
    pub(super) settings: Settings,
    pub(super) state: SettingsUiState,
}

impl Window {
    pub(super) fn open() -> Self {
        crate::i18n::init("en");
        let mut state = SettingsUiState::new();
        state.font_families = Some(Vec::new());
        Self {
            ctx: egui::Context::default(),
            settings: Settings::default(),
            state,
        }
    }
    pub(super) fn pass(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let (out, closed) = self.draw(events);
        assert_eq!(closed, None);
        out
    }
    /// 한 번 그리고, 창을 닫으라고 했으면 저장 여부를 함께 돌려준다.
    pub(super) fn draw(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<bool>) {
        let formats = FileFormatRegistry::new(std::sync::Arc::new(
            tasty_file_format::FileFormatRegistry::new(),
        ));
        let handlers = FileHandlerRegistry::new(std::sync::Arc::new(
            tasty_file_handler::FileHandlerRegistry::new(),
        ));
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let mut closed = None;
        let out = self.ctx.run(raw, |ctx| {
            closed = draw_settings_panel(
                ctx,
                SettingsPanelCtx {
                    settings: &mut self.settings,
                    ui_state: &mut self.state,
                    captured_double_tap: &mut None,
                    file_format: &formats,
                    file_handler: &handlers,
                },
            );
        });
        (out, closed)
    }
    /// 일반 탭의 버튼을 눌러 마법사를 연다.
    pub(super) fn open_wizard(&mut self) -> WindowGrant {
        assert!(self.state.setup.is_none());
        self.pass(Vec::new());
        let out = self.pass(Vec::new());
        let texts = visible_text_rects(&out, SCREEN);
        let label = t("setup.settings_button");
        let at = texts
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label:?} is not drawn: {texts:?}"))
            .1
            .center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(at), press(true)]);
        self.pass(vec![press(false)]);
        self.state.setup.as_ref().expect("wizard").os_auth_grant()
    }
    pub(super) fn cancel_wizard(&mut self) {
        self.state.setup.as_mut().expect("wizard").action = tasty_ui_widgets::SetupAction::Quit;
        self.pass(Vec::new());
        assert!(self.state.setup.is_none());
    }
}

/// OS에 물었는지 돌려준다.
fn asks(grant: &WindowGrant) -> bool {
    let asked = Cell::new(false);
    let request = Request::new(
        Operation::Install,
        Origin::Host,
        [("a".into(), "1".into())].into(),
    );
    let reply = grant.authorize(request.clone(), |r| {
        asked.set(true);
        r.finish(AuthResult::Approved)
    });
    assert_eq!(request.accept(reply), Some(AuthResult::Approved));
    asked.get()
}

/// Given 설정 창의 마법사에서 성공한 OS 인증, When 마법사만 취소하고 다시 엶, Then 묻지 않는다. 설정 창을 닫았다가 열면
/// 다시 묻고, 플러그인 창과는 서로 이어지지 않는다.
#[test]
fn a_reopened_wizard_keeps_the_approval_of_its_settings_window() {
    let mut window = Window::open();
    let first = window.open_wizard();
    assert!(asks(&first));
    window.cancel_wizard();
    let again = window.open_wizard();
    assert!(!asks(&again));

    let plugins = crate::plugins_ui::PluginsUiState::default();
    assert!(!plugins.os_auth.approved());
    assert!(asks(&plugins.os_auth.grant()));

    let mut other = Window::open();
    let grant = other.open_wizard();
    assert!(
        asks(&grant),
        "the plugins window approval must not carry over"
    );

    drop(window);
    assert!(asks(&again), "the closed settings window approval is gone");
    let mut reopened = Window::open();
    assert!(asks(&reopened.open_wizard()));
}
