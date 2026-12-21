//! GUI와 헤드리스에서 원격 attach에 mesh 프레임을 전달한다.
//!
//! 창이 없는 헤드리스·parked engine은 forward_mesh_frames_for_engine으로
//! 플러그인 렌더도 요청한다. 창이 있는 engine은 로컬 화면 크기로 이미 렌더하므로
//! relay_mesh_frame_if_new로 만들어진 프레임만 전달한다.
//! attach 클라이언트의 크기로 다시 렌더하면 로컬 화면의 해상도까지 바뀔 수 있다.
//! 동작: docs/dev-guide/attach-behavior.md.

use crate::core::attach::AttachClientId;
use crate::ipc::stream::{StreamFrame, StreamTag};
use crate::plugin::PluginManager;
use tasty_ipc::stream_hub::{PushResult, StreamHub};

/// 창이 없는 engine의 mesh 구독을 처리한다.
/// 구독이 dirty이면 context를 보내고, 전송하지 않은 프레임이 있으면 client에 전달한다.
/// 두 조건은 독립적으로 확인한다. 창이 있는 engine에는 사용하지 않는다.
pub(crate) fn forward_mesh_frames_for_engine(
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    mgr: &PluginManager,
    stream_hub: &StreamHub,
) {
    for sid in engine.remote.host.mesh_mirror.active_surface_ids() {
        if !engine
            .as_ref()
            .attached_mesh_context_is_current(sid, stream_hub)
        {
            engine.remote.host.mesh_mirror.remove(sid);
            continue;
        }
        let Some(ms) = engine.surface_object(sid).and_then(|surface| {
            surface
                .as_any()
                .downcast_ref::<crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface>()
        }) else {
            engine.remote.host.mesh_mirror.remove(sid);
            continue;
        };
        let plugin_id = ms.plugin_id.clone();
        let kind = ms.kind_static;
        let file = ms.file.clone();
        let display_name = ms.display_name.clone();
        let retirement_binding = ms.retirement_binding.clone();

        let Some(ctx) = engine.remote.host.mesh_mirror.get(sid) else {
            continue;
        };
        let client_id = ctx.client_id;
        let width_px = ctx.width_px;
        let height_px = ctx.height_px;
        let pixels_per_point = ctx.pixels_per_point;
        let theme = ctx.theme.clone();
        let focused = ctx.focused;
        let modifiers = ctx.last_modifiers;

        let dirty = engine.remote.host.mesh_mirror.take_dirty(sid);
        let need_full = engine.remote.host.mesh_mirror.take_need_full_textures(sid);
        // 입력 추가도 dirty를 설정하므로 크기나 테마가 그대로여도 아래에서 전달한다.
        let events = engine.remote.host.mesh_mirror.take_pending_events(sid);

        if dirty || need_full || !events.is_empty() {
            let has_frame = mgr.egui_mesh_frame(sid).is_some();
            if !has_frame {
                mgr.send_egui_mesh_surface_create(
                    &plugin_id,
                    sid,
                    kind,
                    file.as_deref(),
                    &display_name,
                    focused,
                    &retirement_binding,
                );
            }
            let params = tasty_plugin_protocol::SurfaceSetContextParams {
                surface_id: sid,
                width_px,
                height_px,
                pixels_per_point,
                raw_input: tasty_plugin_protocol::RawInputWire {
                    time: Some(crate::plugin_bridge::mesh_time_now()),
                    focused,
                    modifiers,
                    events,
                },
                theme,
                need_full_textures: need_full,
            };
            mgr.send_surface_set_context(&plugin_id, &params);
        }

        relay_mesh_frame_if_new(engine, mgr, stream_hub, sid, client_id);
    }
}

/// 이미 만들어진 새 프레임을 attach client에 전달한다. context는 보내지 않는다.
pub(crate) fn relay_mesh_frame_if_new(
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    mgr: &PluginManager,
    stream_hub: &StreamHub,
    sid: u32,
    client_id: AttachClientId,
) {
    if !engine
        .as_ref()
        .attached_mesh_context_is_current(sid, stream_hub)
    {
        engine.remote.host.mesh_mirror.remove(sid);
        return;
    }
    let Some(binding) = engine
        .remote
        .host
        .mesh_mirror
        .get(sid)
        .filter(|context| context.client_id == client_id)
        .map(|context| context.binding.clone())
    else {
        return;
    };
    let plugin = engine
        .surface_object(sid)
        .and_then(|s| {
            s.as_any()
                .downcast_ref::<crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface>()
        })
        .map(|s| s.plugin_id.clone());
    engine.remote.host.mesh_mirror.offer_edits(
        sid,
        plugin.filter(|id| mgr.supports_edit_outcome(id)),
        stream_hub,
    );
    let Some(frame) = mgr.egui_mesh_frame(sid) else {
        return;
    };
    if !engine
        .remote
        .host
        .mesh_mirror
        .should_forward_generation(sid, frame.generation)
    {
        return;
    }
    let Some(mem) = mgr.plugin_buffer(&frame.plugin_id, frame.buffer_id) else {
        return;
    };
    // SAFETY: mem이 슬라이스를 읽는 동안 매핑을 유지한다.
    // payload를 읽는 동안 다른 프로세스의 쓰기도 배제해야 하지만,
    // 아래 generation 비교만으로는 배제되지 않으며 이 경로에 별도 배제 절차는 없다.
    let raw = unsafe { mem.as_slice() };
    if raw.len() < tasty_shm::footer::SIZE {
        return;
    }
    // SAFETY: 길이는 위에서 확인했고 매핑 시작은 페이지 정렬돼 있다.
    // 첫 8바이트는 양쪽 프로세스가 atomic footer로 사용한다.
    let gen_now = unsafe { tasty_shm::footer::load(raw, std::sync::atomic::Ordering::Acquire) };
    if gen_now != frame.generation {
        // 메타데이터와 버퍼 세대가 다르면 다음 호출로 미룬다. 일치해도 이후 쓰기를 배제하지 않는다.
        return;
    }
    let user = tasty_shm::footer::user_slice(raw);
    let byte_len = frame.byte_len as usize;
    let bytes = if byte_len > 0 && byte_len <= user.len() {
        &user[..byte_len]
    } else {
        // byte_len이 없거나 범위를 벗어나면 전체 payload 용량을 사용한다.
        user
    };

    let Some(frame_id) = engine
        .remote
        .host
        .mesh_mirror
        .mark_forwarded(sid, frame.generation)
    else {
        return;
    };
    // 같은 구독·세대에서만 후보창 위치를 보낸다. 위치가 없으면 client가 새 프레임에서 지운다.
    if engine
        .remote
        .host
        .mesh_mirror
        .get(sid)
        .is_some_and(|c| c.ime_cursor && c.focused)
        && let Some(ime) = frame.ime_cursor.as_ref()
    {
        let r = &ime.cursor_rect;
        let msg = crate::ipc::stream::StreamControl::MeshImeCursor {
            surface_id: sid,
            frame_id,
            generation: frame.generation,
            frame_seq: frame.frame_seq,
            cursor_rect: [r.x, r.y, r.width, r.height],
        };
        if let Ok(payload) = serde_json::to_vec(&msg) {
            let _result = stream_hub.push_bound(
                client_id,
                &binding,
                StreamFrame::new(StreamTag::Control, payload),
            );
        }
    }
    let compact = tasty_plugin_protocol::mesh_clip::compact_paint(
        bytes,
        tasty_ipc::stream::MAX_FRAME_LEN as usize,
    );
    let bytes = compact.as_deref().unwrap_or(bytes);
    for payload in tasty_ipc::mesh_stream::split_mesh_frame(
        sid,
        frame_id,
        frame.generation,
        frame.frame_seq,
        frame.full_textures,
        bytes,
    ) {
        let result = stream_hub.push_bound(
            client_id,
            &binding,
            StreamFrame::new(StreamTag::MeshData, payload),
        );
        if matches!(result, PushResult::Unknown | PushResult::Disconnected) {
            // 연결이 사라졌거나 끊겼으면 이 프레임의 나머지 chunk 전송을 중단한다.
            break;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface;
    use std::sync::Arc;
    use tasty_terminal::waker_factory::NoopWakerFactory;

    /// 터미널 대신 mesh surface를 만들고 client가 hard 점유·구독한 engine을 준비한다.
    pub(crate) fn make_parked_engine(
        client_id: AttachClientId,
        hub: &StreamHub,
    ) -> (crate::runtime::engine::engine_session::EngineSession, u32) {
        use tasty_core::{DomainEvent as E, SurfaceSpec};
        let surface_id = client_id;
        let model = crate::state::tests::test_model(vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "mesh".into(),
                category: 0,
                index: 0,
                pane: 1,
            },
            E::TabCreated {
                id: 1,
                pane: 1,
                index: 0,
                name: "mesh".into(),
                surface: SurfaceSpec {
                    id: surface_id,
                    kind: "demo".into(),
                    data: None,
                },
            },
        ]);
        let (_, mut engine_session) = crate::state::tests::test_state_from_model(model);
        let mut engine = engine_session.borrow_mut();
        crate::runtime::surfaces::surface_registry::egui_mesh::register_test_mesh_owner(
            &engine.runtime.surface_registry,
            "com.example.demo",
        );
        engine.install_surface_object(
            surface_id,
            Box::new(EguiMeshSurface::new(
                surface_id,
                "demo",
                "com.example.demo".into(),
                "Demo".into(),
                None,
            )),
        );
        let grant = engine
            .live
            .occupancy
            .acquire(surface_id, client_id)
            .expect("original grant");
        let binding = hub
            .client_binding(client_id)
            .expect("registered connection");
        let activation = engine
            .core
            .find_surface_by_id(surface_id)
            .unwrap()
            .activation_generation;
        engine.remote.host.mesh_mirror.upsert(
            surface_id,
            client_id,
            grant.granted_seq,
            binding,
            activation,
            800,
            600,
            2.0,
            None,
            true,
        );
        (engine_session, surface_id)
    }

    // 여러 parked engine의 구독이 각각 처리되는지 검사한다.
    #[test]
    fn multiple_parked_engines_are_each_serviced_independently() {
        let stream_hub = StreamHub::new();
        let _receivers = [stream_hub.register(101), stream_hub.register(202)];

        let mut parked: Vec<(crate::runtime::engine::engine_session::EngineSession, u32)> = vec![
            make_parked_engine(101, &stream_hub),
            make_parked_engine(202, &stream_hub),
        ];
        // 플러그인 프로세스는 실행하지 않으며 구독 상태가 처리되는지만 검사한다.
        let mgr = PluginManager::with_registries(
            Arc::new(NoopWakerFactory),
            parked[0].0.runtime.file_format.clone(),
            parked[0].0.runtime.file_handler.clone(),
        );

        for (engine, _sid) in parked.iter_mut() {
            forward_mesh_frames_for_engine(&mut engine.borrow_mut(), &mgr, &stream_hub);
        }

        for (engine, sid) in parked.iter_mut() {
            assert!(
                engine.remote.host.mesh_mirror.get(*sid).is_some(),
                "valid original grant must remain registered"
            );
            assert!(
                !engine.remote.host.mesh_mirror.take_dirty(*sid),
                "parked engine's mesh mirror subscription should have been driven"
            );
            assert!(
                !engine.remote.host.mesh_mirror.take_need_full_textures(*sid),
                "parked engine's need_full_textures should have been consumed"
            );
            assert!(engine.live.occupancy.is_hard_occupied(*sid));
        }
    }

    /// stub 이 지금까지 받은 `surface.set_context` 의 `raw_input.time` 을 받은 순서대로.
    fn sent_context_times(stub: &tasty_host_plugin::manager::CallerStub) -> Vec<Option<f64>> {
        stub.drain_requests()
            .into_iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_SURFACE_SET_CONTEXT)
            .map(|(_, params)| {
                serde_json::from_value::<tasty_plugin_protocol::SurfaceSetContextParams>(params)
                    .expect("surface.set_context params")
                    .raw_input
                    .time
            })
            .collect()
    }

    // 창 없는 엔진이 attach 미러에 보내는 context 가 host 시각을 싣고, 연속 context 의 시각이 줄지 않는지 검사한다.
    #[test]
    fn parked_engine_mirror_context_carries_nondecreasing_host_time() {
        let stream_hub = StreamHub::new();
        let _receiver = stream_hub.register(101);
        let (mut session, sid) = make_parked_engine(101, &stream_hub);
        let mut mgr = PluginManager::with_registries(
            Arc::new(NoopWakerFactory),
            session.runtime.file_format.clone(),
            session.runtime.file_handler.clone(),
        );
        let stub = mgr.attach_caller_stub_for_test("com.example.demo");

        forward_mesh_frames_for_engine(&mut session.borrow_mut(), &mgr, &stream_hub);
        assert!(session.remote.host.mesh_mirror.push_input(
            sid,
            tasty_plugin_protocol::RawInputWire {
                time: None,
                focused: true,
                modifiers: Default::default(),
                events: vec![tasty_plugin_protocol::RawInputEventWire::PointerMoved {
                    x: 1.0,
                    y: 2.0,
                }],
            },
        ));
        forward_mesh_frames_for_engine(&mut session.borrow_mut(), &mgr, &stream_hub);

        let times = sent_context_times(&stub);
        let [Some(first), Some(second)] = times[..] else {
            panic!("mirror context must carry host time: {times:?}");
        };
        assert!(second >= first, "{times:?}");
    }
}
