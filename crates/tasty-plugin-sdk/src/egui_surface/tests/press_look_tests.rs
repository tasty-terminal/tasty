//! 공용 Button 의 Space·Enter 눌림 표시를 pane(누름만 보는 문맥)과 popup(뗌까지 보는 문맥) 경로로 그려 본다. 판정은 보낸 mesh 를
//! decode 한 정점 색(button-overlay-active)과 클릭 횟수다.

use std::cell::Cell;

use egui::epaint::Primitive;
use tasty_plugin_protocol::mesh_wire::decode_paint;
use tasty_plugin_protocol::{
    ModifiersWire, PopupSetContextParams, RawInputEventWire, RawInputWire, SurfaceSetContextParams,
};

use super::{EguiMeshPopup, EguiMeshSurface};

fn theme() -> tasty_type_appearance::theme::Theme {
    tasty_themes::mocha_fallback()
}

fn key(name: &str, pressed: bool) -> RawInputEventWire {
    RawInputEventWire::Key {
        key: name.into(),
        pressed,
        repeat: false,
        modifiers: ModifiersWire::default(),
    }
}

fn raw(events: Vec<RawInputEventWire>) -> RawInputWire {
    RawInputWire {
        events,
        focused: true,
        ..Default::default()
    }
}

fn surface_params(events: Vec<RawInputEventWire>) -> SurfaceSetContextParams {
    SurfaceSetContextParams {
        surface_id: 1,
        width_px: 320,
        height_px: 200,
        pixels_per_point: 1.0,
        raw_input: raw(events),
        theme: None,
        need_full_textures: false,
    }
}

fn popup_params(events: Vec<RawInputEventWire>) -> PopupSetContextParams {
    PopupSetContextParams {
        instance_id: 1,
        width_px: 320,
        height_px: 200,
        pixels_per_point: 1.0,
        raw_input: raw(events),
        theme: None,
        need_full_textures: false,
    }
}

/// 첫 패스에 포커스를 받는 Primary 버튼 하나. 클릭마다 `clicks` 를 센다.
struct Ui<'a> {
    theme: tasty_type_appearance::theme::Theme,
    first: Cell<bool>,
    clicks: &'a Cell<u32>,
    /// 그린 뒤 같은 패스에서 소비할 키. 플러그인이 `consume_key` 로 키를 가져가는 경우다.
    consume: Option<egui::Key>,
}

impl<'a> Ui<'a> {
    fn new(clicks: &'a Cell<u32>) -> Self {
        Self {
            theme: theme(),
            first: Cell::new(true),
            clicks,
            consume: None,
        }
    }

    fn draw(&self, ctx: &egui::Context) {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let resp = tasty_ui_widgets::Button::new("Run")
                    .request_focus(self.first.replace(false))
                    .show(ui, &self.theme);
                if resp.clicked() {
                    self.clicks.set(self.clicks.get() + 1);
                }
            })
        });
        if let Some(key) = self.consume {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        }
    }
}

/// 보낸 frame 에 눌림 덮개 색 정점이 있는지. 보내지 않은 frame(`None`, 출력 같음)은 직전 frame 이 화면에 남는다.
struct Shown {
    overlay: egui::Color32,
    last: bool,
}

impl Shown {
    fn new() -> Self {
        Self {
            overlay: theme().button_overlay_active().to_egui_premultiplied(),
            last: false,
        }
    }

    fn after(&mut self, frame: Option<super::MeshFrame>) -> bool {
        if let Some(frame) = frame {
            let mut decoded = decode_paint(&frame.bytes).expect("decode mesh");
            decoded.textures_delta.clear();
            self.last = decoded.primitives.iter().any(|p| match &p.primitive {
                Primitive::Mesh(m) => m.vertices.iter().any(|v| v.color == self.overlay),
                Primitive::Callback(_) => false,
            });
        }
        self.last
    }
}

/// 누른 frame 뒤의 다음 frame. host 는 egui 가 요청한 재그리기를 `SurfaceInvalidated` 로 받아 사건 없는
/// `set_context` 를 보내고(`run_frame`), plugin 이 직접 다시 그리면 `repaint_last` 다.
#[derive(Clone, Copy, Debug)]
enum Next {
    SetContext,
    RepaintLast,
}

/// pane surface 의 눌림 표시는 뗌을 기다리지 않는다. Space·Enter 누름의 눌림 표시는 누른 frame 에만 있고, egui 가 요청한
/// 다음 frame(사건 없음)에 풀린다. 클릭은 한 번이다.
#[test]
fn a_pane_button_press_look_ends_on_the_next_frame_without_a_release() {
    for name in ["Space", "Enter"] {
        for next in [Next::SetContext, Next::RepaintLast] {
            let clicks = Cell::new(0);
            let ui = Ui::new(&clicks);
            let mut surface = EguiMeshSurface::new(1);
            let mut shown = Shown::new();
            let looks = [
                shown.after(surface.run_frame_inner(&surface_params(Vec::new()), |c| ui.draw(c))),
                shown.after(
                    surface.run_frame_inner(&surface_params(vec![key(name, true)]), |c| ui.draw(c)),
                ),
                {
                    assert!(
                        surface.core.pending_self_repaint().is_some(),
                        "{name}: 누른 frame 뒤 egui 가 다음 frame 을 요청한다"
                    );
                    shown.after(match next {
                        Next::SetContext => {
                            surface.run_frame_inner(&surface_params(Vec::new()), |c| ui.draw(c))
                        }
                        Next::RepaintLast => surface.repaint_last_frame(|c| ui.draw(c)),
                    })
                },
            ];
            assert_eq!(looks, [false, true, false], "{name} {next:?}");
            assert_eq!(clicks.get(), 1, "{name} {next:?}");
        }
    }
}

/// popup 은 뗌을 받는다. 눌림 표시는 누른 뒤 사건 없는 frame 에도 남고 뗌 frame 에 풀린다(지금 동작). 클릭은 한 번이다.
#[test]
fn a_popup_button_press_look_lasts_until_the_release() {
    for name in ["Space", "Enter"] {
        let clicks = Cell::new(0);
        let ui = Ui::new(&clicks);
        let mut popup = EguiMeshPopup::new(1);
        let mut shown = Shown::new();
        let looks = [
            shown.after(popup.run_frame_inner(&popup_params(Vec::new()), |c| ui.draw(c))),
            shown
                .after(popup.run_frame_inner(&popup_params(vec![key(name, true)]), |c| ui.draw(c))),
            shown.after(popup.run_frame_inner(&popup_params(Vec::new()), |c| ui.draw(c))),
            shown.after(
                popup.run_frame_inner(&popup_params(vec![key(name, false)]), |c| ui.draw(c)),
            ),
            shown.after(popup.run_frame_inner(&popup_params(Vec::new()), |c| ui.draw(c))),
        ];
        assert_eq!(looks, [false, true, true, false, false], "{name}");
        assert_eq!(clicks.get(), 1, "{name}");
    }
}

/// 플러그인이 Button 을 그린 뒤 같은 패스에서 그 키를 `consume_key` 로 가져가면 egui 는 남은 사건이 없어
/// 다음 frame 을 요청하지 않는다. 유휴 pane 에서도 Button 이 즉시 다음 frame 을 요청하고, 그 frame 에 눌림
/// 표시가 풀린다.
#[test]
fn a_pane_button_press_look_ends_even_when_the_plugin_consumes_the_key() {
    for (name, egui_key) in [("Enter", egui::Key::Enter), ("Space", egui::Key::Space)] {
        let clicks = Cell::new(0);
        let mut ui = Ui::new(&clicks);
        ui.consume = Some(egui_key);
        let mut surface = EguiMeshSurface::new(1);
        let mut shown = Shown::new();
        let mut idle = false;
        for _ in 0..64 {
            shown.after(surface.run_frame_inner(&surface_params(Vec::new()), |c| ui.draw(c)));
            if surface.core.pending_self_repaint().is_none() {
                idle = true;
                break;
            }
        }
        assert!(idle, "{name}: 누르기 전에 pane 이 유휴가 된다");
        assert!(!shown.last, "{name}: 누르기 전에는 눌림 표시가 없다");
        let pressed = shown
            .after(surface.run_frame_inner(&surface_params(vec![key(name, true)]), |c| ui.draw(c)));
        assert!(pressed, "{name}: 누른 frame 에 눌림 표시가 있다");
        assert_eq!(
            surface.core.pending_self_repaint(),
            Some(std::time::Duration::ZERO),
            "{name}: 키를 소비해도 누른 frame 뒤 다음 frame 을 즉시 요청한다"
        );
        let next =
            shown.after(surface.run_frame_inner(&surface_params(Vec::new()), |c| ui.draw(c)));
        assert!(!next, "{name}: 다음 frame 에 눌림 표시가 풀린다");
        assert_eq!(clicks.get(), 1, "{name}");
    }
}
