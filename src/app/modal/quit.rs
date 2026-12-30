//! close_behavior가 ask일 때 종료 여부를 확인한다.

use tasty_type_geometry::length::LogicalPx;
use winit::event_loop::ActiveEventLoop;

use crate::AppEvent;
use crate::app::App;

/// OS 종료 확인 창의 크기. 갤러리에 같은 값의 사본이 있다.
/// 테마 내부 간격이 아니므로 디자인 토큰으로 치환하지 않는다.
const WINDOW_W: LogicalPx = LogicalPx(400.0);
const WINDOW_H: LogicalPx = LogicalPx(200.0);

impl App {
    /// Closing or replacing the modal drops its deadline along with its view.
    pub(crate) fn quit_deadline(&self) -> Option<std::time::Instant> {
        self.view
            .views
            .get(&self.view.active_modal_id()?)?
            .as_any()
            .downcast_ref::<crate::view::QuitView>()?
            .deadline
    }

    pub(crate) fn handle_quit_requested(&mut self, event_loop: &ActiveEventLoop) {
        if self.quit_before_boot(event_loop) {
            return;
        }
        if self
            .view
            .active_modal_id()
            .and_then(|id| self.view.views.get(&id))
            .and_then(|v| v.as_any().downcast_ref::<crate::view::SetupWizardView>())
            .is_some_and(crate::view::SetupWizardView::close_locked)
        {
            return;
        }
        let quit_modal_open = self
            .view
            .active_modal_id()
            .and_then(|id| self.view.views.get(&id))
            .map(|m| m.as_any().downcast_ref::<crate::view::QuitView>().is_some())
            .unwrap_or(false);
        if quit_modal_open {
            self.close_active_modal();
            self.begin_shutdown(event_loop);
            return;
        }
        // 중단된 저널에서는 확인 창이 입력을 받지 못하고 최소화 요청이 처리되지 않는다. 마지막 창을 닫을 때와 같다.
        if self.journal.is_halted() {
            tracing::info!(
                "quit requested while the journal is halted; quitting without confirmation"
            );
            self.begin_shutdown(event_loop);
            return;
        }

        let behavior = self
            .engines()
            .all()
            .next()
            .map(|e| e.runtime.settings.general.close_behavior.clone())
            .unwrap_or_else(|| "ask".to_string());

        match behavior.as_str() {
            "quit" => {
                self.begin_shutdown(event_loop);
            }
            "minimize" => {
                crate::shortcuts::send_app_event(&self.view.proxy, AppEvent::Minimize);
            }
            _ => {
                self.close_active_modal();
                self.open_quit_modal(event_loop);
            }
        }
    }

    /// 확인 창을 만들 수 없으면 이미 요청한 종료를 계속한다.
    /// toast가 종료 화면에 가릴 수 있어 생략 사실을 오류 로그에도 남긴다.
    fn quit_without_confirmation(
        &mut self,
        context: &str,
        err: impl std::fmt::Display,
        event_loop: &ActiveEventLoop,
    ) {
        tracing::error!("{context}: {err} — quitting without the confirmation step");
        if let Some(view) = self.notice_window_mut() {
            view.state.toasts.push(
                crate::i18n::t("window_error.quit_confirm.skipped"),
                crate::adapters::ui::ToastKind::Error,
                crate::adapters::ui::ToastScope::Window,
            );
        }
        self.begin_shutdown(event_loop);
    }

    /// 창이 모두 최소화되면 포커스 창은 없어도 엔진은 남으므로 그 엔진의 글꼴을 쓴다. 엔진이 하나도 없을 때만 설정
    /// 파일을 읽는다.
    fn create_quit_gpu(
        &mut self,
        window: std::sync::Arc<winit::window::Window>,
    ) -> anyhow::Result<crate::gpu::GpuState> {
        let appearance = self
            .focused_pair()
            .map(|(_, engine)| engine)
            .or_else(|| self.engines().all().next())
            .map(|engine| engine.runtime.settings.appearance.clone())
            .unwrap_or_else(|| crate::settings::Settings::load().appearance);
        self.create_child_gpu(window, &appearance)
    }

    /// 실행 중에 여는 보조 창(종료 확인, 설정, Plugins, Preset)의 GPU. 엔진이 있으면 전역 테마가 이미 설치돼 있으므로
    /// 바꾸지 않는다. 엔진의 설정과 마지막으로 제출한 설정은 새 창이 없어진 테마를 대체한 뒤의 화면과 다를 수 있어
    /// 다시 설치할 값으로 쓰지 않는다. 엔진이 하나도 없을 때만 `appearance`의 테마를 설치한다.
    pub(super) fn create_child_gpu(
        &mut self,
        window: std::sync::Arc<winit::window::Window>,
        appearance: &crate::settings::AppearanceSettings,
    ) -> anyhow::Result<crate::gpu::GpuState> {
        if self.engines().all().next().is_some() {
            self.create_gpu_keeping_theme(window, appearance)
        } else {
            self.create_gpu_state(window, appearance)
        }
    }

    pub(crate) fn open_quit_modal(&mut self, event_loop: &ActiveEventLoop) {
        use winit::window::WindowAttributes;

        let mut attrs = WindowAttributes::default()
            .with_title("Tasty")
            .with_inner_size(winit::dpi::LogicalSize::new(
                WINDOW_W.value(),
                WINDOW_H.value(),
            ))
            .with_resizable(false)
            .with_visible(false);
        if let Some(icon) = crate::app_icon::winit_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        // 확인 창 실패 때문에 종료 자체를 막지 않는다.
        let window = match event_loop.create_window(attrs) {
            Ok(w) => std::sync::Arc::new(w),
            Err(e) => {
                self.quit_without_confirmation("failed to create quit modal window", e, event_loop);
                return;
            }
        };

        let gpu = match self.create_quit_gpu(window.clone()) {
            Ok(g) => g,
            Err(e) => {
                self.quit_without_confirmation(
                    "failed to initialize GPU for quit modal",
                    e,
                    event_loop,
                );
                return;
            }
        };

        let window_id = window.id();
        let mut modal = {
            let clipboard = self.window_clipboard(&window);
            crate::view::QuitView::new(gpu, window, clipboard)
        };
        crate::view::ui::present_first_frame(&mut modal);
        self.open_modal(Box::new(modal), window_id, crate::view::ModalKind::Quit);
    }
}

// X11 EventLoop 도우미로 창을 여는 시험이라 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "tests/quit_tests.rs"]
mod tests;
