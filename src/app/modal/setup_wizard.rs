//! 도구 메뉴에서 여는 마법사는 첫 실행 창과 달리 기존 런타임의 모달이다.

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/setup_wizard_tests.rs"]
mod tests;

use std::sync::Arc;
use winit::event_loop::ActiveEventLoop;

use crate::app::App;
use crate::app::event::WindowRequestOrigin;
use crate::app::startup::first_run::wizard::WizardOrigin;
use crate::app::startup::setup_window;
use crate::app::startup::window_lifecycle::WindowCreationTarget;
use crate::view::{ModalKind, SetupWizardView, ui::present_first_frame};

impl App {
    pub(crate) fn open_setup_wizard_modal(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_modal_active() {
            return;
        }
        let init = self.resolve_settings_init_data();
        let scale = init.settings.appearance.ui_scale_factor();
        let attrs = setup_window::attributes(scale, WizardOrigin::Reopen);
        let window = match event_loop.create_window(attrs) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                self.notify_window_creation_failed(
                    WindowCreationTarget::SetupWizard,
                    WindowRequestOrigin::User,
                    "failed to create setup wizard window",
                    error,
                );
                return;
            }
        };
        #[cfg(target_os = "linux")]
        if let Some(server) =
            crate::view::settings::decoration_step(false, window.is_decorated()).fit
            && let Some(applied) = crate::view::settings::fit_window_height(
                &window,
                &setup_window::chrome_size(scale),
                server,
            )
        {
            tracing::debug!("setup wizard starts at {applied:?} with server decorations");
        }
        let gpu = match self.create_child_gpu(window.clone(), &init.settings.appearance) {
            Ok(gpu) => gpu,
            Err(error) => {
                self.notify_window_creation_failed(
                    WindowCreationTarget::SetupWizard,
                    WindowRequestOrigin::User,
                    "failed to initialize GPU for setup wizard",
                    error,
                );
                return;
            }
        };
        let id = window.id();
        let clipboard = self.window_clipboard(&window);
        let mut view =
            SetupWizardView::new(gpu, window, clipboard, init.settings, init.plugin_pages);
        present_first_frame(&mut view);
        self.open_modal(Box::new(view), id, ModalKind::SetupWizard);
    }

    /// 창을 버릴 때는 마법사가 잠겨 있어도 미리보기 언어를 되돌리고 테마 제거 대기를 거둔다.
    pub(crate) fn cancel_setup_wizard(&mut self) {
        if let Some(wizard) = self
            .view
            .active_modal_id()
            .and_then(|id| self.view.views.get_mut(&id))
            .and_then(|view| view.as_any_mut().downcast_mut::<SetupWizardView>())
        {
            wizard.cancel();
        }
    }
}
