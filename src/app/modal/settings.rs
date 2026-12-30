//! Settings 모달을 열고 닫을 때 저장 실패를 알린다.

use std::sync::Arc;

use crate::app::App;
use crate::view;

struct SettingsInitData {
    settings: crate::settings::Settings,
    file_format: Arc<crate::file::format::FileFormatRegistry>,
    file_handler: Arc<crate::file::handler::FileHandlerRegistry>,
    plugin_pages: Vec<tasty_host_plugin::SettingsPageEntry>,
}

/// 설정창의 inner·최소 크기(논리). settings-window-width × settings-window-height이고, 앱이 제목 줄을 그리면
/// 높이가 settings-window-csd-height(제목 줄 titlebar-height만큼 더 높다)라 제목 줄 아래 1100 × 700은 같다.
/// 창 생성 시점의 크기라 UI 배율을 곱하지 않는다.
pub(crate) fn settings_window_size(app_titlebar: bool) -> winit::dpi::LogicalSize<f32> {
    use tasty_design_tokens::generated::component::settings::{WINDOW_HEIGHT, WINDOW_WIDTH};
    use tasty_design_tokens::generated::semantic::TITLEBAR_HEIGHT;
    let titlebar = if app_titlebar {
        TITLEBAR_HEIGHT.value()
    } else {
        0.0
    };
    winit::dpi::LogicalSize::new(WINDOW_WIDTH.value(), WINDOW_HEIGHT.value() + titlebar)
}

/// 설정창의 크기 규격. 사용자가 크기를 바꿀 수 있어 최소 크기로 쓴다.
#[cfg(target_os = "linux")]
pub(crate) fn settings_chrome_size() -> view::settings::ChromeSize {
    view::settings::ChromeSize {
        app_titlebar: settings_window_size(true),
        server_decorated: settings_window_size(false),
        fixed: false,
    }
}

impl App {
    pub(crate) fn open_settings_modal(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.open_settings_with_setup(event_loop, false);
    }

    pub(crate) fn open_settings_with_setup(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        setup: bool,
    ) {
        if self.view.is_modal_active() {
            return;
        }

        use winit::window::WindowAttributes;

        // Linux는 앱이 제목 줄을 그리므로 그만큼 높은 settings-window-csd-height로 만든다.
        let size = settings_window_size(cfg!(target_os = "linux"));
        let mut attrs = WindowAttributes::default()
            .with_title("Tasty Settings")
            .with_inner_size(size)
            .with_min_inner_size(size)
            .with_visible(false); // Start hidden, show after first render
        if let Some(icon) = crate::app_icon::winit_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }
        // Linux는 OS 장식이 Tasty 테마를 따르지 않으므로 끄고 제목 줄을 앱이 그린다(`SettingsChrome`).
        // macOS·Windows는 OS 장식을 그대로 쓴다.
        #[cfg(target_os = "linux")]
        {
            attrs = crate::platform::window_chrome::apply_csd_attributes(attrs);
        }

        // 생성 실패 시 기존 창은 유지하며 설정 모달 열기만 취소한다.
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.notify_window_creation_failed(
                    crate::app::startup::window_lifecycle::WindowCreationTarget::Settings,
                    crate::app::event::WindowRequestOrigin::User,
                    "failed to create settings window",
                    e,
                );
                return;
            }
        };

        // Wayland 컴포지터가 서버 장식을 골랐으면(첫 configure를 받은 뒤 정해진다) 제목 줄이 없으므로 700으로 줄인다.
        // 창은 앱 제목 줄 크기로 만들었다.
        #[cfg(target_os = "linux")]
        if let Some(server) = view::settings::decoration_step(false, window.is_decorated()).fit
            && let Some(applied) =
                view::settings::fit_window_height(&window, &settings_chrome_size(), server)
        {
            // 아래 GPU 생성이 창의 지금 inner 크기를 읽으므로 따로 넘기지 않는다.
            tracing::debug!("settings window starts at {applied:?} with server decorations");
        }

        let init = self.resolve_settings_init_data();

        let gpu = match self.create_child_gpu(window.clone(), &init.settings.appearance) {
            Ok(g) => g,
            Err(e) => {
                self.notify_window_creation_failed(
                    crate::app::startup::window_lifecycle::WindowCreationTarget::Settings,
                    crate::app::event::WindowRequestOrigin::User,
                    "failed to initialize GPU for settings",
                    e,
                );
                return;
            }
        };

        let modal_window_id = window.id();
        self.settings_edit_owner = Some(crate::app::settings::settings_edit::SettingsEditOwner {
            format: init.file_format.clone(),
            handler: init.file_handler.clone(),
        });
        let clipboard = self.window_clipboard(&window);
        let mut modal = view::SettingsView::new(
            gpu,
            window,
            clipboard,
            init.settings,
            crate::runtime::file_catalog::FormatCatalog::new(init.file_format),
            crate::runtime::file_catalog::HandlerCatalog::new(init.file_handler),
        );
        modal.set_plugin_shortcuts(self.snapshot_plugin_shortcuts());
        modal.set_share_notices(self.state.share_notices.clone());
        modal.show_hub_account(self.state.hub_account.state());
        modal.set_plugin_settings_pages(init.plugin_pages);
        modal.set_bar_badges(self.bar_badges());
        modal.set_budget_facts(crate::app::settings::budget_settings::facts(
            &self.live_session_processes(),
        ));
        self.apply_pending_tab_overrides(&mut modal);
        if setup {
            modal.open_setup();
        }
        crate::view::ui::present_first_frame(&mut modal);
        self.open_modal(
            Box::new(modal),
            modal_window_id,
            crate::view::ModalKind::Settings,
        );
        tracing::info!("opened settings modal {:?}", modal_window_id);
    }

    /// 설정 창이 이 프레임에 고른 UI 배율을 적용하고 저장한다. 나머지 편집은 Save까지 창에 남는다.
    pub(crate) fn apply_picked_ui_scale(&mut self, id: winit::window::WindowId) {
        let Some((scale, opened)) = self.settings_view_mut(id).and_then(|view| {
            let scale = view.picked_ui_scale()?;
            Some((scale, view.opened_settings().clone()))
        }) else {
            return;
        };
        let applied = self.apply_ui_scale(scale, &opened);
        if let Some(view) = self.settings_view_mut(id) {
            view.settle_ui_scale(&applied);
        }
    }

    /// 지금 설정에서 UI 배율만 바꿔 적용하고 저장한다. 적용 뒤의 배율을 돌려준다.
    ///
    /// 카테고리 끄기를 Save 한 설정은 구조 변경이 끝날 때까지 journal 에서 기다린다. 배율 하나가 그 Save 를
    /// 대체하지 않도록 설정 세대를 올리지 않고, 기다리는 사본에도 배율을 넣어 나중에 적용될 때 옛 배율로
    /// 돌아가지 않게 한다.
    pub(crate) fn apply_ui_scale(
        &mut self,
        scale: String,
        opened: &crate::settings::Settings,
    ) -> String {
        let next = view::settings::live_scale::with_scale(
            self.applied_settings().unwrap_or(opened),
            scale,
        );
        let picked = next.appearance.ui_scale.clone();
        let origin = crate::intent::IntentOrigin::User {
            source: crate::intent::UserSource::Menu("settings_ui_scale"),
        };
        if !self.journal.has_pending_settings() {
            self.cascade_settings_updated(next, &origin, None);
        } else if let Err(reason) = next.validate_runtime() {
            tracing::error!("settings not applied: {reason}");
            self.settle_settings_rejected(&origin, None, reason);
        } else {
            self.journal.patch_pending_settings(|settings, _| {
                settings.appearance.ui_scale.clone_from(&picked)
            });
            self.apply_settings_after_structure(next, &origin, None);
        }
        self.applied_settings()
            .map_or(picked, |settings| settings.appearance.ui_scale.clone())
    }

    /// 엔진이 지금 쓰는 설정. 엔진이 하나도 없으면 없다.
    fn applied_settings(&self) -> Option<&crate::settings::Settings> {
        self.engines()
            .windowed_and_parked()
            .next()
            .map(|engine| &engine.runtime.settings)
    }

    pub(crate) fn settings_view_mut(
        &mut self,
        id: winit::window::WindowId,
    ) -> Option<&mut view::SettingsView> {
        self.view
            .views
            .get_mut(&id)?
            .as_any_mut()
            .downcast_mut::<view::SettingsView>()
    }

    /// 본체 바가 그리는 배지: Plugins 배지 수와 포커스 창의 알림 미확인 개수(메인 창 그리기와 같은 값).
    pub(crate) fn bar_badges(&self) -> crate::settings_ui::BarBadges {
        let unread = self.focused_pair().map_or([0; 3], |(_, engine)| {
            let n = engine.live.notifications.unread_counts(None);
            [n.error, n.warning, n.info]
        });
        crate::settings_ui::BarBadges {
            plugins: self
                .plugin_manager
                .as_ref()
                .map_or(0, |m| m.attention_count()),
            unread,
        }
    }

    /// 포커스 창의 설정·레지스트리를 사용한다. 없으면 설정 파일을 읽고 빈 파일 레지스트리를 만든다.
    /// 떠 있는 세션의 `(종류, 세션 프로세스 pid)`. PTY 가 없거나 pid 를 모르는 세션은 뺀다.
    fn live_session_processes(&self) -> Vec<(String, u32)> {
        let Some((_, engine)) = self.focused_pair() else {
            return Vec::new();
        };
        self.services
            .tasks
            .budget()
            .live_sessions()
            .into_iter()
            .filter_map(|(surface, kind)| {
                let pid = engine.runtime.terminals.pty(surface)?.process_id()?;
                Some((kind, pid))
            })
            .collect()
    }

    fn resolve_settings_init_data(&self) -> SettingsInitData {
        let settings = if let Some((_, engine)) = self.focused_pair() {
            engine.runtime.settings.clone()
        } else {
            crate::settings::Settings::load()
        };

        let file_format = self.services.registries.file_format.clone();
        let file_handler = self.services.registries.file_handler.clone();
        let plugin_pages: Vec<tasty_host_plugin::SettingsPageEntry> = self
            .plugin_manager
            .as_ref()
            .map(|mgr| mgr.settings_pages.iter().cloned().collect())
            .unwrap_or_default();

        SettingsInitData {
            settings,
            file_format,
            file_handler,
            plugin_pages,
        }
    }

    /// 플러그인 Configure, 파일 핸들러, 권한 화면 진입 요청과 debug 빌드에서 지정한
    /// 초기 탭·하위 탭을 적용한다.
    fn apply_pending_tab_overrides(&mut self, modal: &mut view::SettingsView) {
        if std::mem::take(&mut self.state.pending_settings_plugin_tab) {
            modal.focus_plugin_tab();
        }
        if std::mem::take(&mut self.state.pending_settings_file_handler_tab) {
            modal.focus_file_handler_tab();
        }
        if std::mem::take(&mut self.state.pending_settings_macos_permissions_tab) {
            modal.focus_macos_permissions_tab();
        }
        #[cfg(debug_assertions)]
        {
            let tab = self.state.pending_settings_tab.take();
            let subtab = self.state.pending_settings_subtab.take();
            crate::app::requests_in::ipc::warn_unknown_debug_tabs(
                tab.as_deref(),
                subtab.as_deref(),
                modal.apply_debug_tabs(tab.as_deref(), subtab.as_deref()),
            );
        }
    }
}
