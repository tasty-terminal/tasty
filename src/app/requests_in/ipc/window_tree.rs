use crate::app::{App, event::IpcCompletion};
use crate::runtime::journaling::layout_stream::LayoutStream;
use serde_json::json;

impl App {
    pub(crate) fn read_window_tree(&mut self, reply: IpcCompletion, retry: bool) {
        let mut rows = std::collections::BTreeMap::new();
        let mut plugins = Vec::new();
        let preserving = self.engines.preserved_closes();
        for session in self.engines.all_sessions() {
            let window = self.engines.window_of(session.id);
            let layout = session
                .journal_binding
                .as_ref()
                .and_then(|b| LayoutStream::parse(&b.stream));
            // 플러그인 창은 저장하는 레이아웃이 없다.
            let plugin = window.and_then(|w| self.plugin_windows.key_of(w).cloned());
            if layout.is_none() && plugin.is_none() {
                continue;
            }
            let (nav, state) = if let Some(w) = window
                && let Some(main) = self.view.views.get(&w).and_then(|v| v.as_main())
            {
                (&main.state.navigation, "open")
            } else if let Some((_, view, _)) = self
                .engines
                .parked_sessions()
                .find(|(id, _, _)| *id == session.id)
            {
                (&view.navigation, "parked")
            } else if let Some((_, nav, _)) = preserving.iter().find(|(id, _, _)| *id == session.id)
            {
                (nav, "preserving")
            } else {
                continue;
            };
            let active = nav
                .workspace_id(&session.core_state.workspaces())
                .and_then(|id| session.core_state.find_workspace_index_for_id(id))
                .unwrap_or(0);
            let workspaces = crate::ipc::handler::build_engine_tree(nav, active, &session.read());
            let mut row = match (layout, &plugin) {
                (Some(LayoutStream::Slot(slot)), _) => json!({"kind":"main","layout_slot":slot}),
                (Some(LayoutStream::Display(id)), _) => json!({"kind":"display","display_id":id}),
                (None, Some((plugin, kind))) => {
                    json!({"kind":"plugin","plugin_id":plugin,"window":kind})
                }
                (None, None) => continue,
            };
            row["state"] = json!(state);
            row["window_id"] = json!(window.map(u64::from));
            row["attached_to"] = json!(
                self.display_relations
                    .parent(session.id)
                    .and_then(|id| self.engines.window_of(id))
                    .map(u64::from)
            );
            row["workspaces"] = serde_json::Value::Array(workspaces);
            match layout {
                Some(layout) => {
                    rows.insert(layout, row);
                }
                None => plugins.push(row),
            }
        }
        self.journal.read_layout_trees(rows, plugins, reply, retry);
    }
}
