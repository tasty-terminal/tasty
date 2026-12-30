#[cfg(target_os = "linux")]
mod chrome;
pub(crate) mod live_scale;
pub mod ui;

#[cfg(target_os = "linux")]
pub(crate) use chrome::{
    ChromeSize, LiveInput, SettingsChrome, TitlebarLook, decoration_step, fit_window_height,
};

use std::sync::Arc;

use winit::event::WindowEvent;

use crate::adapters::ui::{LayoutContext, ToastManager, ToastScope};
use crate::app::hub_account::{HubAccountState, HubAsks, HubEvent, SaveNews, SlotDocument};
use crate::gpu::GpuState;
use crate::runtime::file_catalog::FormatCatalog as FileFormatRegistry;
use crate::runtime::file_catalog::HandlerCatalog as FileHandlerRegistry;
use crate::settings::Settings;
use crate::settings_ui::{self, PluginShortcutDraft, PluginShortcutSnapshot, SettingsUiState};
use crate::view::ui::{View, sealed};
use crate::view::{ModalView, ViewAction, ViewBase, ViewCtx};

/// 설정 모달 윈도우. egui 기반 설정 UI를 렌더한다.
pub struct SettingsView {
    pub base: ViewBase,
    pub settings: Settings,
    settings_ui_state: SettingsUiState,
    /// `FileHandler` 탭의 Extension Mapping sub-tab 에서 사용. Save 시 user TOML 에 직접 저장.
    file_format: FileFormatRegistry,
    /// 같은 사용자 TOML의 handler 섹션을 함께 내보내 저장 시 보존한다.
    file_handler: FileHandlerRegistry,
    shown: bool,
    double_tap: crate::double_tap::DoubleTapDetector,
    captured_double_tap: Option<String>,
    close: SettingsClose,
    original_restore_content: bool,
    /// 창을 열 때의 설정. 저장할 때 창이 바꾸지 않은 값을 그사이 다른 경로가 바꿨는지 가린다.
    opened_settings: Settings,
    pub(crate) toasts: ToastManager,
    /// This window's clipboard: egui widget copies go through the copy door with it.
    clipboard: crate::clipboard::terminal::TerminalClipboard,
    /// Linux는 OS 장식을 끄고 제목 줄·창 가장자리를 앱이 맡는다.
    #[cfg(target_os = "linux")]
    chrome: SettingsChrome,
    /// 지금 처리하는 창 사건이 저널 보류 뒤 재생된 것인지(`set_input_replayed`).
    #[cfg(target_os = "linux")]
    input_replayed: bool,
}

#[derive(Default)]
struct SettingsClose {
    should_close: bool,
    /// footer Save 로 닫혔는가. plugin override draft 는 이것이 참일 때만 회수된다 —
    /// Cancel · 창 닫기 · 설정 토글 키로 닫으면 그 draft 는 버려진다.
    committed: bool,
}

impl SettingsClose {
    fn panel_result(&mut self, action: Option<bool>, titlebar_close: bool) {
        if let Some(committed) = close_outcome(action, titlebar_close) {
            self.should_close = true;
            self.committed = committed;
        }
    }

    fn refuse_save(
        &mut self,
        state: &mut SettingsUiState,
        blocked: settings_ui::plugin_rules::Blocked,
    ) {
        *self = Self::default();
        state.save_blocked(blocked);
    }
}

impl SettingsView {
    pub(crate) fn take_share_requests(
        &mut self,
    ) -> Vec<crate::app::settings::settings_share::ShareRequest> {
        self.settings_ui_state.share.take_requests()
    }

    pub(crate) fn accept_share_result(
        &mut self,
        ticket: u64,
        result: crate::app::settings::settings_share::ShareResult,
    ) {
        self.settings_ui_state.accept_share(ticket, result);
        self.mark_dirty();
    }

    /// App이 드는 결과 알림을 함께 본다. 첫 프레임 전에 부른다.
    pub(crate) fn set_share_notices(&mut self, notices: settings_ui::ShareNotices) {
        self.settings_ui_state.share.set_notices(notices);
    }

    pub(crate) fn take_hub_asks(&mut self) -> HubAsks {
        self.settings_ui_state.hub.take_asks()
    }

    /// Tasty Hub 로그인의 상태가 바뀌었으면 옮기고 다시 그린다.
    pub(crate) fn show_hub_account(&mut self, state: &HubAccountState) {
        if self.settings_ui_state.hub.accept(state) {
            self.mark_dirty();
        }
    }

    /// 끝난 Tasty Hub 일 가운데 이 창이 알릴 것을 토스트로 띄운다.
    pub(crate) fn tell_hub_events(&mut self, events: &[HubEvent]) {
        for (message, kind) in self.settings_ui_state.hub_toasts(events) {
            self.toasts.push(message, kind, ToastScope::Window);
            self.mark_dirty();
        }
    }

    /// 저장 화면이 기다리던 말을 전한다. 이미 떠난 화면의 것은 버린다.
    pub(crate) fn hear_hub_save(&mut self, screen: u64, news: SaveNews) {
        self.settings_ui_state.hear_hub_save(screen, news);
        self.mark_dirty();
    }

    /// 받은 저장 칸을 연다.
    pub(crate) fn accept_hub_document(&mut self, document: SlotDocument) {
        self.settings_ui_state.accept_hub_document(document);
        self.mark_dirty();
    }

    /// 가져오기가 끝났는지 모른다는 알림이 새로 생겼다.
    pub(crate) fn share_unfinished_changed(&mut self) {
        self.settings_ui_state.unfinished_changed();
        self.mark_dirty();
    }

    /// 창을 닫지 않는 저장이 끝났다.
    pub(crate) fn share_saved(&mut self, saved: Result<(), settings_ui::SaveFailure>) {
        self.settings_ui_state.share.saved(saved);
        self.mark_dirty();
    }

    /// 창의 편집본을 저장할 수 있는지 판정한다. 푸터의 Save와 같은 판정이다.
    pub(crate) fn check_save(
        &mut self,
        current: Option<&Settings>,
    ) -> settings_ui::plugin_rules::SaveCheck {
        if let Some(draft) = self.settings_ui_state.draft() {
            self.settings = draft.clone();
        }
        settings_ui::plugin_rules::check_save(
            &self.opened_settings,
            &self.settings,
            current,
            self.plugin_settings_pages(),
        )
    }

    /// 창을 닫지 않는 저장에 넘길 편집. 플러그인 단축키 초안과 설정 값이 아닌 편집이다. 저장이 끝날 때까지 창에도
    /// 남는다.
    pub(crate) fn begin_save(
        &mut self,
    ) -> (
        PluginShortcutDraft,
        crate::app::settings::settings_edit::SettingsEdits,
    ) {
        let clear_scrollback =
            self.original_restore_content && !self.settings.general.restore_surface_content;
        self.settings_ui_state.begin_save(
            &self.opened_settings,
            &self.settings,
            &self.file_format,
            clear_scrollback,
        )
    }

    /// 끝난 저장을 창에 옮긴다. 저장된 편집만 편집에서 빠지고 `current`가 새 기준이 된다. 저장하지 못한 것이 있으면 일부만
    /// 저장했을 때의 남은 편집을 돌려준다.
    pub(crate) fn settle_save(
        &mut self,
        saved: settings_ui::SavedParts,
        current: Option<&Settings>,
    ) -> Result<(), Vec<settings_ui::EditPart>> {
        self.mark_dirty();
        let Some((submitted, left)) = self.settings_ui_state.settle_save(&saved) else {
            return Err(Vec::new());
        };
        if saved.settings {
            let current = current.unwrap_or(&submitted);
            let mut base = submitted.clone();
            if !saved.categories {
                // 끄지 못했으므로 끄기는 아직 편집이다.
                base.general.workspace_categories_enabled =
                    current.general.workspace_categories_enabled;
            }
            self.rebase_from(&base, current);
        }
        if saved.all() { Ok(()) } else { Err(left) }
    }

    /// 가져오기 / 내보내기 화면에서 이 프레임에 누른 것을 이어 간다.
    fn settle_share(&mut self) {
        if self.settings_ui_state.settle_share(
            &self.opened_settings,
            &mut self.settings,
            &self.file_format,
        ) {
            self.mark_dirty();
        }
    }

    pub fn new(
        gpu: GpuState,
        winit: Arc<winit::window::Window>,
        clipboard: crate::clipboard::terminal::TerminalClipboard,
        settings: Settings,
        file_format: FileFormatRegistry,
        file_handler: FileHandlerRegistry,
    ) -> Self {
        settings_ui::install_monitor_probe(&gpu.egui_ctx, &winit);
        Self {
            #[cfg(target_os = "linux")]
            chrome: SettingsChrome::new(
                &winit,
                crate::app::modal::settings::settings_chrome_size(),
            ),
            #[cfg(target_os = "linux")]
            input_replayed: false,
            base: ViewBase::new(gpu, winit),
            clipboard,
            original_restore_content: settings.general.restore_surface_content,
            opened_settings: settings.clone(),
            settings,
            settings_ui_state: SettingsUiState::new(),
            file_format,
            file_handler,
            shown: false,
            double_tap: crate::double_tap::DoubleTapDetector::new(),
            captured_double_tap: None,
            close: SettingsClose::default(),
            toasts: ToastManager::for_settings_window(),
        }
    }

    /// halt 중 제목 줄 닫기 버튼 클릭인지. 참이면 호출자가 모달을 닫는다(초안 폐기).
    #[cfg(target_os = "linux")]
    pub(crate) fn halted_close_click(&mut self, event: &WindowEvent) -> bool {
        // halt 동안 이 창의 Resized는 처리하지 않아 GPU 크기가 낡을 수 있다. 실제 창 크기를 읽는다.
        let width = self.base.winit.inner_size().width;
        self.chrome.halted_close_click(event, width)
    }

    /// 다음에 넘길 창 사건이 저널 보류 뒤 재생된 것인지 알린다. 재생된 누름으로는 OS 이동·리사이즈를 시작하지 않는다.
    #[cfg(target_os = "linux")]
    pub(crate) fn set_input_replayed(&mut self, replayed: bool) {
        self.input_replayed = replayed;
    }

    /// 창에서 골랐고 아직 적용하지 않은 UI 배율.
    pub(crate) fn picked_ui_scale(&self) -> Option<String> {
        live_scale::picked(&self.opened_settings, self.settings_ui_state.draft()?)
    }

    /// 적용이 끝난 UI 배율을 창에 맞춘다. 적용이 거절됐으면 `applied`는 이전 배율이라 카드도 되돌아간다.
    pub(crate) fn settle_ui_scale(&mut self, applied: &str) {
        live_scale::settle(&mut self.opened_settings, &mut self.settings, applied);
        if let Some(draft) = self.settings_ui_state.draft_mut() {
            draft.appearance.ui_scale = applied.to_string();
        }
        self.mark_dirty();
    }

    /// 창이 열린 동안 설정 전체가 바뀌었을 때 새 값 위에 다시 세운다. 저장하지 않은 편집은 새 값 위에 남는다.
    pub(crate) fn rebase(&mut self, current: &Settings) {
        let opened = self.opened_settings.clone();
        self.rebase_from(&opened, current);
    }

    /// `base`에서 고친 것만 `current` 위에 남긴다.
    fn rebase_from(&mut self, base: &Settings, current: &Settings) {
        use tasty_settings::merge::merge_settings_edit;
        self.opened_settings = current.clone();
        self.settings = merge_settings_edit(base, &self.settings, current).settings;
        if let Some(draft) = self.settings_ui_state.draft_mut() {
            *draft = merge_settings_edit(base, draft, current).settings;
        }
        self.original_restore_content = current.general.restore_surface_content;
        self.mark_dirty();
    }

    /// 창을 열 때의 설정.
    pub(crate) fn opened_settings(&self) -> &Settings {
        &self.opened_settings
    }

    /// 푸터 Save 로 닫히려는 중인가. 앱은 이때만 꺼내기 전에 저장 후보의 관계 규칙을 판정한다.
    pub(crate) fn closing_with_save(&self) -> bool {
        self.close.should_close && self.close.committed
    }

    /// 창을 열 때 복사한 플러그인 설정 페이지.
    pub(crate) fn plugin_settings_pages(&self) -> &[tasty_host_plugin::SettingsPageEntry] {
        &self.settings_ui_state.settings_pages
    }

    /// 관계 규칙이 어긋나 Save 를 거둔다. 창은 열린 채 알림을 세우고 입력 없이 다음 프레임을 그린다. 열 때 값·
    /// 편집본·초안·단축키 초안·부수 편집 초안은 그대로다.
    pub(crate) fn refuse_save(&mut self, blocked: settings_ui::plugin_rules::Blocked) {
        self.close.refuse_save(&mut self.settings_ui_state, blocked);
        self.settings_ui_state.share.drop_question();
        self.base.state.dirty = true;
        self.base.winit.request_redraw();
    }

    /// Plugins 서브탭에서 표시할 plugin command snapshot을 주입한다.
    pub(crate) fn open_setup(&mut self) {
        self.settings_ui_state.setup_only = true;
        self.settings_ui_state.setup =
            Some(Box::new(crate::app::startup::first_run::Screen::reopen(
                &self.base.gpu.egui_ctx,
                self.settings.clone(),
            )));
    }

    pub fn set_plugin_shortcuts(&mut self, snapshot: PluginShortcutSnapshot) {
        self.settings_ui_state.plugin_shortcuts = snapshot;
    }

    /// 첫 진입 탭을 `Plugin` 으로 설정 (Plugins 모달의 `Configure` 진입점).
    pub fn focus_plugin_tab(&mut self) {
        self.settings_ui_state.select_plugin_tab();
    }

    /// 첫 진입 탭을 `FileHandler` 로 설정 (file handler picker popup 의
    /// "설정에서 핸들러 등록" 진입점).
    pub fn focus_file_handler_tab(&mut self) {
        self.settings_ui_state.select_file_handler_tab();
    }

    /// 설정 창의 첫 화면을 일반 > 권한으로 맞춘다. 부팅 권한 안내의 [권한 설정 열기]가
    /// 들어오는 지점이다. 위의 두 함수는 L1 탭만 정하지만 여기서는 L2까지 함께 정한다.
    /// L1만 맞추면 권한 화면이 아니라 일반 탭의 기본 화면이 열리는데, 창이 열린 것은
    /// 마찬가지여서 잘못된 것을 알아채기 어렵다.
    pub fn focus_macos_permissions_tab(&mut self) {
        self.settings_ui_state.select_macos_permissions_tab();
    }

    /// debug 전용 — `debug.settings.open` 의 `tab`·`subtab` 을 적용한다. 새로 연 창과
    /// 이미 열린 창이 같은 함수를 쓴다. 바뀐 탭은 다음 프레임에 그린다.
    #[cfg(debug_assertions)]
    pub(crate) fn apply_debug_tabs(
        &mut self,
        tab: Option<&str>,
        subtab: Option<&str>,
    ) -> crate::settings_ui::DebugTabsApplied {
        let applied = self.settings_ui_state.apply_debug_tabs(tab, subtab);
        self.base.state.dirty = true;
        self.base.winit.request_redraw();
        applied
    }

    /// 본체 바가 그리는 배지(Plugins 배지 수, 알림 미확인 개수)를 넣는다. App이 창을 열 때와 창 사건마다 부른다.
    pub(crate) fn set_bar_badges(&mut self, badges: crate::settings_ui::BarBadges) {
        self.settings_ui_state.bar_badges = badges;
    }

    /// Resource budget 페이지가 보이는 잰 값을 넣는다. App 이 창을 열 때 부른다.
    pub(crate) fn set_budget_facts(&mut self, facts: crate::settings_ui::BudgetFacts) {
        self.settings_ui_state.budget_facts = facts;
    }

    /// Plugin 이 contribute 한 settings sub-page 스냅샷을 주입한다. 모달 오픈 직전에
    /// host App 이 호출. 빈 vec 으로 호출하면 plugin sub-tab 이 사라진다.
    pub fn set_plugin_settings_pages(&mut self, pages: Vec<tasty_host_plugin::SettingsPageEntry>) {
        self.settings_ui_state.set_settings_pages(pages);
    }

    pub(crate) fn take_execution_edits(
        &mut self,
    ) -> Option<crate::app::settings::settings_edit::SettingsEdits> {
        self.close.committed.then(|| {
            self.settings_ui_state.take_execution_edits(
                self.original_restore_content && !self.settings.general.restore_surface_content,
            )
        })
    }

    /// Save로 닫았을 때만 plugin 단축키 변경 초안을 반환한다.
    /// 취소·닫기 버튼·설정 단축키로 닫으면 초안을 버린다.
    pub fn take_plugin_shortcut_draft(
        &mut self,
    ) -> std::collections::BTreeMap<
        (String, String),
        Option<crate::plugin::registry_state::ShortcutOverride>,
    > {
        let draft = std::mem::take(&mut self.settings_ui_state.plugin_shortcuts_draft);
        if self.close.committed {
            draft
        } else {
            std::collections::BTreeMap::new()
        }
    }
}

impl View for SettingsView {
    fn window_input(
        &mut self,
    ) -> Option<(
        &mut crate::gpu::GpuState,
        &mut crate::adapters::ui::popup::PopupManager,
    )> {
        use crate::view::window_input::WindowPopups;
        Some((&mut self.base.gpu, self.settings_ui_state.window_popups()))
    }

    fn poll_directory_reads(&mut self, reader: &mut dyn crate::ports::directory::DirectoryReader) {
        if self.settings_ui_state.poll_directory_reads(reader) {
            self.mark_dirty();
        }
    }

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
        self.settings_ui_state.note_window_event(&event);
        if matches!(event, WindowEvent::RedrawRequested)
            && let Some(action) =
                crate::view::replay_edit_keys(self, Self::handle_replayed_edit_event)
        {
            return action;
        }
        #[cfg(target_os = "linux")]
        if self.chrome.take_event(
            &event,
            &self.base.winit,
            LiveInput {
                size: self.base.gpu.size(),
                edit_keys_busy: self.base.gpu.edit_keys_busy(),
                replayed: self.input_replayed,
            },
        ) {
            return ViewAction::None;
        }
        #[cfg(target_os = "linux")]
        if is_left_press(&event) {
            self.chrome.note_left_press(self.input_replayed);
        }
        self.handle_judged_event(event, None)
    }

    fn render(&mut self) {
        // 표면이 다음 시도를 기다리면 이른 redraw는 그리지 않고 dirty를 남긴다(그 시각에 깨운다).
        if !self.base.state.dirty || !self.base.ready_to_draw() {
            return;
        }
        self.base.begin_frame();

        let mut settings = self.settings.clone();
        let reduced_motion = settings.accessibility.reduced_motion;
        let captured_dt = &mut self.captured_double_tap;
        let toasts = &mut self.toasts;
        let mut action: Option<bool> = None;

        let file_format = self.file_format.clone();
        let file_handler = self.file_handler.clone();
        #[cfg(target_os = "linux")]
        let (chrome, winit, size) = (
            &mut self.chrome,
            self.base.winit.clone(),
            self.base.gpu.size(),
        );
        // 한 프레임의 패스가 여럿이어도 앞 패스의 닫기 누름을 잃지 않도록 모은다.
        // 이유: 제목 줄을 그리는 곳이 Linux뿐이라 다른 OS에서는 값이 바뀌지 않는다.
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut titlebar_close = false;
        let window = &self.base.winit;
        let ui_state = &mut self.settings_ui_state;
        let mut full_output = self
            .base
            .gpu
            .run_window_pass(window, ui_state, |ctx, pass| {
                // 팝업이 이 패스 키 주인이면 제목 줄도 본문처럼 키를 보지 않는다(본문과 같은 판정,
                // `PopupManager::window_widget_takes_keys`).
                #[cfg(target_os = "linux")]
                {
                    let titlebar_keys =
                        crate::view::window_input::WindowPopups::window_popups(pass.state)
                            .window_widget_takes_keys(ctx);
                    let th = crate::theme::theme();
                    let look = TitlebarLook {
                        theme: &th,
                        title: None,
                        close_disabled: false,
                    };
                    titlebar_close |= chrome.draw_titlebar(ctx, &winit, size, &look, titlebar_keys);
                }
                draw_panel(
                    ctx,
                    titlebar_close,
                    &mut action,
                    settings_ui::SettingsPanelCtx {
                        settings: &mut settings,
                        ui_state: pass.state,
                        captured_double_tap: captured_dt,
                        file_format: &file_format,
                        file_handler: &file_handler,
                    },
                );

                let empty_layout = LayoutContext {
                    active_workspace: 0,
                    active_workspace_id: 0,
                    pane_rects: Vec::new(),
                    surface_rects: Vec::new(),
                    active_tab_ids: Vec::new(),
                    workspace_rect: None,
                    surface_owners: Vec::new(),
                    tab_content_rects: Vec::new(),
                };
                toasts.draw(ctx, &empty_layout, reduced_motion);
                #[cfg(target_os = "linux")]
                chrome.finish_pass(ctx, &winit, size);
            });

        self.settings = settings;
        if titlebar_close && let Some(setup) = &mut self.settings_ui_state.setup {
            if setup.busy() {
                self.base
                    .gpu
                    .skip_egui_textures(&mut full_output.textures_delta);
                return;
            }
            setup.cancel();
        }
        self.close.panel_result(action, titlebar_close);
        self.settle_share();
        for (message, kind) in self.settings_ui_state.share.take_toasts() {
            self.toasts.push(message, kind, ToastScope::Window);
            self.mark_dirty();
        }

        if let Some(copied) = self.settings_ui_state.hub.take_copied() {
            let (text, toast) = copied.text();
            crate::clipboard::copy::copy_text(
                &mut self.clipboard,
                &mut self.toasts,
                &text,
                false,
                toast,
                Vec::new(),
                ToastScope::Window,
            );
            self.mark_dirty();
        }

        self.base.finish_egui_frame(full_output);
        if crate::clipboard::copy::copy_egui_text(
            &mut self.base.gpu,
            &mut self.clipboard,
            &mut self.toasts,
        ) {
            self.mark_dirty();
        }

        // 장식 전환으로 창이 크기를 그 자리에서 바꾸면(Wayland) `Resized`가 오지 않는다. 이 프레임을 낸 뒤
        // GPU 표면을 새 크기로 맞추고 다시 그린다.
        #[cfg(target_os = "linux")]
        if self.chrome.resize_surface(|applied| {
            self.base.gpu.resize(applied);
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

impl ModalView for SettingsView {
    fn shown(&self) -> bool {
        self.shown
    }
    fn set_shown(&mut self, v: bool) {
        self.shown = v;
    }
}

impl sealed::Sealed for SettingsView {}

/// 좌버튼 누름인지.
#[cfg(target_os = "linux")]
pub(crate) fn is_left_press(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::MouseInput {
            state: winit::event::ElementState::Pressed,
            button: winit::event::MouseButton::Left,
            ..
        }
    )
}

/// 제목 줄을 그린 뒤 같은 패스의 패널을 그린다. 제목 줄 닫기는 기다리던 Save와 마법사 완료를 거둔다.
/// 한 프레임의 패스가 여럿이면 버튼을 누른 패스의 결과가 `action`에 남는다. 다시 그리는 패스에는 입력이 없다.
fn draw_panel(
    ctx: &egui::Context,
    titlebar_close: bool,
    action: &mut Option<bool>,
    panel: settings_ui::SettingsPanelCtx<'_>,
) {
    if titlebar_close {
        panel.ui_state.stop_waiting();
    }
    if let Some(result) = settings_ui::draw_settings_panel(ctx, panel) {
        *action = Some(result);
    }
}

/// 패스의 footer 결과(`panel`: Save면 참, Cancel이면 거짓)와 제목 줄 닫기로 창을 닫는지. 닫으면 초안 저장 여부다.
/// 제목 줄 닫기는 OS 닫기와 같이 초안을 버린다.
fn close_outcome(panel: Option<bool>, titlebar_close: bool) -> Option<bool> {
    match panel {
        Some(save) => Some(save),
        None => titlebar_close.then_some(false),
    }
}

/// 설정 창 더블탭 하나의 처리.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SettingsTap {
    /// 설정 열기 더블탭이라 창을 닫는다.
    Close,
    /// 녹화가 읽을 캡처로 둔다(창 내용, `double_tap_capture::take_capture`).
    Capture,
    Nothing,
}

/// 설정 창이 검출한 더블탭 `dt` 의 처리. 동작은 메인 창과 같은 거르기(`double_tap_actions`)로 그 사건 경로의
/// level(`levels`)에 있는 후보만 본다: 메인 창에서 설정을 여는 더블탭(toggle_settings, engine level)은 녹화 중이 아니면
/// 창을 덮는 팝업 아래에서도 창을 닫는다. 녹화 캡처는 창 내용이라 단계 4 수신 노드가 창 노드일 때(`receives`)만 둔다.
pub(crate) fn settings_double_tap(
    kb: &crate::settings::KeybindingSettings,
    recording: bool,
    dt: crate::double_tap::DoubleTapKey,
    levels: crate::adapters::ui::input::key_level::PathLevels,
    receives: bool,
) -> SettingsTap {
    let actions = crate::adapters::ui::input::shortcuts::double_tap::double_tap_actions(
        kb,
        Some(levels),
        dt.binding_str(),
    );
    if !recording && actions.contains(&"toggle_settings") {
        SettingsTap::Close
    } else if receives {
        SettingsTap::Capture
    } else {
        SettingsTap::Nothing
    }
}

impl SettingsView {
    /// 편집 키 보류가 풀려 다시 온 사건. 재생된 좌버튼 누름은 OS 창 이동을 시작하지 않도록 출처를 적는다.
    fn handle_replayed_edit_event(
        &mut self,
        event: WindowEvent,
        judged: Option<crate::adapters::ui::input::edit_key::EditKey>,
    ) -> ViewAction {
        #[cfg(target_os = "linux")]
        if is_left_press(&event) {
            self.chrome.note_left_press(true);
        }
        self.handle_judged_event(event, judged)
    }

    /// 창 이벤트 하나. 편집 키 판정이 가져간 이벤트는 egui와 창 자체 처리 모두 건너뛰고, 보류가 풀리면
    /// `replay_edit_keys`로 다시 온다. `judged`는 그때 원래 키가 판정받은 편집이다.
    fn handle_judged_event(
        &mut self,
        event: WindowEvent,
        judged: Option<crate::adapters::ui::input::edit_key::EditKey>,
    ) -> ViewAction {
        // 녹화 중이면 키보드 이벤트를 egui에 전달하지 않는다.
        // egui가 Cmd+C 등을 시맨틱 커맨드(Copy)로 소비하면 캡처가 안 되기 때문.
        let is_recording = self.settings_ui_state.is_recording();
        let outgoing = self.settings_ui_state.recording_outgoing();
        if outgoing
            && matches!(
                &event,
                WindowEvent::Focused(false)
                    | WindowEvent::MouseInput {
                        state: winit::event::ElementState::Pressed,
                        ..
                    }
                    | WindowEvent::Touch(winit::event::Touch {
                        phase: winit::event::TouchPhase::Started,
                        ..
                    })
            )
        {
            self.settings_ui_state.cancel_outgoing();
            tasty_ui_widgets::release_recording_lock(&self.base.gpu.egui_ctx);
        }
        let skip_egui = is_recording
            && matches!(&event, WindowEvent::KeyboardInput { event,.. } if !outgoing || event.state==winit::event::ElementState::Pressed);

        // RedrawRequested는 아래에서 렌더링한다. egui 입력에도 넣으면 재그리기가 반복된다.
        let is_redraw = matches!(&event, WindowEvent::RedrawRequested);
        crate::view::judged_window_event(
            self,
            event,
            judged,
            !skip_egui && !is_redraw,
            crate::view::judged_event::WindowOwn {
                event: Self::own_event,
                keys: Self::own_shortcut,
                taps: Some(crate::view::judged_event::WindowTaps {
                    detector: |view| &mut view.double_tap,
                    run: Self::run_double_tap,
                }),
            },
            Self::window_input,
        )
    }

    /// 창 자체 처리가 이 키 누름을 바인딩으로 쓰는지: 녹화 중이 아닐 때 설정 열기(toggle_settings) 조합이면 그 처리가
    /// 창을 닫는다(`own_event`). 단계 4 가 이 값을 창 노드의 단축키 후보로 쓴다.
    fn own_shortcut(&self, event: &winit::event::KeyEvent) -> bool {
        !self.settings_ui_state.is_recording()
            && event.state == winit::event::ElementState::Pressed
            && crate::adapters::ui::input::shortcuts::matches_any_binding(
                &self.settings.keybindings.toggle_settings,
                &event.logical_key,
                self.base.state.modifiers,
            )
    }

    /// 단계 11 맨 앞에서 검출한 더블탭 하나(`judged_event::window_tap_front`). 처리가 창을 닫으면 그 결과다.
    fn run_double_tap(
        &mut self,
        dt: crate::double_tap::DoubleTapKey,
        levels: crate::adapters::ui::input::key_level::PathLevels,
        receives: bool,
    ) -> Option<ViewAction> {
        let recording = self.settings_ui_state.is_recording();
        match settings_double_tap(&self.settings.keybindings, recording, dt, levels, receives) {
            SettingsTap::Close => {
                self.close.should_close = true;
                Some(ViewAction::Close)
            }
            SettingsTap::Capture => {
                self.captured_double_tap = Some(dt.binding_str().to_string());
                self.mark_dirty();
                None
            }
            SettingsTap::Nothing => None,
        }
    }

    /// 편집 키 판정과 egui를 지난 이벤트의 창 자체 처리.
    fn own_event(&mut self, event: WindowEvent) -> ViewAction {
        // egui에 넘기는 일은 입력을 쌓기만 하므로 녹화 상태는 판정 앞에서 읽은 값과 같다.
        let is_recording = self.settings_ui_state.is_recording();
        match event {
            WindowEvent::CloseRequested => {
                if let Some(setup) = &mut self.settings_ui_state.setup {
                    if setup.busy() {
                        return ViewAction::None;
                    }
                    setup.cancel();
                }
                self.close.should_close = true;
                return ViewAction::Close;
            }
            WindowEvent::Resized(new_size) => {
                self.base.gpu.resize(new_size);
                self.mark_dirty();
            }
            WindowEvent::RedrawRequested => {
                #[cfg(target_os = "linux")]
                if self.chrome.decorations_changed(&self.base.winit) {
                    self.mark_dirty();
                }
                self.render();
            }
            WindowEvent::CursorMoved { .. } => {
                self.mark_dirty();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.base.state.modifiers = modifiers.state();
            }
            WindowEvent::Focused(focused) => {
                // MainView 와 **별개 인스턴스**의 detector 라 여기서도 따로 지운다.
                // 이유는 `DoubleTapDetector::reset` 주석 참조.
                self.double_tap.reset();
                if focused {
                    // 권한 상태를 바꾸려면 시스템 설정에 다녀와야 하고, 이 창으로
                    // 돌아오는 것이 그 과정의 끝이다. 권한 화면이 낡은 값을 보여주지
                    // 않도록 여기서 다시 측정한다. macOS가 아니면 아무 일도 하지 않는다.
                    crate::macos_permissions::refresh_permission_snapshot();
                    self.mark_dirty();
                }
            }
            WindowEvent::KeyboardInput { ref event, .. } => {
                use winit::event::ElementState;

                if self.settings_ui_state.setup.is_some()
                    && event.state == ElementState::Pressed
                    && event.logical_key
                        == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                {
                    if let Some(screen) = self.settings_ui_state.setup.as_mut() {
                        screen.escape();
                        self.mark_dirty();
                    }
                    return ViewAction::None;
                }
                // 모달은 자체 키 이벤트를 받으므로 설정 열기 단축키로 여기서 닫는다.
                // 단축키 녹화 중에는 키를 소비하지 않는다.
                // Escape는 텍스트 편집 취소와 충돌하므로 별도 닫기 키로 처리하지 않는다.
                // 메인 창의 Escape 처리는 아직 열지 않은 설정 요청의 취소만 담당한다.
                if !is_recording
                    && event.state == ElementState::Pressed
                    && crate::adapters::ui::input::shortcuts::matches_any_binding(
                        &self.settings.keybindings.toggle_settings,
                        &event.logical_key,
                        self.base.state.modifiers,
                    )
                {
                    self.close.should_close = true;
                    return ViewAction::Close;
                }

                // 녹화 중이면 winit에서 직접 키 조합 캡처. quick-switch bare-key 슬롯은
                // modifier 금지 규칙(capture_bare_key), 그 외 일반 콤보 슬롯은 modifier
                // 필수 규칙(capture_winit_key_combo)으로 분기.
                if is_recording {
                    if self.settings_ui_state.recording_outgoing() {
                        if self.settings_ui_state.captured_winit_combo.is_none()
                            && let Some(key) = crate::settings_ui::capture_any_key(
                                event,
                                self.base.state.modifiers,
                                cfg!(target_os = "macos"),
                            )
                        {
                            let ctx = &self.base.gpu.egui_ctx;
                            match key.as_str() {
                                "space" => {
                                    tasty_ui_widgets::note_recorded_key(ctx, egui::Key::Space)
                                }
                                "enter" => {
                                    tasty_ui_widgets::note_recorded_key(ctx, egui::Key::Enter)
                                }
                                _ => {}
                            }
                            tasty_ui_widgets::release_recording_lock(ctx);
                            self.settings_ui_state.captured_winit_combo =
                                Some(crate::settings_ui::KeyCapture::Combo(key));
                            self.mark_dirty();
                        }
                        return ViewAction::None;
                    }
                    let combo = if self.settings_ui_state.recording_is_bare_key() {
                        crate::settings_ui::capture_bare_key(event, self.base.state.modifiers)
                    } else {
                        crate::settings_ui::capture_winit_key_combo(
                            event,
                            self.base.state.modifiers,
                        )
                    };
                    if !matches!(combo, crate::settings_ui::KeyCapture::None) {
                        self.settings_ui_state.captured_winit_combo = Some(combo);
                        self.mark_dirty();
                    }
                }
            }
            _ => {}
        }

        if self.close.should_close {
            ViewAction::Close
        } else {
            ViewAction::None
        }
    }
}

/// App 시험이 설정 창에 넣는 두 입력. 쓰는 시험이 X11 창을 열므로 Linux에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
impl SettingsView {
    pub(crate) fn hub_for_test(&mut self) -> &mut settings_ui::settings_hub::HubState {
        &mut self.settings_ui_state.hub
    }

    /// Hub 설치가 끝난 테마를 초안에 반영한다. 첫 프레임이 초안을 만들므로 앞뒤로 한 프레임씩 그린다.
    pub(crate) fn end_theme_update_for_test(&mut self, theme: &str) {
        self.draw_for_test();
        self.settings_ui_state.end_theme_update(theme);
        self.draw_for_test();
    }

    /// 한 프레임을 그린다. 첫 프레임이 초안을 만든다.
    pub(crate) fn draw_for_test(&mut self) {
        self.mark_dirty();
        self.render();
    }

    /// 첫 프레임이 만든 초안.
    pub(crate) fn draft_for_test(&mut self) -> &mut Settings {
        self.settings_ui_state.draft_mut().expect("a drawn window")
    }

    pub(crate) fn share_frame_for_test(&mut self) {
        self.settle_share();
    }

    pub(crate) fn press_share_for_test(&mut self, next: settings_ui::ShareNext) {
        self.settings_ui_state.share.press_for_test(next);
    }

    /// 저장하지 않은 편집을 묻는 질문에 저장으로 답한다.
    pub(crate) fn answer_save_for_test(&mut self, next: settings_ui::ShareNext) {
        self.settings_ui_state.share.answer_save_for_test(next);
    }

    pub(crate) fn edits_for_test(&mut self) -> &mut SettingsUiState {
        &mut self.settings_ui_state
    }

    pub(crate) fn share_for_test(&mut self) -> &mut settings_ui::ShareState {
        &mut self.settings_ui_state.share
    }

    pub(crate) fn edited_for_test(&self) -> bool {
        self.settings_ui_state
            .has_unsaved_edits(&self.opened_settings, &self.file_format)
    }

    /// 푸터의 Save나 Cancel을 눌렀을 때의 결과를 넣는다. 닫기는 App이 한다.
    pub(crate) fn press_footer_for_test(&mut self, save: bool) {
        let action = self
            .settings_ui_state
            .press_footer(&mut self.settings, save);
        self.close.panel_result(action, false);
    }
}

#[cfg(test)]
mod tests {
    use super::close_outcome;

    /// Given 설정창, When Save로 닫으면 Then 초안을 저장하고, When Cancel이나 제목 줄 닫기로 닫으면 Then 버린다.
    /// 아무것도 누르지 않으면 닫지 않는다.
    #[test]
    fn only_save_keeps_the_draft() {
        assert_eq!(close_outcome(Some(true), false), Some(true));
        assert_eq!(close_outcome(Some(false), false), Some(false));
        assert_eq!(close_outcome(None, true), Some(false), "title bar close");
        assert_eq!(close_outcome(None, false), None);
    }
}
