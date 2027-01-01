use super::Request;
use crate::app::event::{IpcCompletion, WindowRequestOrigin};
use crate::runtime::journaling::layout_stream::DisplayId;
use crate::{App, AppEvent};
use winit::event_loop::ActiveEventLoop;

impl App {
    pub(crate) fn display_owner_id(
        &self,
        id: DisplayId,
    ) -> Option<crate::runtime::engine::engine_session::EngineId> {
        self.engines
            .all_sessions()
            .find(|s| s.persistence.display == Some(id))
            .map(|s| s.id)
    }

    pub(crate) fn dispatch_display(
        &mut self,
        event_loop: &ActiveEventLoop,
        request: Request,
        completion: Option<IpcCompletion>,
    ) {
        // workflow workspace 를 여는 동안에는 맡겨 두었다가 그 뒤에 이어서 처리한다.
        let Some(crate::AppEvent::Display(request, completion)) = self
            .workflow_engine
            .hold(crate::AppEvent::Display(request, completion))
        else {
            return;
        };
        let origin = if completion.is_some() {
            WindowRequestOrigin::Agent
        } else {
            WindowRequestOrigin::User
        };
        #[cfg(target_os = "macos")]
        let restoring_parked = match request {
            Request::Restore(id) => self
                .display_owner_id(id)
                .is_some_and(|engine| self.engines.window_of(engine).is_none()),
            _ => false,
        };
        match self.apply_display_request(event_loop, request, origin) {
            Ok(Some(window)) => {
                // 보관된 엔진은 창 등록이 끝났으므로 첫 포커스가 오기 전에 출처를 바꾼다.
                #[cfg(target_os = "macos")]
                if restoring_parked {
                    self.mark_program_focus(window, super::relay::Origin::Restore);
                }
                if let Some(pending) = self
                    .pending_window
                    .as_mut()
                    .filter(|p| p.window.id() == window)
                {
                    pending.completion = completion;
                } else if let Some(c) = completion {
                    c.reply_window_create(Ok(u64::from(window)));
                }
            }
            Ok(None) => {
                if let Some(c) = completion {
                    c.reply_ok(serde_json::json!({"accepted":true}));
                }
            }
            Err(error) => {
                if let Some(c) = completion {
                    c.reply_window_create(Err(error));
                } else {
                    tracing::warn!(%error,"display window request failed");
                }
            }
        }
    }

    fn apply_display_request(
        &mut self,
        event_loop: &ActiveEventLoop,
        request: Request,
        origin: WindowRequestOrigin,
    ) -> Result<Option<winit::window::WindowId>, String> {
        if self.journal.is_halted() {
            return Err("journal is halted".into());
        }
        let (id, resume, parked) = match request {
            Request::New | Request::PopOut(_) => (
                self.journal
                    .reserve_display_id()
                    .ok_or("display numbers exhausted")?,
                false,
                None,
            ),
            Request::Open(id) | Request::Restore(id) | Request::Delete(id) => {
                if matches!(request, Request::Delete(_)) && id.is_workflow() {
                    return Err("the workflow workspace cannot be deleted".into());
                }
                if self.journal.deleting_display(id) {
                    return Ok(None);
                }
                let mut parked = None;
                if let Some(engine) = self.display_owner_id(id) {
                    if self.engines.is_retiring_display(engine) {
                        self.display_queue.entry(id).or_insert(request);
                        return Ok(None);
                    }
                    if matches!(request, Request::Delete(_)) {
                        return Err("display is in use".into());
                    }
                    if let Some(window) = self.engines.window_of(engine) {
                        if origin == WindowRequestOrigin::User
                            && (!cfg!(target_os = "macos") || matches!(request, Request::Open(_)))
                            && let Some(view) = self.view.views.get(&window)
                        {
                            view.base().winit.set_minimized(false);
                            view.base().winit.focus_window();
                        }
                        return Ok(Some(window));
                    }
                    if self.engines.pending_id() == Some(engine) {
                        return Ok(None);
                    }
                    parked = Some(engine);
                } else if !self.journal.display_ledger().kept().any(|(d, _)| d == id) {
                    return Err("display layout unavailable".into());
                }
                if matches!(request, Request::Delete(_)) {
                    if !self.journal.retire_kept_display(id, &Default::default()) {
                        return Err("display cannot be deleted".into());
                    }
                    return Ok(None);
                }
                (id, true, parked)
            }
        };
        let pop = match request {
            Request::PopOut(item) => Some(item),
            _ => None,
        };
        let result =
            self.create_workspace_window(event_loop, origin, Some((id, resume, parked)), pop);
        if result.is_err() && !resume {
            self.journal.release_display_id(id);
        }
        result.map(Some)
    }

    pub(crate) fn finish_display_release(&mut self, id: DisplayId) {
        if let Some(request) = self.display_queue.remove(&id)
            && !self.journal.is_halted()
        {
            crate::shortcuts::send_app_event(&self.view.proxy, AppEvent::Display(request, None));
        }
    }
}

impl App {
    /// Only published windows participate. Pending engines start with no workspaces.
    pub(crate) fn close_empty_displays(&mut self) {
        let windows: Vec<_> = self
            .engines()
            .windows()
            .filter_map(|(wid, engine)| {
                (engine.persistence.display.is_some()
                    && !engine.persistence.is_workflow()
                    && engine.core.workspaces().is_empty())
                .then_some(wid)
            })
            .collect();
        for wid in windows {
            self.close_main_window(wid, tasty_plugin_protocol::LifecycleReason::User);
        }
    }
}

impl App {
    pub(crate) fn update_display_lists(&mut self, event_loop: &ActiveEventLoop) {
        use crate::adapters::ui::popup::kinds::display_windows::ID;
        let mut requests = Vec::new();
        let mut open = Vec::new();
        for (wid, view) in &mut self.view.views {
            let Some(main) = view.as_main_mut() else {
                continue;
            };
            let list = &mut main.state.dialogs.displays;
            if let Some(request) = list.pending.take() {
                requests.push(request);
            }
            if main.state.popups.is_open(ID) {
                open.push(*wid);
            } else {
                list.delete = None;
                list.rows.clear();
            }
        }
        for request in requests {
            self.dispatch_display(event_loop, request, None);
        }
        if open.is_empty() {
            return;
        }
        let rows: Vec<_> = self
            .journal
            .display_ledger()
            .kept()
            .filter_map(|(id, entry)| {
                let summary = entry.summary.as_ref()?;
                let owner = self.display_owner_id(id);
                let busy = self.journal.deleting_display(id)
                    || owner.is_some_and(|e| {
                        self.engines.pending_id() == Some(e) || self.engines.is_retiring_display(e)
                    });
                Some(crate::state::display::DisplayRow {
                    id,
                    name: summary.name.clone(),
                    subtitle: summary.subtitle.clone(),
                    // 창 없이 보관 중인 workflow workspace 는 열린 것으로 보이지 않는다.
                    open: owner
                        .is_some_and(|e| !id.is_workflow() || self.engines.window_of(e).is_some()),
                    busy,
                    deletable: !id.is_workflow(),
                })
            })
            .collect();
        for wid in open {
            if let Some(view) = self.view.views.get_mut(&wid).and_then(|w| w.as_main_mut())
                && view.state.dialogs.displays.rows != rows
            {
                view.state.dialogs.displays.rows.clone_from(&rows);
                view.base.state.dirty = true;
                view.base.winit.request_redraw();
            }
        }
    }
}
