use egui::emath::GuiRounding as _;

use crate::adapters::ui::surface::html_script_banner::remote_address_marker;
use crate::model::PhysicalRect;
use crate::runtime::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::state::focus_node::FocusNode;
use crate::theme;

/// 탐색기의 최근 폴더를 RecentFiles에 저장할 kind. 주소창 자동완성에서 다시 읽는다.
const EXPLORER_RECENT_KIND: &str = "directory";

struct EguiPanelInfo {
    pane_id: u32,
    /// If Some, this is a specific surface within a split tab.
    /// If None, this is the entire tab's standalone surface.
    surface_id: Option<u32>,
    logical_x: f32,
    logical_y: f32,
    logical_w: f32,
    logical_h: f32,
    /// 탐색기라면 빈 영역 context menu에 사용할 현재 폴더.
    explorer_cwd: Option<std::path::PathBuf>,
    /// 렌더 중 engine을 빌리고 있으므로 workflow 조회 요청만 모아 두 패스 사이에 처리한다.
    workflow_poll: Option<crate::adapters::ui::surface::workflow_graph::WorkflowPollRequest>,
    /// native WebView가 비워 두는 왼쪽·오른쪽·아래 여백(논리 px). webview chrome의 내용을 자른다.
    webview_inset: [f32; 3],
}

/// 시험이 읽는 Find 입력칸 ID 목록의 시점별 값(비운 직후, 등록한 직후). 패스 사이에 목록을 비우고 다시 채웠는지
/// 가른다(앞 패스 목록을 그대로 쓰면 기록이 없다).
#[cfg(test)]
pub(crate) mod find_fields_seen {
    use std::cell::RefCell;

    thread_local! {
        static SEEN: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn note(fields: &[u64]) {
        SEEN.with(|s| s.borrow_mut().push(fields.to_vec()));
    }

    /// 지금까지 적은 값을 꺼내고 비운다.
    pub(crate) fn take() -> Vec<Vec<u64>> {
        SEEN.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }
}

/// 비터미널 패널을 그린다. 터미널 내용은 별도 GPU 경로에서 처리한다.
#[allow(clippy::cognitive_complexity)] // complexity-exempt: egui 즉시모드 draw — panel kind별 렌더 분기, 클로저 중첩이 구조적
pub fn draw_egui_panels(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    pane_rects: &[(u32, PhysicalRect)],
    scale_factor: f32,
) {
    let mut infos = Vec::new();
    let mut previous_documents = std::mem::take(&mut state.held_documents);
    let mut html_actions = Vec::new();
    let mut web_frames = Vec::new();
    // 원격 표지 툴팁이 피할 WebView 영역(탭 스트립 툴팁과 같은 목록).
    let native_content: Vec<egui::Rect> = state
        .native_content_rects
        .iter()
        .map(|r| crate::adapters::ui::to_egui_rect(*r, scale_factor))
        .collect();
    {
        let ws = state.active_workspace(engine);
        let ws_id = ws.id;
        let tab_bar_h = state.tab_bar_height;
        for &(pane_id, pane_rect) in pane_rects {
            let pane = match ws.pane_layout().find_pane(pane_id) {
                Some(p) => p,
                None => continue,
            };
            let tab = match pane.tabs.get(state.navigation.tab_index(pane)) {
                Some(t) => t,
                None => continue,
            };

            let content_rect = PhysicalRect {
                x: pane_rect.x,
                y: pane_rect.y + tab_bar_h,
                width: pane_rect.width,
                height: (pane_rect.height - tab_bar_h)
                    .max(tasty_type_geometry::length::PhysicalPx(1.0)),
            };
            // 점유된 터미널도 GPU가 읽기 전용으로 그린다. 비터미널은 숨기지 않고 내용을 표시한다.
            // 최소화한 터미널은 GPU가 그리지 않으므로 바탕을 칠할 패널로 넣는다.
            for r in state.tab_surface_regions(engine, tab, content_rect, scale_factor) {
                if r.surface.kind() == "terminal" && !engine.live.summarizes(r.id) {
                    continue;
                }
                // 일반 surface 메뉴로 대체되지 않도록 탐색기의 현재 폴더를 함께 보관한다.
                let explorer_cwd = engine
                    .find_surface_by_id(r.id)
                    .and_then(|surface| surface.explorer())
                    .map(|p| p.current_root().to_path_buf());
                let workflow_poll = engine
                    .find_surface_by_id(r.id)
                    .and_then(|surface| surface.workflow())
                    .map(|p| {
                        crate::adapters::ui::surface::workflow_graph::WorkflowPollRequest::from_surface(
                            p, ws_id,
                        )
                    });
                let logical = r.rect.to_logical(scale_factor);
                let webview_inset = crate::state::webview_edges::webview_edge_inset(
                    r.rect,
                    content_rect,
                    scale_factor,
                )
                .map(|v| v.to_logical(scale_factor).value());
                let info = EguiPanelInfo {
                    pane_id,
                    surface_id: Some(r.id),
                    logical_x: logical.x.value().round_ui(),
                    logical_y: logical.y.value().round_ui(),
                    logical_w: logical.width.value().round_ui(),
                    logical_h: logical.height.value().round_ui(),
                    explorer_cwd,
                    workflow_poll,
                    webview_inset,
                };
                infos.push(info);
            }
        }
    }

    // 비어 있어도 호출해야 안 보이는 workflow의 폴링 타이머를 정리한다.
    // 실제 저장소 읽기는 500ms 간격 제한을 따른다.
    {
        let requests: Vec<_> = infos
            .iter()
            .filter_map(|i| i.workflow_poll.clone())
            .collect();
        let mut workflow_views = std::mem::take(&mut state.workflow_graph_views);
        workflow_views.poll(&engine.as_ref(), &requests);
        state.workflow_graph_views = workflow_views;
    }

    for view in state.child_graph_views.values_mut() {
        view.visible_until = None;
    }
    let mut pending_empty_action: Option<crate::empty_ui::EmptyAction> = None;
    // engine을 빌린 렌더 루프가 끝난 뒤 탐색기 액션을 적용한다.
    let mut pending_explorer_action: Option<(u32, crate::explorer_ui::ExplorerAction)> = None;
    let mut pending_explorer_previews: Vec<(u32, crate::model::ExplorerPreview)> = Vec::new();
    let mut pending_explorer_hidden: Vec<(u32, bool)> = Vec::new();

    let explorer_font = engine
        .settings
        .appearance
        .effective_font_for_kind("explorer");
    let explorer_bg = crate::theme::theme().bg_panel().to_egui();

    // Temporarily extract view stores so we can hold a `&mut View` from
    // the store at the same time as `&mut Panel` from `engine.workspaces()`.
    let mut explorer_views = std::mem::take(&mut state.explorer_views);
    explorer_views.begin_poll_frame();
    // 이번 일반 패스가 그린 Find 입력칸으로 새로 채운다. 키가 가려진 패스에서도 그린 칸은 넣는다.
    state.find_fields.clear();
    #[cfg(test)]
    find_fields_seen::note(&state.find_fields);
    // 이번 일반 패스가 그린 surface 본문 영역으로 새로 채운다.
    state.surface_body_areas.clear();
    let explorer_now = std::time::Instant::now();
    // egui-winit 이 winit Focused 이벤트로 갱신하는 OS 창 포커스.
    let explorer_window_focused = ctx.input(|i| i.focused);
    let mut workflow_views = std::mem::take(&mut state.workflow_graph_views);
    let explorer_favorites = engine.explorer_favorites;
    // cut 대기 경로를 어둡게 표시한다. 복사·붙여넣기 완료·취소 후에는 빈 목록으로 해제된다.
    let explorer_cut_pending: std::collections::HashSet<std::path::PathBuf> =
        state.explorer_clipboard.cut_paths();
    // 렌더 중 state를 빌리기 전에 최근 폴더를 한 번 읽어 둔다.
    let explorer_recent_dirs: Vec<String> = state.recent_files.get(EXPLORER_RECENT_KIND);
    // 외부 변경 확인 대상(포커스 탭)을 고르는 선택 surface. 탐색기 본문과 주소 입력칸이 키를 받을지는 이 값이
    // 아니라 그리는 몫의 키 노드로 정한다. 주소 띠를 꺼내기 전에 읽는다(포커스 노드가 띠의 포커스를 읽는다).
    let focused_surface_id = state.focused_surface_id(engine);
    // 바탕은 선택이 아니라 이 프레임의 키 포커스를 따른다(`state::key_focus`).
    let key_focus = state.frame_key_focus();
    let pass_key_node = state.pass_key_node(engine);
    // 그 몫 키들을 분류한 사건 시점의 복원 안내 포커스. 탐색기 타입어헤드는 그때 안내가 키를 가졌으면 읽지 않는다.
    let pass_notice_focus = state.pass_notice_focus();
    // OS 에서 끌어 오는 파일. 좌표는 물리 픽셀이라 egui 논리 포인트로 바꾼다.
    let ppp = ctx.pixels_per_point();
    let os_hover = state.drop_hover.as_ref().and_then(|h| {
        h.cursor.map(|(x, y)| {
            use tasty_type_geometry::length::PhysicalPx;
            crate::explorer_ui::view::drag::OsHover {
                paths: h.paths.clone(),
                pos: egui::pos2(
                    PhysicalPx(x).to_logical(ppp).value(),
                    PhysicalPx(y).to_logical(ppp).value(),
                ),
            }
        })
    });
    // 놓는 대상은 포인터 대상이다. 그 자리가 팝업 노드(상자, 드롭다운, 덮는 범위)면 팝업은 놓기를 받지 않으므로
    // 놓지 않는다. 팝업 포커스 같은 창 전체 게이트로는 막지 않는다. 덮이지 않은 다른 범위의 탐색기에는 놓을 수
    // 있다. 팝업 트리 밖의 모달(설정·입력 대화상자·전체화면 무대)은 창 전체를 막는다.
    let drop_pos = os_hover
        .as_ref()
        .map(|h| h.pos)
        .or_else(|| ctx.input(|i| i.pointer.hover_pos()));
    let modal_open = state.has_settings_open_request()
        || state.has_input_dialog_open()
        || state.fullscreen_stage_active();
    // egui 패스 중이고 팝업 그리기 전이라 팝업 사각형은 직전 패스 값이다.
    let drag_blocked = state
        .pointer_layer(drop_pos, modal_open, false)
        .blocks_surfaces();
    // 키 바인딩 전체를 파싱하는 작업이라, explorer 패널이 하나도 없는 프레임에서는
    // 만들지 않는다(`explorer_cwd`는 `ExplorerPanel`일 때만 채워진다).
    let explorer_shortcut_chars = if infos.iter().any(|i| i.explorer_cwd.is_some()) {
        crate::explorer_ui::type_ahead::unmodified_binding_chars(&crate::state::display::bindings(
            state.display_window,
            &engine.settings.keybindings,
        ))
    } else {
        std::collections::HashSet::new()
    };

    let mut html_content_insets = std::collections::HashMap::new();
    let mut html_bands = std::mem::take(&mut state.html_address);
    let mut html_navs = Vec::new();
    let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
    let html_hint = engine
        .settings
        .keybindings
        .explorer_focus_address
        .first()
        .map(|b| {
            crate::i18n::t_fmt(
                "html_address.empty_hint",
                &tasty_settings::KeybindingSettings::format_display(b, &engine.settings.general),
            )
        });
    for info in &infos {
        let ws = state.active_workspace(engine);
        let mirror_ws_id = ws.mirror.then_some(ws.id);
        let Some(pane) = ws.pane_layout().find_pane(info.pane_id) else {
            continue;
        };
        let Some(tab) = pane.tabs.get(state.navigation.tab_index(pane)) else {
            continue;
        };
        let Some(sid) = info.surface_id.or_else(|| state.navigation.surface_id(tab)) else {
            continue;
        };
        let Some(surface) = engine.find_surface_by_id(sid) else {
            continue;
        };
        let bed_focused =
            crate::state::surface_focus::bed_focused(key_focus, sid, &engine.live.occupancy);
        // 최소화한 surface는 종류별 본문을 그리지 않고 요약을 표시한다. 본문 위젯이 없으므로 egui 본문 입력도 없다.

        if engine.live.summarizes(sid) {
            let bed = tasty_ui_widgets::surface_bed(&theme::theme(), bed_focused);
            draw_panel_frame_no_margin(ctx, &format!("minimized_panel_{sid}"), info, |ui| {
                ui.painter().rect_filled(ui.max_rect(), 0.0, bed);
                let held = engine.live.occupancy.is_hard_occupied(sid);
                let caption = if engine.live.disconnected_surfaces.contains(&sid) {
                    "attach.disconnected_summary"
                } else if held {
                    "attach.held_summary"
                } else {
                    "attach.minimized_summary"
                };
                let location = surface
                    .source_cwd()
                    .or_else(|| engine.local_surface_cwd(sid));
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() * 0.5 - 30.0).max(0.0));
                    ui.strong(crate::i18n::t(caption));
                    ui.label(engine.tab_display_name(tab, Some(sid)));
                    if let Some(kind) = surface
                        .empty()
                        .and_then(|e| e.powered_off.as_ref())
                        .and_then(|v| v["kind"].as_str())
                    {
                        ui.label(crate::i18n::t_fmt("empty_surface.powered_off", kind));
                    }
                    if let Some(path) = location {
                        ui.add(egui::Label::new(path.to_string_lossy()).truncate());
                    }
                });
            });
            continue;
        }
        if engine.live.occupancy.shows_readonly(sid)
            && let Some(lock) = engine.live.occupancy.occupancy_of(sid)
            && let Some((path, revision)) = surface.held_document()
        {
            let preview = previous_documents
                .remove(&sid)
                .filter(|v| v.matches(&path, lock.granted_seq, revision))
                .unwrap_or_else(|| held_document::Preview::new(path, lock.granted_seq, revision));
            draw_panel_frame_no_margin(ctx, &format!("held_document_{sid}"), info, |ui| {
                preview.draw(ui)
            });
            state.held_documents.insert(sid, preview);
            continue;
        }
        let key = engine
            .tree_snapshot()
            .surface_in_tab(tab.key(), sid)
            .map(|node| node.key());
        let port = crate::input::tree::SurfacePort { id: sid, key };
        let id_suffix = info
            .surface_id
            .map_or(format!("pane_{}", info.pane_id), |sid| {
                format!("surface_{}", sid)
            });

        let id_suffix = match key {
            Some(actual)
                if engine
                    .node_of_surface(sid)
                    .is_none_or(|rep| rep.key() != actual) =>
            {
                format!("{id_suffix}_{actual:?}")
            }
            _ => id_suffix,
        };
        // surface 본문 문: 그 surface 를 그리는 동안 키 입력은 몫의 키 노드가 그 surface(본문·주소 띠)일 때만 있다.
        // egui 포커스 위젯이 노드가 아닌 surface 에 남아 있어도 그 위젯은 키를 읽지 못한다. 본문 영역은 그리기 전
        // 판정(`focus_body_takes_keys`)이 같은 판정을 하도록 적는다.
        let readonly = engine.live.suppresses_body_input(sid);
        let body_takes_keys = !readonly
            && state.segment_accepts_surface(port)
            && crate::state::focus_node::surface_body_takes_keys(
                sid,
                pass_key_node,
                pass_notice_focus,
            );
        let mut body_areas = Vec::new();
        let mut body_area = |kind: &str| {
            let id = format!("{kind}_{id_suffix}");
            body_areas.push(egui::Id::new(&id));
            id
        };
        crate::adapters::ui::popup::body_keys::with_body_keys(ctx, body_takes_keys, || {
            if let Some(empty) = surface.empty() {
                draw_panel_frame_no_margin(ctx, &body_area("empty_panel"), info, |ui| {
                    if let Some(act) = crate::empty_ui::draw_empty(ui, empty, bed_focused) {
                        pending_empty_action = Some(act);
                    }
                });
            } else if let Some(ex_panel) = surface.explorer() {
                let view = explorer_views.get_or_init(ex_panel, mirror_ws_id);
                // 다른 프로그램의 변경은 입력을 받는 창의 포커스 탭에 있는 칸만 확인한다.
                view.poll_external(
                    crate::adapters::ui::surface::explorer::view::poll::checks_outside_changes(
                        explorer_window_focused,
                        focused_surface_id.is_some_and(|f| tab.contains_surface(f)),
                    ),
                    explorer_now,
                );
                view.set_file_details_check(engine.settings.general.explorer_refresh_file_details);
                view.ops.drag.flip = tasty_settings::keybindings::parse::Combo::parse_modifiers(
                    &engine.settings.keybindings.explorer_drag_flip_modifier,
                );
                view.hidden.shortcut = engine
                    .settings
                    .keybindings
                    .explorer_toggle_hidden
                    .first()
                    .map(|b| {
                        tasty_settings::KeybindingSettings::format_display(
                            b,
                            &engine.settings.general,
                        )
                    });
                view.ops.drag.blocked = readonly || drag_blocked;
                view.ops.drag.os = if readonly { None } else { os_hover.clone() };
                view.bed_focused = bed_focused;
                let act = draw_panel_frame(
                    ctx,
                    &body_area("explorer_panel"),
                    info,
                    0,
                    Some(explorer_bg),
                    |ui| {
                        if readonly {
                            ui.disable();
                        }
                        crate::explorer_ui::draw_explorer(
                            ui,
                            ex_panel,
                            view,
                            &explorer_font,
                            &id_suffix,
                            explorer_favorites,
                            &explorer_cut_pending,
                            &explorer_recent_dirs,
                            mirror_ws_id,
                            &crate::explorer_ui::ExplorerInput {
                                takes_keys: body_takes_keys,
                                shortcut_chars: &explorer_shortcut_chars,
                            },
                        )
                    },
                );
                if readonly {
                    // A preview owns no local actions, even for a previously focused field.
                    let _ = view.preview.take_change();
                    let _ = view.hidden.take_change(); // 점유 중 숨김 파일 표시 변경은 해제 뒤에도 적용하지 않는다.
                    return;
                }
                if let Some(id) = view.find_field_id() {
                    state.find_fields.push(id.value());
                    #[cfg(test)]
                    find_fields_seen::note(&state.find_fields);
                }
                if let Some(a) = act
                    && pending_explorer_action.is_none()
                {
                    pending_explorer_action = Some((ex_panel.id, a));
                }
                if let Some(preview) = view.preview.take_change() {
                    pending_explorer_previews.push((ex_panel.id, preview));
                }
                if let Some(show) = view.hidden.take_change() {
                    pending_explorer_hidden.push((ex_panel.id, show));
                }
            } else if let Some(panel) = surface.child_graph() {
                let view = state.child_graph_views.entry(panel.id).or_insert_with(|| {
                    super::surface::child_graph::ChildView::new(
                        panel.base,
                        panel
                            .full_tree
                            .unwrap_or(engine.settings.child_graph.show_full_tree),
                    )
                });
                let previous = (view.base, view.full_tree);
                let mut opened = None;
                draw_panel_frame_no_margin(ctx, &body_area("child_graph_panel"), info, |ui| {
                    if body_takes_keys
                        && view.takes_escape()
                        && crate::adapters::ui::popup::body_keys::take_graph_escape(ui)
                    {
                        view.back();
                    }
                    opened = view.draw(ui, engine, true, &state.child_graph_catalog);
                });
                let next = (view.base, view.full_tree);
                if let Some(action) = view.take_reconnect() {
                    state.dispatch_intent(action.from_user_menu("child_graph"));
                }
                if previous != next
                    && let Some(target) =
                        crate::runtime::surface_binding::SurfaceBinding::capture(engine, sid)
                {
                    state.dispatch_intent(
                        crate::intent::Intent::Engine(
                            crate::app::engine_action::EngineAction::ChildGraphTarget {
                                target,
                                base: next.0,
                                full_tree: next.1,
                            },
                        )
                        .from_user_context_menu(),
                    );
                }
                if let Some(sid) = opened {
                    state.reveal_surface(engine, sid);
                }
            } else if let Some(workflow) = surface.workflow() {
                let view = workflow_views.get_or_init(workflow.id);
                let mut workflow_id = workflow.workflow_id.clone();
                let mut direction = workflow.direction;
                let mut open_session = None;
                draw_panel_frame_no_margin(ctx, &body_area("workflow_panel"), info, |ui| {
                    let target = crate::adapters::ui::surface::workflow_graph::WorkflowTarget {
                        workflow_id: &mut workflow_id,
                        direction: &mut direction,
                    };
                    open_session =
                        crate::adapters::ui::surface::workflow_graph::draw_workflow_graph(
                            ui,
                            target,
                            view,
                            crate::adapters::ui::surface::workflow_graph::WorkflowChrome::Surface {
                                bed_focused,
                            },
                        );
                });
                // 사용자가 상세에서 누른 세션 열기다. 사용자 조작이라 포커스를 옮긴다.
                if let Some(session) = open_session
                    && !state.reveal_surface(engine, session)
                {
                    tracing::warn!(session, "Workflow open session: surface not found");
                }
                if (workflow_id.as_ref(), direction)
                    != (workflow.workflow_id.as_ref(), workflow.direction)
                    && let Some(target) =
                        crate::runtime::surface_binding::SurfaceBinding::capture(engine, sid)
                {
                    state.dispatch_intent(
                        crate::intent::Intent::Engine(
                            crate::app::engine_action::EngineAction::WorkflowSelection {
                                target,
                                workflow_id,
                                direction,
                            },
                        )
                        .from_user_context_menu(),
                    );
                }
            } else if let Some(remote) = surface.remote_webview() {
                // webview 내용은 native overlay가 그린다. 여기서는 URL 부재나 overlay 숨김 때 보일 배경을 그린다.
                if crate::runtime::surface_registry::webview_kind::is_webview_kind(remote.kind()) {
                    let url = remote.url();
                    let chrome_label = remote.label();
                    let tile = crate::webview_chrome_ui::WebviewTile::of(
                        crate::state::surface_focus::focus_mark(
                            remote.kind(),
                            remote.capabilities(),
                        ),
                        bed_focused,
                    );
                    let nav = remote.nav_state();
                    let nav_info = remote.nav_info();
                    let targets =
                        crate::adapters::ui::surface::webview_notices::WebviewChromeTargets::of(
                            info.surface_id,
                            remote.capabilities(),
                        );
                    let html_sid = targets.band;
                    let cwd = html_sid.and_then(|sid| engine.local_surface_cwd(sid));
                    let mirror = html_sid.is_some_and(|sid| engine.is_mirror_surface(sid));
                    let received = targets.receive.and_then(|sid| engine.html_receive(sid));
                    let html_snapshot = targets.script.and_then(|sid| engine.html_script(sid));
                    let chrome_top = info.surface_id.and_then(|sid| {
                        crate::adapters::ui::surface_focus_edge::chrome_top(state, sid)
                    });
                    let mut page_top = 0.0;
                    let remote_queued = targets.script.is_some_and(|sid| {
                        state
                            .banners
                            .web_queued(sid, super::banner::web_notice::REMOTE)
                    });
                    let content_inset =
                        draw_panel_frame(ctx, &body_area("webview_chrome"), info, 0, None, |ui| {
                            let th = theme::theme();
                            // 띠 kind는 leaf 위 포커스 띠 행을 비우고 그 아래부터 주소 띠·배너·tile을 둔다.
                            // 띠를 모을 때 물리 leaf에서 정한 경계라 native 페이지의 위 끝(`webview_sync`)과 같다.
                            let panel = match chrome_top {
                                Some(top) => ui.max_rect().with_min_y(top),
                                None => ui.max_rect(),
                            };
                            // 주소 띠만 페이지의 위 경계를 바꾼다.
                            let band = html_sid.map(|sid| {
                                let source =
                                    crate::adapters::ui::surface::html_address::HtmlAddressSource {
                                        nav,
                                        info: &nav_info,
                                        host_url: url.as_deref(),
                                        cwd: cwd.as_deref(),
                                        home: home.as_deref(),
                                        mirror,
                                        received: received.as_ref(),
                                        remote_marker: html_snapshot
                                            .as_ref()
                                            .and_then(|s| remote_address_marker(s, remote_queued)),
                                        web_page: html_snapshot.as_ref().is_some_and(|s| s.web),
                                        native: &native_content,
                                    };
                                let frame = html_bands.draw(
                                    ui,
                                    &th,
                                    sid,
                                    panel,
                                    &source,
                                    pass_key_node == Some(FocusNode::HtmlAddress(sid)),
                                );
                                if let Some(nav) = frame.nav {
                                    html_navs.push((sid, nav));
                                }
                                if frame.remote_reshow
                                    && let Some(snapshot) = &html_snapshot
                                {
                                    html_actions.push(snapshot.request(
                                        crate::runtime::html_script::HtmlActionKind::RemoteReshow,
                                    ));
                                }
                                frame.height
                            });
                            let band_h = band.unwrap_or_default();
                            let page = panel.with_min_y(panel.min.y + band_h.value());
                            page_top = page.top();
                            let [left, right, bottom] = info.webview_inset;
                            let content = egui::Rect::from_min_max(
                                egui::pos2(page.min.x + left, page.min.y),
                                egui::pos2(page.max.x - right, page.max.y - bottom),
                            );
                            let mut chrome_ui = ui.new_child(egui::UiBuilder::new().max_rect(page));
                            chrome_ui.set_clip_rect(ui.clip_rect().intersect(page));
                            if let Some(snapshot) = &received {
                                crate::adapters::ui::surface::html_receive::page(
                                    &mut chrome_ui,
                                    &th,
                                    snapshot,
                                    content,
                                );
                                // 받은 문서를 띄울 WebView를 만들 수 없는 표시 경로면 받기가 끝난 뒤 안내를 보인다.
                                let unshowable = snapshot.ready
                                    && !snapshot.receiving
                                    && crate::boot::display_backend::current_notice().is_some();
                                if let Some(state) =
                                crate::adapters::ui::surface::html_receive::received_chrome_state(
                                    snapshot, unshowable, nav,
                                )
                            {
                                crate::webview_chrome_ui::draw_webview_chrome(
                                    &mut chrome_ui,
                                    tile,
                                    content,
                                    None,
                                    chrome_label.as_deref(),
                                    state,
                                    None,
                                );
                            }
                            } else {
                                crate::webview_chrome_ui::draw_webview_chrome(
                                    &mut chrome_ui,
                                    tile,
                                    content,
                                    url.as_deref().or(nav_info.url.as_deref()),
                                    chrome_label.as_deref(),
                                    nav,
                                    html_sid.filter(|_| !mirror).and(html_hint.as_deref()),
                                );
                            }
                            band
                        });
                    if let Some(sid) = targets.notices {
                        web_frames.push((
                            sid,
                            super::banner::web_notice::WebFrame {
                                top: page_top,
                                script: html_snapshot,
                                receive: received.filter(|_| {
                                    targets.size.is_some() && remote.viewed_for_receive_notice()
                                }),
                            },
                        ));
                    }
                    if let (Some(sid), Some(inset)) = (info.surface_id, content_inset) {
                        html_content_insets.insert(sid, inset);
                    }
                }
            }
        });
        if readonly {
            continue;
        }
        state
            .surface_body_areas
            .extend(body_areas.into_iter().map(|area| (area, port)));
    }

    html_bands.finish_frame();
    html_bands.retain(|sid| engine.find_surface_by_id(sid).is_some());
    state.html_address = html_bands;
    state.webview_user_nav.extend(html_navs);

    for action in html_actions {
        state.dispatch_intent(
            crate::intent::Intent::Frame(crate::app::frame_effect::DrawEffect::Html(action).into())
                .from_user_menu("html-script-banner"),
        );
    }

    for (sid, frame) in web_frames {
        state.banners.set_web_frame(sid, frame);
    }

    let active_ws = state.active_workspace_index(engine);
    let tab_bar_h = state.tab_bar_height;
    draw_occupied_overlays(
        ctx,
        state,
        active_ws,
        tab_bar_h,
        engine,
        pane_rects,
        scale_factor,
    );

    for view in state.child_graph_views.values_mut() {
        if view.visible_until.is_none() {
            view.hide();
        }
    }
    state.explorer_views = explorer_views;
    state.workflow_graph_views = workflow_views;
    state.html_content_insets = html_content_insets;

    // engine의 하위 항목을 빌린 동안 모은 원격 목록 조회를 큐로 옮긴다.
    let requests = state.explorer_views.drain_outbox();
    for (sid, req) in requests {
        let Some(projection) = engine.mirror_projection_token(req.local_ws_id) else {
            continue;
        };
        let Some(target) = crate::runtime::surface_binding::SurfaceBinding::capture(engine, sid)
        else {
            continue;
        };
        state.dispatch_intent(
            crate::intent::Intent::Engine(crate::app::engine_action::EngineAction::ListDirectory {
                request: crate::core::PendingListDirForward {
                    local_ws_id: req.local_ws_id,
                    request_id: req.request_id,
                    dir: req.dir.to_string_lossy().to_string(),
                    consumer: Some(sid),
                },
                projection,
                target: Some(target),
            })
            .from_user_menu("explorer.list_directory"),
        );
    }

    if let Some((sid, act)) = pending_explorer_action {
        apply_explorer_action(state, engine, sid, act);
    }
    // 미리보기 토글·폭은 view 가 바로 바꾸고, 레이아웃 스냅샷에 실리도록 model 에도 남긴다.
    for (sid, preview) in pending_explorer_previews {
        if let Some(target) = crate::runtime::surface_binding::SurfaceBinding::capture(engine, sid)
        {
            state.dispatch_intent(
                crate::intent::Intent::Engine(
                    crate::app::engine_action::EngineAction::ExplorerPreview { target, preview },
                )
                .from_user_context_menu(),
            );
        }
    }

    // 숨김 파일 토글도 view 가 바로 바꾸고 model 에 남겨 레이아웃 스냅샷에 싣는다.
    for (sid, show) in pending_explorer_hidden {
        if let Some(target) = crate::runtime::surface_binding::SurfaceBinding::capture(engine, sid)
        {
            state.dispatch_intent(
                crate::intent::Intent::Engine(
                    crate::app::engine_action::EngineAction::ExplorerHidden { target, show },
                )
                .from_user_context_menu(),
            );
        }
    }

    if let Some(crate::empty_ui::EmptyAction::PowerOn(surface_id)) = pending_empty_action {
        state.dispatch_intent(
            crate::intent::Intent::ConvertSurface {
                surface_id,
                target: crate::intent::ConvertTarget::Power { on: true },
            }
            .from_user_menu("empty_surface_power"),
        );
    } else if let Some(crate::empty_ui::EmptyAction::OpenConvertPopup(sid)) = pending_empty_action {
        // 같은 surface에 이미 열려 있으면 선택만 처음으로 돌린다.
        state.dispatch_intent(
            crate::intent::UiIntent::ReopenPopup(
                crate::adapters::ui::popup::convert::open_request(sid),
            )
            .from_user_menu("empty_surface_convert"),
        );
    }

    infos.retain(|i| {
        i.surface_id
            .is_none_or(|id| !engine.live.suppresses_body_input(id))
    });
    emit_surface_menu_fallback(state, ctx, &infos);
}

/// 비터미널의 보조 버튼 release를 처리한다. 별도 클릭 위젯을 덮지 않아 내부 버튼과 링크를 가리지 않는다.
/// 탐색기가 먼저 만든 메뉴가 있으면 유지한다. 없더라도 탐색기 위에서는 일반 surface 메뉴 대신
/// 현재 폴더의 빈 영역 메뉴를 연다. 그 폴더가 빈 영역 메뉴를 열지 않으면(`ExplorerView::opens_empty_area_menu`,
/// 이번 프레임에 그린 뷰로 판정) 아무 메뉴도 열지 않는다. 좌표는 egui 논리 좌표이며 한 프레임에 메뉴 하나만 선택한다.
fn emit_surface_menu_fallback(
    state: &mut MainViewState,
    ctx: &egui::Context,
    infos: &[EguiPanelInfo],
) {
    if state.dialogs.pending_native_menu.is_some() {
        return;
    }
    let secondary_pos = ctx.input(|i| {
        if i.pointer.secondary_clicked() {
            i.pointer.interact_pos()
        } else {
            None
        }
    });
    let Some(pos) = secondary_pos else { return };
    for info in infos {
        let Some(sid) = info.surface_id else { continue };
        let within = pos.x >= info.logical_x
            && pos.x <= info.logical_x + info.logical_w
            && pos.y >= info.logical_y
            && pos.y <= info.logical_y + info.logical_h;
        if within {
            if info.explorer_cwd.is_some()
                && state
                    .explorer_views
                    .get(sid)
                    .is_some_and(|view| !view.opens_empty_area_menu())
            {
                return;
            }
            state.dialogs.pending_native_menu = Some(match &info.explorer_cwd {
                Some(cwd) => crate::state::PendingNativeMenu::Explorer {
                    surface_id: sid,
                    paths: Vec::new(),
                    cwd: cwd.clone(),
                    single_is_dir: false,
                    x: pos.x,
                    y: pos.y,
                },
                None => crate::state::PendingNativeMenu::Surface {
                    surface_id: sid,
                    x: pos.x,
                    y: pos.y,
                },
            });
            break;
        }
    }
}

/// 모아 둔 탐색기 액션을 원래 surface ID에 적용한다. 패널 변경만 `ExplorerCommand` 로 App에 보내고,
/// 메뉴·오류 표시·새로고침·파일 열기·파일 작업은 여기서 처리한다.
pub(crate) fn apply_explorer_action(
    state: &mut MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    sid: u32,
    act: crate::explorer_ui::ExplorerAction,
) {
    use crate::app::requests::explorer::ExplorerCommand as C;
    use crate::explorer_ui::ExplorerAction as A;
    match act {
        A::OpenFile(path)
            if state
                .explorer_views
                .get(sid)
                .is_some_and(|v| v.is_broken_link(&path)) =>
        {
            // 사라진 파일처럼 보이지 않도록 링크 대상이 없다는 원인을 알린다.
            state.toasts.push(
                crate::i18n::t_fmt("explorer.state.broken_link", &path.display().to_string()),
                crate::adapters::ui::ToastKind::Error,
                crate::adapters::ui::ToastScope::Surface(sid),
            );
        }
        A::OpenFile(path) => {
            // mirror 탐색기의 경로는 원격 파일이다. 식별과 핸들러 선택은 file::dispatch::remote가 맡는다.
            state.dispatch_intent(
                crate::app::command::DomainIntent::DispatchFile {
                    target: crate::file::format::FileTarget::new(path),
                    depth: crate::file::format::DetectDepth::Deep,
                    origin_surface_id: Some(sid),
                    dispatch_origin: crate::file::dispatch::FileDispatchOrigin::User,
                    ignore_size_limit: false,
                    run: None,
                    // 출처 탐색기의 pane 에 연다.
                    result_place: crate::file::dispatch::FileResultPlace::Unbound,
                }
                .from_user_menu("explorer_open_file"),
            );
        }
        A::Ops(op) => state.apply_explorer_ops(engine, sid, op),
        A::Refresh => {
            if let Some(v) = state.explorer_views.get_mut(sid) {
                v.request_refresh();
            }
        }
        A::AddressRejected(why) => {
            state.toasts.push(
                why.message(),
                crate::adapters::ui::ToastKind::Error,
                crate::adapters::ui::ToastScope::Surface(sid),
            );
        }
        A::SetViewMode(m) => {
            dispatch_explorer_command(state, engine, sid, C::ViewMode(m));
            let mode = m.as_str().to_string();
            if engine.settings.general.explorer_view_mode != mode {
                state.dispatch_intent(
                    crate::intent::Intent::PatchSettings(
                        crate::app::engine_action::SettingsPatch::ExplorerMode(mode),
                    )
                    .from_user_menu("explorer.view_mode"),
                );
            }
        }
        A::SetSort(column) => dispatch_explorer_command(state, engine, sid, C::Sort(column)),
        A::Navigate(path) => {
            let recent = path.display().to_string();
            move_explorer(state, engine, sid, C::Navigate(path));
            // 사용자 탐색만 최근 폴더에 기록한다. 에이전트 cwd 변경은 별도 경로다.
            state.recent_files.add(EXPLORER_RECENT_KIND, recent);
        }
        A::GoBack => move_explorer(state, engine, sid, C::Back),
        A::GoForward => move_explorer(state, engine, sid, C::Forward),
        A::GoUp => move_explorer(state, engine, sid, C::Up),
        A::NewTab => move_explorer(state, engine, sid, C::NewTab),
        A::CloseTab(index) => move_explorer(state, engine, sid, C::CloseTab(index)),
        A::SelectTab(index) => move_explorer(state, engine, sid, C::SelectTab(index)),
        A::Create { dir, name, folder } => {
            state.request_explorer_file(
                engine,
                sid,
                crate::app::explorer_files::Operation::Create { dir, name, folder },
                crate::intent::IntentOrigin::User {
                    source: crate::intent::UserSource::Menu("explorer_create"),
                },
            );
        }
        A::MoreMenu { x, y } => {
            state.dialogs.pending_native_menu =
                Some(crate::state::PendingNativeMenu::ExplorerMore {
                    surface_id: sid,
                    x,
                    y,
                });
        }
        A::ContextMenu { target, cwd, x, y } => {
            use crate::explorer_ui::ExplorerMenuTarget as T;
            let (paths, single_is_dir) = match target {
                T::Favorite { path } => {
                    state.dialogs.pending_native_menu =
                        Some(crate::state::PendingNativeMenu::ExplorerFavorite {
                            surface_id: sid,
                            path,
                            x,
                            y,
                        });
                    return;
                }
                T::Empty => (Vec::new(), false),
                T::Single { path, is_dir } => (vec![path], is_dir),
                T::Multi { paths } => (paths, false),
            };
            state.dialogs.pending_native_menu = Some(crate::state::PendingNativeMenu::Explorer {
                surface_id: sid,
                paths,
                cwd,
                single_is_dir,
                x,
                y,
            });
        }
    }
}

/// 폴더나 내부 탭을 바꾸는 명령. 주소창 편집을 취소해 이전 버퍼가 다른 대상에 적용되지 않게 한다.
fn move_explorer(
    state: &mut MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    sid: u32,
    command: crate::app::requests::explorer::ExplorerCommand,
) {
    dispatch_explorer_command(state, engine, sid, command);
    if let Some(v) = state.explorer_views.get_mut(sid) {
        v.cancel_addr_edit();
        // 타입어헤드 버퍼도 같은 이유로 버린다. `sync` 의 재적재 경로만으로는
        // cwd 가 같은 내부 탭 사이 전환이 안 잡힌다.
        v.reset_type_ahead();
    }
}

/// 지금 surface 세대에 묶어 App에 보낸다. surface가 이미 없으면 보내지 않는다.
fn dispatch_explorer_command(
    state: &mut MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    sid: u32,
    command: crate::app::requests::explorer::ExplorerCommand,
) {
    if let Some(target) = crate::runtime::surface_binding::SurfaceBinding::capture(engine, sid) {
        state.dispatch_intent(
            crate::intent::Intent::Engine(crate::app::engine_action::EngineAction::Explorer(
                crate::app::requests::explorer::BoundExplorerCommand::new(target, command),
            ))
            .from_user_context_menu(),
        );
    }
}

/// egui Area와 Frame을 만들고 body의 반환값을 전달한다.
fn draw_panel_frame<R, F>(
    ctx: &egui::Context,
    id: &str,
    info: &EguiPanelInfo,
    margin: i8,
    bg_color: Option<egui::Color32>,
    body: F,
) -> R
where
    F: FnOnce(&mut egui::Ui) -> R,
    R: Default,
{
    let th = theme::theme();
    let bg = bg_color.unwrap_or(th.bg_app().into());
    let mut out: R = R::default();
    egui::Area::new(egui::Id::new(id))
        .fixed_pos(egui::pos2(info.logical_x, info.logical_y))
        .order(egui::Order::Background)
        .show(ctx, |ui| {
            ui.set_min_size(egui::vec2(info.logical_w, info.logical_h));
            ui.set_max_size(egui::vec2(info.logical_w, info.logical_h));
            let panel_rect = ui.max_rect();
            let mut clip_ui = ui.new_child(egui::UiBuilder::new().max_rect(panel_rect));
            clip_ui.set_clip_rect(panel_rect);
            clip_ui.painter().rect_filled(panel_rect, 0.0, bg);
            egui::Frame::new()
                .fill(bg)
                .inner_margin(egui::Margin::same(margin))
                .show(&mut clip_ui, |ui| {
                    out = body(ui);
                });
        });
    out
}

/// 여백 없이 Area만 거는 변형. Empty surface처럼 배경을 직접 칠하는 경우에 사용.
fn draw_panel_frame_no_margin<F>(ctx: &egui::Context, id: &str, info: &EguiPanelInfo, body: F)
where
    F: FnOnce(&mut egui::Ui),
{
    egui::Area::new(egui::Id::new(id))
        .fixed_pos(egui::pos2(info.logical_x, info.logical_y))
        .order(egui::Order::Background)
        .show(ctx, |ui| {
            ui.set_min_size(egui::vec2(info.logical_w, info.logical_h));
            ui.set_max_size(egui::vec2(info.logical_w, info.logical_h));
            let panel_rect = ui.max_rect();
            let mut clip_ui = ui.new_child(egui::UiBuilder::new().max_rect(panel_rect));
            clip_ui.set_clip_rect(panel_rect);
            body(&mut clip_ui);
        });
}

/// soft/hard 점유를 각각 Theme의 해당 색으로 표시한다.
/// 포커스와 관계없이 표시하며 강제 해제 버튼은 hard 점유에만 제공한다.
pub(crate) fn draw_occupied_overlays(
    ctx: &egui::Context,
    state: &mut crate::state::MainViewState,
    active_ws: usize,
    tab_bar_h: tasty_type_geometry::length::PhysicalPx,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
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
                let Some(mark) = crate::adapters::ui::surface_rings::occupancy_mark(engine, r.id)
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
        let painter =
            ctx.layer_painter(crate::adapters::ui::tab_bar::pane_tab_bar_layer(o.pane_id));
        let rect = egui::Rect::from_min_size(egui::pos2(o.x, o.y), egui::vec2(o.w, o.h));
        // 포커스 띠 leaf는 띠 행 아래만 칠한다. 행 안의 링은 띠가 다시 칠한다.
        let painter = match crate::adapters::ui::surface_focus_edge::ring_clip(state, o.sid) {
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
        let clicked = egui::Area::new(egui::Id::new(format!("attach_force_detach_{}", o.sid)))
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
        let clicked = egui::Area::new(egui::Id::new((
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
        let clicked = egui::Area::new(egui::Id::new(("held_view", o.sid, lock.granted_seq)))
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

pub(crate) mod held_document;
#[cfg(test)]
mod menu_fallback_tests;
#[cfg(test)]
mod minimized_tests;

#[cfg(test)]
mod explorer_open_tests {
    /// 탐색기 더블클릭은 mirror 여부와 관계없이 origin surface를 실은 사용자 파일 dispatch가 된다.
    #[test]
    fn an_explorer_open_dispatches_the_file_with_its_origin_on_both_sides() {
        for mirror in [false, true] {
            let (mut state, mut engine_session) = if mirror {
                crate::state::tests::test_mirror_state()
            } else {
                crate::state::tests::test_state()
            };
            let engine = engine_session.borrow_mut();
            let sid = engine
                .workspace_at(0)
                .expect("workspace index is valid")
                .all_surface_ids()[0];
            super::apply_explorer_action(
                &mut state,
                &engine.read(),
                sid,
                crate::explorer_ui::ExplorerAction::OpenFile("/some/doc.md".into()),
            );
            assert_eq!(state.toasts.len(), 0, "mirror={mirror}");
            let intents = state.take_pending_intents();
            assert_eq!(intents.len(), 1, "mirror={mirror}");
            let crate::intent::Intent::Domain(crate::app::command::DomainIntent::DispatchFile {
                origin_surface_id,
                dispatch_origin,
                ..
            }) = &intents[0].body
            else {
                panic!("expected DispatchFile, got {:?}", intents[0].body);
            };
            assert_eq!(*origin_surface_id, Some(sid));
            assert_eq!(
                *dispatch_origin,
                crate::file::dispatch::FileDispatchOrigin::User
            );
            assert!(intents[0].origin.is_user());
        }
    }
}

#[cfg(test)]
mod explorer_command_tests {
    use crate::app::engine_action::EngineAction;
    use crate::app::requests::explorer::ExplorerCommand as C;
    use crate::explorer_ui::{ExplorerAction as A, ExplorerMenuTarget};

    /// 메뉴·새로고침은 화면에서 끝나고, 패널 변경만 원 surface에 묶인 사용자 실행 요청이 된다.
    #[test]
    fn only_panel_changes_leave_the_view_as_bound_explorer_commands() {
        let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(false);
        let engine = session.borrow_mut();
        for act in [
            A::Refresh,
            A::MoreMenu { x: 1.0, y: 2.0 },
            A::ContextMenu {
                target: ExplorerMenuTarget::Empty,
                cwd: root.clone(),
                x: 1.0,
                y: 2.0,
            },
        ] {
            super::apply_explorer_action(&mut state, &engine.read(), sid, act);
        }
        assert!(state.take_pending_intents().is_empty());
        assert!(state.dialogs.pending_native_menu.is_some());

        let sub = root.join("sub");
        for (act, expected) in [
            (A::Navigate(sub.clone()), C::Navigate(sub)),
            (A::GoBack, C::Back),
            (A::GoForward, C::Forward),
            (A::GoUp, C::Up),
            (
                A::SetSort(crate::model::SortColumn::Size),
                C::Sort(crate::model::SortColumn::Size),
            ),
            (A::NewTab, C::NewTab),
            (A::CloseTab(1), C::CloseTab(1)),
            (A::SelectTab(0), C::SelectTab(0)),
        ] {
            super::apply_explorer_action(&mut state, &engine.read(), sid, act);
            let intents = state.take_pending_intents();
            assert_eq!(intents.len(), 1, "{expected:?}");
            let crate::intent::Intent::Engine(EngineAction::Explorer(request)) = &intents[0].body
            else {
                panic!("expected an explorer command, got {:?}", intents[0].body);
            };
            assert_eq!(request.command(), &expected);
            assert_eq!(request.target().surface_id(), sid);
            assert!(request.target().current_in(&engine.read()));
            assert!(intents[0].origin.is_user());
        }
    }
}
