use crate::app::{App, event::IpcCompletion};
use crate::runtime::journaling::layout_stream::LayoutStream;
use serde_json::json;

impl App {
    pub(crate) fn read_window_tree(&mut self, reply: IpcCompletion, retry: bool) {
        let mut rows = std::collections::BTreeMap::new();
        let preserving = self.engines.preserved_closes();
        for session in self.engines.all_sessions() {
            let Some(layout) = session
                .journal_binding
                .as_ref()
                .and_then(|b| LayoutStream::parse(&b.stream))
            else {
                continue;
            };
            let window = self.engines.window_of(session.id);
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
            let mut row = match layout {
                LayoutStream::Slot(slot) => json!({"kind":"main","layout_slot":slot}),
                LayoutStream::Display(id) => json!({"kind":"display","display_id":id}),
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
            rows.insert(layout, row);
        }
        self.journal.read_layout_trees(rows, reply, retry);
    }
}
