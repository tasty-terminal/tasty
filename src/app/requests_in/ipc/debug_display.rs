use crate::app::App;
use crate::app::display::Request;
use crate::app::event::IpcCompletion;
use crate::app::requests_in::ipc::IpcStep;
use crate::ipc::server::IpcCommand;
use crate::runtime::journaling::layout_stream::DisplayId;

impl App {
    pub(super) fn debug_display(&mut self, cmd: &IpcCommand) -> IpcStep {
        let reply = IpcCompletion::new(
            cmd.response_tx.clone(),
            cmd.request.id.clone().unwrap_or_default(),
        );
        let id = crate::ipc::handler::pipeline::params::read_int::<u32>(
            &cmd.request.params,
            "display_id",
        );
        let request = match cmd.request.method.as_str() {
            "debug.display.kept" => {
                let rows: Vec<_> = self
                    .journal
                    .display_ledger()
                    .kept()
                    .map(|(id, entry)| {
                        let state = if self.journal.deleting_display(id) {
                            "deleting"
                        } else if let Some(e) = self.display_owner_id(id) {
                            if self.engines.is_retiring_display(e) {
                                "preserving"
                            } else if self.engines.pending_id() == Some(e) {
                                "opening"
                            } else if self.engines.window_of(e).is_some() {
                                "open"
                            } else {
                                "parked"
                            }
                        } else {
                            "kept"
                        };
                        serde_json::json!({"display_id":id,"state":state,"summary":entry.summary})
                    })
                    .collect();
                reply.reply_ok(serde_json::json!(rows));
                return IpcStep::Handled;
            }
            "debug.display.open"
                if matches!(id, Ok(None)) && cmd.request.params.get("display_id").is_none() =>
            {
                Request::New
            }
            method => {
                let Some(id) = id.ok().flatten().filter(|i| *i > 0).map(DisplayId) else {
                    reply.reply_err(-32602, "display_id must be a positive integer");
                    return IpcStep::Handled;
                };
                if method == "debug.display.delete" {
                    Request::Delete(id)
                } else {
                    Request::Open(id)
                }
            }
        };
        crate::shortcuts::send_app_event(
            &self.view.proxy,
            crate::AppEvent::Display(request, Some(reply)),
        );
        IpcStep::Handled
    }
}

impl App {
    pub(super) fn debug_display_link(&mut self, cmd: &IpcCommand) -> IpcStep {
        let reply = IpcCompletion::new(
            cmd.response_tx.clone(),
            cmd.request.id.clone().unwrap_or_default(),
        );
        if cmd.request.method == "debug.display.relations" {
            let rows: Vec<_> = self
                .view
                .views
                .keys()
                .flat_map(|main| {
                    self.linked_windows(*main).into_iter().map(
                        |d| serde_json::json!({"main":u64::from(*main),"display":u64::from(d)}),
                    )
                })
                .collect();
            reply.reply_ok(serde_json::json!(rows));
            return IpcStep::Handled;
        }
        let read =
            |key| crate::ipc::handler::pipeline::params::read_int::<u64>(&cmd.request.params, key);
        let window = |id: u64| {
            self.view
                .views
                .keys()
                .copied()
                .find(|w| u64::from(*w) == id)
                .ok_or("unknown window")
        };
        let result = (|| -> Result<_, String> {
            let display = window(read("display")?.ok_or("missing display")?)?;
            let main = if cmd.request.method == "debug.display.attach" {
                Some(window(read("main")?.ok_or("missing main")?)?)
            } else {
                None
            };
            Ok((display, main))
        })()
        .and_then(|(display, main)| self.set_display_link(display, main));
        match result {
            Ok(()) => reply.reply_ok(serde_json::json!({"ok":true})),
            Err(e) => reply.reply_err(-32602, e),
        }
        IpcStep::Handled
    }
}

impl App {
    pub(super) fn debug_pin(&mut self, cmd: &IpcCommand) -> IpcStep {
        use crate::ipc::handler::pipeline::params::read_int;
        use crate::state::display::pins::Stage;
        let reply = IpcCompletion::new(
            cmd.response_tx.clone(),
            cmd.request.id.clone().unwrap_or_default(),
        );
        let params = &cmd.request.params;
        let result = (|| -> Result<(), String> {
            let window = read_int::<u64>(params, "display")?.ok_or("missing display")?;
            let window = self
                .view
                .views
                .keys()
                .copied()
                .find(|w| u64::from(*w) == window)
                .ok_or("missing display")?;
            let tab = read_int::<u32>(params, "tab")?.ok_or("missing tab")?;
            let stage = if cmd.request.method == "debug.display.unpin" {
                None
            } else {
                Some(match params.get("stage").and_then(|v| v.as_str()) {
                    Some("workspace") => Stage::Workspace,
                    Some("pane") => Stage::Pane,
                    Some("tab") => Stage::Tab,
                    Some("surface") => Stage::Surface,
                    _ => return Err("invalid stage".into()),
                })
            };
            self.pin_display_tab(window, tab, stage)
        })();
        match result {
            Ok(()) => reply.reply_ok(serde_json::json!({"ok":true})),
            Err(e) => reply.reply_err(-32602, e),
        }
        IpcStep::Handled
    }
}
