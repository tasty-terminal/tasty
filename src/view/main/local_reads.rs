use super::MainView;
use crate::{
    adapters::ui::popup::kinds::file_picker, app::files::local_reads::ReadRequests, view::ui::View,
};

impl MainView {
    pub(crate) fn poll_local_read_results(&mut self, owner: &mut ReadRequests) {
        let mut changed = self
            .state
            .tutorial_history
            .poll_progress(&mut self.state.tutorial);
        changed |= self.state.dialogs.capture_queue.poll(owner);
        changed |= self.state.explorer_views.poll_local_reads(owner);
        changed |= self.state.report_explorer_create_refusals();
        changed |= self.state.poll_branch_read(owner);
        for preview in self.state.held_documents.values_mut() {
            changed |= preview.poll(owner);
        }
        changed |= file_picker::instances::poll_local_reads(&mut self.state, owner);
        changed |=
            crate::adapters::ui::popup::kinds::explorer_properties::poll(&mut self.state, owner);
        if !crate::adapters::ui::popup::kinds::script_confirm::busy(&self.state)
            && let Some(result) = self
                .state
                .script_reads
                .front_mut()
                .and_then(|request| request.query.poll(owner))
        {
            let request = self.state.script_reads.pop_front().expect("script receipt");
            match result {
                Ok(read) if read.hash == request.stored_hash => {
                    if self
                        .proxy
                        .send_event(crate::AppEvent::RunLuaScript {
                            source: read.source,
                            name: request.name,
                            window: self.base.winit.id(),
                        })
                        .is_err()
                    {
                        tracing::warn!("script execution request after shutdown");
                    }
                }
                Ok(read) => {
                    crate::adapters::ui::popup::kinds::script_confirm::open(
                        &mut self.state,
                        crate::state::PendingScriptConfirm {
                            script_id: request.script_id,
                            name: request.name,
                            source: read.source,
                            new_hash: read.hash,
                            result: None,
                            content_height: None,
                        },
                    );
                }
                Err(error) => {
                    tracing::warn!(%error, "script read failed");
                    let text = crate::hooks::lua_runs::shortcut_failure_text(
                        &request.name,
                        &crate::hooks::lua_runs::ShortcutFailure::ReadFailed(&error.to_string()),
                    );
                    self.state.toasts.push(
                        text,
                        crate::adapters::ui::ToastKind::Error,
                        crate::adapters::ui::ToastScope::Window,
                    );
                }
            }
            changed = true;
        }
        if changed {
            self.mark_dirty();
        }
    }
}
