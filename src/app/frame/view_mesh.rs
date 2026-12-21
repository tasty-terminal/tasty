//! App-owned plugin/attach relay; the View receives only local render cache updates.
use crate::plugin::PluginManager;
use tasty_ipc::stream_hub::StreamHub;
use tasty_plugin_protocol::protocol::{RawInputWire, SurfaceSetContextParams};
/// GUI가 만든 mesh를 attach 구독자에게 중계한다. 평소에는 새 컨텍스트를 만들지 않는다.
/// 아직 한 번도 렌더하지 않은 surface만 초기 생성·컨텍스트를 보낸다.
/// 기존 surface의 새 구독·복구 요청은 pending_full에 넣고 해당 tick의 중계를 생략한다.
pub(in super::super) fn relay_subscribed_mesh(
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    mgr: &PluginManager,
    stream_hub: &StreamHub,
) -> Vec<MeshViewUpdate> {
    let mut updates = Vec::new();
    for sid in engine.remote.host.mesh_mirror.active_surface_ids() {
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
        let need_full = engine.remote.host.mesh_mirror.take_need_full_textures(sid);
        // 컨텍스트 전송은 기존 로컬 경로가 맡으며 여기서는 변경 표시만 비운다.
        let _ = engine.remote.host.mesh_mirror.take_dirty(sid);

        if !engine
            .as_ref()
            .attached_mesh_context_is_current(sid, stream_hub)
        {
            engine.remote.host.mesh_mirror.remove(sid);
            continue;
        }
        let events = engine.remote.host.mesh_mirror.take_pending_events(sid);
        let bootstrap = mgr.egui_mesh_frame(sid).is_none();
        if bootstrap || !events.is_empty() {
            let Some(ms) = engine.surface_object(sid).and_then(|surface| {
                surface
                    .as_any()
                    .downcast_ref::<crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface>()
            }) else {
                engine.remote.host.mesh_mirror.remove(sid);
                continue;
            };
            let plugin_id = ms.plugin_id.clone();
            if bootstrap {
                mgr.send_egui_mesh_surface_create(
                    &plugin_id,
                    sid,
                    ms.kind_static,
                    ms.file.as_deref(),
                    &ms.display_name,
                    focused,
                    &ms.retirement_binding,
                );
            }
            mgr.send_surface_set_context(
                &plugin_id,
                &SurfaceSetContextParams {
                    surface_id: sid,
                    width_px,
                    height_px,
                    pixels_per_point,
                    raw_input: RawInputWire {
                        time: Some(crate::plugin_bridge::mesh_time_now()),
                        focused,
                        modifiers,
                        events,
                    },
                    theme: theme.clone(),
                    need_full_textures: bootstrap || need_full,
                },
            );

            if bootstrap {
                updates.push(MeshViewUpdate::Bootstrap(Box::new(MeshBootstrap {
                    surface: sid,
                    plugin: plugin_id,
                    width: width_px,
                    height: height_px,
                    ppp: pixels_per_point,
                    theme,
                    focused,
                })));
            }
        } else if need_full {
            // Windowed rendering uses local View geometry. The returned request is
            // queued as LocalMesh on the next frame; parked engines use mesh_forward.
            updates.push(MeshViewUpdate::Full { surface: sid });
            continue;
        }

        crate::plugin_bridge::mesh_forward::relay_mesh_frame_if_new(
            &mut *engine,
            mgr,
            stream_hub,
            sid,
            client_id,
        );
    }
    updates
}

/// mesh surface의 첫 렌더에 필요한 컨텍스트 묶음.
pub(crate) struct MeshBootstrap {
    pub(crate) surface: u32,
    pub(crate) plugin: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) ppp: f32,
    pub(crate) theme: Option<tasty_plugin_protocol::protocol::ThemeWire>,
    pub(crate) focused: bool,
}

pub(in super::super) enum MeshViewUpdate {
    /// 큐에 쌓이는 값이라 큰 묶음은 Box로 들고 variant 크기를 Full과 맞춘다.
    Bootstrap(Box<MeshBootstrap>),
    Full {
        surface: u32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface;
    use std::sync::Arc;
    use tasty_terminal::waker_factory::NoopWakerFactory;

    const PLUGIN: &str = "com.example.demo";

    /// 아직 렌더하지 않은 mesh surface 를 client 가 hard 점유·구독한 창 있는 engine 을 준비한다.
    fn subscribed_engine(
        client_id: crate::core::attach::AttachClientId,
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
                PLUGIN.into(),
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

    /// Given 로컬 어디에도 렌더되지 않은 구독 mesh surface, When 중계가 초기 context 를 보내면, Then 그 context 는
    /// host 시각을 싣는다.
    #[test]
    fn a_bootstrap_context_for_an_unrendered_mirror_carries_host_time() {
        let stream_hub = StreamHub::new();
        let _receiver = stream_hub.register(101);
        let (mut session, _sid) = subscribed_engine(101, &stream_hub);
        let mut mgr = PluginManager::with_registries(
            Arc::new(NoopWakerFactory),
            session.runtime.file_format.clone(),
            session.runtime.file_handler.clone(),
        );
        let stub = mgr.attach_caller_stub_for_test(PLUGIN);

        let updates = relay_subscribed_mesh(&mut session.borrow_mut(), &mgr, &stream_hub);
        assert!(matches!(updates[..], [MeshViewUpdate::Bootstrap(_)]));

        let times: Vec<Option<f64>> = stub
            .drain_requests()
            .into_iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_SURFACE_SET_CONTEXT)
            .map(|(_, params)| {
                serde_json::from_value::<SurfaceSetContextParams>(params)
                    .expect("surface.set_context params")
                    .raw_input
                    .time
            })
            .collect();
        assert!(matches!(times[..], [Some(_)]), "{times:?}");
    }
}
