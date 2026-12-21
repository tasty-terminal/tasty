//! attach client가 보낸 입력 사건을 그 surface를 가진 engine에 적용한다. 받는 engine이 없으면 mesh 오류로 답한다.
use crate::app::App;
use tasty_ipc::stream_hub::{InputEvent, StreamHub};

impl App {
    pub(in super::super) fn apply_input_events_batch(
        &mut self,
        events: impl IntoIterator<Item = (u32, InputEvent)>,
        hub: &StreamHub,
    ) {
        for (client, event) in events {
            match event {
                InputEvent::Data(bytes) => self.apply_input_frames_batch([(client, bytes)]),
                InputEvent::Mesh { surface_id, input } => {
                    let manager = &mut self.plugin_manager;
                    if !self.engines.all_sessions_mut().any(|engine| {
                        engine.borrow_mut().apply_attached_mesh_input(
                            surface_id,
                            client,
                            input.clone(),
                            manager.as_mut(),
                        )
                    }) {
                        super::super::event_handler::reply_mesh_error(
                            hub,
                            client,
                            surface_id,
                            "not_attached",
                        );
                    }
                }
                InputEvent::Context(context) => {
                    if !self.any_engine(|engine| {
                        engine.apply_attached_mesh_context(
                            context.surface_id,
                            client,
                            context.width_px,
                            context.height_px,
                            context.pixels_per_point,
                            context.theme.clone(),
                            context.focused,
                            context.ime_cursor,
                            context.mesh_edit_relay,
                        )
                    }) {
                        super::super::event_handler::reply_mesh_error(
                            hub,
                            client,
                            context.surface_id,
                            "not_attached",
                        );
                    }
                }
                InputEvent::Checkpoint(sequence) => hub.acknowledge_input(client, sequence),
                InputEvent::ReceiptedPaste(paste) => {
                    // The engine holding the named subscription answers; without one the shared
                    // admission decides the reason as it would for any absent target.
                    let mut result = None;
                    self.any_engine(|engine| {
                        if !engine.has_input_target(paste.surface_id, client) {
                            return false;
                        }
                        result = Some(crate::remote::subscription::admit_receipted_paste(
                            hub,
                            client,
                            Some(engine),
                            &paste,
                        ));
                        true
                    });
                    let result = result.unwrap_or_else(|| {
                        crate::remote::subscription::admit_receipted_paste(
                            hub, client, None, &paste,
                        )
                    });
                    hub.reply_input_receipt(client, paste.epoch, paste.sequence, result);
                }
                InputEvent::InputReceiptOptIn => {
                    if hub.enable_input_receipt(client) {
                        self.any_engine(|engine| {
                            engine.announce_input_targets(client, hub);
                            false
                        });
                    }
                }
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/attach_input_tests.rs"]
mod tests;
