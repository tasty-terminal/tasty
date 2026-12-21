use super::*;

/// soft/hard 점유를 각각 Theme의 해당 색으로 표시한다.
/// 포커스와 관계없이 표시하며 강제 해제 버튼은 hard 점유에만 제공한다.
pub(crate) fn draw_occupied_overlays(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    active_ws: usize,
    tab_bar_h: tasty_type_geometry::length::PhysicalPx,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    pane_rects: &[(u32, PhysicalRect)],
    scale_factor: f32,
) {
    let th = theme::theme();

    struct Occ {
        pane_id: u32,
        sid: u32,
        hard: bool,
        edge: bool,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    }
    let mut occ: Vec<Occ> = Vec::new();
    {
        let Some(ws) = engine.workspace_at(active_ws) else {
            return;
        };
        for &(pane_id, pane_rect) in pane_rects {
            let Some(pane) = ws.pane_layout().find_pane(pane_id) else {
                continue;
            };
            let Some(tab) = pane.tabs.get(state.navigation.tab_index(pane)) else {
                continue;
            };
            let content_rect = PhysicalRect {
                x: pane_rect.x,
                y: pane_rect.y + tab_bar_h,
                width: pane_rect.width,
                height: (pane_rect.height - tab_bar_h)
                    .max(tasty_type_geometry::length::PhysicalPx(1.0)),
            };
            for r in state.tab_surface_regions(engine, tab, content_rect, scale_factor) {
                let Some(mark) =
                    crate::adapters::ui::overlays::surface_rings::occupancy_mark(engine, r.id)
                else {
                    continue;
                };
                let logical = r.rect.to_logical(scale_factor);
                occ.push(Occ {
                    pane_id,
                    sid: r.id,
                    hard: mark.hard,
                    edge: mark.edge,
                    x: logical.x.value().round_ui(),
                    y: logical.y.value().round_ui(),
                    w: logical.width.value().round_ui(),
                    h: logical.height.value().round_ui(),
                });
            }
        }
    }
    if occ.is_empty() {
        return;
    }

    // 장식 테두리는 입력을 받는 Area 대신 painter로 그려 터미널·구분선 입력을 가로채지 않는다.
    // 페인 탭 바 레이어에 그려 팝업 아래에 두고, 뒤에 그리는 이동 링이 이 테두리를 덮게 한다.
    for o in occ.iter().filter(|o| o.edge) {
        let painter = ctx.layer_painter(crate::adapters::ui::chrome::tab_bar::pane_tab_bar_layer(
            o.pane_id,
        ));
        let rect = egui::Rect::from_min_size(egui::pos2(o.x, o.y), egui::vec2(o.w, o.h));
        // 포커스 띠 leaf는 띠 행 아래만 칠한다. 행 안의 링은 띠가 다시 칠한다.
        let painter =
            match crate::adapters::ui::overlays::surface_focus_edge::ring_clip(state, o.sid) {
                Some(clip) => painter.with_clip_rect(clip),
                None => painter,
            };
        painter.rect_stroke(
            rect,
            0.0,
            tasty_ui_widgets::occupancy_edge_stroke(&th, o.hard),
            egui::StrokeKind::Inside,
        );
    }

    // 점유 해제와 워크스페이스 구조 제어는 각각 작은 영역에서만 입력을 받는다.
    let mut pending_force_detach: Option<u32> = None;
    for o in &occ {
        if !o.hard {
            continue;
        }
        let btn_w = (o.w - 8.0).clamp(24.0, 96.0);
        let inset = th.spacing_xs.value();
        let btn_pos = egui::pos2(o.x + o.w - btn_w - inset, o.y + inset);
        let clicked = egui::Area::new(egui::Id::unique(format!("attach_force_detach_{}", o.sid)))
            .fixed_pos(btn_pos)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| -> bool {
                ui.set_min_size(egui::vec2(btn_w, 20.0));
                ui.set_max_size(egui::vec2(btn_w, 20.0));
                ui.button(crate::i18n::t("attach.force_detach"))
                    .on_hover_text(crate::i18n::t("attach.occupied_surface"))
                    .clicked()
            })
            .inner;
        if clicked {
            pending_force_detach = Some(o.sid);
        }
    }

    // One control per workspace. The authority is the grant seen in this
    // frame, so a click cannot alter a replacement connection.
    if let Some(o) = occ.iter().find(|o| o.hard && o.w >= 160.0 && o.h >= 74.0)
        && let Some(workspace) = engine.live.occupancy.workspace_of_surface(o.sid)
        && let Some(lock) = engine.live.occupancy.occupancy_of(o.sid)
    {
        let shared = !engine.live.occupancy.blocks_structure(workspace);
        let label = if shared {
            "attach.stop_sharing_layout"
        } else {
            "attach.share_layout"
        };
        let inset = th.spacing_xs.value();
        let clicked = egui::Area::new(egui::Id::unique((
            "attach_control",
            workspace,
            lock.granted_seq,
        )))
        .fixed_pos(egui::pos2(o.x + o.w - inset, o.y + inset + 26.0))
        .pivot(egui::Align2::RIGHT_TOP)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.set_max_width(o.w - 2.0 * inset);
            ui.button(crate::i18n::t(label))
                .on_hover_text(crate::i18n::t("attach.share_layout_hint"))
                .clicked()
        })
        .inner;
        if clicked {
            state.dispatch_intent(
                crate::intent::Intent::Engine(
                    crate::app::engine_action::EngineAction::ShareStructure {
                        workspace,
                        grant: lock.granted_seq,
                        shared: !shared,
                    },
                )
                .from_user_context_menu(),
            );
        }
    }

    for o in occ
        .iter()
        .filter(|o| o.hard && o.w >= 160.0 && o.h >= 110.0)
    {
        let Some(surface) = engine.find_surface_by_id(o.sid) else {
            continue;
        };
        if surface.kind() != "terminal"
            && surface.mesh().is_none()
            && surface.explorer().is_none()
            && surface.held_document().is_none()
        {
            continue;
        }
        let Some(lock) = engine.live.occupancy.occupancy_of(o.sid) else {
            continue;
        };
        let shown = engine.live.occupancy.shows_readonly(o.sid);
        let label = if shown {
            "attach.minimize_view"
        } else {
            "attach.view_readonly"
        };
        let inset = th.spacing_xs.value();
        let clicked = egui::Area::new(egui::Id::unique(("held_view", o.sid, lock.granted_seq)))
            .fixed_pos(egui::pos2(o.x + o.w - inset, o.y + inset + 52.0))
            .pivot(egui::Align2::RIGHT_TOP)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.add(
                    egui::Button::new(crate::i18n::t(label)).wrap_mode(egui::TextWrapMode::Extend),
                )
                .clicked()
            })
            .inner;
        if clicked {
            state.dispatch_intent(
                crate::intent::Intent::Engine(
                    crate::app::engine_action::EngineAction::PreviewHeld {
                        surface: o.sid,
                        grant: lock.granted_seq,
                        show: !shown,
                    },
                )
                .from_user_context_menu(),
            );
        }
    }
    if let Some(sid) = pending_force_detach
        && let Some(lock) = engine.live.occupancy.occupancy_of(sid)
    {
        state.dispatch_intent(
            crate::intent::Intent::Engine(crate::app::engine_action::EngineAction::DetachSurface {
                surface: sid,
                grant: lock.granted_seq,
            })
            .from_user_context_menu(),
        );
    }
}
