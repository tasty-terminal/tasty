use winit::window::Window;

use crate::adapters::ui;
use crate::runtime::engine::engine_read::EngineRead;
use crate::settings::EffectiveFont;
use crate::state::MainViewState;
use tasty_font::FontRequest;
use tasty_model::{PhysicalPx, PhysicalRect};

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
    tab_bar_layers: &[egui::LayerId],
    reopen_layers: &[egui::LayerId],
) {
    let Some(banner_layer) = banner_layer else {
        return;
    };
    let status_bar = ui::chrome::status_bar::status_bar_layer_id();
    ctx.set_sublayer(banner_layer, status_bar);
    for &layer in tab_bar_layers {
        ctx.set_sublayer(banner_layer, layer);
    }
    if !reopen_layers.is_empty() {
        // 하위 층끼리는 전체 순서를 따르고, 패스 끝에 함께 올라가는 층끼리는 지금 순서를 지킨다. 그래서 상태 바·탭 바를
        // 한 줄로 이어 세우고 그린 다시 여는 탭 모두를 그 끝에 둔 뒤 올린다. 이 패스에 새로 나타난 탭 바가 함께 올라가도
        // 탭이 위다. 묶음 안의 상태 바·탭 바·탭끼리는 서로 겹치지 않으므로 그 순서는 보이는 결과를 바꾸지 않는다.
        for &reopen in reopen_layers {
            ctx.move_to_top(reopen);
            ctx.set_sublayer(banner_layer, reopen);
        }
        ctx.memory_mut(|memory| {
            let areas = memory.areas_mut();
            let chain: Vec<egui::LayerId> = std::iter::once(status_bar)
                .chain(tab_bar_layers.iter().copied())
                .chain(reopen_layers.iter().copied())
                .collect();
            for pair in chain.windows(2) {
                areas.place_above(pair[1], pair[0]);
            }
        });
    }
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
        plugin_manager: Option<crate::app::plugins::plugin_display::PluginDisplay<'_>>,
        decoded_bodies: &[u64],
    ) -> egui::FullOutput {
        self.egui_ctx.options_mut(|o| {
            o.input_options.line_scroll_speed = engine.settings.general.wheel_line_scroll;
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
            .map(|(id, inst, _, _)| (id, inst))
            .collect();
        let composed_popups = self.composed_popups();
        // egui 내부 패스마다 패스 시작이 고를 창 덮개 후보의 입력. 보임은 이번 프레임 레이아웃으로 판정한다.
        let cover_layout = ui::layout_context::build_layout_context(
            state,
            engine,
            pane_rects,
            terminal_rect,
            scale_factor,
        );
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
                crate::state::pointer::webview_overlay::begin_frame(
                    ctx,
                    &mut state.webview_overlay,
                );
                // 팝업 층보다 먼저 그리는 화면. 창이 이번 프레임 키를 팝업 키 주인에 묶었으면 이 화면들은 그 키를 보지
                // 않는다(팝업이 처리한 Esc 가 탐색기 찾기 입력란 등으로 새지 않는다).
                let surfaces_take_keys = state.surfaces_take_keys();
                let mut tab_bar_layers = Vec::new();
                crate::adapters::ui::popup::key_input::body_keys::with_body_keys(
                    ctx,
                    surfaces_take_keys,
                    || {
                        // 타이틀바를 먼저 등록해 사이드바가 그 아래에서 시작하게 한다.
                        ui::titlebar::draw_titlebar(ctx, state, window, proxy);
                        let plugin_alert = plugin_manager.map_or(0, |m| m.attention_count());
                        ui::draw_ui(ctx, state, engine, scale_factor, plugin_alert);
                        ui::draw_pane_dividers(ctx, dividers, scale_factor);
                        tab_bar_layers = ui::draw_pane_tab_bars(
                            ctx,
                            state,
                            engine,
                            pane_rects,
                            terminal_rect,
                            scale_factor,
                        );
                        // 탭 바가 탭과 높이를 고친 뒤 띠 leaf를 모은다. 링 두 가지와 띠가 이 목록을 함께 읽는다.
                        // attention 링은 층(Middle)으로 쌓이므로 탭 바 뒤에 그려도 순서는 그대로다.
                        ui::overlays::surface_focus_edge::collect(
                            state,
                            engine,
                            pane_rects,
                            scale_factor,
                        );
                        ui::draw_surface_highlights(
                            ctx,
                            state,
                            engine,
                            terminal_rect,
                            scale_factor,
                        );
                        ui::draw_egui_panels(ctx, state, engine, pane_rects, scale_factor);
                        // 탭 바와 점유 테두리 뒤에 그려 대상 rect에서 가장 마지막에 둔다.
                        let move_mark = ui::overlays::move_source::resolve(
                            state.move_slot.get(),
                            &state.navigation,
                            engine,
                            state.active_workspace_index(engine),
                            pane_rects,
                            state.tab_bar_height,
                            Some(&state.layout_previews),
                            scale_factor,
                        );
                        ui::overlays::move_source::draw_move_source_ring(
                            ctx,
                            move_mark,
                            scale_factor,
                        );
                        ui::draw_status_bar(ctx, state, engine, terminal_rect, scale_factor);
                        ui::notices::link_remote_tip::draw(ctx, state, scale_factor);
                    },
                );
                // Publish this pass's plugin geometry before host pointer handling.
                crate::plugin_bridge::popup_scope::sync_plugin_popup_scopes(
                    state,
                    frame_popups.iter().copied(),
                );
                let popup_layout = ui::layout_context::build_layout_context(
                    state,
                    engine,
                    pane_rects,
                    terminal_rect,
                    scale_factor,
                );
                let prepared = crate::plugin_bridge::popup_render::prepare_plugin_popups(
                    ctx,
                    state,
                    plugin_manager,
                    Some(&popup_layout),
                );
                ui::draw_popups_in_layout(
                    ctx,
                    state,
                    engine,
                    &popup_layout,
                    terminal_rect,
                    scale_factor,
                );
                crate::plugin_bridge::popup_render::draw_prepared_plugin_popups(
                    ctx,
                    state,
                    engine,
                    plugin_manager,
                    Some(&popup_layout),
                    prepared,
                );
                // host·plugin 팝업을 모두 그린 뒤 창마다 한 번: 닫힌 인스턴스의 egui 포커스를 놓고 창 하한을 등록한다.
                state
                    .popups
                    .finish_pass_focus(ctx, &state.plugin_drawn_covers);
                // plugin 본문 영역이 정해진 뒤 띠를 칠한다. 쌓임은 층이 정하므로 늦게 칠해도 팝업 아래다.
                ui::overlays::surface_focus_edge::paint(
                    ctx,
                    state,
                    plugin_manager,
                    &composed_popups,
                    scale_factor,
                );
                // 배너 카드가 이번 프레임 자리를 정한 뒤 그린다. 카드와 겹치면 그리지 않는다.
                let reopen_layers =
                    ui::chrome::sidebar::reopen::draw_reopen_tabs(ctx, state, scale_factor);
                enforce_foreground_z_order(
                    ctx,
                    state.banner_layer,
                    &tab_bar_layers,
                    &reopen_layers,
                );
                // 입력 영역 갱신 순서와 별개로 최종 레이어 순서를 명시한다.
                crate::plugin_bridge::banner_render::draw_plugin_banners(
                    ctx,
                    state,
                    engine,
                    plugin_manager,
                );
                ui::notices::drop_overlay::draw_drop_overlay(
                    ctx,
                    state,
                    engine,
                    terminal_rect,
                    scale_factor,
                );
                // attach 대기는 이번 프레임에 그린 배너·검색 막대 아래의 안내 열에서,
                // 그 열에 그린 안내 아래에 잇는다.
                let notice_column = ui::notices::attach_loading::NoticeColumnPlace {
                    top: state.restore_notices.column_top,
                    occupied: state.restore_notices.column,
                };
                ui::notices::attach_loading::draw(
                    ctx,
                    state,
                    engine,
                    terminal_rect,
                    scale_factor,
                    notice_column,
                );

                crate::state::pointer::webview_overlay::end_frame(ctx, &mut state.webview_overlay);
                ui::popup::order_drawn_popups(ctx, state);
                crate::state::pointer::webview_overlay::prepare_paint_job(
                    &mut state.webview_overlay,
                    has_overlay_surface,
                    surface_size,
                    |targets, pages| super::overlay_paint::overlay_shapes(ctx, targets, pages),
                );
                // egui가 프레임마다 커서를 갱신하므로 저장된 창 리사이즈 방향도 여기서 반영한다.
                if let Some(dir) = state.resize_cursor_for_frame() {
                    ctx.set_cursor_icon(ui::titlebar::resize_cursor(dir));
                }
            },
        );
        // 합성 영역을 새로 받아 이번 프레임에 본문을 합성하지 못하는 팝업은 다음 프레임에 그린다.
        if let Some(mgr) = plugin_manager {
            crate::plugin_bridge::popup_scope::redraw_for_undecoded_bodies(
                &self.egui_ctx,
                decoded_bodies,
                &state.plugin_mesh_popup_regions,
                |id| mgr.popup_mesh_frame(id).is_some(),
            );
        }
        output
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

    pub(super) fn apply_terminal_font(&mut self, term_font: &FontRequest) {
        self.renderer
            .update_font(&self.device, &self.queue, term_font);
        self.renderer
            .resize(&self.queue, self.size.width, self.size.height);
        self.last_term_font_sig = term_font_signature(self.renderer.font_request());
        self.layout_resweep_pending = true;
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
        let _theme = crate::theme::pin_theme();
        self.egui_ctx.run_pass(raw_input, ui_fn)
    }

    /// 그리지 않고 넘기는 패스의 텍스처 변경만 반영한다. 다음 패스는 이 변경을 다시 보내지 않는다.
    pub fn skip_egui_textures(&mut self, textures: &mut egui::TexturesDelta) {
        self.keep_egui_textures(textures);
        textures.clear();
    }

    /// Finish an egui frame: tessellate, render, present.
    /// surface를 얻지 못해 present하지 않았으면 `Missed`다.
    pub fn finish_egui_frame(
        &mut self,
        window: &Window,
        mut full_output: egui::FullOutput,
    ) -> tasty_view::window::UiPresent {
        use tasty_view::window::UiPresent;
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

        let output = match self.acquire_sized(screen_descriptor.size_in_pixels) {
            Ok(o) => o,
            Err(_) => {
                // 다음 시도 시각과 기록은 표면의 복구 상태가 맡는다. 크기가 바뀌었으면 다음 프레임을
                // 새 크기로 그린다. 이번 패스의 텍스처 변경은 반영한다.
                self.skip_egui_textures(&mut full_output.textures_delta);
                return UiPresent::Missed;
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
                    depth_slice: None,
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
                multiview_mask: None,
            });
        }
        self.submit_commands(std::iter::once(encoder.finish()));

        for (id, image_delta) in full_output
            .textures_delta
            .set
            .iter()
            .flat_map(|(id, deltas)| deltas.iter().map(move |delta| (id, delta)))
        {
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
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut render_pass = render_pass.forget_lifetime();
            self.egui_renderer
                .render(&mut render_pass, &paint_jobs, &screen_descriptor);
        }
        self.submit_commands(std::iter::once(egui_encoder.finish()));

        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        full_output.textures_delta.clear();

        // 모달·프리셋 창의 캡처도 present 전에 처리한다.
        if let Some(path) = self.pending_screenshot.take() {
            self.capture_frame_to_png(&output.texture, self.size.width, self.size.height, &path);
        }

        self.present_surface(output);
        UiPresent::Shown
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
        self.gpu.egui_ctx.run_pass(raw_input, |ctx| {
            super::ime_field::draw(&mut self.gpu.ime_field, ctx, state, &mut ui)
        })
    }

    fn cuts_and_raw_left(
        &mut self,
    ) -> (
        &mut crate::adapters::ui::popup::key_input::frame_keys::InputCuts,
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
    use tasty_utils::local_path::LocalPathExt as _;

    /// 헤드리스 `egui::Context` 에 지정한 rect 로 interactable Foreground Area 를
    /// 하나 등록한다. `ctx.run_pass(...)` 클로저 안에서 호출해야 한다.
    fn register_area(ctx: &egui::Context, name: &str, rect: egui::Rect) {
        egui::Area::new(egui::Id::unique(name))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .interactable(true)
            .sense(egui::Sense::hover())
            .show(ctx, |ui| {
                ui.allocate_exact_size(rect.size(), egui::Sense::hover());
            });
    }

    fn layer_of(name: &str) -> egui::LayerId {
        egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(name))
    }

    /// 실제 등록 순서인 상태바·탭바→배너로 시작해 정렬 보정이 적용되는지 검사한다.
    #[test]
    fn banner_is_pinned_below_status_bar_and_tab_bar() {
        let ctx = tasty_egui_theme::new_context();
        let status_point = egui::pos2(5.0, 5.0);
        let tab_point = egui::pos2(50.0, 5.0);
        let status_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0));
        let tab_rect = egui::Rect::from_min_size(egui::pos2(45.0, 0.0), egui::vec2(10.0, 10.0));
        let banner_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 10.0));

        ctx.run_pass(Default::default(), |ctx| {
            register_area(ctx, "workspace_status_bar", status_rect);
            register_area(ctx, "pane_tabs_1", tab_rect);
            register_area(ctx, "banner_layer", banner_rect);

            enforce_foreground_z_order(
                ctx,
                Some(layer_of("banner_layer")),
                &[ui::chrome::tab_bar::pane_tab_bar_layer(1)],
                &[],
            );
        })
        .textures_delta
        .clear();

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

    /// 다시 여는 탭은 배너 하위 층 묶음의 맨 위다. 탭 바·상태 바보다 먼저 등록돼도 그 둘과 배너 위에 선다.
    #[test]
    fn the_reopen_tab_stands_above_the_tab_bar_status_bar_and_banner() {
        let ctx = tasty_egui_theme::new_context();
        let point = egui::pos2(5.0, 5.0);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0));
        let reopen = ui::chrome::sidebar::reopen::reopen_layer_id(0);

        ctx.run_pass(Default::default(), |ctx| {
            register_area(ctx, "sidebar_reopen_tab", rect);
            register_area(ctx, "workspace_status_bar", rect);
            register_area(ctx, "pane_tabs_1", rect);
            register_area(ctx, "banner_layer", rect);
            enforce_foreground_z_order(
                ctx,
                Some(layer_of("banner_layer")),
                &[ui::chrome::tab_bar::pane_tab_bar_layer(1)],
                &[ui::chrome::sidebar::reopen::reopen_layer_id(0)],
            );
        })
        .textures_delta
        .clear();
        assert_eq!(reopen, layer_of("sidebar_reopen_tab"));
        assert_eq!(ctx.layer_id_at(point), Some(reopen));

        // 탭을 그리지 않은 프레임에는 묶지 않는다. 탭 바가 맨 위다.
        ctx.run_pass(Default::default(), |ctx| {
            register_area(ctx, "workspace_status_bar", rect);
            register_area(ctx, "pane_tabs_1", rect);
            register_area(ctx, "banner_layer", rect);
            enforce_foreground_z_order(
                ctx,
                Some(layer_of("banner_layer")),
                &[ui::chrome::tab_bar::pane_tab_bar_layer(1)],
                &[],
            );
        })
        .textures_delta
        .clear();
        assert_eq!(ctx.layer_id_at(point), Some(layer_of("pane_tabs_1")));
    }

    /// 탭이 이미 서 있는 동안 새 pane 탭 바나 attach 대기 탭 바가 같은 자리에 처음 나타나도 탭이 위다. 처음 나타난
    /// 층과 탭은 패스 끝에 함께 올라가며 지금 순서를 지킨다.
    #[test]
    fn a_tab_bar_that_appears_under_the_reopen_tab_stays_below_it() {
        let ctx = tasty_egui_theme::new_context();
        let point = egui::pos2(5.0, 5.0);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0));
        let reopen = ui::chrome::sidebar::reopen::reopen_layer_id(0);
        let pending = ui::chrome::tab_bar::pending_pane_tab_bar_layer(9);

        ctx.run_pass(Default::default(), |ctx| {
            register_area(ctx, "workspace_status_bar", rect);
            register_area(ctx, "banner_layer", rect);
            register_area(ctx, "sidebar_reopen_tab", rect);
            enforce_foreground_z_order(
                ctx,
                Some(layer_of("banner_layer")),
                &[],
                &[ui::chrome::sidebar::reopen::reopen_layer_id(0)],
            );
        })
        .textures_delta
        .clear();
        assert_eq!(ctx.layer_id_at(point), Some(reopen));

        for (name, layer) in [
            ("pane_tabs_2", ui::chrome::tab_bar::pane_tab_bar_layer(2)),
            ("pending", pending),
        ] {
            ctx.run_pass(Default::default(), |ctx| {
                register_area(ctx, "workspace_status_bar", rect);
                register_area(ctx, "banner_layer", rect);
                register_area(ctx, "sidebar_reopen_tab", rect);
                egui::Area::new(layer.id)
                    .order(egui::Order::Foreground)
                    .fixed_pos(rect.min)
                    .sense(egui::Sense::hover())
                    .show(ctx, |ui| {
                        ui.allocate_exact_size(rect.size(), egui::Sense::hover());
                    });
                enforce_foreground_z_order(
                    ctx,
                    Some(layer_of("banner_layer")),
                    &[layer],
                    &[ui::chrome::sidebar::reopen::reopen_layer_id(0)],
                );
            })
            .textures_delta
            .clear();
            assert_eq!(ctx.layer_id_at(point), Some(reopen), "{name}");
        }
    }

    /// 오른쪽 변의 사이드바를 `visible`로 두고 실제 프레임 순서(탭 바 → 배너 → 다시 여는 탭 → 층 정렬)로 한 패스를
    /// 그린다. 그린 탭 바 층들을 돌려준다.
    fn bay_pass(
        ctx: &egui::Context,
        state: &mut crate::state::MainViewState,
        read: &crate::runtime::engine::engine_read::EngineRead<'_>,
        terminal: tasty_model::PhysicalRect,
        visible: bool,
    ) -> Vec<egui::LayerId> {
        let screen = egui::vec2(1280.0, 800.0);
        let bars = crate::adapters::ui::chrome::bars::sidebar_on("right");
        state.sidebar_visible = [visible; 2];
        state.bay_layout = ui::chrome::bay::main_layout(
            visible,
            &crate::adapters::ui::chrome::bay::with_bars(&bars),
        );
        state.banner_layer = Some(layer_of("banner_layer"));
        let pane_rects = state.pane_rects(read, state.active_workspace(read), terminal, 1.0);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            ..Default::default()
        };
        let mut layers = Vec::new();
        ctx.run_pass(raw, |ctx| {
            layers = ui::draw_pane_tab_bars(ctx, state, read, &pane_rects, terminal, 1.0);
            let banner = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1.0, 1.0));
            register_area(ctx, "banner_layer", banner);
            let reopen = ui::chrome::sidebar::reopen::draw_reopen_tabs(ctx, state, 1.0);
            enforce_foreground_z_order(ctx, state.banner_layer, &layers, &reopen);
        })
        .textures_delta
        .clear();
        layers
    }

    /// 실제 탭 바 그리기(`draw_pane_tab_bars`)가 attach 대기 pane의 탭 바를 숨긴 오른쪽 사이드바의 다시 여는 탭
    /// 아래에 처음 그려도 탭이 위다. 같은 자리를 사이드바가 보이는 패스(탭을 그리지 않는다)에서 보면 대기 탭 바다.
    #[test]
    fn a_pending_tab_bar_drawn_under_the_right_reopen_tab_stays_below_it() {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let top = crate::theme::theme().titlebar_height.value();
        let terminal = tasty_model::PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(top),
            width: PhysicalPx(1280.0),
            height: PhysicalPx(800.0 - top),
        };
        let ctx = tasty_egui_theme::new_context();
        bay_pass(&ctx, &mut state, &read, terminal, false);
        bay_pass(&ctx, &mut state, &read, terminal, false);
        let tab = state.sidebar_reopen_shown[1].expect("the reopen tab is shown");

        // mirror 장면의 surface는 하나다. 그리기 경로 파일이라 지금 포커스를 읽지 않고 살아 있는 surface에서 고른다.
        let live = read.live_surface_ids();
        assert_eq!(live.len(), 1, "{live:?}");
        let anchor = live.into_iter().next().expect("one live surface");
        let (sender, _queue) = tasty_remote::connection::channel();
        let view = std::sync::Arc::new(());
        state
            .attach_pending
            .begin(
                &read,
                &state.navigation,
                &crate::ipc::stream::StructuralOp::SplitPane {
                    placement: Default::default(),
                    anchor_surface_id: anchor,
                    direction: crate::ipc::stream::SplitAxis::Vertical,
                    surface_kind: "terminal".into(),
                    params: serde_json::json!({}),
                    inherit_cwd: None,
                },
                sender.epoch(),
                std::sync::Arc::downgrade(&view),
                std::time::Instant::now(),
            )
            .expect("the pending split begins");
        let (id, pending, is_pane) = state.pending_regions(&read, terminal, 1.0)[0];
        assert!(is_pane);
        let pending = crate::adapters::ui::to_egui_rect(pending, 1.0);
        assert_eq!(pending.right(), 1280.0, "{pending:?}");

        let layers = bay_pass(&ctx, &mut state, &read, terminal, false);
        let pending_layer = ui::chrome::tab_bar::pending_pane_tab_bar_layer(id.0);
        assert!(layers.contains(&pending_layer), "{layers:?}");
        let strip = egui::Rect::from_min_size(
            pending.min,
            egui::vec2(
                pending.width(),
                state.tab_bar_height.to_logical(1.0).value(),
            ),
        );
        let overlap = tab.intersect(strip);
        assert!(overlap.is_positive(), "{tab:?} and {strip:?}");
        let point = overlap.center();
        assert_eq!(state.sidebar_reopen_shown[1], Some(tab));
        assert_eq!(
            ctx.layer_id_at(point),
            Some(ui::chrome::sidebar::reopen::reopen_layer_id(1))
        );

        bay_pass(&ctx, &mut state, &read, terminal, true);
        assert_eq!(state.sidebar_reopen_shown[1], None);
        assert_eq!(ctx.layer_id_at(point), Some(pending_layer));
    }

    /// 탭은 묶음 안에서만 맨 위다. 배너보다 늦게 연 팝업은 탭이 그 뒤에 처음 나타나도 탭 위에 남는다.
    #[test]
    fn a_popup_opened_after_the_banner_stays_above_the_reopen_tab() {
        let ctx = tasty_egui_theme::new_context();
        let point = egui::pos2(5.0, 5.0);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0));

        ctx.run_pass(Default::default(), |ctx| {
            register_area(ctx, "banner_layer", rect);
            register_area(ctx, "some_popup", rect);
        })
        .textures_delta
        .clear();
        ctx.run_pass(Default::default(), |ctx| {
            register_area(ctx, "banner_layer", rect);
            register_area(ctx, "some_popup", rect);
            register_area(ctx, "sidebar_reopen_tab", rect);
            enforce_foreground_z_order(
                ctx,
                Some(layer_of("banner_layer")),
                &[],
                &[ui::chrome::sidebar::reopen::reopen_layer_id(0)],
            );
        })
        .textures_delta
        .clear();
        assert_eq!(ctx.layer_id_at(point), Some(layer_of("some_popup")));
    }

    /// 정렬 보정을 생략한 대조군에서는 뒤에 등록한 배너가 위에 남는다.
    #[test]
    fn without_enforcement_banner_naturally_ends_up_on_top() {
        let ctx = tasty_egui_theme::new_context();
        let point = egui::pos2(5.0, 5.0);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0));

        ctx.run_pass(Default::default(), |ctx| {
            register_area(ctx, "workspace_status_bar", rect);
            register_area(ctx, "banner_layer", rect);
        })
        .textures_delta
        .clear();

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
        let path = dir.path().join_local("wide.ttf");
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
}

#[cfg(test)]
#[path = "tests/egui_bridge_popup_order_tests.rs"]
mod popup_order_tests;

#[cfg(test)]
#[path = "tests/egui_bridge_cover_floor_tests.rs"]
mod cover_floor_tests;
