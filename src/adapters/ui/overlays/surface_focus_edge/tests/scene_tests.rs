//! 띠 leaf 한 장면에서 띠 행 경계를 읽는 자리들이 같은 물리 경계를 쓰는지 본다. mesh 프레임, attention 링,
//! 점유 링, chrome이 모두 `collect`가 정한 행 아래에서 시작하고, 바탕 kind는 leaf 전체를 쓴다.

use crate::runtime::engine::engine_session::EngineSession;
use crate::state::MainViewState;
use crate::state::mesh_frames::MeshSide;
use tasty_model::{PhysicalPx, PhysicalRect};

const SID: u32 = 701_001;
const SCALE: f32 = 1.25;

/// 위 끝이 물리 px 경계에 맞지 않는 화면. 띠 행 경계가 반올림으로 갈리는 자리다.
fn screen() -> PhysicalRect {
    PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(30.75),
        width: PhysicalPx(800.0),
        height: PhysicalPx(600.0),
    }
}

/// workspace 하나·탭 하나에 `surface`만 둔 장면. `declares_bed`이면 그 plugin이 이 kind를 `bed_focus = true`로
/// 선언해 등록한다.
fn scene(
    kind: &str,
    surface: Box<dyn tasty_model::Surface>,
    declares_bed: Option<&str>,
) -> (MainViewState, EngineSession) {
    use tasty_core::DomainEvent as E;
    let model = crate::state::tests::test_model(vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id: SID,
            name: "Edge".into(),
            category: 0,
            index: 0,
            pane: SID,
        },
        E::TabCreated {
            id: SID,
            pane: SID,
            index: 0,
            name: kind.into(),
            surface: tasty_core::SurfaceSpec {
                id: SID,
                kind: kind.into(),
                data: None,
            },
        },
    ]);
    let (mut state, mut session) = crate::state::tests::test_state_from_model(model);
    session.install_surface_object(SID, surface);
    if let Some(plugin) = declares_bed {
        let decl: tasty_plugin_manifest::SurfaceKindDecl =
            serde_json::from_value(serde_json::json!({
                "kind": kind,
                "display_name_i18n_key": "surface.kind.image",
                "rendering": "egui-mesh",
                "bed_focus": true,
            }))
            .expect("kind decl");
        assert!(
            crate::runtime::surfaces::surface_registry::egui_mesh::register_egui_mesh_kind(
                &session.borrow_mut().runtime.surface_registry,
                plugin,
                &decl,
                tasty_plugin_manifest::HOST_API_VERSION,
            )
        );
    }
    state.reconcile_presentation(&session.core_state);
    (state, session)
}

fn local_mesh(kind: &'static str, plugin: &str) -> Box<dyn tasty_model::Surface> {
    Box::new(
        crate::runtime::surfaces::egui_mesh_surface::EguiMeshSurface::new(
            SID,
            kind,
            plugin.into(),
            "Mesh".into(),
            None,
        ),
    )
}

fn mirror_mesh(bed_focus: bool) -> Box<dyn tasty_model::Surface> {
    Box::new(tasty_model::AttachMeshSurface::new(
        SID,
        "demo",
        "com.example.demo".into(),
        "Mesh".into(),
        bed_focus,
    ))
}

fn pane_rects(
    state: &MainViewState,
    read: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> Vec<(u32, PhysicalRect)> {
    let ws = read
        .workspace_at(state.active_workspace_index(read))
        .expect("workspace");
    state.pane_rects(read, ws, screen(), SCALE)
}

/// 장면의 leaf 하나(물리 px).
fn leaf(
    state: &MainViewState,
    read: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> PhysicalRect {
    let regions = state.surface_regions(read, screen(), SCALE);
    let (_, _, leaves) = regions.first().expect("pane");
    leaves.iter().find(|r| r.id == SID).expect("leaf").rect
}

/// kind 이름, surface, `bed_focus`를 선언해 등록하는 plugin, 그리는 쪽, 띠 행 예약 여부.
type Case = (
    &'static str,
    Box<dyn tasty_model::Surface>,
    Option<&'static str>,
    MeshSide,
    bool,
);

/// mesh 프레임은 띠 kind(선언 없는 로컬 mesh, `bed_focus` 없는 mirror mesh)에서만 띠 행 아래에서 시작한다.
/// 바탕 kind(`bed_focus`를 선언한 로컬 mesh, `bed_focus`를 실은 mirror mesh)는 leaf 전체다. 로컬 바탕 사례는
/// 이름 fallback이 없는 제3자 kind라 선언 경로로만 바탕이 된다.
#[test]
fn a_mesh_frame_starts_below_the_edge_only_for_an_edge_kind() {
    let theme = crate::theme::theme();
    let cases: [Case; 4] = [
        (
            "demo",
            local_mesh("demo", "com.example.demo"),
            None,
            MeshSide::Local,
            true,
        ),
        (
            "my-viewer",
            local_mesh("my-viewer", "com.example.viewer"),
            Some("com.example.viewer"),
            MeshSide::Local,
            false,
        ),
        ("demo", mirror_mesh(false), None, MeshSide::Attach, true),
        ("demo", mirror_mesh(true), None, MeshSide::Attach, false),
    ];
    for (kind, surface, declares_bed, side, edge) in cases {
        let (state, mut session) = scene(kind, surface, declares_bed);
        let engine = session.borrow_mut();
        let read = engine.read();
        let leaf = leaf(&state, &read);
        let frames = state.mesh_frame_regions(&read, screen(), SCALE);
        assert_eq!(frames.len(), 1, "{kind} {side:?}");
        assert_eq!(frames[0].side, side);
        let want = if edge {
            crate::state::focusing::surface_focus::below_edge(&theme, leaf, SCALE)
        } else {
            leaf
        };
        assert_eq!(
            (frames[0].rect.y.value(), frames[0].rect.height.value()),
            (want.y.value(), want.height.value()),
            "{kind} {side:?} edge={edge}"
        );
        assert_eq!(
            crate::state::focusing::surface_focus::reserves_edge(&read, SID),
            edge,
            "{kind} {side:?}"
        );
        if edge {
            assert!(frames[0].rect.y.value() > leaf.y.value(), "{kind} {side:?}");
        }
    }
}

/// 띠 leaf의 attention 링과 chrome은 `collect`가 정한 행 아래 끝에서 시작한다. 행 경계는 물리 정수 px다.
#[test]
fn the_attention_ring_and_the_chrome_start_on_the_row_boundary() {
    let (mut state, mut session) = scene("demo", local_mesh("demo", "com.example.demo"), None);
    let mut engine = session.borrow_mut();
    engine.raise_attention(SID, crate::core::AttentionKind::NeedsInput);
    let read = engine.read();
    let panes = pane_rects(&state, &read);
    super::collect(&mut state, &read, &panes, SCALE);
    let edge = *state.surface_focus_edges.first().expect("edge leaf");
    let leaf = leaf(&state, &read);
    let below =
        crate::state::focusing::surface_focus::below_edge(&crate::theme::theme(), leaf, SCALE);
    assert_eq!(edge.rows.bottom, below.y.value());
    assert_eq!(edge.rows.bottom.fract(), 0.0, "a whole physical pixel");
    assert_eq!(edge.below, crate::adapters::ui::to_egui_rect(below, SCALE));
    assert_eq!(super::chrome_top(&state, SID), Some(edge.below.top()));

    let rings =
        crate::adapters::ui::chrome::divider::regions_from_state(&state, &read, screen(), SCALE);
    let ring = rings
        .iter()
        .find(|r| r.kind.is_some())
        .expect("attention ring");
    assert_eq!(ring.clip, Some(edge.below));
}

/// 띠 leaf의 점유 링은 행 아래로 잘라 칠한다. 행 안의 링은 띠가 다시 칠한다.
#[test]
fn the_occupancy_ring_is_clipped_below_the_row() {
    let (mut state, mut session) = scene("demo", local_mesh("demo", "com.example.demo"), None);
    let engine = session.borrow_mut();
    engine.live.occupancy.acquire(SID, 41).expect("occupy");
    let read = engine.read();
    let panes = pane_rects(&state, &read);
    super::collect(&mut state, &read, &panes, SCALE);
    let below = state.surface_focus_edges.first().expect("edge leaf").below;
    let stroke = tasty_ui_widgets::occupancy_edge_stroke(&crate::theme::theme(), true);
    let ctx = tasty_egui_theme::new_context();
    ctx.set_pixels_per_point(SCALE);
    let active = state.active_workspace_index(&read);
    let tab_bar = state.tab_bar_height;
    let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        crate::adapters::ui::egui_panels::draw_occupied_overlays(
            ctx, &mut state, active, tab_bar, &read, &panes, SCALE,
        );
    });
    output.textures_delta.clear();
    let clips: Vec<egui::Rect> = output
        .shapes
        .iter()
        .filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.stroke == stroke))
        .map(|c| c.clip_rect)
        .collect();
    assert_eq!(clips, vec![below]);
}

/// 칠한 띠 도형이 덮는 논리 점인지. 도형 사각형과 그 도형의 잘림 영역이 함께 덮어야 한다.
fn painted_at(shapes: &[egui::epaint::ClippedShape], at: egui::Pos2) -> bool {
    shapes.iter().any(|c| match &c.shape {
        egui::Shape::Rect(r) => r.rect.intersect(c.clip_rect).contains(at),
        _ => false,
    })
}

/// 실제 칠하기 경로(`paint`)를 egui 패스로 돌린다. 배율 1.75·물리 위 끝 117 leaf에서 띠 도형 아래 끝은 host가
/// 정한 물리 121이다(논리 왕복으로 다시 계산하면 120). 합성할 플러그인 본문의 잘림 영역만
/// 띠에서 빠지고, 같은 팝업 영역이라도 잘림 영역 밖은 칠한다. 본문이 없으면 행을 그대로 칠한다.
#[test]
fn the_painted_edge_ends_on_the_host_row_and_opens_only_the_composited_clip() {
    const PPP: f32 = 1.75;
    const POPUP: u64 = 9_001;
    let px = PhysicalPx;
    let theme = crate::theme::theme();
    let (mut state, _session) = crate::state::tests::test_state();
    let leaf = PhysicalRect {
        x: px(35.0),
        y: px(117.0),
        width: px(700.0),
        height: px(350.0),
    };
    let rows = crate::state::focusing::surface_focus::edge_rows(&theme, leaf, PPP);
    assert_eq!(rows.bottom, 121.0, "전제: host 경계");
    let below = crate::state::focusing::surface_focus::below_edge(&theme, leaf, PPP);
    state.surface_focus_edges = vec![crate::state::focusing::surface_focus::FocusEdgeLeaf {
        surface_id: SID,
        leaf: crate::adapters::ui::to_egui_rect(leaf, PPP),
        below: crate::adapters::ui::to_egui_rect(below, PPP),
        rows,
        focused: true,
        ring: None,
    }];
    // 팝업 영역은 논리 x 120..220, 그중 합성되는 본문의 잘림 영역은 120..170이다.
    state.plugin_mesh_popup_regions = vec![(
        POPUP,
        PhysicalRect {
            x: px(210.0),
            y: px(70.0),
            width: px(175.0),
            height: px(175.0),
        },
    )];
    let composed = std::collections::HashMap::from([(
        POPUP,
        super::ComposedPopup {
            ppp: PPP,
            clips: vec![egui::Rect::from_min_max(
                egui::pos2(0.0, 0.0),
                egui::pos2(50.0, 100.0),
            )],
        },
    )]);
    let mut mgr = crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    mgr.insert_popup_mesh_frame_for_test(
        POPUP,
        tasty_host_plugin::EguiMeshFrame {
            plugin_id: "com.example.popup".into(),
            buffer_id: tasty_plugin_protocol::SharedBufferId(1),
            generation: 1,
            frame_seq: 1,
            full_textures: true,
            byte_len: 0,
            ime_cursor: None,
            banner_body_cut: None,
        },
    );
    let paint = |has_body: bool| {
        let ctx = tasty_egui_theme::new_context();
        ctx.set_pixels_per_point(PPP);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..Default::default()
        };
        {
            let mut output = ctx.run_pass(input, |ctx| {
                super::paint(
                    ctx,
                    &state,
                    has_body.then(|| crate::app::plugins::plugin_display::PluginDisplay::new(&mgr)),
                    &composed,
                    PPP,
                );
            });
            output.textures_delta.clear();
            output
        }
        .shapes
    };

    let under = paint(false);
    let bottom = under
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) => Some(r.rect.intersect(c.clip_rect).bottom()),
            _ => None,
        })
        .fold(f32::MIN, f32::max);
    assert!(
        (bottom * PPP - rows.bottom).abs() < 0.01,
        "띠 도형 아래 끝 {}(물리)이 host 경계 {}와 다르다",
        bottom * PPP,
        rows.bottom
    );
    let row_y = (117.0 + 121.0) / 2.0 / PPP;
    for x in [50.0, 145.0, 195.0] {
        assert!(
            painted_at(&under, egui::pos2(x, row_y)),
            "합성할 본문이 없으면 x={x}도 칠한다"
        );
    }

    let over = paint(true);
    assert!(
        !painted_at(&over, egui::pos2(145.0, row_y)),
        "합성 본문의 잘림 영역은 비운다"
    );
    assert!(
        painted_at(&over, egui::pos2(195.0, row_y)),
        "팝업 영역이어도 잘림 영역 밖은 칠한다"
    );
    assert!(
        painted_at(&over, egui::pos2(50.0, row_y)),
        "팝업 밖은 칠한다"
    );
}

/// 창 범위 팝업이 키를 가진 프레임에는 켜진 표지가 없다: 띠 leaf는 unfocused이고, 바탕 값도 없으며, 팝업 층을
/// 실제로 그려도 창 범위 팝업은 포커스 막대를 그리지 않는다(`popup/draw.rs`가 창 범위를 뺀다). 팝업을 닫은 프레임에는
/// 그 leaf 하나가 켜진다. 창 위로 펼친 팝업과 그 자식은 `popup::window_key_gate_tests`가 본다.
#[test]
fn a_window_scope_popup_with_key_focus_leaves_nothing_lit() {
    let (mut state, mut session) = scene("demo", local_mesh("demo", "com.example.demo"), None);
    let engine = session.borrow_mut();
    let read = engine.read();
    let panes = pane_rects(&state, &read);
    state
        .popups
        .open_centered_focused(
            "notifications",
            crate::adapters::ui::popup::PopupScope::Window,
        )
        .expect("opens");
    state.refresh_frame_key_focus(&read);
    super::collect(&mut state, &read, &panes, SCALE);
    let lit = |state: &MainViewState| {
        let edges = state
            .surface_focus_edges
            .iter()
            .filter(|e| e.focused)
            .count();
        let beds = usize::from(crate::state::focusing::surface_focus::bed_focused(
            state.frame_key_focus(),
            SID,
            &read.live.occupancy,
        ));
        edges + beds
    };
    let ctx = tasty_egui_theme::new_context();
    let bars = |state: &mut MainViewState| {
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            crate::adapters::ui::draw_popups(ctx, state, &read, &panes, screen(), SCALE);
        });
        out.textures_delta.clear();
        let frames: Vec<egui::Rect> = state
            .popups
            .instances_of("notifications")
            .filter(|p| p.open)
            .filter_map(|p| p.box_rect())
            .collect();
        assert!(!frames.is_empty(), "the popup box was drawn");
        crate::adapters::ui::popup::focus_bar_count(&out, &frames)
    };
    assert!(!state.surface_focus_edges.is_empty(), "an edge leaf");
    assert_eq!(lit(&state), 0, "the popup holds key focus");
    assert!(state.popups.is_open("notifications"));
    assert_eq!(bars(&mut state), 0, "a window-scope popup draws no bar");
    assert_eq!(bars(&mut state), 0, "nor on the next frame");

    state.popups.close("notifications");
    state.refresh_frame_key_focus(&read);
    super::collect(&mut state, &read, &panes, SCALE);
    assert_eq!(
        state
            .surface_focus_edges
            .iter()
            .filter(|e| e.focused)
            .count(),
        1,
        "key focus is back in the leaf"
    );
}

/// 키 포커스를 가진 띠 leaf에 남은 완료 강조(OS 창 비활성 등)는 띠 행 안에도 링으로 보인다.
#[test]
fn a_focused_edge_leaf_keeps_a_completion_ring_in_its_row() {
    let (mut state, mut session) = scene("demo", local_mesh("demo", "com.example.demo"), None);
    let mut engine = session.borrow_mut();
    engine.raise_attention(SID, crate::core::AttentionKind::Completion);
    let read = engine.read();
    let panes = pane_rects(&state, &read);
    state.refresh_frame_key_focus(&read);
    super::collect(&mut state, &read, &panes, SCALE);
    let edge = *state.surface_focus_edges.first().expect("edge leaf");
    assert!(edge.focused);
    assert_eq!(
        edge.ring,
        Some(tasty_ui_widgets::attention_edge_stroke(
            &crate::theme::theme(),
            crate::core::AttentionKind::Completion.into(),
        ))
    );
}
