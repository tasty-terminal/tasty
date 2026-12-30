//! 도구 메뉴에서 다시 연 설정 마법사. 창 속성과 제목 줄은 첫 실행과 같다.

#[cfg(test)]
#[path = "tests/setup_wizard_tests.rs"]
mod tests;

use std::sync::Arc;

use tasty_egui_theme::ShowRoot;
use tasty_host_plugin::SettingsPageEntry;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::SetupAction;
use winit::event::WindowEvent;

use crate::adapters::ui::ToastManager;
use crate::app::startup::first_run::Screen;
use crate::app::startup::setup_window;
use crate::clipboard::terminal::TerminalClipboard;
use crate::gpu::GpuState;
use crate::settings::Settings;
#[cfg(target_os = "linux")]
use crate::view::settings::{LiveInput, SettingsChrome, TitlebarLook, is_left_press};
use crate::view::ui::{View, sealed};
use crate::view::{ModalView, ViewAction, ViewBase, ViewCtx};

pub(crate) struct WizardPanel {
    pub(crate) screen: Screen,
    opened: Settings,
    pages: Vec<SettingsPageEntry>,
}

pub(crate) enum WizardEnd {
    Cancelled,
    Finished {
        settings: Box<Settings>,
        installs: Vec<String>,
    },
}

impl WizardPanel {
    pub(crate) fn new(
        ctx: &egui::Context,
        opened: Settings,
        pages: Vec<SettingsPageEntry>,
    ) -> Self {
        Self {
            screen: Screen::reopen(ctx, opened.clone()),
            opened,
            pages,
        }
    }

    pub(crate) fn pass(
        &mut self,
        ctx: &egui::Context,
        look: &Theme,
        titlebar_close: bool,
    ) -> Option<WizardEnd> {
        let screen = &mut self.screen;
        if titlebar_close {
            screen.stop_waiting();
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(look.bg_panel().to_egui()))
            .show_root(ctx, |ui| screen.draw_polled(ui, look));
        let action = screen.action;
        if !screen.close_locked() && (titlebar_close || action == SetupAction::Quit) {
            screen.cancel();
            return Some(WizardEnd::Cancelled);
        }
        let before = screen.progress();
        if let Some(mut settings) = screen.advance_reopened(ctx) {
            let opened = screen.opened_theme();
            if settings.appearance.theme != opened || screen.opened_theme_updated() {
                crate::view::hub_themes::apply_wizard_theme(opened, &mut settings.appearance);
            }
            return Some(WizardEnd::Finished {
                settings,
                installs: screen.installed_ids().cloned().collect(),
            });
        }
        if action != SetupAction::None || before != screen.progress() {
            ctx.request_repaint();
        }
        None
    }
}

pub(crate) struct SetupWizardView {
    base: ViewBase,
    panel: WizardPanel,
    shown: bool,
    pub(crate) toasts: ToastManager,
    clipboard: TerminalClipboard,
    title: &'static str,
    end: Option<WizardEnd>,
    #[cfg(target_os = "linux")]
    chrome: SettingsChrome,
    #[cfg(target_os = "linux")]
    input_replayed: bool,
}

impl SetupWizardView {
    pub(crate) fn new(
        gpu: GpuState,
        window: Arc<winit::window::Window>,
        clipboard: TerminalClipboard,
        settings: Settings,
        pages: Vec<SettingsPageEntry>,
    ) -> Self {
        #[cfg(target_os = "linux")]
        let size = setup_window::chrome_size(settings.appearance.ui_scale_factor());
        Self {
            #[cfg(target_os = "linux")]
            chrome: SettingsChrome::new(&window, size),
            #[cfg(target_os = "linux")]
            input_replayed: false,
            panel: WizardPanel::new(&gpu.egui_ctx, settings, pages),
            base: ViewBase::new(gpu, window),
            shown: false,
            clipboard,
            toasts: ToastManager::for_settings_window(),
            title: setup_window::window_title(),
            end: None,
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn screen_for_test(&mut self) -> &mut Screen {
        &mut self.panel.screen
    }

    pub(crate) fn finishing(&self) -> Option<&Settings> {
        match &self.end {
            Some(WizardEnd::Finished { settings, .. }) => Some(settings),
            _ => None,
        }
    }

    pub(crate) fn take_installs(&mut self) -> Vec<String> {
        match self.end.take() {
            Some(WizardEnd::Finished { installs, .. }) => installs,
            _ => Vec::new(),
        }
    }

    pub(crate) fn opened_settings(&self) -> &Settings {
        &self.panel.opened
    }

    pub(crate) fn pages(&self) -> &[SettingsPageEntry] {
        &self.panel.pages
    }

    pub(crate) fn refuse_save(&mut self, reason: &str) {
        self.end = None;
        self.panel.screen.refuse_save(reason);
        self.mark_dirty();
    }

    pub(crate) fn cancel(&mut self) {
        if !matches!(self.end, Some(WizardEnd::Cancelled)) {
            self.panel.screen.stop_waiting();
            self.panel.screen.cancel();
            self.end = Some(WizardEnd::Cancelled);
        }
    }

    pub(crate) fn close_locked(&self) -> bool {
        self.panel.screen.close_locked()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn halted_close_click(&mut self, event: &WindowEvent) -> bool {
        !self.close_locked()
            && self
                .chrome
                .halted_close_click(event, self.base.winit.inner_size().width)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn set_input_replayed(&mut self, replayed: bool) {
        self.input_replayed = replayed;
    }

    fn handle_judged_event(
        &mut self,
        event: WindowEvent,
        judged: Option<crate::adapters::ui::input::edit_key::EditKey>,
    ) -> ViewAction {
        let to_egui = !matches!(&event, WindowEvent::RedrawRequested);
        crate::view::judged_window_event(
            self,
            event,
            judged,
            to_egui,
            crate::view::judged_event::WindowOwn::plain(Self::own_event),
            |_| None,
        )
    }

    fn own_event(&mut self, event: WindowEvent) -> ViewAction {
        match event {
            WindowEvent::CloseRequested if !self.close_locked() => self.cancel(),
            WindowEvent::Resized(size) => {
                self.base.gpu.resize(size);
                self.mark_dirty();
            }
            WindowEvent::RedrawRequested => {
                #[cfg(target_os = "linux")]
                if self.chrome.decorations_changed(&self.base.winit) {
                    self.mark_dirty();
                }
                self.render();
            }
            WindowEvent::CursorMoved { .. } | WindowEvent::Focused(_) => self.mark_dirty(),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.base.state.modifiers = modifiers.state()
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == winit::event::ElementState::Pressed
                    && event.logical_key
                        == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) =>
            {
                self.panel.screen.escape();
                self.mark_dirty();
            }
            _ => {}
        }
        if self.end.is_some() {
            ViewAction::Close
        } else {
            ViewAction::None
        }
    }
}

impl View for SetupWizardView {
    fn base(&self) -> &ViewBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ViewBase {
        &mut self.base
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_event(&mut self, event: WindowEvent, _ctx: &mut ViewCtx<'_>) -> ViewAction {
        if matches!(event, WindowEvent::RedrawRequested)
            && let Some(action) = crate::view::replay_edit_keys(self, |view, event, judged| {
                #[cfg(target_os = "linux")]
                if is_left_press(&event) {
                    view.chrome.note_left_press(true);
                }
                view.handle_judged_event(event, judged)
            })
        {
            return action;
        }
        #[cfg(target_os = "linux")]
        {
            let input = LiveInput {
                size: self.base.gpu.size(),
                edit_keys_busy: self.base.gpu.edit_keys_busy(),
                replayed: self.input_replayed,
            };
            if self.chrome.take_event(&event, &self.base.winit, input) {
                return ViewAction::None;
            }
            if is_left_press(&event) {
                self.chrome.note_left_press(self.input_replayed);
            }
        }
        self.handle_judged_event(event, None)
    }

    fn render(&mut self) {
        if !self.base.state.dirty || !self.base.ready_to_draw() {
            return;
        }
        self.base.begin_frame();
        let gpu = &mut self.base.gpu;
        let window = &self.base.winit;
        let raw = gpu.take_egui_input(window);
        let pin = crate::theme::pin_theme();
        let look = self
            .panel
            .screen
            .window_theme(&gpu.egui_ctx, &crate::theme::theme());
        #[cfg(target_os = "linux")]
        let size = gpu.size();
        let output = gpu.run_egui(raw, |ctx| {
            #[cfg(target_os = "linux")]
            let close = self.chrome.draw_titlebar(
                ctx,
                window,
                size,
                &TitlebarLook {
                    theme: &look,
                    title: Some(setup_window::window_title()),
                    close_disabled: self.panel.screen.close_locked(),
                },
                true,
            );
            #[cfg(not(target_os = "linux"))]
            let close = false;
            // 입력이 없는 두 번째 패스가 첫 패스의 완료나 취소를 지우지 않게 한다.
            if self.end.is_none() {
                self.end = self.panel.pass(ctx, &look, close);
            }
            self.toasts.draw(
                ctx,
                &crate::adapters::ui::LayoutContext::window_only(),
                look.reduced_motion,
            );
            #[cfg(target_os = "linux")]
            self.chrome.finish_pass(ctx, window, size);
        });
        drop(pin);
        self.base.finish_egui_frame(output);
        if crate::clipboard::copy::copy_egui_text(
            &mut self.base.gpu,
            &mut self.clipboard,
            &mut self.toasts,
        ) {
            self.mark_dirty();
        }
        let title = setup_window::window_title();
        if self.title != title {
            self.base.winit.set_title(title);
            self.title = title;
        }
        #[cfg(target_os = "linux")]
        if self.chrome.resize_surface(|size| {
            self.base.gpu.resize(size);
            self.base.gpu.size()
        }) {
            self.mark_dirty();
        }
        self.reveal_after_first_render();
        if self.base.state.dirty {
            self.base.winit.request_redraw();
        }
    }
}

impl sealed::Sealed for SetupWizardView {}

impl ModalView for SetupWizardView {
    fn shown(&self) -> bool {
        self.shown
    }

    fn set_shown(&mut self, value: bool) {
        self.shown = value;
    }
}
