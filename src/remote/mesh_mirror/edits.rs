//! 원격 입력의 번호는 해당 구독에서만 유일하다. 플러그인에는 호스트에서 발급한 번호만 보낸다.
use super::{MeshMirrorContext, MeshMirrorRegistry, RawInputEventWire};
use crate::plugin::{
    PluginManager,
    manager::{PluginCopyTarget, PluginEditOutcome, PluginEditResult},
};
use std::collections::BTreeMap;
use tasty_ipc::{
    stream::{StreamControl, StreamFrame, StreamTag},
    stream_hub::{PushResult, StreamHub},
};
#[derive(Clone, Debug, Default)]
pub(super) struct ServerEdits {
    pub(super) enabled: bool,
    offered: Option<String>,
    latest: u64,
    pending: BTreeMap<u64, u64>,
}

fn send(ctx: &MeshMirrorContext, hub: &StreamHub, msg: StreamControl) -> bool {
    let Ok(payload) = serde_json::to_vec(&msg) else {
        return false;
    };
    matches!(
        hub.push_bound(
            ctx.client_id,
            &ctx.binding,
            StreamFrame::new(StreamTag::Control, payload)
        ),
        PushResult::Sent
    )
}

impl MeshMirrorRegistry {
    pub(crate) fn offer_edits(&mut self, sid: u32, plugin: Option<String>, hub: &StreamHub) {
        let Some(ctx) = self.contexts.get_mut(&sid) else {
            return;
        };
        if !ctx.edits.enabled || ctx.edits.offered == plugin {
            return;
        }
        if send(
            ctx,
            hub,
            StreamControl::MeshEditSupport {
                surface_id: sid,
                enabled: plugin.is_some(),
            },
        ) {
            ctx.edits.offered = plugin;
            ctx.edits.pending.clear();
        }
    }
    pub(crate) fn bind_edits(
        &mut self,
        sid: u32,
        mut manager: Option<&mut PluginManager>,
        events: &mut Vec<RawInputEventWire>,
    ) {
        let Some(ctx) = self.contexts.get_mut(&sid) else {
            return;
        };
        events.retain_mut(|event| {
            let RawInputEventWire::EditRequest { edit_id, edit } = event else {
                return true;
            };
            // 형식 붙여넣기가 서버의 클립보드를 읽지 않도록 글자가 든 요청만 받는다.
            if !ctx.edits.enabled
                || !ctx.focused
                || *edit_id <= ctx.edits.latest
                || !matches!(
                    edit,
                    tasty_plugin_protocol::EditRequestWire::Copy
                        | tasty_plugin_protocol::EditRequestWire::Cut
                        | tasty_plugin_protocol::EditRequestWire::PasteText { .. }
                )
            {
                return false;
            }
            let Some(plugin) = ctx.edits.offered.as_deref() else {
                return false;
            };
            let Some(mgr) = manager.as_deref_mut() else {
                return false;
            };
            let Some(req) = mgr.begin_edit_request(plugin, PluginCopyTarget::Surface(sid)) else {
                return false;
            };
            ctx.edits.latest = *edit_id;
            ctx.edits.pending.insert(req.edit_id, *edit_id);
            if ctx.edits.pending.len() > 64
                && let Some((old, _)) = ctx.edits.pending.pop_first()
            {
                mgr.cancel_edit_request(old);
            }
            *edit_id = req.edit_id;
            true
        });
    }
}

/// 점유권·연결·surface 세대가 모두 유효한 구독에만 회신한다. 로컬 요청은 원래 소비자에게 남긴다.
pub(crate) fn route_edit_outcomes(
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    outcomes: &mut Vec<PluginEditOutcome>,
) {
    if outcomes.is_empty() {
        return;
    }
    let Some(hub) = engine.remote.notifier() else {
        return;
    };
    outcomes.retain(|outcome| {
        let PluginCopyTarget::Surface(sid) = outcome.request.target else {
            return true;
        };
        let current = engine.as_ref().attached_mesh_context_is_current(sid, &hub);
        let Some(ctx) = engine.remote.host.mesh_mirror.contexts.get_mut(&sid) else {
            return true;
        };
        let Some(edit_id) = ctx.edits.pending.remove(&outcome.request.edit_id) else {
            return true;
        };
        if current && ctx.edits.offered.as_ref() == Some(&outcome.request.plugin_id) {
            for control in chunks(sid, edit_id, outcome.result, outcome.copied.as_deref()) {
                if !send(ctx, &hub, control) {
                    break;
                }
            }
        }
        false
    });
}

fn chunks(
    sid: u32,
    edit_id: u64,
    result: PluginEditResult,
    text: Option<&str>,
) -> impl Iterator<Item = StreamControl> + '_ {
    // JSON 제어 문자 하나는 최대 6바이트로 늘어난다. 96 KiB씩 잘라 제어 프레임 안에 둔다.
    let acted = match result {
        PluginEditResult::Acted => Some(true),
        PluginEditResult::NotActed => Some(false),
        _ => None,
    };
    let mut rest = text.filter(|s| acted == Some(true) && s.len() <= 8 * 1024 * 1024);
    let mut index = 0;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let copied = rest.take().map(|s| {
            let mut end = s.len().min(96 * 1024);
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            if end < s.len() {
                rest = Some(&s[end..]);
            }
            s[..end].to_owned()
        });
        done = rest.is_none();
        let packet = StreamControl::MeshEditOutcome {
            surface_id: sid,
            edit_id,
            acted,
            index,
            last: done,
            copied,
        };
        index += 1;
        Some(packet)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escaped_and_multibyte_copy_chunks_fit_and_round_trip() {
        let text = "가\0\n漢".repeat(170000);
        let mut collected = String::new();
        let mut finished = false;
        for (i, msg) in chunks(7, 42, PluginEditResult::Acted, Some(&text)).enumerate() {
            assert!(!finished);
            let bytes = serde_json::to_vec(&msg).unwrap();
            assert!(bytes.len() < 1024 * 1024);
            let StreamControl::MeshEditOutcome {
                index,
                copied,
                last,
                ..
            } = serde_json::from_slice(&bytes).unwrap()
            else {
                panic!()
            };
            assert_eq!(index, i as u32);
            collected.push_str(&copied.unwrap());
            finished = last;
        }
        assert!(finished);
        assert_eq!(collected, text);
    }
}

#[cfg(all(test, feature = "gui"))]
mod relay_tests {
    use super::*;
    use crate::adapters::ui::input::edit_key::EditKey;
    use crate::remote::mesh_frames::edits::ClientEdits;
    use std::sync::Arc;
    use tasty_plugin_protocol::{CopyTargetWire, EditRequestWire, EditResultWire};

    #[test]
    fn a_reply_goes_to_the_original_connection_without_a_paint() {
        let hub = StreamHub::new();
        let client = 101;
        let rx = hub.register(client);
        let (mut session, sid) =
            crate::plugin_bridge::mesh_forward::tests::make_parked_engine(client, &hub);
        session.remote.set_notifier(hub.clone());
        let mut manager = PluginManager::with_registries(
            Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            session.runtime.file_format.clone(),
            session.runtime.file_handler.clone(),
        );
        let plugin = "com.example.demo";
        manager.attach_edit_outcome_stub_for_test(plugin);
        let slot = ClientEdits::default();
        let request = slot.begin(&mut manager, 74, EditKey::Copy);
        let mut engine = session.borrow_mut();
        let registry = &mut engine.remote.host.mesh_mirror;
        registry.set_features(sid, true, true);
        registry.offer_edits(sid, Some(plugin.into()), &hub);
        let receive =
            || serde_json::from_slice::<StreamControl>(&rx.try_recv().unwrap().payload).unwrap();
        assert!(matches!(
            receive(),
            StreamControl::MeshEditSupport { enabled: true, .. }
        ));
        let event = RawInputEventWire::EditRequest {
            edit_id: request.edit_id,
            edit: EditRequestWire::Copy,
        };
        let mut input = vec![event.clone(), event];
        registry.bind_edits(sid, Some(&mut manager), &mut input);
        let [RawInputEventWire::EditRequest { edit_id, .. }] = input.as_slice() else {
            panic!("one forwarded edit")
        };
        assert_ne!(*edit_id, request.edit_id);
        manager.receive_edit_outcome_for_test(
            plugin,
            CopyTargetWire::Surface { surface_id: sid },
            *edit_id,
            EditResultWire::Acted,
            Some("원격 복사"),
        );
        let mut outcomes = manager.take_edit_outcomes();
        assert_eq!(outcomes.len(), 1);
        route_edit_outcomes(&mut engine, &mut outcomes);
        assert!(outcomes.is_empty());
        let StreamControl::MeshEditOutcome {
            surface_id,
            edit_id,
            acted,
            index,
            last,
            copied,
        } = receive()
        else {
            panic!("edit result")
        };
        assert_eq!((surface_id, edit_id), (sid, request.edit_id));
        slot.receive(edit_id, acted, index, last, copied);
        let result = slot.take().unwrap();
        assert_eq!(result.request.target, PluginCopyTarget::Surface(74));
        assert_eq!(result.copied.as_deref(), Some("원격 복사"));
        assert_eq!(result.result, PluginEditResult::Acted);
    }
}
