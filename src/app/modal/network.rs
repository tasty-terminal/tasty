//! 한 번에 하나만 여는 네트워크 창. 창의 수명과 구성 작업의 수명은 서로 독립이다.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tasty_network_runtime::NetworkNodes;
use tasty_settings::NetworkRole;
use tasty_ui_widgets::network::FailedAttempt;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::app::App;
use crate::view::network::{NetworkView, data::Snapshot};
use crate::view::ui::View as _;

impl App {
    pub(crate) fn process_pending_open_network_window(&mut self, event_loop: &ActiveEventLoop) {
        let mut open = false;
        for w in self.main_windows_iter_mut() {
            open |= std::mem::take(&mut w.state.dialogs.pending_open_network_window);
        }
        if open {
            self.open_network_window(event_loop)
        }
    }

    fn open_network_window(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(id) = self.state.network_view_id {
            if let Some(w) = self.view.views.get(&id) {
                w.base().winit.set_minimized(false);
                w.base().winit.focus_window();
                return;
            }
            self.state.network_view_id = None;
        }
        use winit::window::WindowAttributes;

        // OS 창 크기라 UI 배율을 곱하지 않으므로 배율 1의 Theme에서 읽는다. 색은 쓰지 않는다.
        let unzoomed = crate::theme::Theme::with_colors_and_zoom(
            crate::theme::mocha_fallback_colors(),
            false,
            1.0,
        );
        let mut attrs = WindowAttributes::default()
            .with_title(crate::i18n::t("network_window.title"))
            .with_inner_size(winit::dpi::LogicalSize::new(
                f64::from(unzoomed.network_window_width().value()),
                f64::from(unzoomed.network_window_height().value()),
            ))
            .with_min_inner_size(winit::dpi::LogicalSize::new(
                f64::from(unzoomed.network_window_min_width().value()),
                f64::from(unzoomed.network_window_min_height().value()),
            ))
            .with_visible(false);
        if let Some(icon) = crate::app_icon::winit_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        // 창·GPU 생성이 실패해도 기존 창은 유지하고 네트워크 창 열기만 취소한다.
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.notify_window_creation_failed(
                    crate::app::startup::window_lifecycle::WindowCreationTarget::Network,
                    crate::app::event::WindowRequestOrigin::User,
                    "failed to create network window",
                    e,
                );
                return;
            }
        };
        let appearance = self
            .focused_pair()
            .map(|(_, engine)| engine.runtime.settings.appearance.clone())
            .or_else(|| {
                self.services
                    .latest_settings()
                    .map(|s| s.appearance.clone())
            })
            .unwrap_or_default();
        let gpu = match self.create_child_gpu(window.clone(), &appearance) {
            Ok(g) => g,
            Err(e) => {
                self.notify_window_creation_failed(
                    crate::app::startup::window_lifecycle::WindowCreationTarget::Network,
                    crate::app::event::WindowRequestOrigin::User,
                    "failed to initialize GPU for network window",
                    e,
                );
                return;
            }
        };

        let id = window.id();
        let clipboard = self.window_clipboard(&window);
        let now = Instant::now();
        let mut view = NetworkView::new(gpu, window, clipboard, now);
        sync(&mut view, &self.services.network, now);
        crate::view::ui::present_first_frame(&mut view);
        self.view.views.insert(id, Box::new(view));
        self.state.network_view_id = Some(id);
    }

    pub(crate) fn network_deadline(&self) -> Option<Instant> {
        let view = self
            .view
            .views
            .get(&self.state.network_view_id?)?
            .as_any()
            .downcast_ref::<NetworkView>()?;
        Some(view.next_read.min(view.next_budget))
    }

    pub(crate) fn sync_network_window(&mut self) {
        if let Some(id) = self.state.network_view_id
            && let Some(view) = self
                .view
                .views
                .get_mut(&id)
                .and_then(|v| v.as_any_mut().downcast_mut::<NetworkView>())
        {
            sync(view, &self.services.network, Instant::now());
        }
    }

    pub(crate) fn on_network_window_closed(&mut self, id: WindowId) {
        if self.state.network_view_id == Some(id) {
            self.view.views.remove(&id);
            self.state.network_view_id = None;
        }
    }
}

fn sync(view: &mut NetworkView, service: &NetworkNodes, now: Instant) {
    let retry = std::mem::take(&mut view.retry_read);
    let request = view.configure.take();
    if request.is_none() && !retry && now < view.next_read && now < view.next_budget {
        return;
    }
    let settings = service.settings();
    let mut next = Snapshot::empty(settings.role);
    if settings.role == NetworkRole::Master {
        if let Some(request) = request
            && view.snapshot.running.is_none()
        {
            view.refused = service
                .start_configure(
                    u64::from(request.timeout) * 1000,
                    u64::from(request.size) * 1024,
                    None,
                )
                .err()
                .map(|e| e.message);
        }
        let run = service.configure_status(None).unwrap_or_default();
        let current = service.show(false);
        let changed = current.as_ref().is_ok_and(|g| {
            g["config"]["config_id"].as_str() != view.snapshot.graph.config_id.as_deref()
        });
        if now >= view.next_budget
            || changed
            || retry
            || matches!(
                view.snapshot.read,
                tasty_ui_widgets::network::NetworkRead::Loading
            )
        {
            view.next_budget = now + Duration::from_millis(settings.poll_interval_ms.max(5000));
            if let Err(e) = service.refresh_budgets() {
                tracing::debug!(reason = %e.message, "could not start network budget reads");
            }
        }
        next.load(
            current,
            service.show(true).unwrap_or_default(),
            run,
            service.budgets(),
        );
        if next.running.is_some() || changed {
            view.refused = None;
        } else if let Some(reason) = &view.refused {
            next.attempt = Some(FailedAttempt {
                id: String::new(),
                at: String::new(),
                graph: None,
                reason: reason.clone(),
            });
        }
    } else {
        view.refused = None;
        view.next_budget = now + Duration::from_secs(1);
    }
    view.next_read = now
        + if next.running.is_some() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(1)
        };
    if view.snapshot != next {
        view.snapshot = next;
        view.mark_dirty();
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/network_tests.rs"]
mod tests;
