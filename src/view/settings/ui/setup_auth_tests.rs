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
    pub(super) ctx: egui::Context,
    /// 제목 줄도 그린다. 닫기를 누른 패스는 [`Self::draw`]가 창의 판정대로 돌려준다.
    #[cfg(target_os = "linux")]
    titlebar: bool,
    /// 직전에 그린 제목 줄 닫기 버튼의 가운데.
    #[cfg(target_os = "linux")]
    pub(super) close_at: egui::Pos2,
    /// 그리는 프레임마다 첫 패스를 버리고 한 번 더 그리게 한다. 입력 사건은 첫 패스에만 온다.
    pub(super) two_passes: bool,
    /// 창이 OS 포커스를 가졌는지.
    pub(super) focused: bool,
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
            #[cfg(target_os = "linux")]
            titlebar: false,
            #[cfg(target_os = "linux")]
            close_at: egui::Pos2::ZERO,
            two_passes: false,
            focused: true,
            settings: Settings::default(),
            state,
        }
    }
    /// Linux의 제목 줄도 함께 그린다.
    #[cfg(target_os = "linux")]
    pub(super) fn with_titlebar(mut self) -> Self {
        self.titlebar = true;
        self
    }
    /// 다시 그리기 요청이 올 때마다 값이 오는 수신기. 요청이 남지 않을 때까지 그린 뒤에 돌려준다.
    pub(super) fn repaints(&mut self) -> std::sync::mpsc::Receiver<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.ctx.set_request_repaint_callback(move |_| {
            // 이유: 시험이 수신기를 놓은 뒤의 요청은 볼 곳이 없다.
            let _ = tx.send(());
        });
        for _ in 0..50 {
            self.pass(Vec::new());
            if !self.ctx.has_requested_repaint() {
                while rx.try_recv().is_ok() {}
                return rx;
            }
        }
        panic!("the window keeps asking for a repaint");
    }
    pub(super) fn pass(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let (out, closed) = self.draw(events);
        assert_eq!(closed, None);
        out
    }
    /// 한 번 그리고, 창을 닫으라고 했으면 저장 여부를 함께 돌려준다.
    pub(super) fn draw(
        &mut self,
        mut events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<bool>) {
        // 설정 창처럼 이 프레임의 키 주인을 먼저 정하고 Esc를 그 팝업에 넘긴다.
        let record = crate::adapters::ui::popup::window_keys::WindowFocusRecord::read(&self.ctx);
        let owner = self.state.popups.window_key_owner(&self.ctx, record);
        self.state
            .popups
            .raw_pass_keys(&self.ctx, owner, &mut events);
        let formats = FileFormatRegistry::new(std::sync::Arc::new(
            tasty_file_format::FileFormatRegistry::new(),
        ));
        let handlers = FileHandlerRegistry::new(std::sync::Arc::new(
            tasty_file_handler::FileHandlerRegistry::new(),
        ));
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            focused: self.focused,
            ..Default::default()
        };
        let mut action = None;
        // 이유: 제목 줄을 그리는 곳이 Linux뿐이라 다른 OS에서는 값이 바뀌지 않는다.
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut titlebar_close = false;
        let mut passes = 0;
        let out = self.ctx.run(raw, |ctx| {
            passes += 1;
            if self.two_passes && passes == 1 {
                ctx.request_discard("the test draws the frame twice");
            }
            #[cfg(target_os = "linux")]
            if self.titlebar {
                let (close, rect) = crate::view::settings::chrome::draw_for_test(ctx);
                self.close_at = rect.center();
                titlebar_close |= close;
            }
            crate::view::settings::draw_panel(
                ctx,
                titlebar_close,
                &mut action,
                SettingsPanelCtx {
                    settings: &mut self.settings,
                    ui_state: &mut self.state,
                    captured_double_tap: &mut None,
                    file_format: &formats,
                    file_handler: &handlers,
                },
            );
        });
        assert!(passes == 2 || !self.two_passes);
        (
            out,
            crate::view::settings::close_outcome(action, titlebar_close),
        )
    }
    /// 일반 탭의 버튼을 눌러 마법사를 연다.
    pub(super) fn open_wizard(&mut self) -> WindowGrant {
        assert!(self.state.setup.is_none());
        self.pass(Vec::new());
        assert_eq!(self.click("setup.settings_button"), None);
        self.state.setup.as_ref().expect("wizard").os_auth_grant()
    }
    /// 글자가 `key`인 버튼을 누른다. 창을 닫으라고 했으면 저장 여부를 돌려준다.
    pub(super) fn click(&mut self, key: &str) -> Option<bool> {
        let at = self.text_at(t(key));
        let release = self.press(at);
        self.draw(vec![release]).1
    }
    /// 글자 `label`을 그린 자리. 여럿이면 나중에 그린 것, 곧 팝업의 것이다.
    pub(super) fn text_at(&mut self, label: &str) -> egui::Pos2 {
        let out = self.pass(Vec::new());
        let texts = visible_text_rects(&out, SCREEN);
        texts
            .iter()
            .rfind(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label:?} is not drawn: {texts:?}"))
            .1
            .center()
    }
    /// `at`을 누르고, 클릭을 마칠 떼기 사건을 돌려준다.
    pub(super) fn press(&mut self, at: egui::Pos2) -> egui::Event {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(at), button(true)]);
        button(false)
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
