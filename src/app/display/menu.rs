use crate::app::App;
use crate::state::display::DisplayMenuAction;
use crate::view::main::role::WindowRole;

impl App {
    pub(crate) fn refresh_display_menus(&mut self) {
        if !self
            .view
            .views
            .values()
            .any(|v| v.window_role() == Some(WindowRole::Display))
        {
            return;
        }
        let mut actions = Vec::new();
        let candidates: Vec<_> = self
            .engines
            .graph_sessions()
            .enumerate()
            .filter_map(|(n, s)| {
                let wid = self.engines.window_of(s.id)?;
                let main = self.view.views.get(&wid)?.as_main()?;
                if main.role() != WindowRole::Main {
                    return None;
                }
                let ws = s
                    .core_state
                    .workspace_at(main.state.active_workspace_index(&s.core_state))?;
                let label = crate::i18n::t("display_window.attach_window")
                    .replacen("{}", &(n + 1).to_string(), 1)
                    .replacen("{}", &ws.name, 1);
                Some((self.engines.attached_window(wid)?, label))
            })
            .collect();
        for (&wid, v) in &mut self.view.views {
            let Some(main) = v.as_main_mut().filter(|w| w.state.display_window) else {
                continue;
            };
            let Some(id) = self.engines.of_window(wid) else {
                continue;
            };
            let Some(engine) = self.engines.window_engine(wid) else {
                continue;
            };
            let menu = &mut main.state.dialogs.displays.menu;
            let title = engine
                .core
                .workspace_at(0)
                .map(|w| w.name.as_str())
                .unwrap_or_default();
            if menu.title != title {
                title.clone_into(&mut menu.title);
                main.base.winit.set_title(title);
                main.base.winit.request_redraw();
            }
            menu.attached = self.display_relations.attached.contains_key(&id);
            menu.candidates.clone_from(&candidates);
            menu.pinned.clear();
            if let Some(pins) = self.display_relations.pins.get(&id) {
                menu.pinned.extend(pins.tabs());
            }
            if let Some(action) = menu.action.take() {
                actions.push((wid, action));
            }
        }
        for (wid, action) in actions {
            let result = match action {
                DisplayMenuAction::Link(Some(target))
                    if self.engines.attached_window(target.window) != Some(target) =>
                {
                    continue;
                }
                DisplayMenuAction::Link(main) => self.set_display_link(wid, main.map(|w| w.window)),
                DisplayMenuAction::Pin(tab, stage) => self.pin_display_tab(wid, tab, stage),
            };
            if let Err(error) = result {
                tracing::warn!(%error,"display menu action is no longer available");
            }
        }
    }
}
