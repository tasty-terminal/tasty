//! surface별 크기·입력·테마·포커스를 플러그인에 보내고 비동기 paint를 받는다.
//! 초기 생성·전체 재전송·무효화 요청도 여기서 처리한다.
//! raw_input은 사용자 입력이며 강제 주입은 debug 전용이다.
//! 물리 화면 좌표를 ppp로 나누어 surface 기준 논리 좌표로 보낸다.

use std::collections::HashSet;

use winit::event::{ElementState, MouseButton};
use winit::keyboard::{Key as WinitKey, KeyCode, NamedKey, PhysicalKey};

use tasty_plugin_protocol::{
    ImeWire, ModifiersWire, PointerButtonWire, RawInputEventWire, RawInputWire,
    SurfaceSetContextParams, ThemeWire,
};

use crate::app::plugins::plugin_display::PluginDisplay;
use crate::model::{PhysicalPx, PhysicalRect};
use crate::plugin_bridge::MeshForwardCommon;
use crate::state::mesh_frames::{MeshButtonRoute, MeshButtonStage, MeshPress, MeshSide};
use crate::state::pointer::pointer_grabs::{EndedPress, Grab};

use super::MainView;
use crate::view::ui::View as _;

pub(super) struct MeshKeyPress {
    surface_id: u32,
    side: MeshSide,
    key: String,
}

/// 숨겨진 surface도 전체 재전송에 마지막 컨텍스트가 필요해 레이아웃에 존재하는 동안 상태를 유지한다.
#[derive(Default)]
pub(crate) struct MeshForwardState {
    /// surface·팝업·배너의 공용 전송 상태.
    common: MeshForwardCommon,
    /// 다음 set_context 에 실어 보낼 누적 입력 이벤트(순서 보존).
    events: Vec<RawInputEventWire>,
    /// 이 surface 의 owning plugin id (첫 forward 시 기록). 비가시 상태에서 full
    /// 재전송 요청을 보낼 때 대상 plugin 을 알기 위해 보관한다.
    plugin_id: Option<String>,
    /// 직전 forward 의 focused 상태. 포커스만 바뀌어도(입력·크기·테마 무변) set_context
    /// 재전송을 트리거하기 위해 추적한다 — markdown 등 focused/unfocused 배경 즉시 전환.
    last_focused: Option<bool>,
    /// SurfaceInvalidated를 받으면 입력 변화 없이도 다음 컨텍스트를 한 번 보낸다.
    invalidated: bool,
    /// 직전 렌더 때 이 surface 의 플러그인이 편집 결과 회신을 약속했는지. 키 시점의 편집 판정이 읽는다.
    pub(super) reports_edit_outcomes: bool,
}

impl MeshForwardState {
    /// 다음 전송에 전체 텍스처 요청을 포함한다.
    pub(crate) fn set_pending_full(&mut self) {
        self.common.pending_full = true;
    }

    /// 플러그인의 변경 알림을 다음 전송에 반영한다.
    pub(crate) fn set_invalidated(&mut self) {
        self.invalidated = true;
    }
}

/// forward 대상 egui-mesh surface 1개의 메타 — set_context 송신 + bootstrap create 용.
struct MeshTarget {
    sid: u32,
    plugin_id: String,
    rect: PhysicalRect,
    kind: &'static str,
    /// 생성 params 의 `file`(예: markdown 경로). bootstrap surface.create 로 plugin 에 전달.
    file: Option<String>,
    display_name: String,
}

impl MainView {
    /// mesh에서 누른 버튼의 뗌을 누른 leaf로 보낸다(로컬·attach). 창의 버튼 처리가 다른 분기보다 먼저 부른다.
    /// 판정과 전달은 [`route_mesh_button`]이 한다. 이 메서드는 조건 없이 그 단계로 넘긴다.
    pub(super) fn forward_recorded_mesh_release(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        button: MouseButton,
        button_state: ElementState,
    ) -> bool {
        self.forward_mesh_button(engine, button, button_state, MeshPass::Recorded)
    }

    /// 위 층·분할선 판정 뒤의 버튼 사건을 포인터 아래 mesh leaf로 보낸다(로컬, 그다음 attach). 분할선 드래그
    /// 중이면 로컬 mesh로 보내지 않는다. 보냈으면 `true`다.
    pub(super) fn try_forward_mesh_button(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        button: MouseButton,
        button_state: ElementState,
    ) -> bool {
        self.forward_mesh_button(engine, button, button_state, MeshPass::Below)
    }

    /// 창 상태로 [`MeshButtonWindow`]를 만들어 [`route_mesh_button`]에 넘기고, 사건을 가져갔으면 다시 그린다.
    fn forward_mesh_button(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        button: MouseButton,
        button_state: ElementState,
        pass: MeshPass,
    ) -> bool {
        let regions = self.mesh_regions(engine);
        let ppp = self.base.gpu.scale_factor().max(f32::EPSILON);
        let modifiers = self.mesh_modifiers();
        let window = MeshButtonWindow {
            regions: &regions,
            presses: &mut self.state.pointer_grabs,
            local: &mut self.egui_mesh,
            attach: &mut self.attach_mesh_input,
            left_mouse_down: &mut self.left_mouse_down,
            cursor: self.cursor_position.map(|p| (p.x as f32, p.y as f32)),
            dragging_divider: self.dragging_divider.is_some(),
            ppp,
            modifiers,
        };
        let taken = route_mesh_button(window, pass, button, is_pressed(button_state));
        if taken {
            self.mark_dirty();
        }
        taken
    }

    /// 끝낸 누름 중 mesh leaf의 것을 그 leaf에서도 끝낸다([`end_mesh_presses`]).
    pub(super) fn end_mesh_presses(&mut self, ended: &[EndedPress]) {
        let modifiers = self.mesh_modifiers();
        let (local, attach) = (&mut self.egui_mesh, &mut self.attach_mesh_input);
        if end_mesh_presses(ended, local, attach, modifiers) {
            self.update_mesh_hover(None);
            self.mark_dirty();
        }
    }

    /// 이번 배치에서 포인터를 받는 mesh 프레임 영역(로컬·attach). 최소화한 surface 는 그리지 않으므로 누름·이동·휠
    /// 대상에서 뺀다. 프레임 요청·컨텍스트 크기는 이 목록을 쓰지 않는다.
    pub(super) fn mesh_regions(
        &self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) -> Vec<crate::state::mesh_frames::MeshFrameRegion> {
        let terminal_rect = self.compute_terminal_rect();
        let mut regions =
            self.state
                .mesh_frame_regions(engine, terminal_rect, self.base.gpu.scale_factor());
        regions.retain(|region| !engine.live.suppresses_body_input(region.id));
        regions
    }

    /// wire에 전달할 색·is_light·UI 배율. 현재 reduced_motion은 포함하지 않는다.
    pub(super) fn mesh_theme_snapshot(
        &self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) -> ThemeWire {
        let theme = crate::theme::theme();
        ThemeWire {
            colors: theme.to_colors(),
            is_light: theme.is_light,
            ui_zoom: engine.settings.appearance.ui_scale_factor(),
        }
    }

    /// 로컬·원격 mesh가 공유하는 modifier 변환.
    pub(super) fn mesh_modifiers(&self) -> ModifiersWire {
        let m = &self.base.state.modifiers;
        let cmd = if cfg!(target_os = "macos") {
            m.super_key()
        } else {
            m.control_key()
        };
        ModifiersWire {
            alt: m.alt_key(),
            ctrl: m.control_key(),
            shift: m.shift_key(),
            mac_cmd: m.super_key(),
            command: cmd,
        }
    }

    /// 화면 물리 좌표를 surface 기준 논리 좌표로 바꾼다.
    pub(super) fn mesh_local_point(&self, rect: PhysicalRect, x: f32, y: f32) -> (f32, f32) {
        local_point(rect, (x, y), self.base.gpu.scale_factor().max(f32::EPSILON))
    }

    /// 포인터 이동을 egui-mesh surface 에 누적(hover/interact_pos 추적용).
    pub(super) fn egui_mesh_push_pointer_moved(
        &mut self,
        surface_id: u32,
        rect: PhysicalRect,
        x: f32,
        y: f32,
    ) {
        let press = MeshPress {
            id: surface_id,
            side: MeshSide::Local,
        };
        let at = self.mesh_local_point(rect, x, y);
        let event = pointer_moved_event(&mut self.state.pointer_grabs, press, at);
        self.egui_mesh
            .entry(surface_id)
            .or_default()
            .events
            .push(event);
    }

    /// 이전 hover 대상에 PointerGone을 누적한다.
    pub(super) fn egui_mesh_push_pointer_gone(&mut self, surface_id: u32) {
        let st = self.egui_mesh.entry(surface_id).or_default();
        st.events.push(RawInputEventWire::PointerGone);
    }

    /// 스크롤 델타(논리 포인트)를 egui-mesh surface 에 누적.
    pub(super) fn egui_mesh_push_scroll(&mut self, surface_id: u32, dx: f32, dy: f32) {
        let st = self.egui_mesh.entry(surface_id).or_default();
        st.events.push(RawInputEventWire::Scroll { x: dx, y: dy });
    }

    /// 플러그인 자체 선택을 복사하도록 Copy 이벤트를 누적한다.
    pub(crate) fn egui_mesh_push_copy(&mut self, surface_id: u32) {
        let st = self.egui_mesh.entry(surface_id).or_default();
        st.events.push(RawInputEventWire::Copy);
    }

    /// 플러그인 편집 요청(`EditRequest`)을 대상의 다음 입력에 붙인다. 팝업은 그 팝업의 다음 렌더 입력,
    /// surface 는 그 surface 의 다음 컨텍스트 전송이다.
    pub(crate) fn queue_plugin_edit_request(
        &mut self,
        target: crate::plugin::manager::PluginCopyTarget,
        wire: RawInputEventWire,
    ) {
        if let crate::plugin::manager::PluginCopyTarget::Surface(sid) = target
            && let Some(remote) = self.attach_mesh_input.get_mut(&sid)
        {
            remote.push_event(wire);
            self.mark_dirty();
            return;
        }
        queue_edit_request(
            &mut self.state.plugin_popup_edit_requests,
            &mut self.egui_mesh,
            target,
            wire,
        );
        self.mark_dirty();
    }

    /// 플러그인이 클립보드를 직접 읽어 붙여넣도록 Paste 이벤트를 누적한다.
    pub(crate) fn egui_mesh_push_paste(&mut self, surface_id: u32) {
        let st = self.egui_mesh.entry(surface_id).or_default();
        st.events.push(RawInputEventWire::Paste);
    }

    /// 이 창이 직전 렌더에 그린 surface 의 플러그인. 그리지 않은 surface 는 없다.
    pub(crate) fn egui_mesh_surface_plugin(&self, surface_id: u32) -> Option<&str> {
        self.egui_mesh.get(&surface_id)?.plugin_id.as_deref()
    }

    /// 포커스된 EguiMeshSurface의 ID. 다른 종류에는 입력을 전달하지 않는다.
    pub(crate) fn focused_egui_mesh_surface_id(
        &self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) -> Option<u32> {
        let sid = self.state.focused_surface_id(engine)?;
        let surface = engine.find_surface_by_id(sid)?;
        surface.mesh().map(|_| sid)
    }

    /// 매핑된 누름은 원래 surface와 egui 이름을 기억한다. 포커스나 자판 배열이 바뀌어도 같은 키를 뗀다.
    pub(super) fn egui_mesh_push_key(&mut self, surface_id: u32, event: &winit::event::KeyEvent) {
        self.press_mesh_key(MeshSide::Local, surface_id, event);
    }

    pub(super) fn press_mesh_key(
        &mut self,
        side: MeshSide,
        surface_id: u32,
        event: &winit::event::KeyEvent,
    ) {
        let Some(ev) = key_wire_event(
            &event.logical_key,
            event.physical_key,
            true,
            event.repeat,
            self.mesh_modifiers(),
        ) else {
            return;
        };
        if let RawInputEventWire::Key { key, .. } = &ev {
            if let Some(previous) = self.mesh_keys.get(&event.physical_key)
                && (previous.side != side
                    || previous.surface_id != surface_id
                    || previous.key != *key)
            {
                self.release_mesh_key(event.physical_key);
            }
            self.mesh_keys.insert(
                event.physical_key,
                MeshKeyPress {
                    surface_id,
                    side,
                    key: key.clone(),
                },
            );
        }
        match side {
            MeshSide::Local => self
                .egui_mesh
                .entry(surface_id)
                .or_default()
                .events
                .push(ev),
            MeshSide::Attach => self.enqueue_attach_key(surface_id, ev),
        }
    }

    pub(super) fn sub_mesh_pair(
        &mut self,
        id: u32,
        key: &tasty_view::key_input::KeyInput,
        remote: bool,
    ) {
        let m = crate::adapters::ui::input::key_class::egui_modifiers(key.modifiers);
        for pressed in [true, false] {
            let mods = tasty_plugin_protocol::ModifiersWire {
                alt: m.alt,
                ctrl: m.ctrl,
                shift: m.shift,
                mac_cmd: m.mac_cmd,
                command: m.command,
            };
            if let Some(ev) = key_wire_event(&key.logical, key.physical, pressed, false, mods) {
                if remote {
                    self.enqueue_attach_key(id, ev);
                } else {
                    self.egui_mesh.entry(id).or_default().events.push(ev);
                }
            }
            if pressed
                && let Some(s) = &key.text
                && tasty_view::terminal_key::should_forward_text(s, m.command || m.ctrl, false)
            {
                if remote {
                    self.attach_mesh_push_text(id, s);
                } else {
                    self.egui_mesh_push_text(id, s);
                }
            }
        }
    }

    pub(super) fn release_mesh_key(&mut self, physical: PhysicalKey) {
        let Some(press) = self.mesh_keys.remove(&physical) else {
            return;
        };
        let event = RawInputEventWire::Key {
            key: press.key,
            pressed: false,
            repeat: false,
            modifiers: self.mesh_modifiers(),
        };
        match press.side {
            MeshSide::Local => {
                if let Some(state) = self.egui_mesh.get_mut(&press.surface_id) {
                    state.events.push(event);
                }
            }
            MeshSide::Attach => {
                if self.attach_mesh_input.contains_key(&press.surface_id) {
                    self.enqueue_attach_key(press.surface_id, event);
                }
            }
        }
        self.mark_dirty();
    }

    pub(super) fn release_mesh_keys(&mut self) {
        for physical in self.mesh_keys.keys().copied().collect::<Vec<_>>() {
            self.release_mesh_key(physical);
        }
    }

    /// 텍스트 입력을 egui-mesh surface 에 누적(Text wire 이벤트). 빈 문자열은 무시.
    pub(super) fn egui_mesh_push_text(&mut self, surface_id: u32, text: &str) {
        if text.is_empty() {
            return;
        }
        let st = self.egui_mesh.entry(surface_id).or_default();
        st.events.push(RawInputEventWire::Text {
            text: text.to_string(),
        });
    }

    /// 조합 중 문자열과 확정 문자열을 플러그인에 전달한다.
    pub(super) fn egui_mesh_push_ime(&mut self, surface_id: u32, event: ImeWire) {
        let st = self.egui_mesh.entry(surface_id).or_default();
        st.events.push(RawInputEventWire::Ime { event });
    }

    /// 이 창의 surface가 무효화됐으면 다음 컨텍스트 전송을 요청한다. 다른 창의 ID는 무시한다.
    pub(crate) fn mark_surface_invalidated(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        surface_id: u32,
    ) -> bool {
        let exists = self
            .state
            .egui_mesh_surfaces_existing(engine)
            .iter()
            .any(|(sid, _)| *sid == surface_id);
        if !exists {
            return false;
        }
        self.egui_mesh
            .entry(surface_id)
            .or_default()
            .set_invalidated();
        true
    }

    /// 활성 workspace 의 egui-mesh surface 들에 렌더 컨텍스트를 forward.
    /// [`MainView::prepare_render_inputs`]가 렌더 준비(`prepare_surface_frame`) 전에 부른다.
    pub(super) fn forward_egui_mesh_context(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        mgr: PluginDisplay<'_>,
    ) {
        let terminal_rect = self.compute_terminal_rect();
        let ppp = self.base.gpu.scale_factor();
        // IME 위치는 입력용이라 선택을 읽고, plugin에 알리는 focused 값은 이 프레임의 키 포커스를 읽는다.
        let focused = self.state.focused_surface_id(engine);
        let key_focus = self.state.frame_key_focus();
        let modifiers = self.mesh_modifiers();
        let current_theme = self.mesh_theme_snapshot(engine);

        let targets: Vec<MeshTarget> = self
            .state
            .mesh_frame_regions(engine, terminal_rect, self.base.gpu.scale_factor())
            .into_iter()
            .filter(|r| r.side == MeshSide::Local)
            .filter_map(|r| {
                let ms = engine.find_surface_by_id(r.id)?.mesh()?;
                Some(MeshTarget {
                    sid: r.id,
                    plugin_id: ms.plugin_id.clone(),
                    rect: r.rect,
                    kind: ms.kind_static,
                    file: ms.file.clone(),
                    display_name: ms.display_name.clone(),
                })
            })
            .collect();

        // 숨겨진 surface 상태도 보존하고 레이아웃에서 사라진 것만 정리한다.
        let existing = self.state.egui_mesh_surfaces_existing(engine);
        let live: HashSet<u32> = existing.iter().map(|e| e.0).collect();
        self.egui_mesh.retain(|sid, _| live.contains(sid));

        let visible: HashSet<u32> = targets.iter().map(|t| t.sid).collect();

        // 포커스가 바뀌면 이전 IME 위치가 남지 않게 매 프레임 새로 채운다.
        self.egui_mesh_ime_cursor_area = None;

        for MeshTarget {
            sid,
            plugin_id,
            rect,
            kind,
            file,
            display_name,
        } in targets
        {
            let w = rect.width.value().round().max(1.0) as u32;
            let h = rect.height.value().round().max(1.0) as u32;
            let geom = (w, h, ppp.to_bits());
            let has_frame = mgr.egui_mesh_frame(sid).is_some();

            let st = self.egui_mesh.entry(sid).or_default();
            st.plugin_id = Some(plugin_id.clone());
            st.reports_edit_outcomes = mgr.supports_edit_outcome(&plugin_id);
            st.common.watch_blank(
                has_frame,
                format_args!("surface {sid} (kind '{kind}', plugin '{plugin_id}')"),
                &plugin_id,
            );
            let is_focused = focused == Some(sid);
            let told = crate::state::focusing::key_focus::told_focused(key_focus, sid);
            // 전송을 생략할 프레임도 IME 위치는 필요하므로 조기 반환 전에 갱신한다.
            if is_focused
                && let Some(ime) = mgr.egui_mesh_frame(sid).and_then(|f| f.ime_cursor.as_ref())
            {
                self.egui_mesh_ime_cursor_area =
                    Some(crate::plugin_bridge::mesh_ime_cursor_area(rect, ime, ppp));
            }
            let geom_changed = st.common.geom_changed(geom);
            let has_input = !st.events.is_empty();
            let need_bootstrap = st.common.need_bootstrap(has_frame)
                || engine
                    .find_surface_by_id(sid)
                    .and_then(|surface| surface.mesh())
                    .is_some_and(|mesh| {
                        mgr.needs_egui_mesh_bootstrap(&plugin_id, &mesh.retirement_binding)
                    });
            let theme_changed = st.common.theme_changed(&current_theme);
            let need_full = st.common.pending_full;
            let focus_changed =
                crate::state::focusing::key_focus::focus_changed(st.last_focused, told);
            let invalidated = st.invalidated;

            if !(geom_changed
                || has_input
                || need_bootstrap
                || theme_changed
                || need_full
                || focus_changed
                || invalidated)
            {
                continue;
            }

            let events = std::mem::take(&mut st.events);
            st.common.record_sent(geom, &current_theme, has_frame);
            st.common.pending_full = false;
            st.last_focused = Some(told);
            st.invalidated = false;

            let params = SurfaceSetContextParams {
                surface_id: sid,
                width_px: w,
                height_px: h,
                pixels_per_point: ppp,
                raw_input: RawInputWire {
                    time: Some(crate::plugin_bridge::mesh_time_now()),
                    focused: told,
                    modifiers,
                    events,
                },
                theme: Some(current_theme.clone()),
                need_full_textures: need_full,
            };
            if let Some(target) =
                crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(engine, sid)
                && let Some(registration) = engine.surface_registry.get_live(kind)
            {
                self.state.dispatch_intent(
                    crate::intent::Intent::Frame(
                        crate::app::frame::frame_effect::InputEffect::LocalMesh {
                            target,
                            plugin: plugin_id,
                            registration: registration.registration(),
                            bootstrap: need_bootstrap.then(|| (kind.into(), file, display_name)),
                            params,
                        }
                        .into(),
                    )
                    .from_user_shortcut("mesh-frame"),
                );
            }
        }

        // 숨겨진 surface의 전체 텍스처 요청은 마지막 영역·테마와 빈 입력으로 보낸다.
        for (sid, st) in self.egui_mesh.iter_mut() {
            if !st.common.pending_full || visible.contains(sid) {
                continue;
            }
            let (Some((w, h, ppp_bits)), Some(plugin_id)) =
                (st.common.last_geom, st.plugin_id.as_ref())
            else {
                st.common.pending_full = false;
                continue;
            };
            st.common.pending_full = false;
            let params = SurfaceSetContextParams {
                surface_id: *sid,
                width_px: w,
                height_px: h,
                pixels_per_point: f32::from_bits(ppp_bits),
                raw_input: RawInputWire {
                    time: Some(crate::plugin_bridge::mesh_time_now()),
                    focused: false,
                    modifiers: ModifiersWire::default(),
                    events: Vec::new(),
                },
                theme: st.common.last_theme.clone(),
                need_full_textures: true,
            };
            if let Some(target) =
                crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(engine, *sid)
                && let Some(kind) = engine.core.find_surface_by_id(*sid)
                && let Some(registration) = engine.surface_registry.get_live(&kind.kind)
            {
                self.state.dispatch_intent(
                    crate::intent::Intent::Frame(
                        crate::app::frame::frame_effect::InputEffect::LocalMesh {
                            target,
                            plugin: plugin_id.clone(),
                            registration: registration.registration(),
                            bootstrap: None,
                            params,
                        }
                        .into(),
                    )
                    .from_user_shortcut("mesh-frame"),
                );
            }
        }
    }
}

/// winit 마우스 버튼 → wire 포인터 버튼. 매핑 불가한 버튼(Back/Forward/Other)은 무시.
/// `pub(super)` — `attach_mesh_input.rs` 재사용.
/// [`MainView::queue_plugin_edit_request`]의 대상 고르기.
fn queue_edit_request(
    popups: &mut Vec<(u64, RawInputEventWire)>,
    surfaces: &mut std::collections::HashMap<u32, MeshForwardState>,
    target: crate::plugin::manager::PluginCopyTarget,
    wire: RawInputEventWire,
) {
    use crate::plugin::manager::PluginCopyTarget;
    match target {
        PluginCopyTarget::Popup(instance) => popups.push((instance, wire)),
        PluginCopyTarget::Surface(surface) => {
            surfaces.entry(surface).or_default().events.push(wire)
        }
    }
}

/// 화면 물리 좌표를 `rect` 기준 논리 좌표로 바꾼다.
fn local_point(rect: PhysicalRect, (x, y): (f32, f32), ppp: f32) -> (f32, f32) {
    let local_x = PhysicalPx(x) - rect.x;
    let local_y = PhysicalPx(y) - rect.y;
    (
        local_x.to_logical(ppp).value(),
        local_y.to_logical(ppp).value(),
    )
}

/// 창 버튼 처리에서 mesh 판정을 부르는 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MeshPass {
    /// 다른 분기보다 먼저. mesh가 기록한 버튼의 뗌만 본다.
    Recorded,
    /// 위 층·분할선 판정 뒤의 나머지 사건.
    Below,
}

/// 창 버튼 사건 하나에 mesh 판정·전달이 쓰는 창 상태. MainView와 시험이 같은 [`route_mesh_button`]을 거친다.
pub(super) struct MeshButtonWindow<'a> {
    pub(super) regions: &'a [crate::state::mesh_frames::MeshFrameRegion],
    pub(super) presses: &'a mut crate::state::pointer::pointer_grabs::PointerGrabs,
    pub(super) local: &'a mut std::collections::HashMap<u32, MeshForwardState>,
    pub(super) attach:
        &'a mut std::collections::HashMap<u32, super::attach_mesh_input::AttachMeshForwardState>,
    pub(super) left_mouse_down: &'a mut bool,
    /// 창 안 포인터(물리 px). 창 밖으로 나갔으면 `None`이다.
    pub(super) cursor: Option<(f32, f32)>,
    pub(super) dragging_divider: bool,
    pub(super) ppp: f32,
    pub(super) modifiers: ModifiersWire,
}

/// 버튼 사건 하나를 mesh 판정([`crate::state::mesh_frames::mesh_button_target`])에 넘기고, 고른 leaf의 입력
/// 큐(로컬 `local`, 원격 `attach`)에 surface 기준 좌표로 넣는다. 창 밖(좌표 없음)에서 보낸 기록된 뗌 뒤에는 같은
/// leaf에 `PointerGone`을 다시 넣는다. 왼쪽 버튼 뗌이면 창의 왼쪽 누름 상태도 끈다. 사건을 가져갔으면 `true`다.
pub(super) fn route_mesh_button(
    w: MeshButtonWindow<'_>,
    pass: MeshPass,
    button: MouseButton,
    pressed: bool,
) -> bool {
    let stage = match pass {
        MeshPass::Recorded => MeshButtonStage::Recorded,
        MeshPass::Below => MeshButtonStage::Below {
            dragging_divider: w.dragging_divider,
        },
    };
    let route = crate::state::mesh_frames::mesh_button_target(
        w.regions, w.presses, stage, button, w.cursor, pressed,
    );
    if matches!(route, MeshButtonRoute::Pass) {
        return false;
    }
    if !pressed && button == MouseButton::Left {
        *w.left_mouse_down = false;
    }
    let (r, (lx, ly), outside) = match route {
        MeshButtonRoute::Send(r, at) => (r, local_point(r.rect, at, w.ppp), false),
        MeshButtonRoute::SendLast(r, last) => (r, last, true),
        MeshButtonRoute::Consume | MeshButtonRoute::Pass => return true,
    };
    let Some(wire) = map_button(button) else {
        return true;
    };
    let press = MeshPress {
        id: r.id,
        side: r.side,
    };
    w.presses.sent(press, (lx, ly));
    let event = RawInputEventWire::PointerButton {
        x: lx,
        y: ly,
        button: wire,
        pressed,
        modifiers: w.modifiers,
    };
    // 창 밖에서 보낸 뗌은 SDK가 그 좌표로 포인터를 안에 둔다. CursorLeft가 보낸 PointerGone을 다시 보낸다.
    // egui 0.31.1은 PointerGone에서 interact_pos를 남기므로 그 패스에는 hover가 한 번 보일 수 있고, plugin의 다음
    // 패스에서 사라진다. 합성 이동으로 interact_pos를 옮기면 같은 패스의 끌기 값이 그 좌표로 바뀐다.
    let gone = outside.then_some(RawInputEventWire::PointerGone);
    for event in std::iter::once(event).chain(gone) {
        match r.side {
            MeshSide::Local => w.local.entry(r.id).or_default().events.push(event),
            MeshSide::Attach => w.attach.entry(r.id).or_default().push_event(event),
        }
    }
    true
}

/// 끝낸 누름 `ended` 가운데 mesh leaf가 받은 것의 뗌을 누른 leaf로 보내고 포인터가 떠났다고 알린다. 뗌은 마지막으로
/// 보낸 좌표에서 나므로 끌던 값이 바뀌지 않는다. 그 앞에 클릭 거리 밖으로 나갔다 돌아오는 이동을 두어 plugin의 egui가
/// 그 뗌을 클릭으로 세지 않는다. egui는 누른 자리에서 거리를 재는데 마지막 좌표는 그 자리에서 클릭 거리까지 떨어져 있을
/// 수 있으므로(더 멀면 이미 클릭이 아니다) 클릭 거리의 두 배보다 멀리 나간다. 다른 버튼의 뗌이 누른 자리를 비웠으면
/// 먼저 다시 누른다. 거리는 egui의 기본 클릭 허용 거리로 정하므로, 그 값을 키운 plugin에서는 클릭으로 셀 수 있다.
/// 보낸 것이 있으면 `true`다.
pub(super) fn end_mesh_presses(
    ended: &[EndedPress],
    local: &mut std::collections::HashMap<u32, MeshForwardState>,
    attach: &mut std::collections::HashMap<u32, super::attach_mesh_input::AttachMeshForwardState>,
    modifiers: ModifiersWire,
) -> bool {
    let away = egui::Options::default().input_options.max_click_dist * 2.0 + 1.0;
    let mut any = false;
    for end in ended {
        let (Grab::Mesh(press), Some((x, y)), Some(button)) =
            (end.grab, end.sent, map_button(end.button))
        else {
            continue;
        };
        any = true;
        let pointer_button = |pressed| RawInputEventWire::PointerButton {
            x,
            y,
            button,
            pressed,
            modifiers,
        };
        let events = [
            RawInputEventWire::PointerMoved { x: x + away, y },
            RawInputEventWire::PointerMoved { x, y },
            pointer_button(false),
            RawInputEventWire::PointerGone,
        ];
        let again = end.origin_gone.then(|| pointer_button(true));
        for event in again.into_iter().chain(events) {
            match press.side {
                MeshSide::Local => local.entry(press.id).or_default().events.push(event),
                MeshSide::Attach => attach.entry(press.id).or_default().push_event(event),
            }
        }
    }
    any
}

/// 누른 채인 leaf로 가는 포인터 이동 사건. 보낸 논리 좌표 `at`을 누름 기록에 남겨 창 밖 뗌이 같은 좌표로 간다.
/// 로컬·attach 이동 전달이 함께 쓴다.
pub(super) fn pointer_moved_event(
    presses: &mut crate::state::pointer::pointer_grabs::PointerGrabs,
    press: MeshPress,
    (x, y): (f32, f32),
) -> RawInputEventWire {
    presses.sent(press, (x, y));
    RawInputEventWire::PointerMoved { x, y }
}

pub(super) fn map_button(button: MouseButton) -> Option<PointerButtonWire> {
    match button {
        MouseButton::Left => Some(PointerButtonWire::Primary),
        MouseButton::Right => Some(PointerButtonWire::Secondary),
        MouseButton::Middle => Some(PointerButtonWire::Middle),
        _ => None,
    }
}

/// `ElementState` → pressed bool 헬퍼 (호출부 가독성).
pub(super) fn is_pressed(state: ElementState) -> bool {
    matches!(state, ElementState::Pressed)
}

/// 매핑 가능한 키를 wire 이벤트로 만든다. egui 키 이름으로 보내 SDK가 복원한다.
pub(super) fn key_wire_event(
    logical: &WinitKey,
    physical: PhysicalKey,
    pressed: bool,
    repeat: bool,
    modifiers: ModifiersWire,
) -> Option<RawInputEventWire> {
    let key = winit_key_to_egui(logical, physical)?;
    Some(RawInputEventWire::Key {
        key: key.name().to_string(),
        pressed,
        repeat,
        modifiers,
    })
}

/// winit 논리/물리 키를 egui `Key` 로 변환한다(egui-winit `key_from_winit_key` +
/// `key_from_key_code` 미러). 논리 키를 우선하고, 비-라틴 레이아웃(예: 한글)에서
/// `Ctrl+A`(select-all)·`Ctrl+화살표` 같은 편집 단축키가 **물리 키 위치**로 매칭되도록
/// 물리 키로 폴백한다(<https://github.com/emilk/egui/issues/3653> 와 동일 근거).
fn winit_key_to_egui(logical: &WinitKey, physical: PhysicalKey) -> Option<egui::Key> {
    let logical = match logical {
        WinitKey::Named(named) => named_key_to_egui(*named),
        WinitKey::Character(s) => egui::Key::from_name(s.as_str()),
        WinitKey::Unidentified(_) | WinitKey::Dead(_) => None,
    };
    let physical = match physical {
        PhysicalKey::Code(code) => keycode_to_egui(code),
        PhysicalKey::Unidentified(_) => None,
    };
    logical.or(physical)
}

/// winit `NamedKey` → egui `Key` (egui-winit `key_from_named_key` 미러).
fn named_key_to_egui(named: NamedKey) -> Option<egui::Key> {
    use egui::Key;
    Some(match named {
        NamedKey::Enter => Key::Enter,
        NamedKey::Tab => Key::Tab,
        NamedKey::ArrowDown => Key::ArrowDown,
        NamedKey::ArrowLeft => Key::ArrowLeft,
        NamedKey::ArrowRight => Key::ArrowRight,
        NamedKey::ArrowUp => Key::ArrowUp,
        NamedKey::End => Key::End,
        NamedKey::Home => Key::Home,
        NamedKey::PageDown => Key::PageDown,
        NamedKey::PageUp => Key::PageUp,
        NamedKey::Backspace => Key::Backspace,
        NamedKey::Delete => Key::Delete,
        NamedKey::Insert => Key::Insert,
        NamedKey::Escape => Key::Escape,
        NamedKey::Cut => Key::Cut,
        NamedKey::Copy => Key::Copy,
        NamedKey::Paste => Key::Paste,
        NamedKey::Space => Key::Space,
        NamedKey::F1 => Key::F1,
        NamedKey::F2 => Key::F2,
        NamedKey::F3 => Key::F3,
        NamedKey::F4 => Key::F4,
        NamedKey::F5 => Key::F5,
        NamedKey::F6 => Key::F6,
        NamedKey::F7 => Key::F7,
        NamedKey::F8 => Key::F8,
        NamedKey::F9 => Key::F9,
        NamedKey::F10 => Key::F10,
        NamedKey::F11 => Key::F11,
        NamedKey::F12 => Key::F12,
        NamedKey::F13 => Key::F13,
        NamedKey::F14 => Key::F14,
        NamedKey::F15 => Key::F15,
        NamedKey::F16 => Key::F16,
        NamedKey::F17 => Key::F17,
        NamedKey::F18 => Key::F18,
        NamedKey::F19 => Key::F19,
        NamedKey::F20 => Key::F20,
        NamedKey::F21 => Key::F21,
        NamedKey::F22 => Key::F22,
        NamedKey::F23 => Key::F23,
        NamedKey::F24 => Key::F24,
        NamedKey::F25 => Key::F25,
        NamedKey::F26 => Key::F26,
        NamedKey::F27 => Key::F27,
        NamedKey::F28 => Key::F28,
        NamedKey::F29 => Key::F29,
        NamedKey::F30 => Key::F30,
        NamedKey::F31 => Key::F31,
        NamedKey::F32 => Key::F32,
        NamedKey::F33 => Key::F33,
        NamedKey::F34 => Key::F34,
        NamedKey::F35 => Key::F35,
        _ => return None,
    })
}

/// winit `KeyCode`(물리 위치) → egui `Key` (egui-winit `key_from_key_code` 미러).
fn keycode_to_egui(code: KeyCode) -> Option<egui::Key> {
    use egui::Key;
    Some(match code {
        KeyCode::ArrowDown => Key::ArrowDown,
        KeyCode::ArrowLeft => Key::ArrowLeft,
        KeyCode::ArrowRight => Key::ArrowRight,
        KeyCode::ArrowUp => Key::ArrowUp,
        KeyCode::Escape => Key::Escape,
        KeyCode::Tab => Key::Tab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Enter | KeyCode::NumpadEnter => Key::Enter,
        KeyCode::Insert => Key::Insert,
        KeyCode::Delete => Key::Delete,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Space => Key::Space,
        KeyCode::Comma => Key::Comma,
        KeyCode::Period => Key::Period,
        KeyCode::Semicolon => Key::Semicolon,
        KeyCode::Backslash => Key::Backslash,
        KeyCode::Slash | KeyCode::NumpadDivide => Key::Slash,
        KeyCode::BracketLeft => Key::OpenBracket,
        KeyCode::BracketRight => Key::CloseBracket,
        KeyCode::Backquote => Key::Backtick,
        KeyCode::Quote => Key::Quote,
        KeyCode::Cut => Key::Cut,
        KeyCode::Copy => Key::Copy,
        KeyCode::Paste => Key::Paste,
        KeyCode::Minus | KeyCode::NumpadSubtract => Key::Minus,
        KeyCode::NumpadAdd => Key::Plus,
        KeyCode::Equal => Key::Equals,
        KeyCode::Digit0 | KeyCode::Numpad0 => Key::Num0,
        KeyCode::Digit1 | KeyCode::Numpad1 => Key::Num1,
        KeyCode::Digit2 | KeyCode::Numpad2 => Key::Num2,
        KeyCode::Digit3 | KeyCode::Numpad3 => Key::Num3,
        KeyCode::Digit4 | KeyCode::Numpad4 => Key::Num4,
        KeyCode::Digit5 | KeyCode::Numpad5 => Key::Num5,
        KeyCode::Digit6 | KeyCode::Numpad6 => Key::Num6,
        KeyCode::Digit7 | KeyCode::Numpad7 => Key::Num7,
        KeyCode::Digit8 | KeyCode::Numpad8 => Key::Num8,
        KeyCode::Digit9 | KeyCode::Numpad9 => Key::Num9,
        KeyCode::KeyA => Key::A,
        KeyCode::KeyB => Key::B,
        KeyCode::KeyC => Key::C,
        KeyCode::KeyD => Key::D,
        KeyCode::KeyE => Key::E,
        KeyCode::KeyF => Key::F,
        KeyCode::KeyG => Key::G,
        KeyCode::KeyH => Key::H,
        KeyCode::KeyI => Key::I,
        KeyCode::KeyJ => Key::J,
        KeyCode::KeyK => Key::K,
        KeyCode::KeyL => Key::L,
        KeyCode::KeyM => Key::M,
        KeyCode::KeyN => Key::N,
        KeyCode::KeyO => Key::O,
        KeyCode::KeyP => Key::P,
        KeyCode::KeyQ => Key::Q,
        KeyCode::KeyR => Key::R,
        KeyCode::KeyS => Key::S,
        KeyCode::KeyT => Key::T,
        KeyCode::KeyU => Key::U,
        KeyCode::KeyV => Key::V,
        KeyCode::KeyW => Key::W,
        KeyCode::KeyX => Key::X,
        KeyCode::KeyY => Key::Y,
        KeyCode::KeyZ => Key::Z,
        KeyCode::F1 => Key::F1,
        KeyCode::F2 => Key::F2,
        KeyCode::F3 => Key::F3,
        KeyCode::F4 => Key::F4,
        KeyCode::F5 => Key::F5,
        KeyCode::F6 => Key::F6,
        KeyCode::F7 => Key::F7,
        KeyCode::F8 => Key::F8,
        KeyCode::F9 => Key::F9,
        KeyCode::F10 => Key::F10,
        KeyCode::F11 => Key::F11,
        KeyCode::F12 => Key::F12,
        KeyCode::F13 => Key::F13,
        KeyCode::F14 => Key::F14,
        KeyCode::F15 => Key::F15,
        KeyCode::F16 => Key::F16,
        KeyCode::F17 => Key::F17,
        KeyCode::F18 => Key::F18,
        KeyCode::F19 => Key::F19,
        KeyCode::F20 => Key::F20,
        KeyCode::F21 => Key::F21,
        KeyCode::F22 => Key::F22,
        KeyCode::F23 => Key::F23,
        KeyCode::F24 => Key::F24,
        KeyCode::F25 => Key::F25,
        KeyCode::F26 => Key::F26,
        KeyCode::F27 => Key::F27,
        KeyCode::F28 => Key::F28,
        KeyCode::F29 => Key::F29,
        KeyCode::F30 => Key::F30,
        KeyCode::F31 => Key::F31,
        KeyCode::F32 => Key::F32,
        KeyCode::F33 => Key::F33,
        KeyCode::F34 => Key::F34,
        KeyCode::F35 => Key::F35,
        _ => return None,
    })
}

impl MainView {
    pub(crate) fn note_mesh_bootstrap(&mut self, boot: crate::app::MeshBootstrap) {
        let crate::app::MeshBootstrap {
            surface,
            plugin,
            width,
            height,
            ppp,
            theme,
            focused,
        } = boot;
        let state = self.egui_mesh.entry(surface).or_default();
        state.plugin_id = Some(plugin);
        state.common.last_geom = Some((width, height, ppp.to_bits()));
        state.common.last_theme = theme;
        state.last_focused = Some(focused);
        state.common.bootstrap_sent = true;
    }
    pub(crate) fn request_mesh_full(&mut self, surface: u32) {
        self.egui_mesh
            .entry(surface)
            .or_default()
            .set_pending_full();
        self.base.state.dirty = true;
    }
}

#[cfg(test)]
#[path = "tests/egui_mesh_button_tests.rs"]
mod button_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::SmolStr;

    /// 편집 요청은 대상 팝업의 입력 줄이나 대상 surface 의 입력에만 붙는다.
    #[test]
    fn an_edit_request_joins_only_its_target_input() {
        use crate::plugin::manager::PluginCopyTarget;
        let wire = |edit_id| RawInputEventWire::EditRequest {
            edit_id,
            edit: tasty_plugin_protocol::EditRequestWire::Copy,
        };
        let mut popups = Vec::new();
        let mut surfaces = std::collections::HashMap::new();
        queue_edit_request(
            &mut popups,
            &mut surfaces,
            PluginCopyTarget::Surface(5),
            wire(1),
        );
        queue_edit_request(
            &mut popups,
            &mut surfaces,
            PluginCopyTarget::Popup(7),
            wire(2),
        );
        assert_eq!(popups, vec![(7, wire(2))]);
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[&5].events, vec![wire(1)]);
    }

    fn phys(code: KeyCode) -> PhysicalKey {
        PhysicalKey::Code(code)
    }

    #[test]
    fn named_keys_map_from_logical() {
        assert_eq!(
            winit_key_to_egui(&WinitKey::Named(NamedKey::Space), phys(KeyCode::Space)),
            Some(egui::Key::Space)
        );
        assert_eq!(
            winit_key_to_egui(
                &WinitKey::Named(NamedKey::Enter),
                PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified)
            ),
            Some(egui::Key::Enter)
        );
    }

    #[test]
    fn latin_char_maps_from_logical() {
        let a: SmolStr = "a".into();
        assert_eq!(
            winit_key_to_egui(&WinitKey::Character(a), phys(KeyCode::KeyA)),
            Some(egui::Key::A)
        );
    }

    #[test]
    fn non_latin_char_falls_back_to_physical() {
        let hangul: SmolStr = "ㅁ".into();
        assert_eq!(
            winit_key_to_egui(&WinitKey::Character(hangul), phys(KeyCode::KeyA)),
            Some(egui::Key::A)
        );
    }

    #[test]
    fn unmappable_key_is_none() {
        let dead: SmolStr = "\u{1}".into();
        assert_eq!(
            winit_key_to_egui(
                &WinitKey::Character(dead),
                PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified)
            ),
            None
        );
    }

    #[test]
    fn key_wire_event_carries_egui_key_name() {
        let mods = ModifiersWire {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let ev = key_wire_event(
            &WinitKey::Character("a".into()),
            phys(KeyCode::KeyA),
            true,
            false,
            mods,
        )
        .expect("mapped");
        match ev {
            RawInputEventWire::Key {
                key,
                pressed,
                repeat,
                modifiers,
            } => {
                assert_eq!(egui::Key::from_name(&key), Some(egui::Key::A));
                assert!(pressed);
                assert!(!repeat);
                assert!(modifiers.ctrl && modifiers.command);
            }
            other => panic!("expected Key wire event, got {other:?}"),
        }
    }

    #[test]
    fn a_key_up_is_never_another_press() {
        let up = key_wire_event(
            &WinitKey::Named(NamedKey::Space),
            phys(KeyCode::Space),
            false,
            false,
            ModifiersWire::default(),
        );
        assert!(
            matches!(up,Some(RawInputEventWire::Key{pressed:false,repeat:false,key,..}) if key==egui::Key::Space.name())
        );
    }

    #[test]
    fn key_wire_event_skips_unmappable() {
        let ev = key_wire_event(
            &WinitKey::Character("\u{1}".into()),
            PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified),
            true,
            false,
            ModifiersWire::default(),
        );
        assert!(ev.is_none());
    }
}
