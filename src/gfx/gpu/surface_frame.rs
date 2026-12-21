//! Inputs for surface composition. Capture the selected tab after egui processes input so a
//! same-frame tab change selects the matching cells, mesh geometry, and resweep flag.
use crate::model::PhysicalRect;
use crate::remote::mesh_frames::MeshSurfaceFrame;
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::state::mesh_frames::MeshSide;
use crate::state::terminal_view::TerminalPaintRegion;
use std::time::Instant;

pub(super) struct MeshDestination {
    pub id: u32,
    pub rect: PhysicalRect,
    pub bed: Option<egui::Color32>,
}

pub(super) struct SurfaceFrame {
    pub terminals: Vec<TerminalPaintRegion>,
    pub local_targets: Vec<MeshDestination>,
    pub attach_targets: Vec<MeshDestination>,
    pub attach_existing: Vec<MeshSurfaceFrame>,
    pub needs_resweep: bool,
    pub reverse_screen: bool,
    pub layout_ms: f64,
    pub terminal_capture_ms: f64,
}

impl SurfaceFrame {
    pub(super) fn capture(
        state: &MainViewState,
        engine: &EngineRead<'_>,
        terminal_rect: PhysicalRect,
        scale_factor: f32,
        key_focus: Option<u32>,
        has_local_plugins: bool,
    ) -> Self {
        let start = Instant::now();
        let regions = state.surface_regions(engine, terminal_rect, scale_factor);
        let needs_resweep = state.draws_unswept_terminal(engine, &regions);
        let layout_ms = start.elapsed().as_secs_f64() * 1000.0;

        crate::stall_watchdog::set_phase(crate::stall_watchdog::Phase::Submit);
        let start = Instant::now();
        // 최소화한 surface는 로컬 paint 대상에서 뺀다. 캡처와 그 뒤 합성이 함께 줄고, 레이아웃·resize·attach 전송은
        // 이 목록과 따로 돈다.
        let minimized = |sid: u32| engine.live.summarizes(sid);
        let terminals: Vec<_> = regions
            .iter()
            .flat_map(|(_, _, surfaces)| surfaces)
            .filter(|region| !minimized(region.id))
            .filter_map(|region| {
                state
                    .terminal_views
                    .paint_region(engine, region.id, region.rect, key_focus)
            })
            .collect();
        state.terminal_views.retain_drawn_frames(&terminals);
        let terminal_capture_ms = start.elapsed().as_secs_f64() * 1000.0;
        let mut local_targets = Vec::new();
        let mut attach_targets = Vec::new();
        // mesh는 로컬 plugin과 attach로 받은 원격 surface 모두 이 창에 합성하는 것만 뺀다. 프레임 요청·디코드·전송은
        // 이 목록과 따로 돈다.
        for region in MainViewState::mesh_regions_in(engine, &regions, scale_factor)
            .into_iter()
            .filter(|region| !minimized(region.id))
        {
            // 바탕은 공유한 mesh 바깥에서 각 창의 이번 프레임 값으로 고른다.
            let bed = (!crate::state::focusing::surface_focus::reserves_edge(engine, region.id))
                .then(|| {
                    let theme = crate::theme::theme();
                    if crate::state::focusing::surface_focus::bed_focused(
                        key_focus,
                        region.id,
                        &engine.live.occupancy,
                    ) {
                        theme.surface_bed_focused().to_egui()
                    } else {
                        theme.surface_bed_unfocused().to_egui()
                    }
                });
            let destination = MeshDestination {
                id: region.id,
                rect: region.rect,
                bed,
            };
            match region.side {
                MeshSide::Local if has_local_plugins => local_targets.push(destination),
                MeshSide::Local => {}
                MeshSide::Attach => attach_targets.push(destination),
            }
        }
        let attach_existing = state
            .collect_attach_mesh_surfaces(engine, |sid| engine.attach_mesh_frames.capture(sid));
        Self {
            terminals,
            local_targets,
            attach_targets,
            attach_existing,
            needs_resweep,
            reverse_screen: engine.settings.general.reverse_screen_enabled,
            layout_ms,
            terminal_capture_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::display_mode::SurfaceDisplayMode;
    use tasty_type_geometry::length::PhysicalPx;

    const RECT: PhysicalRect = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(800.0),
        height: PhysicalPx(600.0),
    };

    fn painted(
        state: &MainViewState,
        session: &crate::runtime::engine::engine_session::EngineSession,
    ) -> Vec<u32> {
        let read = session.read();
        SurfaceFrame::capture(state, &read, RECT, 1.0, None, false)
            .terminals
            .iter()
            .map(|region| region.id)
            .collect()
    }

    #[test]
    fn held_mesh_preview_changes_local_targets_without_dropping_the_subscription() {
        let hub = tasty_ipc::stream_hub::StreamHub::new();
        let _receiver = hub.register(65);
        let (mut session, sid) =
            crate::plugin_bridge::mesh_forward::tests::make_parked_engine(65, &hub);
        let (state, _) = crate::state::tests::test_state();
        let grant = session
            .live
            .occupancy
            .occupancy_of(sid)
            .unwrap()
            .granted_seq;
        for show in [false, true, false] {
            session.live.occupancy.set_readonly_view(sid, grant, show);
            let frame = SurfaceFrame::capture(&state, &session.read(), RECT, 1.0, None, true);
            assert_eq!(frame.local_targets.len(), usize::from(show));
            assert!(session.live.suppresses_body_input(sid));
            assert_eq!(
                session
                    .borrow_mut()
                    .remote
                    .host
                    .mesh_mirror
                    .active_surface_ids(),
                vec![sid]
            );
        }
    }

    #[test]
    fn lost_link_masks_the_previous_frame_until_connected() {
        let (state, mut session) = crate::state::tests::test_state();
        let sid = painted(&state, &session)[0];
        session.borrow_mut().live.disconnected_surfaces.insert(sid);
        assert!(painted(&state, &session).is_empty());
        assert!(session.borrow_mut().live.suppresses_body_input(sid));
        session.borrow_mut().live.disconnected_surfaces.clear();
        assert_eq!(painted(&state, &session), vec![sid]);
        assert!(!session.borrow_mut().live.suppresses_body_input(sid));
    }

    #[test]
    fn readonly_preview_restores_paint_without_body_input() {
        let (state, mut session) = crate::state::tests::test_state();
        let sid = painted(&state, &session)[0];
        let grant = session
            .borrow_mut()
            .live
            .occupancy
            .acquire(sid, 71)
            .unwrap()
            .granted_seq;
        assert!(session.borrow_mut().refresh_readonly_views(None));
        for show in [false, true, false] {
            session
                .borrow_mut()
                .live
                .occupancy
                .set_readonly_view(sid, grant, show);
            assert_eq!(painted(&state, &session).contains(&sid), show);
            assert!(session.borrow_mut().live.suppresses_body_input(sid));
            assert!(session.read().visible_terminal(sid).is_some());
        }
        session
            .borrow_mut()
            .live
            .occupancy
            .release_all_for_client(71);
        assert_eq!(painted(&state, &session), vec![sid]);
        assert!(!session.borrow_mut().live.suppresses_body_input(sid));
    }

    /// 최소화한 터미널은 로컬 paint 대상에서 빠지고, 일반으로 돌리면 같은 대상이 다시 잡힌다. 터미널 상태는 그대로다.
    #[test]
    fn a_minimized_terminal_leaves_the_local_paint_targets() {
        let (state, mut session) = crate::state::tests::test_state();
        let sid = session
            .read()
            .workspace_at(0)
            .expect("workspace")
            .all_surface_ids()[0];
        let before = painted(&state, &session);
        assert_eq!(before, vec![sid], "일반 터미널은 그린다");
        session
            .borrow_mut()
            .live
            .display_modes
            .set(sid, SurfaceDisplayMode::Minimized);
        assert!(painted(&state, &session).is_empty());
        assert!(
            session.read().visible_terminal(sid).is_some(),
            "터미널은 남는다"
        );
        session
            .borrow_mut()
            .live
            .display_modes
            .set(sid, SurfaceDisplayMode::Normal);
        assert_eq!(painted(&state, &session), before, "일반 모드는 전과 같다");
    }
}
