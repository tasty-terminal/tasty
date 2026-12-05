use winit::window::Window;

use crate::adapters::ui;
use crate::model::{PhysicalPx, PhysicalRect};
use crate::runtime::engine_read::EngineRead;
use crate::settings::EffectiveFont;
use crate::state::MainViewState;
use tasty_font::FontRequest;

use super::GpuState;

/// 터미널 렌더러에 넘길 글꼴 값. 창을 만들 때와 설정이 바뀌었을 때 모두 이 함수를 거친다.
/// family는 해석하지 않은 원본이다. 해석된 family를 원본과 비교하면 빈 값·monospace의 정규화
/// 때문에 매 프레임 다른 값으로 판단할 수 있다.
pub(super) fn terminal_font_request(font: &EffectiveFont, scale_factor: f32) -> FontRequest {
    FontRequest {
        size: PhysicalPx(font.effective_font_size(scale_factor)),
        family: font.font_family.clone(),
        custom_font_path: font.custom_font_path.clone(),
        line_height: font.line_height,
    }
}

/// 창을 만들 때 저장 설정으로 터미널 글꼴을 구성하고, 구성에 실제로 적용한 값의 서명을 함께
/// 돌려준다. GPU 없이 구성되므로 첫 프레임 전에 저장값이 적용되는지 시험할 수 있다.
pub(super) fn boot_terminal_font(
    appearance: &crate::settings::AppearanceSettings,
    scale_factor: f32,
) -> (tasty_font::FontConfig, String) {
    let request = terminal_font_request(&appearance.effective_terminal_font(), scale_factor);
    let config = tasty_font::FontConfig::from_request(&request);
    let signature = term_font_signature(config.request());
    (config, signature)
}

/// 이 프레임에 터미널 글꼴을 다시 적용해야 하면 그 값을 돌려준다.
pub(super) fn terminal_font_update(
    last_signature: &str,
    appearance: &crate::settings::AppearanceSettings,
    scale_factor: f32,
) -> Option<FontRequest> {
    let request = terminal_font_request(&appearance.effective_terminal_font(), scale_factor);
    (term_font_signature(&request) != last_signature).then_some(request)
}

/// 변경 감지용 서명. 문자열로 비교해 NaN 행간도 같은 값으로 본다.
pub(super) fn term_font_signature(font: &FontRequest) -> String {
    format!(
        "{}|{}|{}|{}",
        font.size.value(),
        font.family,
        font.custom_font_path,
        font.line_height
    )
}

/// 최소화된 창의 크기는 egui 화면으로 쓰지 않고 직전 화면을 유지한다. egui-winit 는 크기 0 만
/// 최소화로 보는데, 장식 없는 창(CSD)은 Windows 에서 최소화 중에도 작업 표시줄 아이콘 크기의
/// client 영역(측정 160x28)을 보고한다. 그 크기로 한 프레임을 그리면 팝업이 그 안으로 줄고 옮겨지며, 제목줄과
/// 여백보다 낮은 콘텐츠 영역이 만들어진다. 복원하면 직전 화면 그대로 이어진다.
pub(crate) fn keep_screen_while_minimized(raw_input: &mut egui::RawInput, minimized: bool) {
    if minimized {
        raw_input.screen_rect = None;
    }
}

/// 같은 Foreground 안에서 배너 < 상태바·탭바 순서를 정한다.
/// move_to_top만 반복하면 등록 순서가 남으므로 set_sublayer로 바로 위에 배치한다.
/// 별도 OS 모달과 다른 Order 영역은 대상이 아니다. 단축키 도움말처럼 포커스를 받지 않는 팝업을
/// 다른 팝업 아래에 두는 일은 팝업 관리자가 한다.
fn enforce_foreground_z_order(
    ctx: &egui::Context,
    banner_layer: Option<egui::LayerId>,
    pane_rects: &[(u32, PhysicalRect)],
) {
    if let Some(banner_layer) = banner_layer {
        ctx.set_sublayer(banner_layer, ui::status_bar::status_bar_layer_id());
        for (pane_id, _) in pane_rects {
            ctx.set_sublayer(banner_layer, ui::tab_bar::pane_tab_bar_layer(*pane_id));
        }
    }
}

/// host·plugin 팝업의 그룹 순서를 set_sublayer로 지정한다. 단순 그리기 호출 순서에 의존하지 않는다.
/// 두 종류가 번갈아 겹치는 개별 순서는 지원하지 않고 그룹 전체를 위·아래로 배치한다.
/// host 그룹은 포커스를 받는 팝업만이다.
///
/// 위 묶음 전체를 아래 묶음의 레이어 하나([`top_lower_popup_layer`])에만 자식으로 건다. egui `end_pass`는
/// sublayer 부모를 HashMap 순서로 처리해 나중에 처리한 부모 뒤에 자식을 붙이므로, 부모가 여럿이면 패스마다
/// 위 묶음이 다른 아래 레이어 뒤에 붙는다. 덮는 팝업은 덮음 막이와 셸 두 레이어라 이 경우가 된다.
fn enforce_host_plugin_popup_z_order(
    ctx: &egui::Context,
    host_popup_layers: &[egui::LayerId],
    plugin_popup_layers: &[egui::LayerId],
    host_popup_on_top: bool,
) {
    let (lower, upper) = if host_popup_on_top {
        (plugin_popup_layers, host_popup_layers)
    } else {
        (host_popup_layers, plugin_popup_layers)
    };
    if upper.is_empty() {
        return;
    }
    let Some(parent) = top_lower_popup_layer(ctx, lower) else {
        return;
    };
    for child in upper {
        ctx.set_sublayer(parent, *child);
    }
}

/// 아래 묶음에서 이번 패스 끝에 맨 위에 올 레이어. 이번 패스까지 쌓인 순서 벡터(`Memory::layer_ids`)에서
/// 가장 뒤의 것이다. 이미 순서에 있는 레이어의 이번 패스 올림 예약은 이 벡터에 보이지 않으므로, 아래 묶음 일부만
/// 올라가는 패스에는 패스 끝 맨 위가 아닐 수 있다. plugin 묶음은 대개 함께 올리지만, 셸 위에 있던 덮음 막이를
/// 셸 아래로 되돌리는 패스(`cover_layers::PassLift`), 접힌 팝업의 보기 버튼 Area가 처음 보이거나 다시 보인
/// 패스, 뒤로·앞으로 버튼으로 막이를 누른 패스(egui가 그 막이만 올린다)에는 일부만 오른다.
/// egui는 순서에 없는 레이어를 순서 있는 레이어를 모두 그린 뒤에 그리므로, 그런 아래 레이어는 위 묶음보다
/// 위에 남는다. 그래서 순서에 없는 아래 레이어는 여기서 묶음 순서대로 `move_to_top`해 순서에 넣고 그중
/// 마지막을 부모로 한다. 이번 패스에 올린 레이어는 순서 끝에 붙어 이미 있던 레이어보다 위다.
fn top_lower_popup_layer(ctx: &egui::Context, lower: &[egui::LayerId]) -> Option<egui::LayerId> {
    let order: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let missing: Vec<egui::LayerId> = lower
        .iter()
        .filter(|l| !order.contains(l))
        .copied()
        .collect();
    if let Some(last) = missing.last() {
        for layer in &missing {
            ctx.move_to_top(*layer);
        }
        return Some(*last);
    }
    lower
        .iter()
        .copied()
        .max_by_key(|l| order.iter().position(|o| o == l))
}

/// 양쪽 팝업 그룹의 최대 z_seq를 비교한다. 한쪽이 없으면 false다.
/// 셸 정렬과 GPU 콘텐츠 합성은 같은 값을 사용한다. 그룹 전체를 정렬하므로
/// host A < plugin B < host C처럼 종류가 섞인 개별 순서를 모두 재현하지는 못한다.
pub(super) fn host_popup_should_render_on_top(
    host_top_z_seq: Option<u64>,
    plugin_top_z_seq: Option<u64>,
) -> bool {
    match (host_top_z_seq, plugin_top_z_seq) {
        (Some(host), Some(plugin)) => host > plugin,
        _ => false,
    }
}

/// 그릴 수 있는 인스턴스만 셸·본문·WebView 오버레이의 합성 순서를 결정한다.
fn visible_host_on_top(
    popups: &ui::popup::PopupManager,
    plugins: Option<crate::app::plugin_display::PluginDisplay<'_>>,
    layout: &ui::LayoutContext,
) -> bool {
    let host = popups.topmost_visible_open(Some(layout)).map(|(_, _, z)| z);
    let plugin = plugins.and_then(|display| {
        display
            .local_popups(popups)
            .filter(|(_, _, scope)| ui::popup::PopupManager::is_scope_visible(scope, Some(layout)))
            .map(|(_, instance, _)| instance.z_seq)
            .max()
    });
    host_popup_should_render_on_top(host, plugin)
}

impl GpuState {
    #[allow(clippy::too_many_arguments)] // reason: frame context 전체 전달
    pub(super) fn run_egui_frame(
        &mut self,
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
        window: &Window,
        pane_rects: &[(u32, PhysicalRect)],
        dividers: &[PhysicalRect],
        terminal_rect: PhysicalRect,
        plugin_manager: Option<crate::app::plugin_display::PluginDisplay<'_>>,
    ) -> (egui::FullOutput, bool) {
        self.egui_ctx.options_mut(|o| {
            o.line_scroll_speed = engine.settings.general.wheel_line_scroll;
        });
        let scale_factor = self.scale_factor;
        let proxy = self.proxy.clone();
        let proxy = &proxy;
        // 직전 동기화가 지원 모드를 골랐으면 그 모드·그림 위치·페이지로 그림을 준비한다. 동기화는 이 그림이
        // present 된 프레임에만 페이지를 드러낸다.
        let has_overlay_surface = self.overlay_surface.is_some();
        let surface_size = [self.size.width, self.size.height];

        // 최소화 중 크기를 잘못 보고하는 것은 Windows 의 장식 없는 창이다. 다른 OS 는 그대로 둔다.
        let minimized = cfg!(windows) && window.is_minimized() == Some(true);
        // 이번 프레임 팝업 본문을 egui 패스 전에 디코드해 띠 구멍과 합성이 같은 clip을 쓰게 한다. 대상은 직전
        // 프레임에 합성 영역을 받은 팝업이다(접힌 팝업·배치되지 않은 팝업은 디코드하지 않는다).
        let frame_popups: Vec<_> = plugin_manager
            .into_iter()
            .flat_map(|mgr| mgr.local_popups(&state.popups))
            .map(|(id, inst, _)| (id, inst))
            .collect();
        let bodies = crate::plugin_bridge::popup_scope::bodies_to_decode(
            &state.plugin_mesh_popup_regions,
            frame_popups.iter().map(|(id, _)| *id),
        );
        if let Some(mgr) = plugin_manager {
            self.prepare_mesh_popups(bodies.iter().copied(), mgr);
        }
        let composed_popups = self.composed_popups();
        // egui 내부 패스마다 패스 시작이 고를 창 덮개 후보의 입력. 보임은 이번 프레임 레이아웃으로 판정한다.
        let cover_layout = ui::layout_context::build_layout_context(
            state,
            engine,
            pane_rects,
            terminal_rect,
            scale_factor,
        );
        let host_popup_on_top = visible_host_on_top(&state.popups, plugin_manager, &cover_layout);
        crate::plugin_bridge::window_covers::prepare(
            state,
            Some(cover_layout),
            frame_popups.iter().copied(),
        );
        let output = self.run_main_pass(
            window,
            state,
            |raw_input| keep_screen_while_minimized(raw_input, minimized),
            |ctx, state| {
                crate::state::webview_overlay::begin_frame(ctx, &mut state.webview_overlay);
                // 팝업 층보다 먼저 그리는 화면. 창이 이번 프레임 키를 팝업 키 주인에 묶었으면 이 화면들은 그 키를 보지
                // 않는다(팝업이 처리한 Esc 가 탐색기 찾기 입력란 등으로 새지 않는다).
                let surfaces_take_keys = state.surfaces_take_keys();
                crate::adapters::ui::popup::body_keys::with_body_keys(
                    ctx,
                    surfaces_take_keys,
                    || {
                        // 타이틀바를 먼저 등록해 사이드바가 그 아래에서 시작하게 한다.
                        ui::titlebar::draw_titlebar(ctx, state, window, proxy);
                        let plugin_alert = plugin_manager.map_or(0, |m| m.attention_count());
                        // 닫힌 대상의 이동 대기 표시와 "이곳으로 이동" 메뉴가 남지 않게 한다.
                        ui::move_source::clear_if_target_closed(engine, &mut state.pending_move);
                        ui::draw_ui(ctx, state, engine, scale_factor, plugin_alert);
                        ui::draw_pane_dividers(ctx, dividers, scale_factor);
                        ui::draw_pane_tab_bars(
                            ctx,
                            state,
                            engine,
                            pane_rects,
                            terminal_rect,
                            scale_factor,
                        );
                        // 탭 바가 탭과 높이를 고친 뒤 띠 leaf를 모은다. 링 두 가지와 띠가 이 목록을 함께 읽는다.
                        // attention 링은 층(Middle)으로 쌓이므로 탭 바 뒤에 그려도 순서는 그대로다.
                        ui::surface_focus_edge::collect(state, engine, pane_rects, scale_factor);
                        ui::draw_surface_highlights(
                            ctx,
                            state,
                            engine,
                            terminal_rect,
                            scale_factor,
                        );
                        ui::draw_egui_panels(ctx, state, engine, pane_rects, scale_factor);
                        // 탭 바와 점유 테두리 뒤에 그려 대상 rect에서 가장 마지막에 둔다.
                        let move_mark = ui::move_source::resolve(
                            state.pending_move,
                            &state.navigation,
                            engine,
                            state.active_workspace_index(engine),
                            pane_rects,
                            state.tab_bar_height,
                            Some(&state.layout_previews),
                            scale_factor,
                        );
                        ui::move_source::draw_move_source_ring(ctx, move_mark, scale_factor);
                        ui::draw_status_bar(ctx, state, engine, terminal_rect, scale_factor);
                        ui::link_remote_tip::draw(ctx, state, scale_factor);
                    },
                );
                // host 팝업을 먼저 그려 같은 프레임의 영역을 plugin hit-test에 전달한다.
                // 반대로 host가 보는 plugin 영역은 직전 프레임 값이다.
                // source_guards::frame_draw_order가 호출 순서를 검사한다.
                crate::plugin_bridge::popup_scope::sync_plugin_popup_scopes(
                    state,
                    frame_popups.iter().copied(),
                );
                let popup_layout =
                    ui::draw_popups(ctx, state, engine, pane_rects, terminal_rect, scale_factor);
                crate::plugin_bridge::popup_render::draw_plugin_popups(
                    ctx,
                    state,
                    engine,
                    plugin_manager,
                    Some(&popup_layout),
                );
                // host·plugin 팝업을 모두 그린 뒤 창마다 한 번: 닫힌 인스턴스의 egui 포커스를 놓고 창 하한을 등록한다.
                state
                    .popups
                    .finish_pass_focus(ctx, &state.plugin_drawn_covers);
                // plugin 본문 영역이 정해진 뒤 띠를 칠한다. 쌓임은 층이 정하므로 늦게 칠해도 팝업 아래다.
                ui::surface_focus_edge::paint(
                    ctx,
                    state,
                    plugin_manager,
                    &composed_popups,
                    host_popup_on_top,
                    scale_factor,
                );
                enforce_foreground_z_order(ctx, state.banner_layer, pane_rects);
                // 입력 영역 갱신 순서와 별개로 최종 레이어 순서를 명시한다.
                enforce_host_plugin_popup_z_order(
                    ctx,
                    &state.popup_layers,
                    &state.plugin_popup_layers,
                    host_popup_on_top,
                );
                crate::plugin_bridge::banner_render::draw_plugin_banners(
                    ctx,
                    state,
                    engine,
                    plugin_manager,
                );
                ui::drop_overlay::draw_drop_overlay(
                    ctx,
                    state,
                    engine,
                    terminal_rect,
                    scale_factor,
                );
                // attach 대기는 이번 프레임에 그린 배너·검색 막대 아래의 안내 열에서,
                // 그 열에 그린 안내 아래에 잇는다.
                let notice_column = ui::attach_loading::NoticeColumnPlace {
                    top: state.restore_notices.column_top,
                    occupied: state.restore_notices.column,
                };
                ui::attach_loading::draw(
                    ctx,
                    state,
                    engine,
                    terminal_rect,
                    scale_factor,
                    notice_column,
                );

                crate::state::webview_overlay::end_frame(ctx, &mut state.webview_overlay);
                crate::state::webview_overlay::prepare_paint_job(
                    &mut state.webview_overlay,
                    has_overlay_surface,
                    surface_size,
                    |targets, pages| {
                        super::overlay_paint::overlay_shapes(ctx, targets, host_popup_on_top, pages)
                    },
                );
                // egui가 프레임마다 커서를 갱신하므로 저장된 창 리사이즈 방향도 여기서 반영한다.
                if let Some(dir) = state.pending_resize_cursor {
                    ctx.set_cursor_icon(ui::titlebar::resize_cursor(dir));
                }
            },
        );
        // 합성 영역을 새로 받아 이번 프레임에 본문을 합성하지 못하는 팝업은 다음 프레임에 그린다.
        if let Some(mgr) = plugin_manager {
            crate::plugin_bridge::popup_scope::redraw_for_undecoded_bodies(
                &self.egui_ctx,
                &bodies,
                &state.plugin_mesh_popup_regions,
                |id| mgr.popup_mesh_frame(id).is_some(),
            );
        }
        (output, host_popup_on_top)
    }

    /// 메인 창의 egui 패스 하나. 패스 하나는 입력 몫 하나다. 창이 끊은 자리 하나(`InputCuts::split_pass`)로 이번
    /// 패스 입력을 나누고, 그 몫의 결속·넘길 Esc·누름 스냅샷을 이 패스에서 쓴 뒤 닫는다
    /// (`MainViewState::close_input_pass`). 그리기가 몫을 읽지 않는 패스(전체화면 무대)도 같은 함수로 열고 닫아,
    /// 끊은 자리와 몫이 늘 하나씩 짝을 이룬다. 메인 창의 egui 패스는 모두 이 함수로 연다.
    pub(super) fn run_main_pass(
        &mut self,
        window: &Window,
        state: &mut MainViewState,
        adjust: impl FnOnce(&mut egui::RawInput),
        ui: impl FnMut(&egui::Context, &mut MainViewState),
    ) -> egui::FullOutput {
        self.set_plugin_paste_target(state.frame_plugin_key_target(None));
        super::input_pass::run_input_pass(&mut MainPass { gpu: self, window }, state, adjust, ui)
    }

    pub(super) fn post_egui_update(
        &mut self,
        engine: &crate::runtime::engine_read::EngineRead<'_>,
        _prev_theme: &str,
    ) {
        // 설정 변경은 App의 SettingsUpdated에서 전달받고, 여기서는 현재 Theme의 스타일을 다시 적용한다.
        tasty_egui_theme::apply_theme_to_egui(&crate::theme::theme(), &self.egui_ctx);

        if let Some(term_font) = terminal_font_update(
            &self.last_term_font_sig,
            &engine.settings.appearance,
            self.scale_factor,
        ) {
            self.renderer
                .update_font(&self.device, &self.queue, &term_font);
            self.renderer
                .resize(&self.queue, self.size.width, self.size.height);
            self.last_term_font_sig = term_font_signature(self.renderer.font_request());
            // 이번 프레임 스윕은 옛 셀 크기로 돌았다. 새 셀 크기로 다음 프레임에 다시 맞춘다.
            self.layout_resweep_pending = true;
        }
    }

    /// Apply the theme to the egui context.
    pub(super) fn apply_theme(ctx: &egui::Context, _theme: &str) {
        tasty_egui_theme::apply_theme_to_egui(&crate::theme::theme(), ctx);
    }

    /// Re-apply the current global `Theme` to this window's egui context.
    /// App settings 적용에서 main과 modal에 같은 스타일을 전달한다.
    pub fn refresh_theme(&self) {
        tasty_egui_theme::apply_theme_to_egui(&crate::theme::theme(), &self.egui_ctx);
    }

    /// Run an egui frame with a custom UI closure.
    pub fn run_egui(
        &self,
        raw_input: egui::RawInput,
        ui_fn: impl FnMut(&egui::Context),
    ) -> egui::FullOutput {
        self.egui_ctx.run(raw_input, ui_fn)
    }

    /// Finish an egui frame: tessellate, render, present.
    /// surface를 얻지 못해 present하지 않았으면 `false`다.
    pub fn finish_egui_frame(&mut self, window: &Window, full_output: egui::FullOutput) -> bool {
        // egui의 비입력 프레임이 창 IME를 끄지 않게 한다.
        self.egui_state.set_allow_ime(false);
        self.apply_egui_output(window, full_output.platform_output);

        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.size.width, self.size.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        let output = match self.acquire_surface() {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!("modal surface error: {e}");
                return false;
            }
        };
        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let th = crate::theme::theme();
        let bg = th.bg_panel().to_float();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("modal_clear"),
            });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("modal_clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: bg[0] as f64,
                            g: bg[1] as f64,
                            b: bg[2] as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
        }
        self.submit_commands(std::iter::once(encoder.finish()));

        for (id, image_delta) in &full_output.textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, image_delta);
        }
        let mut egui_encoder =
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("modal_egui"),
                });
        self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut egui_encoder,
            &paint_jobs,
            &screen_descriptor,
        );
        {
            let render_pass = egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("modal_egui_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let mut render_pass = render_pass.forget_lifetime();
            self.egui_renderer
                .render(&mut render_pass, &paint_jobs, &screen_descriptor);
        }
        self.submit_commands(std::iter::once(egui_encoder.finish()));

        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }

        // 모달·프리셋 창의 캡처도 present 전에 처리한다.
        if let Some(path) = self.pending_screenshot.take() {
            self.capture_frame_to_png(&output.texture, self.size.width, self.size.height, &path);
        }

        self.present_surface(output);
        true
    }
}

/// 메인 창 패스의 주체(`input_pass::run_input_pass`). 입력은 창 egui 입력에서 끊은 자리로 나눠 꺼낸다.
struct MainPass<'a> {
    gpu: &'a mut GpuState,
    window: &'a Window,
}

impl super::input_pass::InputPassHost<MainViewState> for MainPass<'_> {
    fn escape_held(&self) -> bool {
        self.gpu.egui_escape_held()
    }

    fn held_pastes(&mut self) -> &mut super::text_selection::HeldPastes {
        &mut self.gpu.held_pastes
    }

    fn take_input(&mut self) -> egui::RawInput {
        self.gpu.take_pass_input(self.window, true)
    }

    fn egui_ctx(&self) -> &egui::Context {
        &self.gpu.egui_ctx
    }

    fn input_dropped(&mut self) {
        self.gpu.edit_keys.input_dropped();
    }

    fn focus_tag(&self) -> u64 {
        self.gpu.focus_tag()
    }

    fn run(
        &mut self,
        raw_input: egui::RawInput,
        state: &mut MainViewState,
        mut ui: impl FnMut(&egui::Context, &mut MainViewState),
    ) -> egui::FullOutput {
        self.gpu.egui_ctx.run(raw_input, |ctx| ui(ctx, state))
    }

    fn cuts_and_raw_left(
        &mut self,
    ) -> (
        &mut crate::adapters::ui::popup::frame_keys::InputCuts,
        usize,
    ) {
        let raw_left = self.gpu.egui_state.egui_input().events.len();
        (&mut self.gpu.egui_input_cuts, raw_left)
    }
}

#[cfg(test)]
// 테스트는 의도적으로 무시하는 결과가 많아 let _ 사유 검사에서 제외한다.
#[allow(clippy::let_underscore_must_use)]
mod tests {
    use super::*;
    use tasty_type_geometry::length::PhysicalPx;

    /// 헤드리스 `egui::Context` 에 지정한 rect 로 interactable Foreground Area 를
    /// 하나 등록한다. `ctx.run(...)` 클로저 안에서 호출해야 한다.
    fn register_area(ctx: &egui::Context, name: &str, rect: egui::Rect) {
        egui::Area::new(egui::Id::new(name))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .interactable(true)
            .sense(egui::Sense::hover())
            .show(ctx, |ui| {
                ui.allocate_exact_size(rect.size(), egui::Sense::hover());
            });
    }

    fn layer_of(name: &str) -> egui::LayerId {
        egui::LayerId::new(egui::Order::Foreground, egui::Id::new(name))
    }

    fn dummy_pane_rect(pane_id: u32) -> (u32, PhysicalRect) {
        (
            pane_id,
            PhysicalRect {
                x: PhysicalPx(0.0),
                y: PhysicalPx(0.0),
                width: PhysicalPx(10.0),
                height: PhysicalPx(10.0),
            },
        )
    }

    /// 실제 등록 순서인 상태바·탭바→배너로 시작해 정렬 보정이 적용되는지 검사한다.
    #[test]
    fn banner_is_pinned_below_status_bar_and_tab_bar() {
        let ctx = egui::Context::default();
        let status_point = egui::pos2(5.0, 5.0);
        let tab_point = egui::pos2(50.0, 5.0);
        let status_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0));
        let tab_rect = egui::Rect::from_min_size(egui::pos2(45.0, 0.0), egui::vec2(10.0, 10.0));
        let banner_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 10.0));

        let _ = ctx.run(Default::default(), |ctx| {
            register_area(ctx, "workspace_status_bar", status_rect);
            register_area(ctx, "pane_tabs_1", tab_rect);
            register_area(ctx, "banner_layer", banner_rect);

            enforce_foreground_z_order(ctx, Some(layer_of("banner_layer")), &[dummy_pane_rect(1)]);
        });

        assert_eq!(
            ctx.layer_id_at(status_point),
            Some(layer_of("workspace_status_bar")),
            "status_bar 가 banner 위에 그려져야 한다"
        );
        assert_eq!(
            ctx.layer_id_at(tab_point),
            Some(layer_of("pane_tabs_1")),
            "tab_bar 가 banner 위에 그려져야 한다"
        );
    }

    /// 정렬 보정을 생략한 대조군에서는 뒤에 등록한 배너가 위에 남는다.
    #[test]
    fn without_enforcement_banner_naturally_ends_up_on_top() {
        let ctx = egui::Context::default();
        let point = egui::pos2(5.0, 5.0);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0));

        let _ = ctx.run(Default::default(), |ctx| {
            register_area(ctx, "workspace_status_bar", rect);
            register_area(ctx, "banner_layer", rect);
        });

        assert_eq!(
            ctx.layer_id_at(point),
            Some(layer_of("banner_layer")),
            "강제 없이는 나중에 등록된 banner 가 위에 그려진다(수정 전 버그 재현)"
        );
    }

    fn base_font() -> EffectiveFont {
        EffectiveFont {
            font_family: String::new(),
            font_size: 14.0,
            custom_font_path: String::new(),
            line_height: 1.0,
            font_scale_mode: "auto".to_string(),
        }
    }

    fn sig(font: &EffectiveFont) -> String {
        term_font_signature(&terminal_font_request(font, 1.0))
    }

    /// 창을 만들 때 쓰는 값 묶음이 저장한 파일과 행간을 담는다. 빠지면 재시작과 새 창에서
    /// 저장값이 적용되지 않는다.
    #[test]
    fn request_carries_every_saved_value() {
        let mut f = base_font();
        f.font_family = "Hack".into();
        f.custom_font_path = "/tmp/x.ttf".into();
        f.line_height = 1.5;
        let request = terminal_font_request(&f, 2.0);
        assert_eq!(request.size, PhysicalPx(28.0));
        assert_eq!(request.family, "Hack");
        assert_eq!(request.custom_font_path, "/tmp/x.ttf");
        assert_eq!(request.line_height, 1.5);
    }

    /// family는 원본을 유지한다. 해석된 이름을 넣으면 빈 값이 매 프레임 재적용을 일으킨다.
    #[test]
    fn request_keeps_the_family_unresolved() {
        assert_eq!(terminal_font_request(&base_font(), 1.0).family, "");
    }

    /// 묶음 D2Coding 의 unitsPerEm 을 절반으로 줄여 칸 폭이 14가 되는 파일. 시스템 글꼴과 겹치지
    /// 않도록 family 이름도 바꾼다.
    fn wide_renamed_font() -> Vec<u8> {
        let mut font = tasty_font::D2CODING_REGULAR_TTF.to_vec();
        let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
        let table = |font: &[u8], tag: &[u8; 4]| {
            let r = (0..tables)
                .map(|i| 12 + 16 * i)
                .find(|&r| &font[r..r + 4] == tag)
                .unwrap();
            let word =
                |at: usize| u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) as usize;
            (word(r + 8), word(r + 12))
        };
        let (head, _) = table(&font, b"head");
        let units = u16::from_be_bytes([font[head + 18], font[head + 19]]);
        font[head + 18..head + 20].copy_from_slice(&(units / 2).to_be_bytes());
        let (name, len) = table(&font, b"name");
        let from: Vec<u8> = "D2Coding"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let to: Vec<u8> = "D2Codinh"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        for start in name..name + len - from.len() {
            if font[start..start + from.len()] == from[..] {
                font[start..start + to.len()].copy_from_slice(&to);
            }
        }
        font
    }

    /// 저장 설정으로 창을 만들면 custom 파일과 줄 높이가 첫 프레임 전에 적용되고, 첫 프레임은
    /// 글꼴을 다시 적용하지 않는다(`terminal_font_updates == 0`과 같은 판정).
    #[test]
    fn a_new_window_applies_the_saved_font_before_the_first_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.ttf");
        std::fs::write(&path, wide_renamed_font()).unwrap();
        let saved = format!(
            "[default_font]\nfont_family = \"D2Codinh ligature\"\ncustom_font_path = {:?}\nline_height = 1.5\n",
            path.display().to_string()
        );
        let appearance: crate::settings::AppearanceSettings = toml::from_str(&saved).unwrap();
        let (config, signature) = boot_terminal_font(&appearance, 1.0);
        assert_eq!(config.metrics.cell_height, 21.0);
        assert_eq!(config.metrics.cell_width, 14.0);
        assert_eq!(signature, term_font_signature(config.request()));
        assert!(terminal_font_update(&signature, &appearance, 1.0).is_none());
    }

    #[test]
    fn signature_stable_for_identical_input() {
        let f = base_font();
        assert_eq!(sig(&f), sig(&f));
    }

    #[test]
    fn signature_differs_when_family_changes() {
        let a = base_font();
        let mut b = base_font();
        b.font_family = "Hack".into();
        assert_ne!(sig(&a), sig(&b));
    }

    #[test]
    fn signature_differs_when_custom_font_path_changes() {
        let a = base_font();
        let mut b = base_font();
        b.custom_font_path = "/tmp/x.ttf".into();
        assert_ne!(sig(&a), sig(&b));
    }

    #[test]
    fn signature_differs_when_line_height_changes() {
        let a = base_font();
        let mut b = base_font();
        b.line_height = 1.25;
        assert_ne!(sig(&a), sig(&b));
    }

    #[test]
    fn signature_differs_when_effective_size_changes() {
        let f = base_font();
        assert_ne!(
            term_font_signature(&terminal_font_request(&f, 1.0)),
            term_font_signature(&terminal_font_request(&f, 2.0))
        );
    }

    /// 나중에 연 host 팝업이 plugin 팝업보다 위에 온다.
    #[test]
    fn host_popup_on_top_when_host_z_seq_is_higher() {
        assert!(host_popup_should_render_on_top(Some(2), Some(1)));
    }

    #[test]
    fn plugin_popup_stays_on_top_when_plugin_z_seq_is_higher() {
        assert!(!host_popup_should_render_on_top(Some(1), Some(2)));
    }

    #[test]
    fn no_contention_when_only_one_kind_open() {
        assert!(!host_popup_should_render_on_top(Some(5), None));
        assert!(!host_popup_should_render_on_top(None, Some(5)));
        assert!(!host_popup_should_render_on_top(None, None));
    }
}

#[cfg(test)]
#[path = "egui_bridge_popup_order_tests.rs"]
mod popup_order_tests;

#[cfg(test)]
#[path = "egui_bridge_cover_floor_tests.rs"]
mod cover_floor_tests;
