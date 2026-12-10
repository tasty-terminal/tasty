//! Inputs for surface composition. Capture the selected tab after egui processes input so a
//! same-frame tab change selects the matching cells, mesh geometry, and resweep flag.
use crate::model::PhysicalRect;
use crate::remote::mesh_frames::MeshSurfaceFrame;
use crate::runtime::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::state::mesh_frames::MeshSide;
use crate::state::terminal_view::TerminalPaintRegion;
use std::time::Instant;

pub(super) struct SurfaceFrame {
    pub terminals: Vec<TerminalPaintRegion>,
    pub local_targets: Vec<(u32, PhysicalRect)>,
    pub attach_targets: Vec<(u32, PhysicalRect)>,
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
        let minimized = |sid: u32| engine.live.display_modes.is_minimized(sid);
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
            match region.side {
                MeshSide::Local if has_local_plugins => {
                    local_targets.push((region.id, region.rect))
                }
                MeshSide::Local => {}
                MeshSide::Attach => attach_targets.push((region.id, region.rect)),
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
        session: &crate::runtime::engine_session::EngineSession,
    ) -> Vec<u32> {
        let read = session.read();
        SurfaceFrame::capture(state, &read, RECT, 1.0, None, false)
            .terminals
            .iter()
            .map(|region| region.id)
            .collect()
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
