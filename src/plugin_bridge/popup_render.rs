//! 플러그인 팝업의 배경·테두리를 그리고 입력과 콘텐츠 크기를 전달한다.
//! 콘텐츠 mesh는 GPU에서 별도로 합성한다.
//! 플러그인 팝업은 동적 instance_id를 사용하므로 고정 PopupId를 쓰는 호스트 팝업과 따로 관리한다.

use std::collections::HashSet;

use egui::emath::GuiRounding as _;
use egui::{Context, Event, Id, ImeEvent, Pos2, Rect, Stroke, Vec2};
use tasty_plugin_manifest::PopupRendering;
#[cfg(test)]
use tasty_plugin_manifest::PopupScopeDecl;
use tasty_plugin_protocol::{
    ImeWire, ModifiersWire, PointerButtonWire, PopupCloseReason, PopupSetContextParams,
    RawInputEventWire, RawInputWire, ThemeWire,
};

use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::display::{self, CollapsedDraw};
use crate::adapters::ui::popup::key_input::occlusion::{Occluder, PointOwnership, point_ownership};
use crate::adapters::ui::popup::{self, PopupManager, PopupScope, key_input::press};
use crate::app::plugins::plugin_display::PluginDisplay;
use crate::plugin::manifest::PopupAnchor;
use crate::plugin_bridge::wire_scroll;
use crate::state::RequestContext;
use tasty_model::LogicalPx;
use tasty_ui_widgets::CollapsedPlacement;

mod cover_layers;
mod plugin_keys;
mod prepared;

pub(crate) use prepared::{PreparedPopups, prepare_plugin_popups};

pub(crate) use cover_layers::window_cover;

use plugin_keys::{KeyRoutes, pass_keys, send_undrawn_releases};

/// `size_hint`를 생략한 팝업의 크기. 실행 중 선언과 같은 값을 쓰도록 매니페스트 크레이트의 상수를 읽는다.
fn default_popup_size() -> Vec2 {
    let s = tasty_plugin_manifest::DEFAULT_POPUP_SIZE;
    Vec2::new(s.width.value(), s.height.value())
}

#[cfg(test)]
pub fn draw_plugin_popups(
    ctx: &Context,
    state: &mut RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    plugin_manager: Option<PluginDisplay<'_>>,
    layout: Option<&LayoutContext>,
) {
    let prepared = prepare_plugin_popups(ctx, state, plugin_manager, layout);
    draw_prepared_plugin_popups(ctx, state, engine, plugin_manager, layout, prepared);
    popup::order_drawn_popups(ctx, state);
}

pub(crate) fn draw_prepared_plugin_popups(
    ctx: &Context,
    state: &mut RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    plugin_manager: Option<PluginDisplay<'_>>,
    layout: Option<&LayoutContext>,
    prepared: PreparedPopups,
) {
    use crate::adapters::ui::popup::key_input::body_keys::{hand_escape, withdraw_escape};
    // 창이 plugin 키 주인 몫으로 egui 입력에서 뺀 원래 Esc 사건. 렌더가 키 주인 팝업에만 키를 보내므로 렌더하는
    // 동안 넣는다. host 키 주인 몫은 host 그리기가 이미 꺼냈다. egui 의 사건 순서·눌린 키 상태는 넣은 사건으로
    // 갱신하고, 선언이 그 Esc 를 내용에 보내지 않으면 렌더가 wire 에서 그 누름만 건너뛴다.
    let handed = state.popups.take_handed_escape();
    let put = hand_escape(ctx, &handed);
    draw_plugin_popups_with_keys(ctx, state, engine, plugin_manager, layout, &put, prepared);
    // plugin 렌더는 egui 입력에서 Esc 를 소비하지 않는다(wire 로 보낼 뿐이다).
    withdraw_escape(ctx, &put, false);
}

/// WebView에 구멍으로 보이는 팝업(`PopupManager::plugin_cuts_webview_hole`)이 아니면 오버레이 대상에 넣는다.
fn push_overlay_target(
    state: &mut RequestContext,
    id: u64,
    target: impl FnOnce() -> crate::state::pointer::webview_overlay::OverlayTarget,
) {
    if !state
        .popups
        .plugin_cuts_webview_hole(id, &state.popup_paint)
    {
        state.webview_overlay.targets.push(target());
    }
}

fn draw_plugin_popups_with_keys(
    ctx: &Context,
    state: &mut RequestContext,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    plugin_manager: Option<PluginDisplay<'_>>,
    layout: Option<&LayoutContext>,
    put: &crate::adapters::ui::popup::key_input::body_keys::PutEscape,
    mut prepared: PreparedPopups,
) {
    // plugin Esc 는 창이 사건마다 그 수식키로 판정해 넘긴 Esc 가 있을 때다. egui 입력을 다시 읽지 않는다.
    let escape_pressed = !put.is_empty();
    // 누름 스냅샷은 직전 렌더의 키 후보로 찍는다. 아래에서 후보를 비우기 전이어야 키 주인 plugin 팝업이 포커스
    // 노드로 남는다(host 팝업 그리기가 먼저 찍었으면 그 값을 쓴다).
    let press = crate::adapters::ui::popup::frame::frame_press(ctx, state, _engine, layout);
    // host 그리기가 이번 프레임에 정한 키 주인. 조기 반환해도 다음 프레임에 남지 않게 먼저 꺼낸다.
    let decided_key_owner = state.frame_key_owner.take();
    // 조기 반환 때도 이전 프레임의 합성·입력·IME 상태가 남지 않도록 먼저 비운다.
    state.plugin_mesh_popup_regions.clear();
    state.plugin_popup_layers.clear();
    state.plugin_popup_open = false;
    state.plugin_drawn_covers.clear();
    state.popups.begin_plugin_placement();
    state.plugin_popup_replies.clear();
    state.plugin_popup_ime_cursor_area = None;

    let Some(mgr) = plugin_manager else {
        state.webview_overlay.prev_plugin_rects.clear();
        state.plugin_mesh_popup_forward.clear();
        state.plugin_popup_user_activated.clear();
        state.plugin_popup_edit_sent.clear();
        return;
    };

    prepared.remove_closed(state, layout, ctx.viewport_rect());
    let PreparedPopups {
        placed,
        live_plugins,
        pointer: pointer_pos,
        scrims: (scrim_rects, scrim_paints),
    } = prepared;
    state
        .plugin_mesh_popup_forward
        .retain(|k, _| live_plugins.contains_key(k));
    state
        .plugin_key_bindings
        .retain(|k| live_plugins.contains_key(&k));
    // 사용자 활성화 기록은 조회로 소비하지 않고 팝업이 닫힐 때 제거한다.
    // 열린 동안 같은 팝업을 근거로 여러 번 사용자 요청을 보낼 수 있다(docs/features/file-handler/index.md).
    state
        .plugin_popup_user_activated
        .retain(|id| live_plugins.contains_key(&id));
    // 닫힌 팝업에 줄 선 편집 요청은 받을 곳이 없다. 그 보류는 App이 대상 닫힘으로 끝낸다.
    state
        .plugin_popup_edit_requests
        .retain(|(k, _)| live_plugins.contains_key(k));
    state
        .plugin_popup_edit_sent
        .retain(|k, _| live_plugins.contains_key(k));

    for (snap, _) in &placed {
        state.popups.note_plugin_placement(snap.instance_id);
    }
    state.plugin_popup_replies.extend(
        placed
            .iter()
            .filter(|(snap, _)| mgr.supports_edit_outcome(&snap.plugin_id))
            .map(|(snap, _)| snap.instance_id),
    );

    // host/plugin 전체에서 최상단 팝업만 키·Escape를 받는다. 창의 키 처리도 같은 판정을 쓴다.
    let key_target = state.frame_plugin_key_target(decided_key_owner);
    // 이 패스 키 사건마다 받는 인스턴스(`PluginKeyBindings::route`). 키 주인은 내용을 그리는(접히지 않은) 팝업이다.
    let key_focus = placed
        .iter()
        .find(|(s, _)| {
            !matches!(s.display, SnapDisplay::Collapsed(_))
                && crate::adapters::ui::popup::key_input::frame_keys::receives_frame_keys(
                    key_target,
                    s.instance_id,
                )
        })
        .map(|(s, _)| s.instance_id);
    let keys = pass_keys(ctx);
    let key_routes = state.plugin_key_bindings.route(
        keys.iter().map(|k| crate::plugin_bridge::PassKey {
            key: k.key,
            pressed: k.pressed,
        }),
        key_focus,
    );
    let mut collected: HashSet<u64> = HashSet::new();

    if placed.is_empty() {
        send_undrawn_releases(ctx, state, &live_plugins, &collected, &keys, &key_routes);
        state.webview_overlay.prev_plugin_rects.clear();
        return;
    }
    // 불투명 모드 WebView 페이지(직전 동기화 값). 비어 있으면 모든 셸이 원래 모양이다.
    let pages = tasty_egui_theme::overlay_edge::opaque_pages(ctx);
    let prev_plugin_rects = std::mem::take(&mut state.webview_overlay.prev_plugin_rects);

    let occluders: Vec<_> = state
        .popup_paint
        .regions()
        .copied()
        .chain(press.as_ref().and_then(|p| p.occluder))
        .collect();
    state.plugin_popup_open = placed.iter().any(|(snap, _)| {
        !state
            .popups
            .plugin_cuts_webview_hole(snap.instance_id, &state.popup_paint)
    });

    // 셸(보기 버튼·접기 버튼)의 키 통로. Enter·Space 만 받고, 이번 프레임 키 주인 팝업에만 키를 준다.
    let edits = crate::adapters::ui::input::edit_key::EditBindings::from_settings(
        &_engine.settings.keybindings,
    );
    let shell_keys = |takes_keys: bool| {
        crate::adapters::ui::popup::key_input::keys::PopupKeys::new(
            ctx,
            takes_keys,
            crate::adapters::ui::popup::PopupKeyboard::Keys,
            &edits,
        )
    };
    let ppp = ctx.pixels_per_point().max(f32::EPSILON);
    let current_theme = {
        let th = crate::theme::theme();
        ThemeWire {
            colors: th.to_colors(),
            is_light: th.is_light,
            ui_zoom: _engine.settings.appearance.ui_scale_factor(),
        }
    };
    for (idx, (snap, rect)) in placed.iter().enumerate() {
        let node = popup::key_input::focus::PopupNode::Plugin(snap.instance_id);
        let Some(input) = state.popups.input_node(node, &state.popup_paint) else {
            continue;
        };
        let rect = *rect;
        let scope_rect = scrim_rects[idx];
        let ownership = pointer_pos.map(|p| point_ownership(rect, snap.z_seq, &occluders, p));

        let layer_id = cover_layers::shell_layer(snap.instance_id);
        // 덮는 범위의 아래 위젯 입력은 팝업 바로 아래 막는 레이어가 받는다. 창을 덮고 포커스를 받는 선언이면 그 막이가 창 하한 후보다.
        let block = cover_layers::push_popup_layers(
            ctx,
            &mut state.plugin_popup_layers,
            snap.z_seq,
            layer_id,
            snap.covers().then_some(scope_rect),
        );
        if block.is_some() && input.takes_focus && snap.scope == PopupScope::Window {
            state
                .plugin_drawn_covers
                .push(window_cover(snap.instance_id, snap.z_seq));
        }
        let has_key_focus = crate::adapters::ui::popup::key_input::frame_keys::receives_frame_keys(
            key_target,
            snap.instance_id,
        );

        if let SnapDisplay::Collapsed(frame) = snap.display {
            // 접힌 팝업은 보기 버튼 프레임만 그리고 플러그인에 크기·입력을 보내지 않는다.
            let look = CollapsedDraw {
                scrim: (scrim_paints[idx]
                    && !tasty_egui_theme::overlay_edge::scrim_skipped(scope_rect, &pages))
                .then_some(scope_rect),
                on_scrim: snap.layout.covers_scope,
                ring: has_key_focus,
                border: crate::adapters::ui::popup::key_input::focus_border::judge(
                    input.takes_focus,
                    &snap.scope,
                    has_key_focus,
                ),
            };
            push_overlay_target(state, snap.instance_id, || {
                display::collapsed_overlay_target(
                    crate::state::pointer::webview_overlay::TargetKind::PluginPopup,
                    layer_id,
                    frame.rect,
                    scope_rect,
                    &look,
                    ppp,
                )
            });
            // 보이지 않게 그리는 패스에는 구멍을 내지 않는다(`quiet_popup_rects`).
            if display::area_measures_only(ctx, layer_id) {
                state.popup_paint.plugin_clips.remove(&snap.instance_id);
            }
            let th = crate::theme::theme();
            if display::draw_collapsed(
                ctx,
                &th,
                layer_id,
                frame,
                scope_rect,
                look,
                &mut shell_keys(has_key_focus),
            ) {
                state.popups.expand_plugin(snap.instance_id);
                state.plugin_popup_focus_bumps.push(snap.instance_id);
            }
            route_press(
                state,
                snap.instance_id,
                &input,
                rect,
                scope_rect,
                &occluders,
                press.as_ref(),
            );
            apply_escape(
                state,
                snap.instance_id,
                escape_action(escape_pressed && has_key_focus, false, input.policy.escape),
            );
            continue;
        }

        let expanded = snap.display == SnapDisplay::Expanded;
        // 펼친 팝업은 위쪽 host 제목줄 아래가 콘텐츠다.
        let shell_rect = if expanded {
            Rect::from_min_max(display::host_bar_rect(rect).left_bottom(), rect.max)
        } else {
            rect
        };
        // 배율을 곱한 여백은 정수 픽셀이 아닐 수 있어 안쪽 상자도 물리 픽셀에 맞춘다.
        let content_rect = shell_rect
            .shrink(popup::content_margin().value())
            .round_to_pixels(ppp);
        // 창에 맞춘 펼친 프레임보다 큰 내용은 필요 크기로 그리고 창 끝에서 잘린다.
        let mesh_rect = if expanded {
            let full = snap.size + Vec2::new(0.0, popup::title_bar_height().value());
            Rect::from_min_size(
                content_rect.min,
                content_rect.size() + (full - rect.size()).max(Vec2::ZERO),
            )
        } else {
            content_rect
        };
        // surface 범위를 벗어난 팝업 배경·테두리가 이웃 영역에 보이지 않도록 자른다.
        let painter = ctx.layer_painter(layer_id).with_clip_rect(scope_rect);
        let th = crate::theme::theme();
        // 페이지와 겹친 셸은 전체가 각진 모서리·그림자 없음이고, 범위에 페이지가 보이면 scrim 을
        // 그리지 않는다(docs/design/systems/webview.md).
        let edge = tasty_egui_theme::overlay_edge::edge_for(rect, false, &pages);
        let radius = edge.radius(&th, th.corner_radius).value();
        let scrim = (scrim_paints[idx]
            && !tasty_egui_theme::overlay_edge::scrim_skipped(scope_rect, &pages))
        .then_some(scope_rect);
        if let Some(scrim_rect) = scrim {
            painter.rect_filled(scrim_rect, 0.0, th.scrim().to_egui());
        }
        // 어두운 배경에서도 경계가 보이도록 팝업 배경보다 먼저 그림자를 그린다.
        let shadow = edge.shadow(&th, th.shadow_modal()).to_egui();
        painter.add(shadow.as_shape(rect, radius));
        push_overlay_target(state, snap.instance_id, || {
            let target_rect = crate::state::pointer::webview_overlay::plugin_box(
                layer_id,
                rect,
                &prev_plugin_rects,
            );
            crate::state::pointer::webview_overlay::OverlayTarget {
                kind: crate::state::pointer::webview_overlay::TargetKind::PluginPopup,
                layer: layer_id,
                rect: target_rect,
                opaque_rect: crate::state::pointer::webview_overlay::outlined_box(
                    target_rect,
                    th.border_width,
                    scope_rect,
                    ppp,
                ),
                paint_rect: (target_rect + shadow.margin()).intersect(scope_rect),
                scrim,
            }
        });
        state
            .webview_overlay
            .prev_plugin_rects
            .push((layer_id, rect));
        paint_shell_background_excluding_content(
            &painter,
            rect,
            content_rect,
            radius,
            th.bg_panel().to_egui(),
        );
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(
                th.border_width.value(),
                // 배치 범위로 판정하므로 창 위로 펼친 팝업은 자기 토큰이다.
                crate::adapters::ui::popup::key_input::focus_border::judge(
                    input.takes_focus,
                    &snap.scope,
                    has_key_focus,
                )
                .color(&th, th.border_default().to_egui()),
            ),
            egui::StrokeKind::Outside,
        );

        if expanded {
            let btn = display::title_end_btn_rect(display::host_bar_rect(rect));
            let hovered = ownership == Some(PointOwnership::Mine)
                && pointer_pos.is_some_and(|p| btn.contains(p));
            let keyed = display::paint_host_bar(
                ctx,
                &painter,
                &th,
                layer_id,
                display::HostBar {
                    box_rect: rect,
                    radius,
                    title_edge: th.border_frame().to_egui(),
                    hovered,
                    id: Id::unique("plugin_popup.collapse_button").with(snap.instance_id),
                },
                &mut shell_keys(has_key_focus),
            );
            if keyed || hovered && press.as_ref().is_some_and(|p| p.is_primary()) {
                state.popups.refold_plugin(snap.instance_id);
            }
        }

        // 펼친 팝업의 Esc 는 선언과 무관하게 다시 접기다. 다시 접기와 Ignore 는 넘긴 Esc 누름을 내용에 보내지 않는다
        // (markdown 파일 열기처럼 내용이 Esc 를 취소로 받는 팝업이 닫히지 않는다).
        let escape = escape_action(
            escape_pressed && has_key_focus,
            expanded,
            input.policy.escape,
        );
        let skip: &[(usize, Event)] = if escape.keeps_escape_from_content() {
            put.handed_presses()
        } else {
            &[]
        };
        // 아래 팝업에 키가 전달되면 Escape 하나로 여러 팝업이 닫힐 수 있다.
        let forward = state.plugin_mesh_popup_forward.get(&snap.instance_id);
        let mut route = forward.map(|f| f.pointer.clone()).unwrap_or_default();
        // 덮개가 본문 전체를 가렸거나 같은 인스턴스 번호에 새 노드가 들어오면 예전 드래그를 끝낸다.
        if let Some((_, key)) = live_plugins.get(&snap.instance_id) {
            route.bind_owner(*key);
        }
        if state
            .popup_paint
            .covers()
            .any(|cover| cover.z_seq > snap.z_seq && cover.rect.contains_rect(content_rect))
        {
            route.cancel_presses();
        }
        collected.insert(snap.instance_id);
        let mut raw_input = collect_mesh_popup_input(
            ctx,
            content_rect,
            pointer_pos,
            &|pos| {
                point_ownership(rect, snap.z_seq, &occluders, pos)
                    == PointOwnership::OccludedByHigher
            },
            has_key_focus,
            MeshRoutes {
                pointer: &mut route,
                keys: KeyRoutes {
                    routes: &key_routes,
                    instance: snap.instance_id,
                },
            },
            skip,
        );
        // 보류한 편집 키의 요청은 이 프레임 입력 뒤에 붙인다. 그 뒤의 입력은 보류 뒤에 줄을 서 있다.
        raw_input.events.extend(take_edit_requests(
            &mut state.plugin_popup_edit_requests,
            snap.instance_id,
        ));

        // 첫 프레임을 받기 전 context를 반복 요청하면 폰트 atlas가 포함된
        // 프레임이 후속 프레임에 대체될 수 있어 초기 요청은 한 번만 보낸다.
        let physical = crate::plugin_bridge::mesh_region_of(mesh_rect, ppp);
        let has_frame = mgr.popup_mesh_frame(snap.instance_id).is_some();
        if has_frame {
            painter.add(egui::Shape::Callback(egui::PaintCallback {
                rect: mesh_rect,
                callback: std::sync::Arc::new(PopupMeshPaint {
                    instance: snap.instance_id,
                    region: physical,
                }),
            }));
        } else {
            // 첫 프레임 전에는 콘텐츠 자리가 비어 있다. 구멍을 내면 페이지 대신 빈 자리가 보인다.
            state.popup_paint.plugin_clips.remove(&snap.instance_id);
        }
        let w_px = physical.width.value().round().max(1.0) as u32;
        let h_px = physical.height.value().round().max(1.0) as u32;
        let geom = (w_px, h_px, ppp.to_bits());
        let has_input = !raw_input.events.is_empty();
        if sends_edit(&raw_input) {
            state
                .plugin_popup_edit_sent
                .insert(snap.instance_id, next_edit_seq());
        }
        if is_user_activation(&raw_input) {
            state
                .plugin_popup_user_activated
                .insert(snap.instance_id, snap.plugin_id.clone());
        }
        let fwd = state
            .plugin_mesh_popup_forward
            .entry(snap.instance_id)
            .or_default();
        fwd.pointer = route;
        let need_bootstrap = fwd.need_bootstrap(has_frame);
        fwd.watch_blank(
            has_frame,
            format_args!(
                "popup instance {} (plugin '{}')",
                snap.instance_id, snap.plugin_id
            ),
            &snap.plugin_id,
        );
        let geom_changed = fwd.geom_changed(geom);
        let theme_changed = fwd.theme_changed(&current_theme);
        let need_full = fwd.take_pending_full();
        // 비동기 조회 결과와 플러그인 자체 repaint 요청도 크기·입력 변경 없이 전달한다.
        let need_repaint = state
            .plugin_mesh_popup_pending_repaint
            .remove(&snap.instance_id);
        if geom_changed || has_input || need_bootstrap || theme_changed || need_full || need_repaint
        {
            state
                .plugin_mesh_popup_forward
                .entry(snap.instance_id)
                .or_default()
                .record_sent(geom, &current_theme, has_frame);
            state.dispatch_intent(
                crate::intent::Intent::Frame(
                    crate::app::frame::frame_effect::DrawEffect::PluginDisplay(
                        crate::app::plugins::plugin_display::PluginDisplayRequest::Popup {
                            plugin: snap.plugin_id.clone(),
                            params: PopupSetContextParams {
                                instance_id: snap.instance_id,
                                width_px: w_px,
                                height_px: h_px,
                                pixels_per_point: ppp,
                                raw_input,
                                theme: Some(current_theme.clone()),
                                need_full_textures: need_full,
                            },
                        },
                    )
                    .into(),
                )
                .from_user_menu("plugin-render-context"),
            );
        }

        state
            .plugin_mesh_popup_regions
            .push((snap.instance_id, physical));

        // 키 포커스가 있는 팝업의 IME 캐럿만 창 좌표로 저장한다.
        if has_key_focus
            && let Some(ime) = mgr
                .popup_mesh_frame(snap.instance_id)
                .and_then(|f| f.ime_cursor.as_ref())
        {
            state.plugin_popup_ime_cursor_area = Some(crate::plugin_bridge::mesh_ime_cursor_area(
                physical, ime, ppp,
            ));
        }

        route_press(
            state,
            snap.instance_id,
            &input,
            rect,
            scope_rect,
            &occluders,
            press.as_ref(),
        );
        apply_escape(state, snap.instance_id, escape);
    }

    send_undrawn_releases(ctx, state, &live_plugins, &collected, &keys, &key_routes);
}

/// 누름을 팝업에 나눈다. 상자 안이면 앞으로 가져오고, 상자 밖이면 host와 같은 범위 규칙(`press::outside_press`)대로
/// 닫거나 앞으로 가져온다. plugin 팝업은 포커스 해제 상태가 없어 `Unfocus`는 아무 일도 하지 않는다. 렌더 중에는
/// 매니저를 변경하지 않고 메인 루프에 요청한다.
fn route_press(
    state: &mut RequestContext,
    id: u64,
    input: &popup::PopupInput,
    box_rect: Rect,
    cover_rect: Rect,
    occluders: &[Occluder],
    press: Option<&crate::adapters::ui::popup::key_input::route::RoutedPress>,
) {
    let Some(press) = press else {
        return;
    };
    if point_ownership(box_rect, input.rank, occluders, press.pos) == PointOwnership::Mine {
        state.plugin_popup_focus_bumps.push(id);
    }
    match input.outside_press(
        Some(box_rect),
        Some(cover_rect),
        state.plugin_popup_has_open_child(id),
        press,
        occluders,
    ) {
        press::OutsidePress::Close => state
            .plugin_popup_closes
            .push((id, PopupCloseReason::OutsideClick)),
        press::OutsidePress::Focus => state.plugin_popup_focus_bumps.push(id),
        press::OutsidePress::None | press::OutsidePress::Unfocus => {}
    }
}

/// Marks the point in the shell's paint list where the plugin renderer supplies the body.
pub(crate) struct PopupMeshPaint {
    pub(crate) instance: u64,
    pub(crate) region: tasty_model::PhysicalRect,
}

struct MeshSnap {
    instance_id: u64,
    plugin_id: String,
    anchor: PopupAnchor,
    /// 배치 범위. 좁은 범위면 창으로 바뀐다.
    scope: PopupScope,
    /// 선언·결속으로 정한 논리 범위. 바뀌지 않는다.
    logical_scope: PopupScope,
    size: Vec2,
    /// 덮음·좁은 범위·Esc·키 선언.
    layout: tasty_plugin_manifest::PopupLayout,
    z_seq: u64,
    display: SnapDisplay,
}

impl MeshSnap {
    /// 배치 범위를 덮는지. 펼친 팝업은 선언과 무관하게 창을 덮는다(host `PopupState::covers`와 같다).
    fn covers(&self) -> bool {
        self.layout.covers_scope || self.display == SnapDisplay::Expanded
    }

    /// Esc가 이 팝업을 닫는지(선언 `close`).
    #[cfg(test)]
    fn closes_on_escape(&self) -> bool {
        self.layout.escape == tasty_plugin_protocol::popup_decl::PopupEscape::Close
    }
}

/// 플러그인 팝업의 이번 프레임 표시 상태. host 팝업의 `PopupDisplay`와 같은 전이를 따른다.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SnapDisplay {
    /// 범위 안에 그대로 그린다.
    Fits,
    /// 범위 안의 보기 버튼 프레임만 그린다.
    Collapsed(CollapsedPlacement),
    /// 창 위로 펼쳐 host 제목줄을 붙여 그린다.
    Expanded,
}

impl SnapDisplay {
    /// 이 팝업이 연 host 피커가 따르는 표시 상태. 접힌 팝업의 버튼 자리는 피커에 필요 없다.
    fn parent_display(self) -> display::PopupDisplay {
        match self {
            SnapDisplay::Fits => display::PopupDisplay::Fits,
            SnapDisplay::Collapsed(_) => display::PopupDisplay::Collapsed(None),
            SnapDisplay::Expanded => display::PopupDisplay::Expanded {
                restore: egui::Pos2::ZERO,
            },
        }
    }
}

// 숨겨진 범위의 인스턴스도 유지해야 다시 보일 때 전송 상태를 복원할 수 있다.
fn mesh_snapshots<'manager, 'view>(
    instances: impl Iterator<
        Item = (
            u64,
            &'manager tasty_host_plugin::PopupInstance,
            &'view PopupScope,
            u64,
        ),
    >,
) -> Vec<MeshSnap> {
    let mut mesh_snaps: Vec<MeshSnap> = Vec::new();
    for (id, inst, scope, rank) in instances {
        let size = inst
            .contribute
            .size_hint
            .map(|s| Vec2::new(s.width as f32, s.height as f32))
            .unwrap_or_else(default_popup_size);
        match inst.contribute.rendering {
            PopupRendering::EguiMesh => mesh_snaps.push(MeshSnap {
                instance_id: id,
                plugin_id: inst.plugin_id.clone(),
                anchor: inst.contribute.anchor,
                scope: scope.clone(),
                logical_scope: scope.clone(),
                size,
                layout: inst.contribute.layout,
                z_seq: rank,
                display: SnapDisplay::Fits,
            }),
        }
    }
    // Snapshot iteration order must remain stable for scrim selection.
    mesh_snaps.sort_by_key(|s| s.z_seq);
    mesh_snaps
}

/// 표시 상태를 정하고 배치한다. 논리 범위가 숨으면 펼친 팝업도 그리지 않는다. 펼친 팝업은 배치 범위가
/// 창이고 창 가운데에 둔다. 창보다 크면 프레임을 창에 맞추고 내용은 필요 크기를 유지한다(`place_expanded`). 범위가 선언 크기보다 작으면 범위 안 보기 버튼
/// 프레임으로 접는다. `frames`는 라벨·아이콘 버튼 프레임 크기다.
fn place_visible(
    snaps: Vec<MeshSnap>,
    layout: Option<&LayoutContext>,
    screen_rect: Rect,
    pointer_pos: Option<Pos2>,
    is_expanded: impl Fn(u64) -> bool,
    frames: (Vec2, Vec2),
) -> Vec<(MeshSnap, Rect)> {
    snaps
        .into_iter()
        .filter_map(|mut snap| {
            if !PopupManager::is_scope_visible(&snap.logical_scope, layout) {
                return None;
            }
            if is_expanded(snap.instance_id) {
                snap.scope = PopupScope::Window;
                snap.display = SnapDisplay::Expanded;
                // 프레임은 창에 맞추고 내용은 필요 크기를 유지한다(host 펼침과 같은 공용 함수).
                let size = snap.size + Vec2::new(0.0, popup::title_bar_height().value());
                let centered = Rect::from_center_size(screen_rect.center(), size).min;
                let placed = tasty_ui_widgets::place_expanded(screen_rect, centered, size);
                return Some((snap, placed.frame));
            }
            let scope_rect = (snap.scope != PopupScope::Window)
                .then(|| PopupManager::scope_rect(&snap.scope, layout))
                .flatten();
            let input = display::FitInput {
                scope_rect,
                fit: snap.layout.fit,
                scope_inset: snap.layout.scope_inset,
                needed: snap.size,
                anchor: (snap.anchor == PopupAnchor::Cursor)
                    .then_some(pointer_pos)
                    .flatten(),
            };
            let inset_cap = crate::theme::theme().spacing_sm.value();
            if let Some(frame) = display::collapse_placement(input, inset_cap, frames) {
                // 범위보다 큰 프레임은 범위 안에서만 그리므로 포인터 상자도 그 부분이다.
                let shown = scope_rect.map_or(frame.rect, |scope| frame.rect.intersect(scope));
                snap.display = SnapDisplay::Collapsed(frame);
                return Some((snap, shown));
            }
            let rect = place_popup(
                snap.anchor,
                &snap.scope,
                snap.size,
                layout,
                screen_rect,
                pointer_pos,
            )?;
            Some((snap, rect))
        })
        .collect()
}

/// 창마다 플러그인 팝업에 편집을 보낸 순서. 모든 창이 함께 쓰므로 가장 최근에 보낸 창을 고를 수 있다.
static EDIT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_edit_seq() -> u64 {
    EDIT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// 복사 결과가 돌아올 편집(복사·잘라내기)을 보내는지.
fn sends_edit(raw: &RawInputWire) -> bool {
    raw.events
        .iter()
        .any(|ev| matches!(ev, RawInputEventWire::Copy | RawInputEventWire::Cut))
}

/// App 이 `instance`에 보내려고 줄 세운 편집 요청을 넣은 순서대로 꺼낸다. 다른 팝업의 요청은 남긴다.
fn take_edit_requests(
    queued: &mut Vec<(u64, RawInputEventWire)>,
    instance: u64,
) -> Vec<RawInputEventWire> {
    let mut taken = Vec::new();
    queued.retain(|(id, event)| {
        if *id == instance {
            taken.push(event.clone());
            false
        } else {
            true
        }
    });
    taken
}

/// 버튼·키 누름이 전달될 때 사용자 활성화로 기록한다.
/// 포인터 이동·휠·떼기는 포함하지 않는다.
fn is_user_activation(raw: &RawInputWire) -> bool {
    raw.is_user_activation()
}

/// 키 주인 plugin 팝업이 받은 Esc 의 처리. 렌더가 선언 `escape` 와 표시 상태로 정하는 유일한 자리다. 펼친 팝업은
/// 선언과 관계없이 다시 접는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscapeAction {
    /// 넘긴 Esc 가 없다.
    None,
    /// 다시 접는다. 넘긴 Esc 를 내용에 보내지 않는다.
    Refold,
    /// 사유 Escape 로 닫는다.
    Close,
    /// 이 패스 입력을 내용에 보낸 뒤 인스턴스 포커스를 놓는다. 닫지 않는다.
    Unfocus,
    /// 넘긴 Esc 를 내용에 보내지 않고 포커스를 유지한다.
    Ignore,
}

impl EscapeAction {
    /// 넘긴 Esc 누름을 wire 에서 건너뛰는지.
    fn keeps_escape_from_content(self) -> bool {
        matches!(self, Self::Refold | Self::Ignore)
    }
}

fn escape_action(
    owner_escape: bool,
    expanded: bool,
    declared: tasty_plugin_protocol::popup_decl::PopupEscape,
) -> EscapeAction {
    use tasty_plugin_protocol::popup_decl::PopupEscape;
    match (owner_escape, expanded, declared) {
        (false, ..) => EscapeAction::None,
        (true, true, _) => EscapeAction::Refold,
        (true, false, PopupEscape::Close) => EscapeAction::Close,
        (true, false, PopupEscape::Unfocus) => EscapeAction::Unfocus,
        (true, false, PopupEscape::Ignore) => EscapeAction::Ignore,
    }
}

/// 렌더가 정한 Esc 처리를 적용한다. 입력 전송(접히지 않은 팝업) 뒤에 부른다.
fn apply_escape(state: &mut RequestContext, instance: u64, escape: EscapeAction) {
    match escape {
        // 다시 접기는 닫기 사건이 없다.
        EscapeAction::Refold => state.popups.refold_plugin(instance),
        EscapeAction::Close => state
            .plugin_popup_closes
            .push((instance, PopupCloseReason::Escape)),
        EscapeAction::Unfocus => state.popups.unfocus_node(
            crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(instance),
        ),
        EscapeAction::None | EscapeAction::Ignore => {}
    }
}

/// mesh 팝업 하나의 포인터 기록(`MeshForwardCommon::pointer`, 입력을 모으는 동안 갱신한다)과 이 패스 키 사건의 수신
/// 인스턴스(`keys`).
struct MeshRoutes<'a> {
    pointer: &'a mut crate::plugin_bridge::MeshPointerRoute,
    keys: KeyRoutes<'a>,
}

/// 포인터는 가리지 않은 콘텐츠 영역의 입력만 전달하며 좌표는 콘텐츠 기준 논리 포인트다. 뗌은 이 팝업에서
/// 누른 버튼만 보낸다(`route`). PointerGone은 영역과 관계없이 전달하고, 포인터가 콘텐츠를 떠나거나 가려지면
/// 보낸다. 키 누름·텍스트·IME·편집(붙여넣기·복사·잘라내기)은 최상단 팝업에만 보낸다. 키 뗌은 egui 입력 순서 그대로 그
/// 키의 누름을 받은 팝업에만 보낸다(`routes.keys`). 빈 붙여넣기는 보내지 않는다.
fn collect_mesh_popup_input(
    ctx: &Context,
    content_rect: Rect,
    pointer_pos: Option<Pos2>,
    pointer_occluded: &dyn Fn(Pos2) -> bool,
    has_key_focus: bool,
    routes: MeshRoutes<'_>,
    skip: &[(usize, Event)],
) -> RawInputWire {
    let MeshRoutes {
        pointer: route,
        keys,
    } = routes;
    let origin = content_rect.min;
    let accepts_pointer = |p: Pos2| content_rect.contains(p) && !pointer_occluded(p);
    let mut event_pos = pointer_pos;
    // ctx.input 안에서 같은 컨텍스트의 다른 잠금을 잡지 않도록 먼저 읽는다.
    let line = wire_scroll::line_scroll(ctx);
    // 사건마다 그 앞에 온 키 사건 수, 곧 키 사건일 때의 이 패스 키 사건 순번(`KeyRoutes`, `pass_keys`와 같은 순서).
    // 건너뛰는 Esc 누름도 센다.
    let key_numbers: Vec<usize> = ctx.input(|i| {
        i.events
            .iter()
            .scan(0, |seen, ev| {
                let at = *seen;
                *seen += usize::from(matches!(ev, Event::Key { .. }));
                Some(at)
            })
            .collect()
    });
    ctx.input(|i| {
        let modifiers = map_modifiers(&i.modifiers);
        let mut events: Vec<RawInputEventWire> = Vec::new();
        // `skip` 은 넘긴 Esc 누름의 순번이다. 사건 값으로 고르지 않는다(같은 값의 다른 누름을 남긴다).
        let mut presses = 0;
        route.begin_pass(i);
        for (ev, &key_event) in i.events.iter().zip(&key_numbers) {
            match ev {
                Event::PointerMoved(p) | Event::PointerButton { pos: p, .. } => {
                    event_pos = Some(*p)
                }
                Event::PointerGone => event_pos = None,
                _ => {}
            }
            if crate::adapters::ui::popup::key_input::body_keys::is_escape_press(ev) {
                presses += 1;
                if let Some((_, put)) = skip.iter().find(|(n, _)| *n == presses - 1) {
                    debug_assert_eq!(put, ev, "건너뛰는 누름은 넘긴 사건이다");
                    continue;
                }
            }
            match ev {
                Event::PointerMoved(p) if route.motion(accepts_pointer(*p)) => {
                    events.push(RawInputEventWire::PointerMoved {
                        x: p.x - origin.x,
                        y: p.y - origin.y,
                    });
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: m,
                } if if *pressed {
                    route.press(*button, accepts_pointer(*pos))
                } else {
                    route.release(*button)
                } =>
                {
                    if let Some(button) = map_button(*button) {
                        events.push(RawInputEventWire::PointerButton {
                            x: pos.x - origin.x,
                            y: pos.y - origin.y,
                            button,
                            pressed: *pressed,
                            modifiers: map_modifiers(m),
                        });
                    }
                }
                // wire Scroll은 논리 포인트이므로 Line 입력은 노치 거리로 환산한다.
                Event::MouseWheel { unit, delta, .. } if event_pos.is_some_and(accepts_pointer) => {
                    let (dx, dy) = wire_scroll::wheel_delta_to_points(
                        *unit,
                        *delta,
                        LogicalPx(i.viewport_rect().height()),
                        line,
                    );
                    events.push(RawInputEventWire::Scroll {
                        x: dx.value(),
                        y: dy.value(),
                    });
                }
                Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers: m,
                    ..
                } if keys.takes(key_event) => {
                    events.push(RawInputEventWire::Key {
                        key: key.name().to_string(),
                        pressed: *pressed,
                        repeat: *repeat,
                        modifiers: map_modifiers(m),
                    });
                }
                Event::Text(t) if has_key_focus => {
                    events.push(RawInputEventWire::Text { text: t.clone() })
                }
                // TextEdit이 조합 상태를 이어받도록 Commit뿐 아니라 조합 중인 글자도 전달한다.
                Event::Ime(ime) if has_key_focus => {
                    events.extend(map_ime(ime).map(|event| RawInputEventWire::Ime { event }));
                }
                // 편집 이벤트는 창의 키 처리가 단축키 설정대로 바꿔 둔 것이다. 여기서는 다시 판정하지 않는다.
                Event::Paste(text) if has_key_focus && !text.is_empty() => {
                    events.push(RawInputEventWire::PasteText { text: text.clone() });
                }
                Event::Copy if has_key_focus => events.push(RawInputEventWire::Copy),
                Event::Cut if has_key_focus => events.push(RawInputEventWire::Cut),
                Event::PointerGone => events.push(RawInputEventWire::PointerGone),
                _ => {}
            }
        }
        if route.hover(route.motion(event_pos.is_some_and(accepts_pointer)))
            && !events
                .iter()
                .any(|e| matches!(e, RawInputEventWire::PointerGone))
        {
            events.push(RawInputEventWire::PointerGone);
        }
        RawInputWire {
            time: Some(crate::plugin_bridge::mesh_time_now()),
            focused: has_key_focus,
            modifiers,
            events,
        }
    })
}

/// 창의 egui 입력에 오는 조합 이벤트를 와이어로 옮긴다. egui-winit이 만드는 것은 두 종류뿐이고
/// 조합의 끝은 빈 Preedit이나 Commit이다.
fn map_ime(ime: &ImeEvent) -> Option<ImeWire> {
    match ime {
        ImeEvent::Preedit { text, .. } => Some(ImeWire::Preedit { text: text.clone() }),
        ImeEvent::Commit(text) => Some(ImeWire::Commit { text: text.clone() }),
        _ => None,
    }
}

fn map_modifiers(m: &egui::Modifiers) -> ModifiersWire {
    ModifiersWire {
        alt: m.alt,
        ctrl: m.ctrl,
        shift: m.shift,
        mac_cmd: m.mac_cmd,
        command: m.command,
    }
}

fn map_button(b: egui::PointerButton) -> Option<PointerButtonWire> {
    match b {
        egui::PointerButton::Primary => Some(PointerButtonWire::Primary),
        egui::PointerButton::Secondary => Some(PointerButtonWire::Secondary),
        egui::PointerButton::Middle => Some(PointerButtonWire::Middle),
        _ => None,
    }
}

/// 콘텐츠 영역을 비우고 주변을 네 띠로 칠한다. 상·하단의 바깥 모서리만 둥글게 그린다.
/// 모서리가 상·하단 띠 안에 들어가도록 content_margin() >= corner_radius를 전제로 한다.
fn paint_shell_background_excluding_content(
    painter: &egui::Painter,
    rect: Rect,
    content_rect: Rect,
    corner_radius: f32,
    bg_fill: egui::Color32,
) {
    let cr = corner_radius as u8;
    painter.rect_filled(
        Rect::from_min_max(rect.min, Pos2::new(rect.max.x, content_rect.min.y)),
        egui::CornerRadius {
            nw: cr,
            ne: cr,
            sw: 0,
            se: 0,
        },
        bg_fill,
    );
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(rect.min.x, content_rect.max.y), rect.max),
        egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: cr,
            se: cr,
        },
        bg_fill,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.min.x, content_rect.min.y),
            Pos2::new(content_rect.min.x, content_rect.max.y),
        ),
        0.0,
        bg_fill,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(content_rect.max.x, content_rect.min.y),
            Pos2::new(rect.max.x, content_rect.max.y),
        ),
        0.0,
        bg_fill,
    );
}

/// 팝업 범위별 배경과 중복 표시 여부를 호스트의 공통 함수로 구한다.
fn scrim_plan(
    placed: &[(MeshSnap, Rect)],
    layout: Option<&LayoutContext>,
    screen_rect: Rect,
) -> (Vec<Rect>, Vec<bool>) {
    let rects: Vec<Rect> = placed
        .iter()
        .map(|(snap, _)| PopupManager::scope_rect(&snap.scope, layout).unwrap_or(screen_rect))
        .collect();
    // scrim 겹침은 덮는 팝업끼리만 고른다. 덮지 않는 팝업은 scrim이 없다.
    let covering: Vec<usize> = (0..placed.len())
        .filter(|&i| placed[i].0.covers())
        .collect();
    let picked =
        PopupManager::pick_scrim_layers(&covering.iter().map(|&i| rects[i]).collect::<Vec<_>>());
    let mut paints = vec![false; placed.len()];
    for (i, p) in covering.into_iter().zip(picked) {
        paints[i] = p;
    }
    (rects, paints)
}

/// 범위가 보이지 않으면 None을 반환한다. 경계는 호스트 팝업과 같은 scope_bounds를 쓰며
/// surface 안쪽 여백은 spacing_sm으로 정한다.
fn place_popup(
    anchor: PopupAnchor,
    scope: &PopupScope,
    size: Vec2,
    layout: Option<&LayoutContext>,
    screen_rect: Rect,
    pointer_pos: Option<Pos2>,
) -> Option<Rect> {
    if !PopupManager::is_scope_visible(scope, layout) {
        return None;
    }
    let bounds = PopupManager::scope_bounds(
        scope,
        layout,
        screen_rect,
        crate::theme::theme().spacing_sm.value(),
    );
    // GPU에서 합성하는 콘텐츠는 egui layer clip만으로 잘리지 않으므로 크기도 경계 안으로 줄인다.
    let size = Vec2::new(size.x.min(bounds.width()), size.y.min(bounds.height()));
    let pos = clamp_to_bounds(anchor_pos(anchor, size, bounds, pointer_pos), size, bounds);
    Some(Rect::from_min_size(pos, size))
}

fn clamp_to_bounds(pos: Pos2, size: Vec2, bounds: Rect) -> Pos2 {
    egui::pos2(
        pos.x
            .clamp(bounds.min.x, (bounds.max.x - size.x).max(bounds.min.x)),
        pos.y
            .clamp(bounds.min.y, (bounds.max.y - size.y).max(bounds.min.y)),
    )
}

// 가운데 정렬은 화면이 아닌 소속 범위를 기준으로 한다.
fn anchor_pos(anchor: PopupAnchor, size: Vec2, bounds: Rect, pointer_pos: Option<Pos2>) -> Pos2 {
    let centered = egui::pos2(
        bounds.center().x - size.x / 2.0,
        bounds.center().y - size.y / 2.0,
    );
    match anchor {
        PopupAnchor::ScreenCenter => centered,
        PopupAnchor::Cursor => pointer_pos.unwrap_or(centered),
        // 대상을 다시 찾지 않고 바인딩된 scope의 중앙을 사용한다.
        PopupAnchor::ActiveSurfaceCenter => centered,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    fn wire(events: Vec<RawInputEventWire>) -> RawInputWire {
        RawInputWire {
            events,
            ..RawInputWire::default()
        }
    }

    #[test]
    fn only_a_press_is_a_user_activation() {
        use tasty_plugin_protocol::PointerButtonWire;
        let press = |pressed| RawInputEventWire::PointerButton {
            x: 1.0,
            y: 1.0,
            button: PointerButtonWire::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let key = |pressed| RawInputEventWire::Key {
            key: "Enter".into(),
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        assert!(is_user_activation(&wire(vec![press(true)])));
        assert!(is_user_activation(&wire(vec![key(true)])));
        assert!(!is_user_activation(&wire(vec![press(false), key(false)])));
        assert!(!is_user_activation(&wire(vec![
            RawInputEventWire::PointerMoved { x: 1.0, y: 1.0 },
            RawInputEventWire::Scroll { x: 0.0, y: 3.0 },
            RawInputEventWire::PointerGone,
        ])));
        assert!(!is_user_activation(&wire(Vec::new())));
    }

    const SCREEN: Rect = Rect {
        min: Pos2::new(0.0, 0.0),
        max: Pos2::new(1600.0, 1000.0),
    };
    const SURFACE_7: Rect = Rect {
        min: Pos2::new(800.0, 500.0),
        max: Pos2::new(1600.0, 1000.0),
    };

    /// 라벨 버튼 프레임 134×38, 아이콘 버튼 프레임 38×38(정본 실측값).
    const FRAMES: (Vec2, Vec2) = (Vec2::new(134.0, 38.0), Vec2::new(38.0, 38.0));

    fn place(
        snaps: Vec<MeshSnap>,
        layout: &LayoutContext,
        pointer: Option<Pos2>,
        expanded: &[u64],
    ) -> Vec<(MeshSnap, Rect)> {
        let expanded: HashSet<u64> = expanded.iter().copied().collect();
        place_visible(
            snaps,
            Some(layout),
            SCREEN,
            pointer,
            |id| expanded.contains(&id),
            FRAMES,
        )
    }

    fn layout_with_surface_7(visible: bool) -> LayoutContext {
        LayoutContext {
            active_workspace: 0,
            active_workspace_id: 0,
            pane_rects: Vec::new(),
            surface_rects: if visible {
                vec![(7, SURFACE_7)]
            } else {
                Vec::new()
            },
            active_tab_ids: Vec::new(),
            workspace_rect: None,
            surface_owners: Vec::new(),
            tab_content_rects: Vec::new(),
        }
    }

    pub(super) fn instance(
        scope: PopupScopeDecl,
        anchor: PopupAnchor,
    ) -> tasty_host_plugin::PopupInstance {
        tasty_host_plugin::PopupInstance {
            plugin_id: "com.example.p".into(),
            popup_id: "file-open".into(),
            contribute: tasty_plugin_manifest::PopupContribute {
                id: "file-open".into(),
                size_hint: Some(tasty_plugin_manifest::PopupSizeHint {
                    width: 400,
                    height: 200,
                }),
                anchor,
                scope,
                dismiss_on_outside_click: true,
                rendering: PopupRendering::EguiMesh,
                layout: Default::default(),
            },
            z_seq: 1,
        }
    }

    fn placed_rect(
        inst: &tasty_host_plugin::PopupInstance,
        scope: &PopupScope,
        layout: &LayoutContext,
        pointer: Option<Pos2>,
    ) -> Option<Rect> {
        let snaps = mesh_snapshots(std::iter::once((1, inst, scope, 1)));
        place(snaps, layout, pointer, &[])
            .into_iter()
            .next()
            .map(|(_, r)| r)
    }

    #[test]
    fn a_surface_scoped_popup_centers_on_its_surface() {
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let rect = placed_rect(
            &inst,
            &PopupScope::Surface(7),
            &layout_with_surface_7(true),
            None,
        )
        .expect("surface 가 보이면 그려져야 한다");
        assert_eq!(rect.center(), SURFACE_7.center());
    }

    #[test]
    fn a_surface_scoped_popup_is_not_placed_while_its_surface_is_hidden() {
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        assert_eq!(
            placed_rect(
                &inst,
                &PopupScope::Surface(7),
                &layout_with_surface_7(false),
                None
            ),
            None
        );
    }

    #[test]
    fn the_scrim_of_a_surface_scoped_plugin_popup_covers_its_surface_once() {
        let layout = layout_with_surface_7(true);
        let bound = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let placed = place(
            mesh_snapshots(
                [
                    (1, &bound, &PopupScope::Surface(7), 1),
                    (2, &bound, &PopupScope::Surface(7), 2),
                ]
                .into_iter(),
            ),
            &layout,
            None,
            &[],
        );
        assert_eq!(
            placed.len(),
            2,
            "배경 중복 표시 검사를 위해 인스턴스 두 개가 필요하다"
        );
        let (rects, paints) = scrim_plan(&placed, Some(&layout), SCREEN);
        assert_eq!(rects, vec![SURFACE_7, SURFACE_7]);
        assert_eq!(
            paints,
            vec![true, false],
            "같은 범위의 배경을 중복해서 그리지 않는다"
        );
    }

    /// 덮지 않는다고 선언한 plugin 팝업은 scrim이 없다. 같은 범위의 덮는 팝업은 그대로 칠한다.
    #[test]
    fn a_plugin_popup_declared_not_to_cover_paints_no_scrim() {
        let layout = layout_with_surface_7(true);
        let covering = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let mut plain = covering.clone();
        plain.contribute.layout.covers_scope = false;
        let placed = place(
            mesh_snapshots(
                [
                    (1, &plain, &PopupScope::Surface(7), 1),
                    (2, &covering, &PopupScope::Surface(7), 2),
                ]
                .into_iter(),
            ),
            &layout,
            None,
            &[],
        );
        assert!(!placed[0].0.covers());
        assert!(placed[1].0.covers());
        let (_, paints) = scrim_plan(&placed, Some(&layout), SCREEN);
        assert_eq!(paints, vec![false, true]);
    }

    /// Esc는 선언이 닫기일 때만 plugin 팝업을 닫는다.
    #[test]
    fn escape_closes_a_plugin_popup_only_when_declared_to_close() {
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        let layout = layout_with_surface_7(true);
        for (escape, closes) in [
            (PopupEscape::Close, true),
            (PopupEscape::Unfocus, false),
            (PopupEscape::Ignore, false),
        ] {
            let mut inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
            inst.contribute.layout.escape = escape;
            let placed = place(
                mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
                &layout,
                None,
                &[],
            );
            assert_eq!(placed[0].0.closes_on_escape(), closes, "{escape:?}");
        }
    }

    #[test]
    fn the_scrim_of_a_window_scoped_plugin_popup_stays_the_whole_screen() {
        let hidden = layout_with_surface_7(false);
        let inst = instance(PopupScopeDecl::Window, PopupAnchor::ScreenCenter);
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Window, 1))),
            &hidden,
            None,
            &[],
        );
        let (rects, paints) = scrim_plan(&placed, Some(&hidden), SCREEN);
        assert_eq!(rects, vec![SCREEN]);
        assert_eq!(paints, vec![true]);
    }

    /// 대상 없는 surface 선언 인스턴스는 창 범위로 바꿔 그리지 않는다.
    #[test]
    fn an_unbound_surface_popup_is_not_drawn_on_the_window() {
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        mgr.insert_popup_instance_for_test(
            1,
            instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter),
        );
        let popups = PopupManager::new();
        assert!(mesh_snapshots(PluginDisplay::new(&mgr).local_popups(&popups)).is_empty());
    }

    #[test]
    fn same_surface_id_in_another_window_cannot_render_or_take_input_for_the_popup() {
        let (mut owner, owner_session) = crate::state::tests::two_pane_fixture();
        let (mut other, other_session) = crate::state::tests::two_pane_fixture();
        let surface = owner
            .focused_surface_id(&owner_session.core_state)
            .expect("surface");
        assert_eq!(
            other.focused_surface_id(&other_session.core_state),
            Some(surface)
        );
        let mut manager = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        manager.insert_popup_instance_for_test(
            1,
            instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter),
        );
        owner
            .popups
            .mount_plugin_for_test(1, PopupScope::Surface(surface));
        let layout = layout_with_surface(surface, SCREEN);
        for (view, engine, owned) in [
            (&mut owner, owner_session.read(), true),
            (&mut other, other_session.read(), false),
        ] {
            pass_in(
                &tasty_egui_theme::new_context(),
                view,
                &engine,
                &manager,
                Vec::new(),
                Modifiers::NONE,
                &layout,
            );
            assert_eq!(!view.popup_paint.plugin.boxes.is_empty(), owned);
            assert_eq!(
                view.popups
                    .input_node(
                        crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(1),
                        &view.popup_paint
                    )
                    .is_some_and(|p| p.placed),
                owned
            );
            view.popups
                .set_focus(Some(popup::key_input::focus::PopupNode::Plugin(1)));
            assert_eq!(view.popup_focus().is_some(), owned);
        }
    }

    #[test]
    fn a_surface_scoped_popup_is_clamped_inside_its_surface_inset() {
        let inset = crate::theme::theme().spacing_sm.value();
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::Cursor);
        let rect = placed_rect(
            &inst,
            &PopupScope::Surface(7),
            &layout_with_surface_7(true),
            Some(Pos2::new(10.0, 10.0)),
        )
        .expect("surface 가 보이면 그려져야 한다");
        assert_eq!(rect.min, SURFACE_7.shrink(inset).min);
        assert!(SURFACE_7.contains_rect(rect));
    }

    pub(super) fn layout_with_surface(id: u32, rect: Rect) -> LayoutContext {
        LayoutContext {
            surface_rects: vec![(id, rect)],
            ..layout_with_surface_7(false)
        }
    }

    /// Given surface 폭이 선언 크기(400×200)보다 좁을 때, Then 범위 안 보기 버튼 프레임으로 접히고 scrim 은
    /// 그 surface 를 덮는다.
    #[test]
    fn a_surface_narrower_than_the_declared_size_collapses_the_popup_in_it() {
        let narrow = Rect::from_min_size(Pos2::new(1400.0, 0.0), Vec2::new(200.0, 1000.0));
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let layout = layout_with_surface(7, narrow);
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
            &layout,
            None,
            &[],
        );
        assert_eq!(placed.len(), 1);
        let SnapDisplay::Collapsed(frame) = placed[0].0.display else {
            panic!("collapsed expected: {:?}", placed[0].0.display);
        };
        assert_eq!(frame.form, tasty_ui_widgets::CollapsedForm::Label);
        assert_eq!(placed[0].1, frame.rect);
        assert!(narrow.contains_rect(frame.rect));
        assert_eq!(frame.rect.center(), narrow.center());
        assert_eq!(placed[0].0.scope, PopupScope::Surface(7));
        let (rects, _) = scrim_plan(&placed, Some(&layout), SCREEN);
        assert_eq!(rects, vec![narrow], "scrim 은 논리 범위를 덮는다");
    }

    /// Given 줄이는(shrink) 선언, Then 좁은 surface에서도 접지 않는다(host와 같은 판정 함수).
    #[test]
    fn a_plugin_popup_declared_to_shrink_does_not_collapse() {
        let narrow = Rect::from_min_size(Pos2::new(1400.0, 0.0), Vec2::new(200.0, 1000.0));
        let mut inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        inst.contribute.layout.fit = tasty_plugin_protocol::popup_decl::PopupFit::Shrink;
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
            &layout_with_surface(7, narrow),
            None,
            &[],
        );
        assert_eq!(placed[0].0.display, SnapDisplay::Fits);
    }

    /// Given 포인터 기준(Cursor) 팝업이 접힐 때, Then 보기 버튼 프레임은 포인터 자리에 둔다(정본 collapsed
    /// popup place).
    #[test]
    fn a_collapsed_cursor_popup_puts_its_frame_at_the_pointer() {
        let narrow = Rect::from_min_size(Pos2::new(1400.0, 0.0), Vec2::new(200.0, 1000.0));
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::Cursor);
        let pointer = Pos2::new(1500.0, 200.0);
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
            &layout_with_surface(7, narrow),
            Some(pointer),
            &[],
        );
        let SnapDisplay::Collapsed(frame) = placed[0].0.display else {
            panic!("collapsed expected: {:?}", placed[0].0.display);
        };
        assert_eq!(frame.rect.center(), pointer);
    }

    /// Given surface 높이만 모자랄 때, Then 접힌다(한 축이면 충분하다).
    #[test]
    fn a_surface_lower_than_the_declared_size_collapses_the_popup() {
        let low = Rect::from_min_size(Pos2::new(0.0, 900.0), Vec2::new(1600.0, 100.0));
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
            &layout_with_surface(7, low),
            None,
            &[],
        );
        assert!(matches!(placed[0].0.display, SnapDisplay::Collapsed(_)));
    }

    /// Given 테두리 inset 을 뺀 안쪽이 선언 크기보다 작을 때, Then 범위 밖으로 넘치지 않고 접힌다.
    #[test]
    fn a_surface_that_fits_only_with_no_inset_still_collapses() {
        let inset = crate::theme::theme().spacing_sm.value();
        let exact = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0 + inset, 600.0));
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
            &layout_with_surface(7, exact),
            None,
            &[],
        );
        assert!(matches!(placed[0].0.display, SnapDisplay::Collapsed(_)));
    }

    /// Given 펼친 팝업, Then 배치 범위가 창이고 host 제목줄만큼 커진 상자를 창 가운데에 두며 scrim 은 창을
    /// 덮는다. 논리 범위는 surface 그대로다. 범위가 넓어져도 펼친 채다.
    #[test]
    fn an_expanded_popup_opens_over_the_window_with_a_host_bar() {
        let narrow = Rect::from_min_size(Pos2::new(1400.0, 0.0), Vec2::new(200.0, 1000.0));
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let bar = popup::title_bar_height().value();
        for layout in [layout_with_surface(7, narrow), layout_with_surface_7(true)] {
            let placed = place(
                mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
                &layout,
                None,
                &[1],
            );
            assert_eq!(placed[0].0.display, SnapDisplay::Expanded);
            assert_eq!(placed[0].0.scope, PopupScope::Window);
            assert_eq!(placed[0].0.logical_scope, PopupScope::Surface(7));
            assert_eq!(placed[0].1.size(), Vec2::new(400.0, 200.0 + bar));
            assert_eq!(placed[0].1.center(), SCREEN.center());
            let (rects, _) = scrim_plan(&placed, Some(&layout), SCREEN);
            assert_eq!(rects, vec![SCREEN]);
        }
    }

    /// Given 창보다 큰 펼친 팝업, Then 프레임을 창에 맞춰 왼쪽·위에 두고(제목줄과 접기 버튼이 창 안) 내용은 필요
    /// 크기를 유지한다(사용자 결정 2026-11-19).
    #[test]
    fn an_expanded_popup_larger_than_the_window_fits_its_frame_to_the_window() {
        let mut inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        inst.contribute.size_hint = Some(tasty_plugin_manifest::PopupSizeHint {
            width: 2000,
            height: 1200,
        });
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
            &layout_with_surface_7(true),
            None,
            &[1],
        );
        let frame = placed[0].1;
        assert_eq!(frame, SCREEN);
        assert!(SCREEN.contains_rect(display::title_end_btn_rect(display::host_bar_rect(frame))));
        assert_eq!(
            placed[0].0.size,
            Vec2::new(2000.0, 1200.0),
            "필요 크기는 그대로다"
        );
    }

    /// Given 펼친 팝업의 논리 범위가 숨으면, Then 펼친 팝업도 그리지 않는다.
    #[test]
    fn an_expanded_popup_hides_with_its_logical_scope() {
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        let placed = place(
            mesh_snapshots(std::iter::once((1, &inst, &PopupScope::Surface(7), 1))),
            &layout_with_surface_7(false),
            None,
            &[1],
        );
        assert!(placed.is_empty());
    }

    #[test]
    fn window_scope_keeps_the_screen() {
        let hidden = layout_with_surface_7(false);
        let inst = instance(PopupScopeDecl::Window, PopupAnchor::ScreenCenter);
        let rect = placed_rect(&inst, &PopupScope::Window, &hidden, None)
            .expect("창 범위는 항상 그려진다");
        assert_eq!(rect.center(), SCREEN.center());
    }

    fn collected_scroll(unit: egui::MouseWheelUnit, delta: Vec2) -> Option<(f32, f32)> {
        collected_scroll_with_notch(unit, delta, tasty_settings::DEFAULT_WHEEL_LINE_SCROLL)
    }

    fn collected_scroll_with_notch(
        unit: egui::MouseWheelUnit,
        delta: Vec2,
        notch: f32,
    ) -> Option<(f32, f32)> {
        let ctx = tasty_egui_theme::new_context();
        // 호스트의 노치 거리를 지정하지 않으면 egui 기본값 40이 남는다.
        ctx.options_mut(|o| o.input_options.line_scroll_speed = notch);
        let content_rect = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(300.0, 200.0));
        let pointer = Pos2::new(150.0, 150.0);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(1280.0, PAGE_HEIGHT),
            )),
            events: vec![Event::MouseWheel {
                unit,
                delta,
                modifiers: egui::Modifiers::default(),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            }],
            ..Default::default()
        };
        let mut wire = None;
        // 실제 입력 처리를 실행하되 렌더 결과는 사용하지 않는다.
        ctx.run_pass(input, |ctx| {
            wire = Some(collect_mesh_popup_input(
                ctx,
                content_rect,
                Some(pointer),
                &|_| false,
                true,
                MeshRoutes {
                    pointer: &mut Default::default(),
                    keys: KeyRoutes {
                        routes: &[],
                        instance: 1,
                    },
                },
                &[],
            ));
        })
        .textures_delta
        .clear();
        wire?.events.iter().find_map(|e| match e {
            RawInputEventWire::Scroll { x, y } => Some((*x, *y)),
            _ => None,
        })
    }

    #[test]
    fn overlapping_popup_drag_stays_with_the_press_and_wheel_follows_the_pointer() {
        use egui::PointerButton::Primary;
        let ctx = tasty_egui_theme::new_context();
        let mut receivers = [
            crate::plugin_bridge::MeshPointerRoute::default(),
            Default::default(),
        ];
        let back = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
        let front = back.translate(Vec2::new(100.0, 0.0));
        let origin = Pos2::new(50.0, 20.0);
        let overlap = Pos2::new(150.0, 20.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: Primary,
            pressed,
            modifiers: Default::default(),
        };
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::Y,
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        };
        let mut pass = |events| {
            let mut seen = [Vec::new(), Vec::new()];
            ctx.run_pass(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    for (idx, (route, rect)) in receivers.iter_mut().zip([back, front]).enumerate()
                    {
                        let raw = collect_mesh_popup_input(
                            ctx,
                            rect,
                            None,
                            &|pos| idx == 0 && front.contains(pos),
                            false,
                            MeshRoutes {
                                pointer: route,
                                keys: KeyRoutes {
                                    routes: &[],
                                    instance: idx as u64,
                                },
                            },
                            &[],
                        );
                        seen[idx] = raw
                            .events
                            .iter()
                            .filter_map(|e| match e {
                                RawInputEventWire::PointerMoved { .. } => Some("move"),
                                RawInputEventWire::PointerButton { pressed: true, .. } => {
                                    Some("down")
                                }
                                RawInputEventWire::PointerButton { pressed: false, .. } => {
                                    Some("up")
                                }
                                RawInputEventWire::Scroll { .. } => Some("wheel"),
                                _ => None,
                            })
                            .collect();
                    }
                },
            )
            .textures_delta
            .clear();
            seen
        };
        assert_eq!(pass(vec![button(origin, true)]), [vec!["down"], vec![]]);
        assert_eq!(
            pass(vec![
                Event::PointerMoved(overlap),
                wheel,
                button(overlap, false)
            ]),
            [vec!["move", "up"], vec!["wheel"]]
        );
        assert_eq!(
            pass(vec![button(overlap, true), button(overlap, false)]),
            [vec![], vec!["down", "up"]]
        );
    }

    // Page 단위를 환산할 화면 높이.
    const PAGE_HEIGHT: f32 = 800.0;

    /// 두 plugin 팝업(42, 43)을 가진 창의 키 결속과 이번 패스 키 주인.
    struct KeyScene {
        bindings: crate::plugin_bridge::PluginKeyBindings,
        focus: Option<u64>,
    }

    impl KeyScene {
        fn focused(focus: u64) -> Self {
            Self {
                bindings: Default::default(),
                focus: Some(focus),
            }
        }
    }

    /// 이 패스 키 사건.
    fn plain_keys(ctx: &Context) -> Vec<crate::plugin_bridge::PassKey> {
        ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Key { key, pressed, .. } => Some(crate::plugin_bridge::PassKey {
                        key: *key,
                        pressed: *pressed,
                    }),
                    _ => None,
                })
                .collect()
        })
    }

    /// egui 패스 하나에 `events` 를 싣고 창의 결속(`PluginKeyBindings::route`)으로 팝업 42·43 마다 wire 키 사건(키 이름,
    /// 눌림, 반복)을 모은다.
    fn key_pass(
        ctx: &Context,
        events: Vec<Event>,
        scene: &mut KeyScene,
    ) -> Vec<Vec<(String, bool, bool)>> {
        let content_rect = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(300.0, 200.0));
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
            events,
            ..Default::default()
        };
        let mut wires = Vec::new();
        ctx.run_pass(input, |ctx| {
            let routes = scene.bindings.route(plain_keys(ctx), scene.focus);
            wires = [42, 43]
                .into_iter()
                .map(|instance| {
                    collect_mesh_popup_input(
                        ctx,
                        content_rect,
                        None,
                        &|_| false,
                        scene.focus == Some(instance),
                        MeshRoutes {
                            pointer: &mut Default::default(),
                            keys: KeyRoutes {
                                routes: &routes,
                                instance,
                            },
                        },
                        &[],
                    )
                    .events
                    .into_iter()
                    .filter_map(|e| match e {
                        RawInputEventWire::Key {
                            key,
                            pressed,
                            repeat,
                            ..
                        } => Some((key, pressed, repeat)),
                        _ => None,
                    })
                    .collect()
                })
                .collect();
        })
        .textures_delta
        .clear();
        wires
    }

    fn key_event(key: egui::Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn wire_key(key: &str, pressed: bool, repeat: bool) -> (String, bool, bool) {
        (key.to_string(), pressed, repeat)
    }

    /// Given plugin 팝업 42 가 A 누름을 받았고 키 주인이 43 으로 옮겼다, When 한 패스 [B 누름, A 뗌] 이 오면, Then A 뗌은
    /// egui 입력 순서대로 누름을 받은 42 에만 가고 43 은 B 누름만 받는다.
    #[test]
    fn a_key_release_goes_to_the_popup_that_took_its_press_in_order() {
        let ctx = tasty_egui_theme::new_context();
        let mut scene = KeyScene::focused(42);
        let first = key_pass(&ctx, vec![key_event(egui::Key::A, true)], &mut scene);
        assert_eq!(first, vec![vec![wire_key("A", true, false)], vec![]]);
        scene.focus = Some(43);
        let second = key_pass(
            &ctx,
            vec![
                key_event(egui::Key::B, true),
                key_event(egui::Key::A, false),
            ],
            &mut scene,
        );
        assert_eq!(
            second,
            vec![
                vec![wire_key("A", false, false)],
                vec![wire_key("B", true, false)]
            ]
        );
    }

    /// Given plugin 팝업 42 가 받은 A 누름이 창 상태에 남아 있고 키 주인이 43 으로 옮겼다, When A 를 떼고 다시 누르면, Then
    /// 뗌은 egui 입력에 실려(`MainViewState::pair_key_release`) 42 에 한 번 가고 egui 가 A 를 놓으므로, 43 이 받는 새 누름은
    /// 반복이 아니다. 42 가 다시 키 주인이 되어 A 를 누르면 그 누름도 반복이 아니고 뗌은 42 에 한 번 간다.
    #[test]
    fn a_new_press_after_a_release_on_another_popup_is_not_a_repeat() {
        let (mut state, _session) = crate::state::tests::test_state();
        let ctx = tasty_egui_theme::new_context();
        let mut scene = KeyScene::focused(42);
        let feed = |state: &mut crate::state::MainViewState, key, pressed, fed| {
            state
                .pair_key_release(Some((key, pressed)), fed)
                .map(|_| key_event(key, pressed))
        };
        let press = feed(&mut state, egui::Key::A, true, Some(true));
        drop(key_pass(&ctx, press.into_iter().collect(), &mut scene));
        scene.focus = Some(43);
        // 키 주인이 바뀐 뒤의 뗌은 지금 게이트가 egui 로 보내지 않는 자리다.
        let release = feed(&mut state, egui::Key::A, false, None);
        let moved = key_pass(&ctx, release.into_iter().collect(), &mut scene);
        assert_eq!(moved, vec![vec![wire_key("A", false, false)], vec![]]);
        let again = feed(&mut state, egui::Key::A, true, Some(true));
        let pressed = key_pass(&ctx, again.into_iter().collect(), &mut scene);
        assert_eq!(pressed, vec![vec![], vec![wire_key("A", true, false)]]);
        let up = feed(&mut state, egui::Key::A, false, Some(true));
        drop(key_pass(&ctx, up.into_iter().collect(), &mut scene));
        scene.focus = Some(42);
        let mut seen = Vec::new();
        for pressed in [true, false] {
            let event = feed(&mut state, egui::Key::A, pressed, Some(true));
            seen.extend(key_pass(&ctx, event.into_iter().collect(), &mut scene));
        }
        assert_eq!(
            seen,
            vec![
                vec![wire_key("A", true, false)],
                vec![],
                vec![wire_key("A", false, false)],
                vec![]
            ],
            "the press again is not a repeat and its release reaches 42 once"
        );
    }

    /// Given plugin 팝업 42 가 받은 A 누름이 남아 있다, When 창이 OS 포커스를 잃으면, Then 합성 뗌은 egui 입력 순서대로
    /// 실려 42 에 한 번만 가고 키 주인이 아닌 다른 팝업에는 가지 않는다.
    #[test]
    fn a_focus_loss_release_reaches_the_popup_that_took_the_press_once() {
        let (mut state, _session) = crate::state::tests::test_state();
        let ctx = tasty_egui_theme::new_context();
        let mut scene = KeyScene::focused(42);
        assert_eq!(
            state.pair_key_release(Some((egui::Key::A, true)), Some(true)),
            Some(true)
        );
        drop(key_pass(
            &ctx,
            vec![key_event(egui::Key::A, true)],
            &mut scene,
        ));
        scene.focus = Some(43);
        let releases = state.release_on_window_focus(false);
        let wires = key_pass(&ctx, releases, &mut scene);
        assert_eq!(wires, vec![vec![wire_key("A", false, false)], vec![]]);
    }

    #[test]
    fn a_wheel_notch_reaches_the_wire_as_the_shared_line_scroll_distance() {
        let (dx, dy) = collected_scroll(egui::MouseWheelUnit::Line, Vec2::new(0.0, -1.0))
            .expect("휠 이벤트가 와이어 Scroll 로 수집돼야 한다");
        assert_eq!(dx, 0.0);
        assert_eq!(dy, -tasty_settings::DEFAULT_WHEEL_LINE_SCROLL);
        assert_ne!(dy, -1.0);
    }

    #[test]
    fn the_wire_distance_follows_the_host_option() {
        let (_, slow) =
            collected_scroll_with_notch(egui::MouseWheelUnit::Line, Vec2::new(0.0, -1.0), 20.0)
                .expect("휠 이벤트가 와이어 Scroll 로 수집돼야 한다");
        let (_, fast) =
            collected_scroll_with_notch(egui::MouseWheelUnit::Line, Vec2::new(0.0, -1.0), 120.0)
                .expect("휠 이벤트가 와이어 Scroll 로 수집돼야 한다");
        assert_eq!(slow, -20.0);
        assert_eq!(fast, -120.0);
    }

    #[test]
    fn a_trackpad_delta_reaches_the_wire_unchanged() {
        let (dx, dy) = collected_scroll(egui::MouseWheelUnit::Point, Vec2::new(2.0, -17.5))
            .expect("휠 이벤트가 와이어 Scroll 로 수집돼야 한다");
        assert_eq!((dx, dy), (2.0, -17.5));
    }

    #[test]
    fn a_page_delta_reaches_the_wire_scaled_by_the_screen_height() {
        let (_, dy) = collected_scroll(egui::MouseWheelUnit::Page, Vec2::new(0.0, -1.0))
            .expect("휠 이벤트가 와이어 Scroll 로 수집돼야 한다");
        assert_eq!(dy, -PAGE_HEIGHT);
    }

    fn collected_events(events: Vec<Event>, has_key_focus: bool) -> Vec<RawInputEventWire> {
        collected_events_skipping(events, has_key_focus, &[])
    }

    /// [`collected_events`]와 같고 넘긴 Esc 누름 `skip`(순번과 값)을 건너뛴다.
    fn collected_events_skipping(
        events: Vec<Event>,
        has_key_focus: bool,
        skip: &[(usize, Event)],
    ) -> Vec<RawInputEventWire> {
        let ctx = tasty_egui_theme::new_context();
        let content_rect = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(300.0, 200.0));
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(1280.0, PAGE_HEIGHT),
            )),
            events,
            ..Default::default()
        };
        let mut wire = None;
        ctx.run_pass(input, |ctx| {
            wire = Some(collect_mesh_popup_input(
                ctx,
                content_rect,
                None,
                &|_| false,
                has_key_focus,
                MeshRoutes {
                    pointer: &mut Default::default(),
                    keys: KeyRoutes {
                        routes: &crate::plugin_bridge::PluginKeyBindings::default()
                            .route(plain_keys(ctx), has_key_focus.then_some(1)),
                        instance: 1,
                    },
                },
                skip,
            ));
        })
        .textures_delta
        .clear();
        wire.expect("수집 함수가 와이어를 만들어야 한다").events
    }

    fn collected_ime(events: Vec<Event>, has_key_focus: bool) -> Vec<ImeWire> {
        collected_events(events, has_key_focus)
            .into_iter()
            .filter_map(|e| match e {
                RawInputEventWire::Ime { event } => Some(event),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_ime_stage_egui_winit_makes_reaches_the_wire() {
        let preedit = |text: &str| {
            Event::Ime(ImeEvent::Preedit {
                text: text.into(),
                active_range_chars: None,
            })
        };
        let got = collected_ime(
            vec![
                preedit("ㅎ"),
                Event::Ime(ImeEvent::Commit("한".into())),
                preedit("ㄱ"),
                preedit(""),
            ],
            true,
        );
        assert_eq!(
            got,
            vec![
                ImeWire::Preedit { text: "ㅎ".into() },
                ImeWire::Commit { text: "한".into() },
                ImeWire::Preedit { text: "ㄱ".into() },
                ImeWire::Preedit {
                    text: String::new()
                },
            ]
        );
    }

    #[test]
    fn ime_is_dropped_without_key_focus() {
        let got = collected_ime(
            vec![
                Event::Ime(ImeEvent::Preedit {
                    text: "ㅎ".into(),
                    active_range_chars: None,
                }),
                Event::Ime(ImeEvent::Commit("한".into())),
            ],
            false,
        );
        assert!(
            got.is_empty(),
            "포커스 없는 팝업에 IME 입력이 전달됐다: {got:?}"
        );
    }

    /// 보류한 편집 키의 요청은 그 팝업 입력에만 넣은 순서대로 가고, 다른 팝업의 요청은 남는다.
    #[test]
    fn edit_requests_reach_only_their_popup_in_order() {
        use tasty_plugin_protocol::EditRequestWire;
        let req = |edit_id, edit| RawInputEventWire::EditRequest { edit_id, edit };
        let mut queued = vec![
            (1, req(1, EditRequestWire::Copy)),
            (2, req(2, EditRequestWire::Cut)),
            (1, req(3, EditRequestWire::Cut)),
        ];
        assert_eq!(
            take_edit_requests(&mut queued, 1),
            vec![req(1, EditRequestWire::Copy), req(3, EditRequestWire::Cut)]
        );
        assert_eq!(queued, vec![(2, req(2, EditRequestWire::Cut))]);
    }

    /// 붙여넣기·복사·잘라내기는 키를 받는 팝업에만 그 순서대로 가고, 빈 붙여넣기는 버린다.
    #[test]
    fn edit_events_reach_only_the_key_focused_popup() {
        let edits = || {
            vec![
                Event::Paste("a".into()),
                Event::Paste(String::new()),
                Event::Copy,
                Event::Cut,
            ]
        };
        assert_eq!(
            collected_events(edits(), true),
            vec![
                RawInputEventWire::PasteText { text: "a".into() },
                RawInputEventWire::Copy,
                RawInputEventWire::Cut,
            ]
        );
        assert!(collected_events(edits(), false).is_empty());
    }

    /// 펼친 키 주인 팝업의 Esc 는 선언이 닫기여도 다시 접기이고, 넘긴 그 Esc 누름은 mesh 내용에 가지 않는다(Ignore 도
    /// 같다). markdown 파일 열기처럼 내용이 Esc 를 취소로 받는 팝업이 닫히지 않는다. 같은 패스의 Esc 뗌과 글자는 간다.
    #[test]
    fn escape_on_an_expanded_popup_refolds_and_never_reaches_its_content() {
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        assert_eq!(
            escape_action(true, true, PopupEscape::Close),
            EscapeAction::Refold
        );
        assert_eq!(
            escape_action(true, true, PopupEscape::Ignore),
            EscapeAction::Refold
        );
        assert_eq!(
            escape_action(true, false, PopupEscape::Close),
            EscapeAction::Close
        );
        assert_eq!(
            escape_action(true, false, PopupEscape::Unfocus),
            EscapeAction::Unfocus
        );
        assert_eq!(
            escape_action(true, false, PopupEscape::Ignore),
            EscapeAction::Ignore
        );
        assert_eq!(
            escape_action(false, true, PopupEscape::Close),
            EscapeAction::None
        );
        assert!(EscapeAction::Refold.keeps_escape_from_content());
        assert!(EscapeAction::Ignore.keeps_escape_from_content());
        assert!(!EscapeAction::Unfocus.keeps_escape_from_content());
        assert!(!EscapeAction::Close.keeps_escape_from_content());

        let esc = |pressed| Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let got = collected_events_skipping(
            vec![esc(true), Event::Text("a".into()), esc(false)],
            true,
            &[(0, esc(true))],
        );
        assert!(
            !got.iter()
                .any(|e| matches!(e, RawInputEventWire::Key { pressed: true, .. })),
            "넘긴 누름은 가지 않는다: {got:?}"
        );
        assert!(
            got.iter()
                .any(|e| matches!(e, RawInputEventWire::Key { pressed: false, .. })),
            "뗌은 간다: {got:?}"
        );
        assert!(
            got.iter()
                .any(|e| matches!(e, RawInputEventWire::Text { text } if text == "a"))
        );
    }

    /// 창 범위 Close 선언 plugin 팝업 하나를 열고 창의 포커스 노드로 둔다. 첫 프레임을 그려 창 판정이 쓸 직전 렌더를
    /// 남긴다.
    fn focused_plugin_popup() -> (
        crate::state::RequestContext,
        crate::runtime::engine::engine_session::EngineSession,
        crate::plugin::PluginManager,
        Context,
    ) {
        let (mut state, mut session) = crate::state::tests::test_state();
        state.popups.mount_plugin_for_test(1, PopupScope::Window);
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let mut inst = instance(PopupScopeDecl::Window, PopupAnchor::ScreenCenter);
        inst.contribute.layout.escape = tasty_plugin_protocol::popup_decl::PopupEscape::Close;
        mgr.insert_popup_instance_for_test(1, inst);
        let ctx = tasty_egui_theme::new_context();
        {
            let engine = session.borrow_mut();
            escape_pass(
                &ctx,
                &mut state,
                &engine.read(),
                &mgr,
                Vec::new(),
                Modifiers::NONE,
            );
        }
        state.popups.set_focus(Some(
            crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(1),
        ));
        (state, session, mgr, ctx)
    }

    /// 창 입력 몫 하나를 패스 수식키 `modifiers` 로 그린다.
    fn escape_pass(
        ctx: &Context,
        state: &mut crate::state::RequestContext,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        mgr: &crate::plugin::PluginManager,
        events: Vec<Event>,
        modifiers: Modifiers,
    ) {
        pass_in(
            ctx,
            state,
            engine,
            mgr,
            events,
            modifiers,
            &layout_with_surface_7(true),
        );
    }

    /// [`escape_pass`]와 같고 레이아웃이 `layout` 이다.
    fn pass_in(
        ctx: &Context,
        state: &mut crate::state::RequestContext,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        mgr: &crate::plugin::PluginManager,
        events: Vec<Event>,
        modifiers: Modifiers,
        layout: &LayoutContext,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(1280.0, PAGE_HEIGHT),
            )),
            events: {
                let mut with_modifiers = vec![egui::Event::ModifiersChanged(modifiers)];
                with_modifiers.extend(events);
                with_modifiers
            },
            ..Default::default()
        };
        ctx.run_pass(input, |ctx| {
            crate::plugin_bridge::popup_scope::sync_plugin_popup_scopes(
                state,
                mgr.popup_instances(),
            );
            // host 층이 이번 프레임 키 주인을 정하고 남은 넘긴 Esc 를 plugin 렌더에 둔다.
            crate::adapters::ui::popup::frame::draw_popup_layer(ctx, state, engine, layout);
            draw_plugin_popups(
                ctx,
                state,
                engine,
                Some(crate::app::plugins::plugin_display::PluginDisplay::new(mgr)),
                Some(layout),
            );
        })
        .textures_delta
        .clear();
        state.press_snapshot = None;
    }

    fn plugin_closed(state: &crate::state::RequestContext) -> bool {
        state.plugin_popup_closes.iter().any(|(id, _)| *id == 1)
    }

    /// 창이 받은 Esc 하나(`escape_with`)와 그 몫 패스. 창이 처리했는지와 패스에 든 사건을 돌려준다.
    fn window_escape_pass(
        ctx: &Context,
        state: &mut crate::state::RequestContext,
        session: &mut crate::runtime::engine::engine_session::EngineSession,
        mgr: &crate::plugin::PluginManager,
        event_mods: Modifiers,
        pass_mods: Modifiers,
    ) -> (bool, Vec<Event>) {
        let engine = session.borrow_mut();
        let mut input =
            crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default(
            );
        let handled = input.escape_with(ctx, state, &engine.read(), true, event_mods);
        assert!(input.escape_fed(), "Esc 는 egui 큐에 실린다");
        let events = input.take_pass(state, ctx);
        escape_pass(ctx, state, &engine.read(), mgr, events.clone(), pass_mods);
        (handled, events)
    }

    /// Given Close 선언 plugin 팝업이 키 주인일 때, When Shift+Esc 가 오면, Then 창은 처리하지 않아 넘긴 Esc 가 없고
    /// 팝업은 열려 있다. 그 키는 egui 입력에 남아 mesh 입력으로 간다.
    #[test]
    fn shift_escape_does_not_close_a_plugin_popup() {
        let (mut state, mut session, mgr, ctx) = focused_plugin_popup();
        let (handled, events) = window_escape_pass(
            &ctx,
            &mut state,
            &mut session,
            &mgr,
            Modifiers::SHIFT,
            Modifiers::SHIFT,
        );
        assert!(!handled, "창은 Shift+Esc 를 처리하지 않는다");
        assert!(!plugin_closed(&state), "팝업은 열려 있다");
        assert!(
            events.iter().any(|e| matches!(
                e,
                Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. } if modifiers.shift
            )),
            "Shift+Esc 는 egui 입력에 남는다: {events:?}"
        );
        assert!(
            collected_events(events, true)
                .iter()
                .any(|e| matches!(e, RawInputEventWire::Key { .. })),
            "그 키는 wire 로 간다"
        );
    }

    /// Given Close 선언 plugin 팝업이 키 주인일 때, When 수식키 없는 Esc 뒤 같은 패스에 Shift 가 눌려 패스 수식키가
    /// Shift 면, Then 넘긴 Esc 로 닫는다. 판정은 패스 끝 수식키가 아니라 사건 시점 수식키다.
    #[test]
    fn a_bare_escape_closes_even_if_shift_is_down_at_the_pass_end() {
        let (mut state, mut session, mgr, ctx) = focused_plugin_popup();
        let (handled, _) = window_escape_pass(
            &ctx,
            &mut state,
            &mut session,
            &mgr,
            Modifiers::NONE,
            Modifiers::SHIFT,
        );
        assert!(handled, "창은 수식키 없는 Esc 를 처리한다");
        assert!(plugin_closed(&state), "넘긴 Esc 로 닫는다");
    }

    /// Given Close 선언 plugin 팝업이 키 주인일 때, When Shift+Esc 뒤 같은 패스에 Shift 를 떼 패스 수식키가 없으면,
    /// Then 닫지 않는다.
    #[test]
    fn a_shift_escape_does_not_close_after_shift_is_released() {
        let (mut state, mut session, mgr, ctx) = focused_plugin_popup();
        let (handled, _) = window_escape_pass(
            &ctx,
            &mut state,
            &mut session,
            &mgr,
            Modifiers::SHIFT,
            Modifiers::NONE,
        );
        assert!(!handled, "창은 Shift+Esc 를 처리하지 않는다");
        assert!(!plugin_closed(&state), "팝업은 열려 있다");
    }

    /// 선언 Esc 가 `escape` 인 plugin 팝업 하나(id 1)의 장면과 그 레이아웃.
    struct PluginScene {
        state: crate::state::RequestContext,
        session: crate::runtime::engine::engine_session::EngineSession,
        mgr: crate::plugin::PluginManager,
        ctx: Context,
        layout: LayoutContext,
    }

    /// `narrow` 면 포커스 surface 범위(200×120)에서 좁아 접히고, 아니면 창 범위다. 첫 프레임을 그린 뒤 창의 포커스
    /// 노드로 두고, 그때까지의 요청은 비운다.
    fn plugin_scene(
        escape: tasty_plugin_protocol::popup_decl::PopupEscape,
        narrow: bool,
    ) -> PluginScene {
        let (mut state, mut session) = crate::state::tests::test_state();
        let sid = state
            .focused_surface_id(&session.borrow_mut().read())
            .expect("surface");
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let (mut inst, layout) = if narrow {
            state
                .popups
                .mount_plugin_for_test(1, PopupScope::Surface(sid));
            let rect = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(200.0, 120.0));
            (
                instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter),
                layout_with_surface(sid, rect),
            )
        } else {
            state.popups.mount_plugin_for_test(1, PopupScope::Window);
            (
                instance(PopupScopeDecl::Window, PopupAnchor::ScreenCenter),
                layout_with_surface_7(true),
            )
        };
        inst.contribute.layout.escape = escape;
        mgr.insert_popup_instance_for_test(1, inst);
        let mut scene = PluginScene {
            state,
            session,
            mgr,
            ctx: tasty_egui_theme::new_context(),
            layout,
        };
        scene.pass(Vec::new());
        scene.state.popups.set_focus(Some(
            crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(1),
        ));
        drop(scene.state.take_pending_intents());
        scene
    }

    impl PluginScene {
        /// 창을 거치지 않은 사건으로 한 패스를 그린다.
        fn pass(&mut self, events: Vec<Event>) {
            let engine = self.session.borrow_mut();
            pass_in(
                &self.ctx,
                &mut self.state,
                &engine.read(),
                &self.mgr,
                events,
                Modifiers::NONE,
                &self.layout,
            );
        }

        /// `before` 뒤 창이 받은 수식키 없는 Esc 누름(`held` 는 직전 Escape 눌림), 그 뒤 `after` 를 한 패스로 그린다.
        /// 창이 그 Esc 를 처리했는지 돌려준다.
        fn escape_pass(&mut self, before: Vec<Event>, held: bool, after: Vec<Event>) -> bool {
            let mut events = before;
            events.push(esc_press(held));
            let handled = {
                let engine = self.session.borrow_mut();
                crate::adapters::ui::popup::key_input::window_input_test_support::window_escape_step(
                    &mut self.state,
                    &engine.read(),
                    &mut events,
                    held,
                )
            };
            events.extend(after);
            self.pass(events);
            handled
        }

        /// 이번 패스까지 쌓인 plugin 팝업 1 의 wire 요청들(요청마다 키 포커스와 사건).
        fn sent(&mut self) -> Vec<(bool, Vec<RawInputEventWire>)> {
            use crate::app::frame::frame_effect::{DrawEffect, FrameEffect};
            use crate::app::plugins::plugin_display::PluginDisplayRequest;
            self.state
                .take_pending_intents()
                .into_iter()
                .filter_map(|d| match d.body {
                    crate::intent::Intent::Frame(FrameEffect::Draw(DrawEffect::PluginDisplay(
                        PluginDisplayRequest::Popup { params, .. },
                    ))) if params.instance_id == 1 => {
                        Some((params.raw_input.focused, params.raw_input.events))
                    }
                    _ => None,
                })
                .collect()
        }

        /// 팝업 1 의 배치 사각형 가운데(내용 영역 안).
        fn center(&self) -> Pos2 {
            self.state
                .popup_paint
                .plugin
                .boxes
                .first()
                .expect("팝업이 배치됐다")
                .rect
                .center()
        }

        fn focused(&self) -> bool {
            self.state.popups.focus()
                == Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(1))
        }

        fn closed(&self) -> bool {
            plugin_closed(&self.state)
        }
    }

    fn esc_press(repeat: bool) -> Event {
        Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat,
            modifiers: Modifiers::NONE,
        }
    }

    fn esc_release() -> Event {
        Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn shift_esc_press() -> Event {
        Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        }
    }

    /// wire 사건이 Esc 키면 (눌림, 반복, Shift).
    fn wire_escape(e: &RawInputEventWire) -> Option<(bool, bool, bool)> {
        match e {
            RawInputEventWire::Key {
                key,
                pressed,
                repeat,
                modifiers,
            } if key == "Escape" => Some((*pressed, *repeat, modifiers.shift)),
            _ => None,
        }
    }

    fn is_wire_pointer_move(e: &RawInputEventWire) -> bool {
        matches!(e, RawInputEventWire::PointerMoved { .. })
    }

    /// 이번 패스 요청 하나를 꺼낸다. 요청이 있고 대상이 키 주인(포커스 있음)인지 먼저 단정한다.
    fn the_request(scene: &mut PluginScene) -> Vec<RawInputEventWire> {
        let mut sent = scene.sent();
        assert_eq!(
            sent.len(),
            1,
            "이번 패스에 팝업 1 의 wire 요청이 하나 있다: {sent:?}"
        );
        let (focused, events) = sent.remove(0);
        assert!(focused, "렌더의 키 대상이 팝업 1 이다");
        events
    }

    /// T-4b-1: Given Ignore 선언 plugin 키 주인(접히지 않음), When 한 패스 [포인터 이동, Esc] 가 오면, Then 그 Esc 는
    /// 부모 경로로 가 창이 처리하지 않고, 그 요청에 포인터 이동은 있고 Esc 는 없으며 포커스가 남는다.
    #[test]
    fn an_ignore_plugin_popup_gets_no_escape_on_the_wire() {
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        let mut scene = plugin_scene(PopupEscape::Ignore, false);
        let at = scene.center();
        assert!(!scene.escape_pass(vec![Event::PointerMoved(at)], false, Vec::new()));
        let events = the_request(&mut scene);
        assert!(
            events.iter().any(is_wire_pointer_move),
            "포인터 이동이 실린다(내용 안, 가림 없음): {events:?}"
        );
        assert!(
            !events.iter().any(|e| wire_escape(e).is_some()),
            "Esc 는 가지 않는다: {events:?}"
        );
        assert!(scene.focused(), "포커스가 남는다");
        assert!(!scene.closed());
    }

    /// 좁은 범위에서 접힌 plugin 팝업을 펼친 장면.
    fn expanded_scene(escape: tasty_plugin_protocol::popup_decl::PopupEscape) -> PluginScene {
        let mut scene = plugin_scene(escape, true);
        scene.state.popups.expand_plugin(1);
        scene.pass(Vec::new());
        scene.pass(Vec::new());
        assert!(scene.state.popups.plugin_is_expanded(1), "펼쳤다");
        drop(scene.state.take_pending_intents());
        scene
    }

    /// T-4b-2: Given 펼친 Ignore 선언 plugin 키 주인, When Esc 가 오면, Then 다시 접히고 포커스가 남는다.
    #[test]
    fn an_expanded_ignore_plugin_popup_folds_on_escape() {
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        let mut scene = expanded_scene(PopupEscape::Ignore);
        assert!(scene.escape_pass(Vec::new(), false, Vec::new()));
        assert!(!scene.state.popups.plugin_is_expanded(1), "접힌다");
        assert!(scene.focused(), "묶인 주인이 그대로다");
        assert!(!scene.closed());
    }

    /// T-4b-3: Given Unfocus 선언 plugin 키 주인, When [포인터 이동, Esc] 가 오면, Then 그 요청에 Esc 가 실리고 그 뒤
    /// 포커스를 놓으며 닫지 않는다.
    #[test]
    fn an_unfocus_plugin_popup_sends_escape_then_releases_focus() {
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        let mut scene = plugin_scene(PopupEscape::Unfocus, false);
        let at = scene.center();
        assert!(scene.escape_pass(vec![Event::PointerMoved(at)], false, Vec::new()));
        let events = the_request(&mut scene);
        assert!(
            events
                .iter()
                .any(|e| wire_escape(e) == Some((true, false, false))),
            "Esc 가 내용에 간다: {events:?}"
        );
        assert!(!scene.focused(), "포커스를 놓는다");
        assert!(!scene.closed(), "닫지 않는다");
    }

    /// T-4b-4: Given Close 선언 plugin 키 주인, When Esc 가 오면, Then 닫힌다.
    #[test]
    fn a_close_plugin_popup_closes_on_escape() {
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        let mut scene = plugin_scene(PopupEscape::Close, false);
        assert!(scene.escape_pass(Vec::new(), false, Vec::new()));
        assert!(scene.closed());
    }

    /// T-4b-5: Given Ignore 선언 plugin 키 주인, When 한 패스 [Esc 누름, Esc 뗌, Shift+Esc 누름] 이 오면, Then 그 누름은
    /// 부모 경로로 가 wire 에 없고, 팝업이 받지 않은 그 누름의 뗌도 wire 에 없다(`PluginKeyBindings`: 뗌은 누름을 받은
    /// 인스턴스에만 간다). Shift+Esc 는 보통 키로 wire 에 간다.
    #[test]
    fn an_ignore_plugin_popup_keeps_a_modified_escape_on_the_wire_without_the_release_of_a_passed_up_press()
     {
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        let mut scene = plugin_scene(PopupEscape::Ignore, false);
        let at = scene.center();
        assert!(!scene.escape_pass(
            vec![Event::PointerMoved(at)],
            false,
            vec![esc_release(), shift_esc_press()],
        ));
        let events = the_request(&mut scene);
        let escapes: Vec<_> = events.iter().filter_map(wire_escape).collect();
        assert_eq!(
            escapes.iter().map(|(p, _, s)| (*p, *s)).collect::<Vec<_>>(),
            vec![(true, true)],
            "Shift+Esc 누름만 남는다: {events:?}"
        );
    }

    /// 접힌 plugin 키 주인의 Esc 한 패스. 접힘 표시를 그렸고 wire 요청이 없는지 먼저 단정한다.
    fn collapsed_escape(escape: tasty_plugin_protocol::popup_decl::PopupEscape) -> PluginScene {
        let mut scene = plugin_scene(escape, true);
        assert!(!scene.state.popups.plugin_is_expanded(1), "펼치지 않았다");
        assert!(scene.escape_pass(Vec::new(), false, Vec::new()));
        assert!(
            scene.sent().is_empty(),
            "접힌 갈래는 wire 요청을 만들지 않는다"
        );
        scene
    }

    /// T-4b-6: Given 접힌 Close 선언 plugin 키 주인, When Esc 가 오면, Then 닫힌다.
    #[test]
    fn escape_closes_a_collapsed_close_plugin_popup() {
        let scene = collapsed_escape(tasty_plugin_protocol::popup_decl::PopupEscape::Close);
        assert!(scene.closed());
    }

    /// T-4b-7: Given 접힌 Unfocus 선언 plugin 키 주인, When Esc 가 오면, Then 포커스를 놓고 열린 채다.
    #[test]
    fn escape_releases_focus_of_a_collapsed_unfocus_plugin_popup() {
        let scene = collapsed_escape(tasty_plugin_protocol::popup_decl::PopupEscape::Unfocus);
        assert!(!scene.focused(), "포커스를 놓는다");
        assert!(!scene.closed());
    }

    /// T-4b-8: Given 접힌 Ignore 선언 plugin 키 주인, When Esc 가 오면, Then 그 Esc 는 부모 경로로 가 창이 처리하지
    /// 않고 포커스가 남으며 열린 채다.
    #[test]
    fn escape_keeps_focus_of_a_collapsed_ignore_plugin_popup() {
        let mut scene = plugin_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Ignore, true);
        assert!(!scene.escape_pass(Vec::new(), false, Vec::new()));
        assert!(scene.sent().is_empty(), "접힌 팝업은 wire 요청이 없다");
        assert!(scene.focused(), "포커스가 남는다");
        assert!(!scene.closed());
    }

    /// 몫 1 [Esc 누름] 을 그린 Ignore 키 주인 장면. 그 누름이 부모 경로로 가 창이 넘기지 않았고 egui 에 Escape 눌림이
    /// 없는지 단정한다.
    fn after_an_escape_sent_up_the_path() -> PluginScene {
        let mut scene = plugin_scene(
            tasty_plugin_protocol::popup_decl::PopupEscape::Ignore,
            false,
        );
        assert!(
            !scene.escape_pass(Vec::new(), false, Vec::new()),
            "넘긴 Esc 가 없다"
        );
        assert!(
            !scene
                .ctx
                .input(|i| i.keys_down.contains(&egui::Key::Escape)),
            "몫 1 패스 끝에 Escape 가 눌려 있지 않다"
        );
        drop(scene.state.take_pending_intents());
        scene
    }

    /// 창이 처리하지 않는 Shift+Esc 누름 한 몫의 wire Esc 사건.
    fn shift_escape_share(scene: &mut PluginScene) -> Vec<(bool, bool, bool)> {
        scene.pass(vec![shift_esc_press()]);
        the_request(scene).iter().filter_map(wire_escape).collect()
    }

    /// T-4b-9: Given 몫 1 의 Esc 누름이 부모 경로로 간 Ignore 키 주인, When 몫 2 [Shift+Esc 누름] 이 오면, Then egui 가
    /// 앞 누름을 보지 않아 wire 의 Shift+Esc 는 반복이 아니다.
    #[test]
    fn an_escape_sent_up_the_path_leaves_no_egui_key_state_for_the_next_share() {
        let mut scene = after_an_escape_sent_up_the_path();
        assert_eq!(shift_escape_share(&mut scene), vec![(true, false, true)]);
    }

    /// T-4b-9r: Given T-4b-9 의 몫 1·2 뒤, When 몫 3 [Esc 뗌], 몫 4 [Shift+Esc 누름] 이 오면, Then 몫 4 의 Shift+Esc 는
    /// 반복이 아니다.
    #[test]
    fn a_new_press_after_the_release_is_not_a_repeat() {
        let mut scene = after_an_escape_sent_up_the_path();
        drop(shift_escape_share(&mut scene));
        scene.pass(vec![esc_release()]);
        drop(scene.state.take_pending_intents());
        assert_eq!(shift_escape_share(&mut scene), vec![(true, false, true)]);
    }

    /// T-4b-10: Given 펼친 plugin 키 주인, When 한 몫 [창이 처리하지 않은 Esc 누름(Super+Esc), 포인터 이동, 넘긴 Esc
    /// 누름] 이 오면, Then wire 에는 포인터 이동 앞 누름 하나만 있고, 거둔 뒤 egui `events`·`raw.events` 도 포인터 이동
    /// 앞에만 Esc 누름이 하나 있으며 Escape 눌림이 남는다. 비-macOS 에서 Super 는 egui 사건에 없어 두 누름의 값이 같다.
    /// 넘긴 누름은 값이 아니라 자리로 고른다.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_handed_press_is_skipped_by_its_place_not_its_value() {
        let mut scene = expanded_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Close);
        let at = scene.center();
        assert_eq!(
            esc_press(false),
            esc_press(false),
            "두 누름의 egui 값이 같다"
        );
        assert!(scene.escape_pass(
            vec![esc_press(false), Event::PointerMoved(at)],
            false,
            Vec::new(),
        ));
        let events = the_request(&mut scene);
        let moved = events
            .iter()
            .position(is_wire_pointer_move)
            .expect("포인터 이동이 실린다(내용 안)");
        let presses: Vec<usize> = events
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(wire_escape(e), Some((true, ..))))
            .map(|(n, _)| n)
            .collect();
        assert_eq!(presses.len(), 1, "wire 의 Esc 누름은 하나다: {events:?}");
        assert!(
            presses[0] < moved,
            "그 누름은 포인터 이동 앞이다: {events:?}"
        );
        let (seen, raw, held) = scene.ctx.input(|i| {
            (
                i.events.clone(),
                i.raw.events.clone(),
                i.keys_down.contains(&egui::Key::Escape),
            )
        });
        for (what, list) in [("events", seen), ("raw.events", raw)] {
            let moved = list
                .iter()
                .position(|e| matches!(e, Event::PointerMoved(_)))
                .expect("포인터 이동");
            let presses: Vec<usize> = list
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    crate::adapters::ui::popup::key_input::body_keys::is_escape_press(e)
                })
                .map(|(n, _)| n)
                .collect();
            assert_eq!(presses.len(), 1, "{what}: {list:?}");
            assert!(presses[0] < moved, "{what}: {list:?}");
        }
        assert!(held, "Escape 눌림이 남는다");
    }

    /// T-4b-11: Given 펼친 plugin 키 주인, When 한 몫 [넘긴 Esc 누름, Esc 뗌, Shift+Esc 누름] 이 오면, Then 다시 접히고
    /// wire 에는 넘긴 누름이 없고 Esc 뗌과 Shift+Esc 누름이 있다.
    #[test]
    fn an_expanded_plugin_popup_keeps_the_release_and_other_escapes_on_the_wire() {
        let mut scene = expanded_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Close);
        let at = scene.center();
        assert!(scene.escape_pass(
            vec![Event::PointerMoved(at)],
            false,
            vec![esc_release(), shift_esc_press()],
        ));
        let events = the_request(&mut scene);
        let escapes: Vec<_> = events
            .iter()
            .filter_map(wire_escape)
            .map(|(p, _, s)| (p, s))
            .collect();
        assert_eq!(escapes, vec![(false, false), (true, true)], "{events:?}");
        assert!(!scene.state.popups.plugin_is_expanded(1), "접힌다");
        assert!(!scene.closed(), "닫지 않는다");
    }

    fn shell_key(key: egui::Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// T-5-8: Given 접힌 plugin 키 주인, When Enter 를 누르면, Then 펼친다.
    #[test]
    fn enter_expands_a_collapsed_plugin_popup() {
        let mut scene = plugin_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Close, true);
        assert!(!scene.state.popups.plugin_is_expanded(1));
        scene.pass(vec![shell_key(egui::Key::Enter, Modifiers::NONE)]);
        assert!(scene.state.popups.plugin_is_expanded(1), "펼친다");
    }

    /// T-5-9: Given 접힌 plugin 키 주인, When Shift+Enter 를 누르면, Then 펼치지 않는다.
    #[test]
    fn shift_enter_does_not_expand_a_collapsed_plugin_popup() {
        let mut scene = plugin_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Close, true);
        scene.pass(vec![shell_key(egui::Key::Enter, Modifiers::SHIFT)]);
        scene.pass(Vec::new());
        assert!(!scene.state.popups.plugin_is_expanded(1));
    }

    /// T-5-10: Given 접기 버튼이 egui 포커스인 펼친 plugin 키 주인, When Shift+Enter 를 누르면, Then 접히지 않는다.
    #[test]
    fn shift_enter_does_not_fold_an_expanded_plugin_popup() {
        let mut scene = expanded_scene(tasty_plugin_protocol::popup_decl::PopupEscape::Close);
        let id = Id::unique("plugin_popup.collapse_button").with(1u64);
        scene.ctx.memory_mut(|m| m.request_focus(id));
        scene.pass(Vec::new());
        assert!(
            scene.ctx.memory(|m| m.has_focus(id)),
            "접기 버튼이 egui 포커스다"
        );
        scene.pass(vec![shell_key(egui::Key::Enter, Modifiers::SHIFT)]);
        scene.pass(Vec::new());
        assert!(scene.state.popups.plugin_is_expanded(1), "접히지 않는다");
    }

    #[test]
    fn plain_text_still_reaches_the_wire() {
        let got = collected_events(vec![Event::Text("a".into())], true);
        assert!(
            got.contains(&RawInputEventWire::Text { text: "a".into() }),
            "영문 텍스트가 전달되지 않았다: {got:?}"
        );
    }

    /// X7 wire 순서. Given 키 주인 plugin 팝업 1 에 줄 세운 편집 요청. When 같은 패스에 글자 `x` 가 든다. Then 그 패스 wire
    /// 에서 `x` 가 편집 요청보다 앞선다(요청은 패스 입력 뒤에 붙는다). 대조: 편집 요청만 든 패스 뒤 다음 패스에 `y` 가 들면
    /// 요청이 앞 요청으로 먼저 나간다. 지금 보류 줄(`PluginEditHolds`)이 뒤 키를 다음 패스로 미루는 것이 이 순서를 만든다.
    #[test]
    fn x7_an_edit_request_follows_the_whole_input_of_its_pass_on_the_wire() {
        use tasty_plugin_protocol::EditRequestWire;
        use tasty_plugin_protocol::popup_decl::PopupEscape;
        let request = |edit_id| RawInputEventWire::EditRequest {
            edit_id,
            edit: EditRequestWire::Copy,
        };
        let is_request = |e: &RawInputEventWire, id| matches!(e, RawInputEventWire::EditRequest { edit_id, .. } if *edit_id == id);
        let mut scene = plugin_scene(PopupEscape::Ignore, false);
        scene.state.plugin_popup_edit_requests.push((1, request(7)));
        scene.pass(vec![Event::Text("x".into())]);
        let events = the_request(&mut scene);
        let text = events
            .iter()
            .position(|e| *e == RawInputEventWire::Text { text: "x".into() })
            .expect("글자가 wire 에 있다");
        let edit = events
            .iter()
            .position(|e| is_request(e, 7))
            .expect("편집 요청이 wire 에 있다");
        assert!(
            text < edit,
            "같은 패스의 글자가 요청보다 앞선다: {events:?}"
        );

        scene.state.plugin_popup_edit_requests.push((1, request(8)));
        scene.pass(Vec::new());
        let first = the_request(&mut scene);
        assert!(first.iter().any(|e| is_request(e, 8)), "{first:?}");
        scene.pass(vec![Event::Text("y".into())]);
        let second = the_request(&mut scene);
        assert!(
            second.contains(&RawInputEventWire::Text { text: "y".into() })
                && !second.iter().any(|e| is_request(e, 8)),
            "다음 패스 글자는 뒤 요청으로 간다: {second:?}"
        );
    }

    /// plugin 팝업 여럿을 연 창의 키 wire 장면. 사건은 창을 거치지 않고 egui 입력으로 그린다(제품 그리기
    /// `draw_plugin_popups`).
    struct KeyWireScene {
        state: crate::state::RequestContext,
        session: crate::runtime::engine::engine_session::EngineSession,
        mgr: crate::plugin::PluginManager,
        ctx: Context,
        layout: LayoutContext,
    }

    /// 창 범위 plugin 팝업 1 을 연 장면. 첫 프레임을 그린 뒤 그때까지의 요청은 비운다.
    fn window_key_wire_scene() -> KeyWireScene {
        let (state, session) = crate::state::tests::test_state();
        let mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let mut scene = key_wire_scene(state, session, mgr, layout_with_surface_7(true));
        scene.open_window_popup(1);
        scene
    }

    /// 포커스 surface 범위 plugin 팝업 1 을 연 장면(그 surface 가 보이는 레이아웃).
    fn surface_key_wire_scene() -> KeyWireScene {
        let (mut state, mut session) = crate::state::tests::test_state();
        let sid = state
            .focused_surface_id(&session.borrow_mut().read())
            .expect("surface");
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let inst = instance(PopupScopeDecl::Surface, PopupAnchor::ScreenCenter);
        state
            .popups
            .mount_plugin_for_test(1, PopupScope::Surface(sid));
        mgr.insert_popup_instance_for_test(1, inst);
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 780.0));
        key_wire_scene(state, session, mgr, layout_with_surface(sid, rect))
    }

    fn key_wire_scene(
        state: crate::state::RequestContext,
        session: crate::runtime::engine::engine_session::EngineSession,
        mgr: crate::plugin::PluginManager,
        layout: LayoutContext,
    ) -> KeyWireScene {
        let mut scene = KeyWireScene {
            state,
            session,
            mgr,
            ctx: tasty_egui_theme::new_context(),
            layout,
        };
        scene.pass(Vec::new());
        drop(scene.state.take_pending_intents());
        scene
    }

    impl KeyWireScene {
        fn pass(&mut self, events: Vec<Event>) {
            let engine = self.session.borrow_mut();
            pass_in(
                &self.ctx,
                &mut self.state,
                &engine.read(),
                &self.mgr,
                events,
                Modifiers::NONE,
                &self.layout,
            );
        }

        /// 창 범위 plugin 팝업 `id` 를 지금 연 팝업들 위(순번 `id`)에 열고 키 사건 없는 패스로 한 번 그린다. 창 범위 plugin
        /// 팝업은 창을 덮으므로 연 뒤로 아래 팝업은 키 주인이 될 수 없다(`RequestContext::normalize_focus`).
        fn open_window_popup(&mut self, id: u64) {
            self.state
                .popups
                .mount_plugin_for_test(id, PopupScope::Window);
            let mut inst = instance(PopupScopeDecl::Window, PopupAnchor::ScreenCenter);
            inst.z_seq = id;
            self.mgr.insert_popup_instance_for_test(id, inst);
            self.pass(Vec::new());
        }

        /// plugin 팝업 `id` 를 창의 포커스 노드로 둔다.
        fn focus(&mut self, id: u64) {
            self.state.popups.set_focus(Some(
                crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(id),
            ));
        }

        /// 지금까지 쌓인 wire 요청에서 팝업 `id` 가 받은 키 사건(키 이름, 눌림, 반복). 다른 팝업의 요청도 비운다.
        fn keys(&mut self) -> std::collections::BTreeMap<u64, Vec<(String, bool, bool)>> {
            use crate::app::frame::frame_effect::{DrawEffect, FrameEffect};
            use crate::app::plugins::plugin_display::PluginDisplayRequest;
            let mut keys: std::collections::BTreeMap<u64, Vec<(String, bool, bool)>> =
                Default::default();
            for d in self.state.take_pending_intents() {
                if let crate::intent::Intent::Frame(FrameEffect::Draw(DrawEffect::PluginDisplay(
                    PluginDisplayRequest::Popup { params, .. },
                ))) = d.body
                {
                    keys.entry(params.instance_id).or_default().extend(
                        params.raw_input.events.into_iter().filter_map(|e| match e {
                            RawInputEventWire::Key {
                                key,
                                pressed,
                                repeat,
                                ..
                            } => Some((key, pressed, repeat)),
                            _ => None,
                        }),
                    );
                }
            }
            keys.retain(|_, k| !k.is_empty());
            keys
        }
    }

    impl KeyWireScene {
        /// 지금까지 쌓인 wire 요청에서 팝업 `id` 가 받은 context 의 `time` 을 보낸 순서대로. 다른 요청도 비운다.
        fn times(&mut self, id: u64) -> Vec<Option<f64>> {
            use crate::app::frame::frame_effect::{DrawEffect, FrameEffect};
            use crate::app::plugins::plugin_display::PluginDisplayRequest;
            self.state
                .take_pending_intents()
                .into_iter()
                .filter_map(|d| match d.body {
                    crate::intent::Intent::Frame(FrameEffect::Draw(DrawEffect::PluginDisplay(
                        PluginDisplayRequest::Popup { params, .. },
                    ))) if params.instance_id == id => Some(params.raw_input.time),
                    _ => None,
                })
                .collect()
        }
    }

    /// 모두 host 시각이고 앞 시각보다 작지 않은지 본다.
    fn assert_nondecreasing_host_times(times: &[Option<f64>]) {
        assert!(!times.is_empty(), "no popup context was sent");
        let mut last = f64::NEG_INFINITY;
        for t in times {
            let t = t.unwrap_or_else(|| panic!("popup context must carry host time: {times:?}"));
            assert!(t >= last, "{times:?}");
            last = t;
        }
    }

    fn a_key(pressed: bool, repeat: bool) -> Event {
        Event::Key {
            key: egui::Key::A,
            physical_key: Some(egui::Key::A),
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        }
    }

    /// Given 팝업 1 이 A 누름을 받은 뒤 그 위에 팝업 2 가 열려 키 주인이 2 로 옮겼다, When A 의 repeat 누름과 뗌이
    /// 오면, Then 둘 다 누름을 받은 1 에만 가고 2 는 A 를 받지 않는다. 한 뗌을 두 팝업이 받지 않는다.
    #[test]
    fn a_repeat_after_a_focus_move_stays_with_the_popup_that_took_the_press() {
        let mut scene = window_key_wire_scene();
        scene.focus(1);
        scene.pass(vec![a_key(true, false)]);
        scene.open_window_popup(2);
        scene.focus(2);
        assert_eq!(scene.state.plugin_popup_key_target(), Some(2));
        scene.pass(vec![a_key(true, true)]);
        scene.pass(vec![a_key(false, false)]);
        let keys = scene.keys();
        assert_eq!(
            keys.get(&1),
            Some(&vec![
                wire_key("A", true, false),
                wire_key("A", true, true),
                wire_key("A", false, false)
            ])
        );
        assert_eq!(keys.get(&2), None, "{keys:?}");
    }

    /// Given 팝업 1 이 A 누름을 받은 창, When 키 주인을 옮기지 않고 repeat 와 뗌이 오면, Then 1 이 셋 다 받는다.
    #[test]
    fn a_repeat_without_a_focus_move_reaches_the_popup_that_took_the_press() {
        let mut scene = window_key_wire_scene();
        scene.focus(1);
        scene.pass(vec![a_key(true, false)]);
        scene.pass(vec![a_key(true, true)]);
        scene.pass(vec![a_key(false, false)]);
        let keys = scene.keys();
        assert_eq!(keys.get(&1).map(Vec::len), Some(3), "{keys:?}");
    }

    /// Given 포커스 surface 범위 팝업 1 이 A 누름을 받았다, When 그 surface 가 안 보이는 동안(작업 공간 전환) A 를 떼면,
    /// Then 그리지 않는 1 에도 그 뗌이 간다.
    #[test]
    fn a_release_while_the_scope_is_hidden_reaches_the_popup_that_took_the_press() {
        let mut scene = surface_key_wire_scene();
        scene.focus(1);
        scene.pass(vec![a_key(true, false)]);
        assert_eq!(scene.keys().get(&1).map(Vec::len), Some(1));
        scene.layout = layout_with_surface_7(false);
        scene.pass(vec![a_key(false, false)]);
        assert_eq!(
            scene.keys().get(&1),
            Some(&vec![wire_key("A", false, false)])
        );
    }

    /// Given 같은 장면, When surface 가 보이는 채 A 를 떼면, Then 1 이 그 뗌을 받는다.
    #[test]
    fn a_release_while_the_scope_is_shown_reaches_the_popup_that_took_the_press() {
        let mut scene = surface_key_wire_scene();
        scene.focus(1);
        scene.pass(vec![a_key(true, false)]);
        drop(scene.keys());
        scene.pass(vec![a_key(false, false)]);
        assert_eq!(
            scene.keys().get(&1),
            Some(&vec![wire_key("A", false, false)])
        );
    }

    /// Given 보이는 plugin 팝업 1, When 두 패스에 입력이 오면, Then 두 패스의 context 모두 host 시각을 싣고 줄지 않는다.
    #[test]
    fn a_drawn_popup_context_carries_nondecreasing_host_time() {
        let mut scene = surface_key_wire_scene();
        scene.focus(1);
        scene.pass(vec![a_key(true, false)]);
        scene.pass(vec![a_key(false, false)]);
        let times = scene.times(1);
        assert_eq!(times.len(), 2, "{times:?}");
        assert_nondecreasing_host_times(&times);
    }

    /// Given 폭이 홀수인 surface 가운데에 놓인 plugin 팝업(시작 자리가 픽셀 사이다), When 그리면, Then 콘텐츠 mesh 의
    /// 시작 자리는 정수 물리 픽셀이다. 픽셀 사이에 합성하면 글자가 흐려진다.
    #[test]
    fn a_centered_popup_body_starts_on_a_whole_pixel() {
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let mut scene = surface_key_wire_scene();
            let sid = scene.layout.surface_rects[0].0;
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(533.0, 305.0));
            scene.layout = layout_with_surface(sid, rect);
            scene.ctx.set_pixels_per_point(ppp);
            scene.pass(Vec::new());
            scene.pass(Vec::new());
            let regions = &scene.state.plugin_mesh_popup_regions;
            assert_eq!(regions.len(), 1, "ppp {ppp}");
            let r = regions[0].1;
            for v in [r.x, r.y, r.width, r.height] {
                let v = v.value();
                assert!((v - v.round()).abs() < 1e-3, "ppp {ppp}: {r:?}");
            }
        }
    }

    /// Given 팝업 1 이 A 누름을 받았다, When 그 범위가 숨은 동안 A 를 떼면, Then 그리지 않는 1 에 가는 뗌 context 도
    /// host 시각을 싣고, 그 시각은 앞서 보낸 누름 context 의 시각보다 작지 않다.
    #[test]
    fn an_undrawn_popup_release_carries_host_time_after_the_press() {
        let mut scene = surface_key_wire_scene();
        scene.focus(1);
        scene.pass(vec![a_key(true, false)]);
        let mut times = scene.times(1);
        assert_eq!(times.len(), 1, "{times:?}");
        scene.layout = layout_with_surface_7(false);
        scene.pass(vec![a_key(false, false)]);
        let release = scene.times(1);
        assert_eq!(release.len(), 1, "{release:?}");
        times.extend(release);
        assert_nondecreasing_host_times(&times);
    }

    /// Given 팝업 1 이 Shift+Esc 누름(창이 넘기지 않은 수식키 Esc, 다른 키와 같다)을 받은 뒤 그 위에 팝업 2 가 열려
    /// 키 주인이 2 로 옮겼다, When 그 뗌이 오면, Then 누름을 받은 1 에만 가고 2 는 짝 없는 Esc 뗌을 받지 않는다.
    #[test]
    fn a_shift_escape_release_after_a_focus_move_reaches_only_the_popup_that_took_the_press() {
        let mut scene = window_key_wire_scene();
        scene.focus(1);
        scene.pass(vec![shift_esc_press()]);
        scene.open_window_popup(2);
        scene.focus(2);
        assert_eq!(scene.state.plugin_popup_key_target(), Some(2));
        let mut release = esc_release();
        if let Event::Key { modifiers, .. } = &mut release {
            *modifiers = Modifiers::SHIFT;
        }
        scene.pass(vec![release]);
        let keys = scene.keys();
        assert_eq!(
            keys.get(&1),
            Some(&vec![
                wire_key("Escape", true, false),
                wire_key("Escape", false, false)
            ])
        );
        assert_eq!(keys.get(&2), None, "{keys:?}");
    }
}

// plugin 팝업 셸 테두리의 포커스 쌍 장면 시험. 인라인 `tests`의 장면 도우미를 쓴다.
#[cfg(all(test, feature = "gui"))]
#[path = "popup_render/tests/focus_border_tests.rs"]
mod focus_border_tests;

// 플러그인 프로세스 없이 렌더 루프의 사용자 활성화 기록과 정리를 검사한다.
#[cfg(test)]
#[path = "tests/popup_render_activation_tests.rs"]
mod activation_tests;

// 메인 창 plugin Window 덮개의 창 하한 장면 시험. host 장면 시험과 gfx 층 정렬 시험도 이 장면을 쓴다.
#[cfg(all(test, feature = "gui"))]
#[path = "popup_render/tests/cover_floor_tests.rs"]
pub(crate) mod cover_floor_tests;
