use super::*;

/// HTML surface 전체와 활성 surface의 영역을 수집한다. native 호출은 하지 않는다.
/// 활성 surface의 영역은 플랫폼에 넘길 논리 좌표와 egui 툴팁 배치에 쓸 물리 사각형을 함께 돌려준다.
pub(super) fn collect_html_surfaces(
    view: &MainView,
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    scale_factor: f64,
) -> HtmlSurfaces {
    let terminal_rect = view.compute_terminal_rect();

    // Collect all Html surface IDs and their visibility/bounds
    let active_ws = view.state.active_workspace_index(engine);
    let mut active_html: std::collections::HashMap<u32, crate::webview::WebViewBounds> =
        std::collections::HashMap::new();
    let mut active_physical: std::collections::HashMap<u32, crate::model::PhysicalRect> =
        std::collections::HashMap::new();
    let mut active_holes: std::collections::HashMap<u32, Vec<crate::model::PhysicalRect>> =
        std::collections::HashMap::new();
    let mut active_clips: std::collections::HashMap<u32, Vec<crate::model::PhysicalRect>> =
        std::collections::HashMap::new();
    // 포커스를 받지 않는 팝업(복원 안내·단축키 도움말). native 창은 이 부분을 그리지 않고
    // 표시·포커스·bounds는 그대로 둔다.
    // 다시 여는 탭과 그 툴팁, 사이드바가 작업 영역 쪽으로 띄운 툴팁도 WebView 위에 서야 하므로 안내 카드와 같은 구멍을
    // 낸다. 보이게 그린 패스에만 값이 있다.
    let mut notice_cards = crate::adapters::ui::chrome::sidebar::full::webview_notice_cards(
        &view.state,
        scale_factor as f32,
    );
    // Keep the keyed WebView alive. Clip only painted cards, leaving stack gaps interactive.
    notice_cards.extend(
        view.state
            .toasts
            .card_rects()
            .iter()
            .map(|r| r.to_physical(scale_factor as f32)),
    );
    let mut all_html_ids: Vec<u32> = Vec::new();
    let window = view.base.gpu.size();
    let resize_band = view.window_resize_band();

    for (ws_idx, ws) in engine.workspaces().into_iter().enumerate() {
        all_html_ids.extend(ws.all_surface_ids().into_iter().filter(|sid| {
            engine
                .find_surface_by_id(*sid)
                .is_some_and(|surface| hosts_webview(view, surface, *sid))
        }));
        let pane_rects = view
            .state
            .pane_rects(engine, ws, terminal_rect, scale_factor as f32);
        let pane_dividers =
            view.state
                .pane_dividers(engine, ws, terminal_rect, scale_factor as f32);
        for (pane_id, pane_rect) in &pane_rects {
            if let Some(pane) = ws.pane_layout().find_pane(*pane_id) {
                // tab bar 아래 콘텐츠 영역 — 탭 내부 분할(SurfaceGroup)의 leaf rect
                // 는 이 영역을 기준으로 계산한다(`impl_pty` / `focus` 와 동일 유도).
                let content_rect = crate::model::PhysicalRect {
                    x: pane_rect.x,
                    y: pane_rect.y + view.state.tab_bar_height,
                    width: pane_rect.width,
                    height: (pane_rect.height - view.state.tab_bar_height)
                        .max(crate::model::PhysicalPx(1.0)),
                };
                for (tab_idx, tab) in pane.tabs.iter().enumerate() {
                    let Some(_) = tab.layout_if_initialized() else {
                        continue;
                    };
                    // Only visible if: active workspace AND active tab
                    let is_visible =
                        ws_idx == active_ws && tab_idx == view.state.navigation.tab_index(pane);
                    // native WebView가 가리면 안 되는 host 입력 영역: pane·surface 분할선 hit 띠와
                    // 창 가장자리 리사이즈 밴드. 활성 탭에서만 쓴다.
                    let input_zones = if is_visible {
                        let mut dividers = pane_dividers.clone();
                        dividers.extend(view.state.surface_dividers(
                            engine,
                            tab,
                            content_rect,
                            scale_factor as f32,
                        ));
                        crate::state::pointer::webview_edges::host_input_zones(
                            &dividers,
                            crate::model::PhysicalPx(window.width as f32),
                            crate::model::PhysicalPx(window.height as f32),
                            resize_band,
                            scale_factor as f32,
                        )
                    } else {
                        Vec::new()
                    };
                    // 비포커스 leaf에도 native WebView가 필요하므로 탭 전체를 순회한다.
                    for region in view.state.tab_surface_regions(
                        engine,
                        tab,
                        content_rect,
                        scale_factor as f32,
                    ) {
                        let sid = region.id;
                        let leaf_rect = region.rect;
                        let Some(surface) = engine.find_surface_by_id(region.id) else {
                            continue;
                        };
                        if !hosts_webview(view, surface, sid) {
                            continue;
                        }

                        // 최소화한 surface는 활성 표시 집합에서 빠져 native 창을 숨기고, 숨김 전 키 회수 대상이 된다.
                        // 전체 등록(`all_html_ids`)에는 남아 페이지는 그대로 돈다.
                        if is_visible
                            && !engine.live.suppresses_body_input(sid)
                            && !engine.live.display_modes.is_minimized(sid)
                            && !view.state.loading_surface(engine, sid)
                        {
                            // 패널 바깥쪽 변에는 divider 드래그 영역만큼 여백을 둔다.
                            // egui chrome도 같은 여백 안쪽으로 내용을 자른다.
                            let [left, right, bottom] =
                                crate::state::pointer::webview_edges::webview_edge_inset(
                                    leaf_rect,
                                    content_rect,
                                    scale_factor as f32,
                                )
                                .map(|v| v.value() as f64);
                            // 물리 사각형을 만든 뒤 플랫폼 API에 맞는 논리 좌표로 변환한다.
                            // 띠 kind는 포커스 띠 행 아래(정수 물리 px)에서 시작한다. 그리기 전 첫 프레임도 같다.
                            // 띠 행이 본문을 다 쓰면 창을 드러내지 않는다(bounds 목록에서 빠진다).
                            let Some(physical) = page_bounds(
                                leaf_rect,
                                [left, right, bottom],
                                edge_reserved(surface, leaf_rect, scale_factor as f32),
                                view.html_content_top(sid, scale_factor),
                            ) else {
                                continue;
                            };
                            let bounds = crate::webview::WebViewBounds::from_physical(
                                physical,
                                scale_factor,
                            );
                            active_html.insert(sid, bounds);
                            let webview_rect = crate::model::PhysicalRect {
                                x: crate::model::PhysicalPx(physical.x as f32),
                                y: crate::model::PhysicalPx(physical.y as f32),
                                width: crate::model::PhysicalPx(physical.width as f32),
                                height: crate::model::PhysicalPx(physical.height as f32),
                            };
                            // native 창은 물리 px 를 반올림한 정수 사각형에 놓인다(`set_bounds`).
                            // 구멍도 같은 정수 사각형 기준으로 잘라 창 좌표와 한 픽셀도 어긋나지 않게 한다.
                            let px = |v: f64| crate::model::PhysicalPx(v.round() as f32);
                            let window_rect = crate::model::PhysicalRect {
                                x: px(physical.x),
                                y: px(physical.y),
                                width: px(physical.width),
                                height: px(physical.height),
                            };
                            let holes = if page_input_yields_to_band(view, sid) {
                                vec![crate::model::PhysicalRect {
                                    x: crate::model::PhysicalPx(0.0),
                                    y: crate::model::PhysicalPx(0.0),
                                    width: window_rect.width,
                                    height: window_rect.height,
                                }]
                            } else {
                                crate::state::pointer::webview_edges::webview_input_holes(
                                    window_rect,
                                    &input_zones,
                                )
                            };
                            active_holes.insert(sid, holes);
                            active_clips.insert(
                                sid,
                                crate::state::pointer::webview_edges::notice_clip_holes(
                                    window_rect,
                                    &notice_cards,
                                ),
                            );
                            active_physical.insert(sid, webview_rect);
                        }
                    }
                }
            }
        }
    }

    HtmlSurfaces {
        bounds: active_html,
        physical: active_physical,
        holes: active_holes,
        clips: active_clips,
        all_ids: all_html_ids,
    }
}
