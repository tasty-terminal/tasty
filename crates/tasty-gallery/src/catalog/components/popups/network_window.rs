//! gallery/overlays-windows/network-window.jsx. 실제 호스트의 네트워크에 접근하지 않는다.
mod copy;
mod frames;
mod live;
mod sample;
#[cfg(test)]
mod tests;

use crate::catalog::components::chrome::tools_menu;
use crate::catalog::layouts_bars_band::view;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::{t, translated_languages};
use copy::copy;
use egui::{Align, Key, Layout, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, vec2};
pub use frames::{draw_configure, draw_header, draw_nodes, draw_resources, draw_window};
use sample::*;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize, MenuBody, MenuMark, network::*};

#[derive(Default, Clone, Copy)]
enum Size {
    #[default]
    Full,
    Minimum,
    Narrow,
    Header,
    SmallHeader,
}
impl Size {
    fn size(self, t: &Theme) -> Vec2 {
        let w = t.network_window_width();
        let h = t.network_window_height();
        let (w, h) = match self {
            Self::Full => (w, h),
            Self::Minimum => (t.network_window_min_width(), t.network_window_min_height()),
            Self::Narrow => (t.narrow_window_specimen_width(), h),
            Self::Header => (w, t.network_header_specimen_height()),
            Self::SmallHeader => (
                t.network_header_specimen_narrow_width(),
                t.network_header_specimen_height(),
            ),
        };
        vec2(w.value(), h.value())
    }
}
#[derive(Default, Clone, Copy)]
struct Win<'a> {
    size: Size,
    lang: Option<&'a str>,
    tab: NetworkTab,
    selected: Option<&'a str>,
    status: Status,
    view: MapView,
    preview: NetworkPreview<'a>,
    os_close: bool,
    drilled: bool,
    invalid: bool,
}
impl<'a> Win<'a> {
    fn selected(id: &'a str) -> Self {
        Self {
            selected: Some(id),
            ..Default::default()
        }
    }
    fn draw(self, ui: &mut Ui, t: &Theme, sample: &Sample) {
        let mut state = NetworkWindowState::default();
        state.tab = self.tab;
        state.view = self.view;
        state.selected = self.selected.map(String::from);
        state.drilled = self.drilled;
        if self.invalid {
            state.fields = ["601".into(), "63".into()];
        }
        let outer = self.size.size(t) + Vec2::splat(t.border_width.value() * 2.);
        let (slot, _) = ui.allocate_exact_size(outer, Sense::hover());
        if !ui.is_rect_visible(slot) {
            return;
        }
        let mut u = ui.new_child(UiBuilder::new().id_salt(ui.next_auto_id()).max_rect(slot));
        u.shrink_clip_rect(slot);
        freeze(&mut u);
        let rect = if matches!(self.size, Size::Header | Size::SmallHeader) {
            slot.with_max_y(slot.top() + t.network_window_height().value())
        } else {
            slot
        };
        self.paint(&mut u, t, rect, sample, &mut state, true);
    }
    fn paint(
        self,
        ui: &mut Ui,
        t: &Theme,
        outer: Rect,
        sample: &Sample,
        state: &mut NetworkWindowState,
        still: bool,
    ) -> NetworkWindowOutput {
        let reach = sample.variant(self.status);
        let border = t.border_width.value();
        let v = NetworkWindow {
            copy: copy(self.lang),
            graph: &sample.graph,
            reach: reach.as_ref(),
            budgets: &sample.budgets,
            role: sample.role,
            read: &sample.read,
            running: sample.run.as_deref(),
            attempt: sample.attempt.as_ref(),
            os_close: self.os_close,
            preview: NetworkPreview {
                still,
                ..self.preview
            },
        };
        let out = network_window(ui, t, outer.shrink(border), v, state);
        ui.painter().rect_stroke(
            outer,
            t.corner_radius.value(),
            Stroke::new(border, t.border_frame().to_egui()),
            egui::StrokeKind::Inside,
        );
        out
    }
}
// 고정 프레임과 메뉴 뒤의 창은 입력만 막는다. 비활성 컨트롤의 잉크는 뷰가 정한다.
fn freeze(ui: &mut Ui) {
    let fade = ui.visuals().fade_towards_background;
    ui.visuals_mut().fade_towards_background = false;
    ui.disable();
    ui.set_opacity(1.);
    ui.visuals_mut().fade_towards_background = fade;
}

fn themes() -> [Theme; 2] {
    [
        tasty_themes::mocha_fallback(),
        crate::host_shell::latte_theme(),
    ]
}
fn tools() -> (Vec<tools_menu::BuiltinRow>, usize) {
    let mut rows = tools_menu::BUILTIN.to_vec();
    let at = rows
        .iter()
        .position(|r| r.0 == "remote_tool.tools_menu_item")
        .expect("the built-in remote tool")
        + 1;
    rows.insert(at, ("network_window.tools_menu_item", &[]));
    (rows, at)
}
fn frame(ui: &mut Ui, t: &Theme, id: &str, body: impl FnOnce(&mut Ui)) {
    ui.push_id(id, |ui| {
        view(ui, t, id, |ui| {
            egui::ScrollArea::horizontal()
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = t.spacing_lg.value();
                        body(ui);
                    });
                });
        })
    });
}
pub fn draw_reach(ui: &mut Ui, th: &Theme) {
    let c = copy(None);
    let kinds = [
        ReachKind::Local,
        ReachKind::Ok,
        ReachKind::Silent,
        ReachKind::Blocked,
        ReachKind::Retry,
        ReachKind::First,
        ReachKind::Unknown,
        ReachKind::Outside,
    ];
    spec::stage(ui, th, StageVariant::Column, |ui| {
        for (i, t) in themes().iter().enumerate() {
            ui.push_id(i, |ui| {
                for (ground, bg) in [
                    (MarkGround::Base, t.bg_panel()),
                    (MarkGround::Raised, t.surface_raised()),
                    (MarkGround::Active, t.surface_active()),
                ] {
                    egui::Frame::NONE
                        .fill(bg.to_egui())
                        .inner_margin(tasty_ui_widgets::margin_all(t.spacing_sm))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for k in kinds {
                                    reach_mark(ui, t, k, ground).on_hover_text(c.reach(k));
                                }
                            });
                        });
                }
            });
        }
    });
    frame(ui, th, "network-config-results", |ui| {
        use NodeConfigState::*;
        for t in themes() {
            egui::Frame::NONE
                .fill(t.bg_panel().to_egui())
                .inner_margin(tasty_ui_widgets::margin_all(t.spacing_lg))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for k in [
                            Connected,
                            NoFlow,
                            OtherNetwork,
                            Rejected,
                            Left,
                            NoMembership,
                            Excluded,
                            OldVersion,
                            OtherMaster,
                            TooLarge,
                            NoResponse,
                            Unreachable,
                            UnreachableUnidentified,
                        ] {
                            tasty_ui_widgets::tag(
                                ui,
                                &t,
                                c.result(k),
                                if k == Connected {
                                    tasty_ui_widgets::TagVariant::Default
                                } else {
                                    tasty_ui_widgets::TagVariant::Warning
                                },
                                false,
                            );
                        }
                    });
                });
        }
    });
    spec::meta(
        ui,
        th,
        &[
            (c.reach_self, "Master, outside every count"),
            (c.reach_outside, "Configuration did not connect the machine"),
            (c.reach_unknown, "Connected, no status data"),
            (c.reach_silent, "Unreachable, no upstream cause"),
            (c.reach_blocked, "Unreachable behind a machine"),
            (c.reach_first, "Direct, neither a success nor a failure yet"),
            (c.reach_retry, "Direct, reachable with failures"),
            (c.reach_ok, "All other reachable machines"),
        ],
        &[TokenChip::without_color(
            "network-theme-specimen-basis",
            "theme comparison",
        )],
    );
    spec::note(
        ui,
        th,
        "Read the first matching row. Only a failed configuration’s map has no response states.",
    );
}
