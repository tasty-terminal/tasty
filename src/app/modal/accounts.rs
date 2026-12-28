//! 계정 창 열기와 틱 조정. 창은 플러그인 매니저를 보지 않으므로 페이지 인스턴스를 열고 닫는 일, 본문 context 전송,
//! 새 프레임 전달을 App 이 여기서 한다.

use std::sync::Arc;

use tasty_plugin_protocol::PopupCloseReason;

use crate::app::App;
use crate::app::plugins::plugin_display::{PluginDisplay, PluginDisplayRequest};
use crate::plugin_bridge::popup_render::page::MeshPage;
use crate::view;
use crate::view::accounts::ui::{AccountPageKey, AccountPageRow, PageSlot, sort_rows};
use crate::view::accounts::{AccountsRequests, AccountsView};
use crate::view::ui::View as _;

impl App {
    /// 계정 창을 연다. 이미 떠 있으면 그 창에 포커스를 준다. 다른 모달이 떠 있으면 열지 않는다.
    pub(crate) fn open_accounts_modal(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if self.view.is_modal_active() {
            if let Some(accounts) = self.accounts_view_mut() {
                accounts.base.winit.focus_window();
            }
            return;
        }

        use winit::window::WindowAttributes;

        // OS 창 크기라 UI 배율을 곱하지 않으므로 배율 1의 Theme에서 읽는다. 색은 쓰지 않는다.
        let unzoomed = crate::theme::Theme::with_colors_and_zoom(
            crate::theme::mocha_fallback_colors(),
            false,
            1.0,
        );
        let mut attrs = WindowAttributes::default()
            .with_title("Tasty Accounts")
            .with_inner_size(winit::dpi::LogicalSize::new(
                f64::from(unzoomed.accounts_window_width().value()),
                f64::from(unzoomed.accounts_window_height().value()),
            ))
            .with_min_inner_size(winit::dpi::LogicalSize::new(
                f64::from(unzoomed.accounts_window_min_width().value()),
                f64::from(unzoomed.accounts_window_min_height().value()),
            ))
            .with_visible(false);
        if let Some(icon) = crate::app_icon::winit_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        // 창·GPU 생성이 실패해도 기존 창은 유지하고 모달 열기만 취소한다.
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.notify_window_creation_failed(
                    crate::app::startup::window_lifecycle::WindowCreationTarget::Accounts,
                    crate::app::event::WindowRequestOrigin::User,
                    "failed to create accounts window",
                    e,
                );
                return;
            }
        };
        let appearance = self
            .focused_pair()
            .map(|(_, engine)| engine.runtime.settings.appearance.clone())
            .unwrap_or_else(|| crate::settings::Settings::load().appearance);
        let gpu = match self.create_child_gpu(window.clone(), &appearance) {
            Ok(g) => g,
            Err(e) => {
                self.notify_window_creation_failed(
                    crate::app::startup::window_lifecycle::WindowCreationTarget::Accounts,
                    crate::app::event::WindowRequestOrigin::User,
                    "failed to initialize GPU for accounts window",
                    e,
                );
                return;
            }
        };

        let rows = self.account_page_rows();
        let modal_window_id = window.id();
        let clipboard = self.window_clipboard(&window);
        let mut modal = AccountsView::new(
            gpu,
            window,
            clipboard,
            rows,
            self.last_account_page.as_ref(),
        );
        crate::view::ui::present_first_frame(&mut modal);
        self.open_modal(Box::new(modal), modal_window_id, view::ModalKind::Accounts);
        tracing::info!("opened accounts modal {:?}", modal_window_id);
    }

    pub(crate) fn accounts_view_mut(&mut self) -> Option<&mut AccountsView> {
        let id = self.view.active_modal_id()?;
        self.view
            .views
            .get_mut(&id)?
            .as_any_mut()
            .downcast_mut::<AccountsView>()
    }

    /// 번역한 제목 순서의 페이지 목록.
    fn account_page_rows(&self) -> Vec<AccountPageRow> {
        let mut rows: Vec<_> = self
            .plugin_manager
            .as_ref()
            .map(|mgr| mgr.plugin_account_pages())
            .unwrap_or_default()
            .into_iter()
            .map(|entry| AccountPageRow {
                key: AccountPageKey {
                    plugin: entry.plugin_id,
                    page: entry.page_id,
                },
                title: crate::adapters::ui::label_or_raw_key(&entry.title_key),
                plugin_name: entry.plugin_name,
                popup: entry.popup_id,
            })
            .collect();
        sort_rows(&mut rows);
        rows
    }

    /// 계정 창이 떠 있으면 목록·페이지 인스턴스·프레임을 매니저와 맞춘다. 틱마다 부른다.
    pub(crate) fn sync_accounts_window(&mut self) {
        if self.accounts_view_mut().is_none() {
            return;
        }
        let rows = self.account_page_rows();
        let Some(accounts) = self.accounts_view_mut() else {
            return;
        };
        accounts.set_rows(rows);
        let shown = accounts.state().selected_row().map(|row| row.key.clone());
        let activated = accounts
            .state_mut()
            .page_mut()
            .and_then(|page| page.take_activated().then(|| page_owner(page)));
        let AccountsRequests { closed, contexts } = accounts.take_requests();
        // 목록이 비면 고른 페이지가 없으므로 마지막으로 본 페이지가 남는다.
        if shown.is_some() && shown != self.last_account_page {
            self.last_account_page = shown;
        }
        // 사용자의 누름은 그 입력을 받은 플러그인의 요청보다 먼저 기록해야 한다.
        if let Some((instance, plugin)) = activated {
            for main in self.main_windows_iter_mut() {
                main.state
                    .plugin_popup_user_activated
                    .insert(instance, plugin.clone());
            }
        }
        if let Some(mgr) = self.plugin_manager.as_ref() {
            for (plugin, params) in contexts {
                PluginDisplayRequest::Popup { plugin, params }.apply(mgr);
            }
        }
        self.close_account_pages(closed);
        self.settle_account_page();
        self.hand_account_frame();
        self.hand_account_exit();
    }

    /// 매니저에서 사라진 페이지는 멈춘 상태로 두고, 아직 열지 않은 페이지는 연다.
    fn settle_account_page(&mut self) {
        let Some(accounts) = self.accounts_view_mut() else {
            return;
        };
        let open = accounts.state().page().map(MeshPage::instance);
        let wanted = match accounts.state().slot {
            PageSlot::Unopened => accounts
                .state()
                .selected_row()
                .map(|row| (row.key.plugin.clone(), row.popup.clone())),
            _ => None,
        };
        let slot = if let Some(instance) = open {
            // 열기 실패, 플러그인 종료, 플러그인이 스스로 닫음이 모두 인스턴스가 사라진 것으로 나타난다.
            let alive = self
                .plugin_manager
                .as_ref()
                .is_some_and(|mgr| mgr.popup_instance(instance).is_some());
            (!alive).then_some(PageSlot::Stopped)
        } else if let Some((plugin, popup)) = wanted {
            Some(self.open_account_page(plugin, &popup))
        } else {
            None
        };
        if let Some(slot) = slot
            && let Some(accounts) = self.accounts_view_mut()
        {
            accounts.state_mut().slot = slot;
            accounts.mark_dirty();
        }
    }

    fn open_account_page(&mut self, plugin: String, popup: &str) -> PageSlot {
        // 같은 팝업이 메인 창에 떠 있으면 플러그인은 인스턴스를 하나만 가지므로 먼저 닫는다.
        let shown = self
            .plugin_manager
            .as_ref()
            .and_then(|mgr| mgr.find_open_popup_instance(&plugin, popup));
        if let Some(instance) = shown {
            self.close_popup_now(instance);
        }
        match self
            .plugin_manager
            .as_mut()
            .and_then(|mgr| mgr.open_account_page(&plugin, popup))
        {
            Some(instance) => PageSlot::Open(Box::new(MeshPage::new(instance, plugin))),
            None => PageSlot::Stopped,
        }
    }

    /// 매니저가 받은 새 프레임을 창에 넘긴다.
    fn hand_account_frame(&mut self) {
        let Some(id) = self.view.active_modal_id() else {
            return;
        };
        let (Some(mgr), Some(accounts)) = (
            self.plugin_manager.as_ref(),
            self.view
                .views
                .get_mut(&id)
                .and_then(|view| view.as_any_mut().downcast_mut::<AccountsView>()),
        ) else {
            return;
        };
        let Some(page) = accounts.state_mut().page_mut() else {
            return;
        };
        let display = PluginDisplay::new(mgr);
        let Some(frame) = display.popup_mesh_frame(page.instance()) else {
            return;
        };
        if page.frame_stamp() == Some((frame.frame_seq, frame.generation)) {
            return;
        }
        let frame = display.retain_frame(frame, page.plugin());
        page.set_frame(frame);
        accounts.mark_dirty();
    }

    /// 페이지의 Tab 이 끝을 지났으면 창에 넘긴다.
    fn hand_account_exit(&mut self) {
        let Some(instance) = self
            .accounts_view_mut()
            .and_then(|accounts| accounts.state().page().map(MeshPage::instance))
        else {
            return;
        };
        let exit = self
            .plugin_manager
            .as_mut()
            .and_then(|mgr| mgr.take_account_page_exit(instance));
        if let Some(exit) = exit
            && let Some(accounts) = self.accounts_view_mut()
        {
            if let Some(page) = accounts.state_mut().page_mut() {
                page.leave(exit);
            }
            accounts.mark_dirty();
        }
    }

    /// 입력 없이 다시 그리기를 요청한 플러그인이 계정 페이지면 창을 다시 그린다.
    pub(crate) fn repaint_account_page(&mut self, invalidated: &[u64]) {
        let Some(accounts) = self.accounts_view_mut() else {
            return;
        };
        if let Some(page) = accounts.state_mut().page_mut()
            && invalidated.contains(&page.instance())
        {
            page.request_repaint();
            accounts.mark_dirty();
        }
    }

    /// 닫히는 계정 창의 페이지를 닫고, 마지막 틱 뒤에 고른 페이지까지 기억한다. 기억은 실행 중에만 남는다.
    pub(crate) fn finish_accounts_view(&mut self, accounts: &mut AccountsView) {
        if let Some(row) = accounts.state().selected_row() {
            self.last_account_page = Some(row.key.clone());
        }
        let pages = accounts.take_pages();
        self.close_account_pages(pages);
        for main in self.main_windows_iter_mut() {
            main.state.accounts_open = false;
            main.mark_dirty();
        }
    }

    pub(crate) fn close_account_pages(&mut self, pages: Vec<MeshPage>) {
        for page in pages {
            let instance = page.instance();
            // 이미 사라진 인스턴스에는 닫기를 보내지 않는다.
            if self
                .plugin_manager
                .as_ref()
                .is_some_and(|mgr| mgr.popup_instance(instance).is_some())
            {
                self.close_popup_now(instance);
            }
        }
    }

    /// 닫기를 공용 큐에 넣고 바로 비운다. 미루면 같은 회차의 열기가 곧 닫힐 인스턴스를 돌려받는다.
    fn close_popup_now(&mut self, instance: u64) {
        self.enqueue_plugin_popup_close(instance, PopupCloseReason::HostShutdown);
        self.dispatch_plugin_popup_events();
    }
}

fn page_owner(page: &MeshPage) -> (u64, String) {
    (page.instance(), page.plugin().to_string())
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/accounts_tests.rs"]
mod tests;
