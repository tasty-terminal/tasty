//! 설정 창과 마법사 창을 OS 창 없이 그리는 시험 도구.

use super::*;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use crate::view::setup_wizard::{WizardEnd, WizardPanel};

/// 일반 탭 끝까지 스크롤 없이 보이는 크기.
const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(900.0, 3000.0),
};

pub(super) struct Window {
    pub(super) ctx: egui::Context,
    wizard: Option<WizardPanel>,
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
            ctx: tasty_egui_theme::new_context(),
            wizard: None,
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
    /// 자체 컨텍스트를 쓰는 마법사 창. 설정 패널은 그리지 않는다.
    pub(super) fn wizard(appearance: tasty_settings::AppearanceSettings) -> Self {
        let mut window = Self::open();
        window.settings.appearance = appearance;
        window.wizard = Some(WizardPanel::new(
            &window.ctx,
            window.settings.clone(),
            Vec::new(),
        ));
        window
    }

    pub(super) fn screen(&mut self) -> &mut crate::app::startup::first_run::Screen {
        &mut self.wizard.as_mut().expect("wizard").screen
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
        let record =
            crate::adapters::ui::popup::key_input::window_keys::WindowFocusRecord::read(&self.ctx);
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
        let screen_rect = if self.wizard.is_some() {
            #[cfg(target_os = "linux")]
            let titlebar = self.titlebar;
            #[cfg(not(target_os = "linux"))]
            let titlebar = false;
            let size = crate::app::startup::setup_window::content_size(1.0, titlebar);
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.width, size.height))
        } else {
            SCREEN
        };
        let raw = egui::RawInput {
            screen_rect: Some(screen_rect),
            events,
            focused: self.focused,
            ..Default::default()
        };
        let mut action = None;
        // 이유: 제목 줄을 그리는 곳이 Linux뿐이라 다른 OS에서는 값이 바뀌지 않는다.
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut titlebar_close = false;
        let mut passes = 0;
        let look = self
            .wizard
            .as_mut()
            .map(|panel| panel.screen.window_theme(&self.ctx, &crate::theme::theme()));
        let mut out = self.ctx.run_pass(raw, |ctx| {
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
            if let (Some(panel), Some(look)) = (&mut self.wizard, &look) {
                if action.is_none() {
                    action = panel.pass(ctx, look, titlebar_close).map(|end| match end {
                        WizardEnd::Cancelled => false,
                        WizardEnd::Finished { settings, .. } => {
                            self.settings = *settings;
                            true
                        }
                    });
                }
                return;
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
        out.textures_delta.clear();
        assert!(passes == 2 || !self.two_passes);
        (
            out,
            crate::view::settings::close_outcome(action, titlebar_close),
        )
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
}

/// 실제 설정 창을 여는 App 시험이 쓴다. 그 시험은 Linux에서만 컴파일한다.
#[cfg(target_os = "linux")]
impl SettingsUiState {
    pub(in crate::view::settings) fn end_theme_update(&mut self, theme: &str) {
        let hub = self.hub_themes.as_mut().expect("the first frame was drawn");
        hub.end_change(Ok(crate::view::hub_themes::Finished::Installed(
            theme.into(),
        )));
    }

    pub(in crate::view::settings) fn press_footer(
        &mut self,
        settings: &mut Settings,
        save: bool,
    ) -> Option<bool> {
        let mut result = None;
        if save {
            commit_settings_save(settings, self, &mut result);
        } else {
            discard_settings_draft(self, &mut result);
        }
        result
    }
}

#[test]
fn general_has_no_setup_entry() {
    let mut window = Window::open();
    window.pass(Vec::new());
    let out = window.pass(Vec::new());
    let texts = visible_text_rects(&out, SCREEN);
    let has = |label: &str| texts.iter().any(|(text, _)| text == label);
    assert!(has(t("settings.general.language_label")));
    assert!(!has("First-run setup:"));
    assert!(!has("Run setup again"));
}
