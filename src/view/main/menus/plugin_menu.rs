//! Manifest entries are scoped to their live kind owner and the original surface.
use super::super::MainView;
use crate::platform::native_menu::MenuItem;
use crate::runtime::engine::engine_read::EngineRead;
use crate::view::ui::View as _;
use tasty_host_plugin::PluginManager;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    owner: String,
    kind: String,
    command: String,
    title: String,
}
pub(crate) type Catalog = Vec<Entry>;

// 이 도우미를 부르는 App의 네이티브 메뉴 시험은 Linux에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
impl Entry {
    pub(crate) fn for_test(owner: &str, kind: &str) -> Self {
        Self {
            owner: owner.into(),
            kind: kind.into(),
            command: "probe".into(),
            title: "Probe".into(),
        }
    }
}

pub(crate) fn catalog(mgr: &PluginManager) -> Catalog {
    let mut items = Vec::new();
    for pkg in mgr.packages() {
        let m = &pkg.manifest;
        if mgr.config.is_disabled(&m.id) || mgr.is_auto_disabled(&m.id) {
            continue;
        }
        for decl in &m.contributes.menu_items {
            if decl.menu != "surface" {
                continue;
            }
            let Some(kind) = decl.when.as_deref().and_then(|s| s.strip_prefix("kind=")) else {
                continue;
            };
            if !m.surface_kinds.iter().any(|d| d.kind == kind) {
                continue;
            }
            let Some(cmd) = mgr.command_registry.find(&m.id, &decl.command) else {
                continue;
            };
            if cmd.action.is_some()
                || !matches!(cmd.scope, crate::plugin::manifest::CommandScope::Surface)
            {
                continue;
            }
            let entry = Entry {
                owner: m.id.clone(),
                kind: kind.into(),
                command: decl.command.clone(),
                title: cmd.title_i18n_key.clone(),
            };
            if !items.contains(&entry) {
                items.push(entry);
            }
        }
    }
    items
}

fn matches_target(engine: &EngineRead<'_>, sid: u32, item: &Entry) -> bool {
    if engine.mirror_workspace_of(sid).is_some() {
        return false;
    }
    let Some(surface) = engine.find_surface_by_id(sid) else {
        return false;
    };
    surface.kind() == item.kind
        && engine
            .surface_registry
            .get_live(&item.kind)
            .is_some_and(|def| def.source.plugin_id() == Some(item.owner.as_str()))
}

/// 플러그인 화면 메뉴의 진행 상태.
#[derive(Default)]
pub(crate) struct PluginMenuSlot {
    /// 앞 메뉴가 닫히면 열 메뉴의 surface와 자리.
    queued: Option<(u32, egui::Pos2)>,
    /// 지금 열린 메뉴의 surface.
    open_for: Option<u32>,
}

impl PluginMenuSlot {
    pub(in super::super) fn forget_queued(&mut self) {
        self.queued = None;
    }
}

impl MainView {
    /// 열린 메뉴 때문에 미룬 플러그인 메뉴를 연다. 이 메뉴가 떠 있으면 참이고, 다른 메뉴 요청은 닫힌 뒤에 본다.
    pub(in super::super) fn open_queued_plugin_menu(&mut self, engine: &EngineRead<'_>) -> bool {
        if self.fallback_cont.is_none() {
            self.plugin_menu.open_for = None;
            if let Some((sid, at)) = self.plugin_menu.queued.take() {
                self.open_plugin_menu(engine, sid, at);
            }
        }
        // 플러그인 메뉴를 연 클릭의 뗌을 egui가 같은 surface의 일반 메뉴 요청으로도 만든다. 남겨 두면 메뉴를 닫은
        // 뒤에 그 메뉴가 뜬다.
        if let Some(sid) = self.plugin_menu.open_for
            && matches!(
                self.state.dialogs.pending_native_menu,
                Some(crate::state::PendingNativeMenu::Surface { surface_id, .. }) if surface_id == sid
            )
        {
            self.state.dialogs.pending_native_menu = None;
        }
        self.fallback_cont.is_some()
    }

    /// `sid`에 띄울 항목이 있으면 메뉴를 열고 참을 돌려준다. 다른 메뉴가 열려 있으면 그 메뉴를 닫고, 닫힌 결과를
    /// 회수한 뒤 연다(`open_queued_plugin_menu`).
    pub(crate) fn open_plugin_menu(
        &mut self,
        engine: &EngineRead<'_>,
        sid: u32,
        at: egui::Pos2,
    ) -> bool {
        if self.state.fullscreen_stage_active()
            || !self.is_surface_visible(engine, sid)
            || engine.live.display_modes.is_minimized(sid)
        {
            return false;
        }
        let entries: Vec<_> = self
            .state
            .dialogs
            .surface_menus
            .iter()
            .filter(|item| matches_target(engine, sid, item))
            .cloned()
            .collect();
        let mut rows = Vec::new();
        if self.webviews.contains_key(&sid) {
            rows.push(MenuItem::new(
                1,
                crate::i18n::t("terminal_context_menu.copy"),
            ));
        }
        for (i, item) in entries.iter().enumerate() {
            rows.push(MenuItem::new(
                2 + i as u32,
                crate::adapters::ui::label_or_raw_key(&item.title),
            ));
        }
        if rows.is_empty() {
            return false;
        }
        if self.fallback_cont.is_some() || self.pending_menu.is_some() {
            self.dismiss_pending_native_menu();
            self.plugin_menu.queued = Some((sid, at));
            return true;
        }
        self.plugin_menu.open_for = Some(sid);
        use crate::adapters::ui::menus::fallback_menu::{ID, Menu};
        let (menu, pos) = Menu::new(&self.base.gpu.egui_ctx, &rows, at);
        self.state.dialogs.fallback_menu = Some(menu);
        self.fallback_cont = Some(Box::new(move |view, engine, choice| {
            let Some(choice) = choice else { return };
            if !view.is_surface_visible(engine, sid) {
                return;
            }
            if choice == 1 {
                if let Some(wv) = view.webviews.get(&sid) {
                    wv.execute_edit(crate::webview::WebViewEditAction::Copy);
                }
                return;
            }
            if let Some(item) = choice.checked_sub(2).and_then(|n| entries.get(n as usize))
                && view.state.dialogs.surface_menus.contains(item)
                && matches_target(engine, sid, item)
                && let Some(target) = view.state.command_target_for_surface(engine, sid)
            {
                view.state.pending_plugin_command_invokes.push((
                    item.owner.clone(),
                    item.command.clone(),
                    target,
                ));
            }
        }));
        let request =
            crate::intent::OpenRequest::new(ID, tasty_model::popup_kind::PopupScope::Window)
                .at(pos)
                .focused();
        self.state.dispatch_intent(
            crate::intent::UiIntent::OpenPopup(request).from_user_menu("surface_menu"),
        );
        self.mark_dirty();
        true
    }
}
