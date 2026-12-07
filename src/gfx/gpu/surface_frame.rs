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
        let terminals: Vec<_> = regions
            .iter()
            .flat_map(|(_, _, surfaces)| surfaces)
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
        for region in MainViewState::mesh_regions_in(engine, &regions, scale_factor) {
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
