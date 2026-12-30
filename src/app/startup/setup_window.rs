//! 첫 실행 마법사의 전용 창. 메인 창과 GPU·상태를 나누지 않고, 내용이 마법사 패널 하나인 고정 크기 창이다.
//! Linux에서는 설정창과 같은 제목 줄을 창 이름과 함께 그리고, 다른 OS는 OS 제목 줄을 쓴다.
//! 마법사를 끝내면 이 창을 닫고 메인 창을 만들어 부팅한다(docs/architecture/boot-sequence.md).

use std::sync::Arc;
use std::time::Instant;

use tasty_ui_widgets::SetupAction;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

use super::first_run::{Screen, wizard::WizardOrigin};
use crate::App;
use crate::adapters::ui::ToastManager;
use crate::adapters::ui::input::edit_key::EditBindings;
use crate::gpu::{GpuState, SurfaceError};
use crate::settings::Settings;
#[cfg(target_os = "linux")]
use crate::view::settings::{
    ChromeSize, LiveInput, SettingsChrome, TitlebarLook, decoration_step, fit_window_height,
};

/// 창의 내용 크기(논리). setup-wizard-width × setup-wizard-height에 UI 배율을 곱해 반올림한 패널 크기이고, 앱이
/// 제목 줄을 그리면 titlebar-height만큼 더 높다. 제목 줄은 UI 배율을 받지 않는다.
/// 창은 전역 테마보다 먼저 만들어지므로 배율을 인자로 받는다. 반올림은 Theme 접근자와 같아야 패널이 줄지 않는다.
pub(crate) fn content_size(ui_scale: f32, app_titlebar: bool) -> LogicalSize<f32> {
    use tasty_design_tokens::generated::component::setup::{WIZARD_HEIGHT, WIZARD_WIDTH};
    use tasty_design_tokens::generated::semantic::TITLEBAR_HEIGHT;
    let titlebar = if app_titlebar {
        TITLEBAR_HEIGHT.value()
    } else {
        0.0
    };
    LogicalSize::new(
        (WIZARD_WIDTH.value() * ui_scale).round(),
        (WIZARD_HEIGHT.value() * ui_scale).round() + titlebar,
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn chrome_size(ui_scale: f32) -> ChromeSize {
    ChromeSize {
        app_titlebar: content_size(ui_scale, true),
        server_decorated: content_size(ui_scale, false),
        fixed: true,
    }
}

pub(crate) fn window_title() -> &'static str {
    crate::i18n::t("setup.window_title")
}

/// 숨겨 만드는 고정 크기 창. 메인 창의 클래스를 달지 않아 두 번째 실행이 메인 창으로 보지 않는다.
/// Windows에서는 최대화도 끈다. winit이 크기 조절과 최대화 버튼을 따로 다뤄 `with_resizable(false)`로는 남는다.
pub(crate) fn attributes(ui_scale: f32, _origin: WizardOrigin) -> WindowAttributes {
    let size = content_size(ui_scale, cfg!(target_os = "linux"));
    let mut attrs = WindowAttributes::default()
        .with_title(window_title())
        .with_inner_size(size)
        .with_min_inner_size(size)
        .with_max_inner_size(size)
        .with_resizable(false)
        .with_visible(false);
    if let Some(icon) = crate::app_icon::winit_window_icon() {
        attrs = attrs.with_window_icon(Some(icon));
    }
    // Linux만 앱이 제목 줄을 그린다. macOS·Windows는 OS 장식을 그대로 쓴다.
    #[cfg(target_os = "linux")]
    {
        attrs = crate::platform::window_chrome::apply_csd_attributes(attrs);
    }
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        use winit::window::WindowButtons;
        if _origin == WizardOrigin::FirstRun {
            attrs =
                attrs.with_class_name(crate::platform::single_instance_windows::SETUP_WINDOW_CLASS);
        }
        attrs = attrs.with_enabled_buttons(WindowButtons::CLOSE | WindowButtons::MINIMIZE);
    }
    attrs
}

pub(crate) struct SetupWizardWindow {
    pub(crate) window: Arc<Window>,
    /// 준비하지 못했거나 오류로 버렸으면 없다. 그동안 창은 숨어 있고 `gpu_outage`가 다시 시도한다.
    pub(crate) gpu: Option<GpuState>,
    pub(crate) screen: Screen,
    /// 창에 건 이름. 첫 단계에서 언어를 고르면 바뀐다.
    title: &'static str,
    #[cfg(target_os = "linux")]
    chrome: SettingsChrome,
}

impl SetupWizardWindow {
    pub(crate) fn new(window: Arc<Window>, settings: &Settings) -> Self {
        Self {
            #[cfg(target_os = "linux")]
            chrome: SettingsChrome::new(
                &window,
                chrome_size(settings.appearance.ui_scale_factor()),
            ),
            window,
            gpu: None,
            screen: Screen::new(WizardOrigin::FirstRun, settings.clone()),
            title: window_title(),
        }
    }

    /// 한 프레임을 그린다. 제목 줄의 닫기는 Quit을 누른 것과 같다.
    fn render(&mut self, toasts: &mut ToastManager) -> Result<(), SurfaceError> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        let screen = &mut self.screen;
        let window = &self.window;
        let pin = crate::theme::pin_theme();
        // 창 바탕·제목 줄·패널을 모두 이 테마 하나로 그린다. 프레임 안에서 다시 계산하지 않는다.
        let look = screen.window_theme(&gpu.egui_ctx, &crate::theme::theme());
        #[cfg(target_os = "linux")]
        let (chrome, size) = (&mut self.chrome, gpu.size());
        // 한 프레임의 패스가 여럿이어도 앞 패스의 닫기 누름을 잃지 않도록 모은다.
        // 이유: 제목 줄을 그리는 곳이 Linux뿐이라 다른 OS에서는 값이 바뀌지 않는다.
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut close = false;
        let drawn = gpu.render_preboot_screen(window, &look, look.bg_panel(), |ctx| {
            #[cfg(target_os = "linux")]
            {
                let bar = TitlebarLook {
                    theme: &look,
                    title: Some(window_title()),
                    close_disabled: screen.close_locked(),
                };
                close |= chrome.draw_titlebar(ctx, window, size, &bar, true);
            }
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(look.bg_panel().into()))
                    .show(root_ui, |ui| screen.draw_polled(ui, &look))
            });
            toasts.draw(
                ctx,
                &crate::adapters::ui::LayoutContext::window_only(),
                false,
            );
            #[cfg(target_os = "linux")]
            chrome.finish_pass(ctx, window, size);
        });
        drop(pin);
        if close && !screen.close_locked() {
            screen.action = SetupAction::Quit;
        }
        let title = window_title();
        if self.title != title {
            window.set_title(title);
            self.title = title;
        }
        // 장식 전환으로 창이 크기를 그 자리에서 바꾸면(Wayland) `Resized`가 오지 않는다.
        #[cfg(target_os = "linux")]
        if chrome.resize_surface(|applied| {
            gpu.resize(applied);
            gpu.size()
        }) {
            window.request_redraw();
        }
        drawn
    }

    /// 그리기를 뺀 창 사건 하나를 처리한다. 창을 닫으라는 사건이면 참이다.
    fn handle_event(&mut self, event: &WindowEvent) -> bool {
        let Some(gpu) = &mut self.gpu else {
            return matches!(event, WindowEvent::CloseRequested);
        };
        #[cfg(target_os = "linux")]
        {
            let edit_keys_busy = gpu.edit_keys_busy();
            // 편집 키가 붙잡은 누름은 나중에 egui로 간다. 그때는 버튼이 이미 떨어졌을 수 있어 창을 옮기지 않는다.
            if crate::view::settings::is_left_press(event) {
                self.chrome.note_left_press(edit_keys_busy);
            }
            let input = LiveInput {
                size: gpu.size(),
                edit_keys_busy,
                replayed: false,
            };
            if self.chrome.take_event(event, &self.window, input) {
                return false;
            }
        }
        let (_, egui_repaint) = gpu.handle_egui_event_with_edit_keys(&self.window, event);
        let effect = super::offview_window_events::offview_event_effect(event, egui_repaint);
        if effect.reconfigure_surface {
            gpu.sync_scale_factor(&self.window);
            gpu.resize(self.window.inner_size());
        }
        if effect.redraw {
            self.window.request_redraw();
        }
        effect.exit
    }
}

impl App {
    /// 첫 실행 마법사 창을 열고 첫 프레임을 그린 뒤 보인다. 창이나 GPU를 준비하지 못하면 거짓이다.
    pub(crate) fn open_setup_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        settings: &Settings,
    ) -> bool {
        let ui_scale = settings.appearance.ui_scale_factor();
        let attrs =
            Self::with_launch_evidence(attributes(ui_scale, WizardOrigin::FirstRun), event_loop);
        let window = match event_loop.create_window(attrs) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                tracing::warn!("skipping the first-run setup without a window: {error}");
                return false;
            }
        };
        // Wayland 컴포지터가 서버 장식을 골랐으면 앱 제목 줄이 없으므로 그만큼 줄인다.
        #[cfg(target_os = "linux")]
        if let Some(server) = decoration_step(false, window.is_decorated()).fit
            && let Some(applied) = fit_window_height(&window, &chrome_size(ui_scale), server)
        {
            // 아래 GPU 생성이 창의 지금 inner 크기를 읽으므로 따로 넘기지 않는다.
            tracing::debug!("setup window starts at {applied:?} with server decorations");
        }
        let gpu = match self.init_boot_gpu(&window, &settings.appearance, None) {
            Ok(gpu) => gpu,
            Err(error) => {
                tracing::warn!("skipping the first-run setup without a GPU: {error}");
                self.closed_setup_window = Some(window.id());
                return false;
            }
        };
        self.reset_boot_screen_feedback(Some(settings.overlay.toast_duration_ms));
        self.setup_window = Some(SetupWizardWindow::new(window, settings));
        self.show_setup_window(gpu, settings);
        true
    }

    /// 마법사의 첫 프레임을 그리고 창을 보인다. 렌더가 실패해도 창은 표시해 숨긴 채 남지 않게 한다.
    pub(crate) fn show_setup_window(&mut self, mut gpu: GpuState, settings: &Settings) {
        let Some(setup) = &mut self.setup_window else {
            return;
        };
        gpu.set_edit_bindings(Some(EditBindings::from_settings(&settings.keybindings)));
        setup.gpu = Some(gpu);
        if let Err(e) = setup.render(&mut self.boot_screen_toasts)
            && e != SurfaceError::Occluded
        {
            tracing::warn!("setup wizard first frame render failed: {e} — showing window anyway");
        }
        if let Some(gpu) = &mut setup.gpu {
            gpu.show_first_window(&setup.window);
        }
    }

    /// 마법사의 입력과 작업을 한 걸음 진행한다. 설정 저장이 끝나면 메인 창으로 부팅한다.
    pub(crate) fn drive_setup(&mut self, event_loop: &ActiveEventLoop) {
        let Some(setup) = &mut self.setup_window else {
            return;
        };
        let screen = &mut setup.screen;
        if screen.action == SetupAction::Quit {
            screen.cancel();
            event_loop.exit();
            return;
        }
        let before = screen.progress();
        let input = screen.action != SetupAction::None;
        if let Some(settings) = screen.drive(&mut self.services) {
            self.boot_after_setup_window(event_loop, *settings, true);
        } else if input || before != screen.progress() {
            setup.window.request_redraw();
        }
    }

    /// 마법사 창을 메인 창으로 바꾸고 부팅을 시작한다. `after_setup`은 마법사가 설정을 저장하고 끝났는지다.
    /// 메인 창이 로딩 화면을 보인 뒤에 마법사 창을 닫는다. 먼저 닫으면 그사이 앞 창이 다른 앱으로 넘어가 메인 창이
    /// 뒤에 뜰 수 있다.
    pub(crate) fn boot_after_setup_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        settings: Settings,
        after_setup: bool,
    ) {
        let Some(setup) = self.setup_window.take() else {
            return;
        };
        self.closed_setup_window = Some(setup.window.id());
        // 마법사 창에 묶인 클립보드를 창보다 먼저 버린다.
        self.reset_boot_screen_feedback(None);
        let now = Instant::now();
        let window = Self::boot_create_hidden_window(event_loop, now);
        window.set_ime_allowed(true);
        self.begin_boot(window, None, settings, now, true, after_setup);
        drop(setup);
    }

    /// 닫은 마법사 창의 id인지. OS가 id를 다시 쓸 수 있으므로 지금 있는 창의 것이면 거짓이다.
    pub(crate) fn is_closed_setup_window(&self, id: winit::window::WindowId) -> bool {
        self.closed_setup_window == Some(id)
            && !self.view.views.contains_key(&id)
            && self.boot.as_ref().is_none_or(|b| b.window.id() != id)
            && [&self.shell_setup_window, &self.boot_error_window]
                .into_iter()
                .flatten()
                .all(|window| window.id() != id)
    }

    pub(crate) fn handle_setup_window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        event: WindowEvent,
    ) {
        let Some(setup) = &mut self.setup_window else {
            return;
        };
        if !matches!(event, WindowEvent::RedrawRequested) {
            if setup.handle_event(&event) {
                self.leave_setup_window(event_loop);
            }
            return;
        }
        // 표면이 다음 시도를 기다리면 그리지 않는다. 그 시각에 `drive_deferred_repaints`가 깨운다.
        if setup.gpu.as_ref().is_some_and(GpuState::surface_ready) {
            // 표면을 얻지 못했으면 복구 상태가 다음 시도 시각과 기록을 정했다.
            let _recovering = setup.render(&mut self.boot_screen_toasts);
            if let Some(gpu) = &mut setup.gpu {
                Self::copy_boot_screen_text(
                    &mut self.boot_screen_clipboard,
                    &mut self.boot_screen_toasts,
                    &self.view.display_owner,
                    gpu,
                    &setup.window,
                );
            }
        }
        // RedrawRequested에서 다시 요청하면 유휴 상태에도 렌더가 계속 반복된다.
        if let Some(gpu) = &mut setup.gpu {
            gpu.handle_egui_event(&setup.window, &event);
        }
    }
}

#[cfg(test)]
#[path = "tests/setup_window_tests.rs"]
mod tests;
