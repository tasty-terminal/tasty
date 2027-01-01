//! 창 밖의 시계와 조작부. 실행 결과는 표본에만 남긴다.
use super::*;
use std::time::Duration;
use tasty_ui_widgets::{MenuPress, MenuRoom, MenuStep};

#[derive(Clone)]
struct Live {
    sample: Sample,
    state: NetworkWindowState,
    open: bool,
    menu: Option<MenuMark>,
    status: Status,
    finish_at: Option<f64>,
}
impl Default for Live {
    fn default() -> Self {
        Self {
            sample: initial(),
            state: NetworkWindowState::default(),
            open: true,
            menu: None,
            status: Status::Given,
            finish_at: None,
        }
    }
}
pub(super) fn draw(ui: &mut Ui, th: &Theme) {
    let key = ui.scope_id().with("live");
    let mut live = ui.data_mut(|d| d.get_temp::<Live>(key)).unwrap_or_default();
    let now = ui.input(|i| i.time);
    let still = std::env::var_os("TASTY_GALLERY_SHOT").is_some();
    if !still && let Some(end) = live.finish_at {
        if now >= end {
            live.sample.finish();
            live.finish_at = None;
        } else {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(end - now));
        }
    }
    egui::ScrollArea::horizontal()
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .id_salt("strip")
        .show(ui, |ui| {
            let size = Size::Full.size(th) + Vec2::splat(2. * th.border_width.value());
            let inset = th.spacing_lg.value();
            let (room, _) = ui.allocate_exact_size(
                size + vec2(inset * 2., th.network_live_specimen_tools_room().value()),
                Sense::hover(),
            );
            if !ui.is_rect_visible(room) {
                return;
            }
            ui.painter()
                .rect_filled(room, th.corner_radius.value(), th.bg_app().to_egui());
            let rect = Rect::from_min_size(room.min + Vec2::splat(inset), size);
            let mut closed = false;
            if live.open {
                let mut u = ui.new_child(
                    UiBuilder::new()
                        .id_salt("window")
                        .max_rect(rect)
                        .layout(Layout::top_down(Align::Min)),
                );
                u.shrink_clip_rect(rect);
                if live.menu.is_some() {
                    freeze(&mut u);
                }
                let win = Win {
                    status: live.status,
                    ..Default::default()
                };
                let out = win.paint(&mut u, th, rect, &live.sample, &mut live.state, still);
                if let Some(id) = out.copy_id {
                    ui.ctx().copy_text(id);
                }
                if out.configure.is_some() {
                    live.sample.configure();
                    live.finish_at = Some(now + 5.);
                    ui.ctx().request_repaint()
                }
                if out.retry_read {
                    live.sample.read = NetworkRead::Ready
                }
                if out.close
                    || live.menu.is_none()
                        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
                {
                    live.open = false;
                    closed = true;
                }
            }
            let side = ControlSize::Sm.height(th);
            let pos = egui::pos2(rect.left(), room.bottom() - th.spacing_sm.value() - side);
            let slot = Rect::from_min_size(
                pos,
                vec2(th.network_live_specimen_tools_width().value(), side),
            );
            let mut u = ui.new_child(
                UiBuilder::new()
                    // 창이 사라지는 다음 프레임에도 닫을 때 돌려준 포커스를 유지한다.
                    .scope_id(ui.scope_id().with("tools"))
                    .max_rect(slot)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let tools = Button::new(t("sidebar.tools_button"))
                .leading_icon(&|u, r, c| tasty_icons::TOOLS.image(r.height(), c).paint_at(u, r))
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .block(true)
                .request_focus(closed)
                .show(&mut u, th);
            if tools.clicked() {
                live.menu = if live.menu.is_some() {
                    None
                } else {
                    tools.surrender_focus();
                    Some(MenuMark::new(ui.ctx()))
                };
            } else if let Some(mark) = &mut live.menu
                && let Some(open) = menu(ui, th, room, tools.rect, mark)
            {
                live.menu = None;
                if open {
                    live.open = true;
                    live.state.focus_header = true;
                } else {
                    tools.request_focus();
                }
                ui.ctx().request_repaint();
            }
        });
    controls(ui, th, &mut live);
    ui.data_mut(|d| d.insert_temp(key, live));
}
fn menu(ui: &mut Ui, th: &Theme, room: Rect, anchor: Rect, mark: &mut MenuMark) -> Option<bool> {
    let (rows, at) = tools();
    let items = tools_menu::items(&rows, tools_menu::PLUGIN);
    let body = MenuBody::tools(th, &items);
    let size = body.size(ui.ctx(), th, room.size());
    let slot = Rect::from_min_size(anchor.left_top() - vec2(0., size.y), size);
    let mut presses = vec![];
    for (k, mods, step) in [
        (Key::Tab, egui::Modifiers::SHIFT, MenuStep::Previous),
        (Key::Tab, egui::Modifiers::NONE, MenuStep::Next),
        (Key::ArrowDown, egui::Modifiers::NONE, MenuStep::Next),
        (Key::ArrowUp, egui::Modifiers::NONE, MenuStep::Previous),
        (Key::ArrowRight, egui::Modifiers::NONE, MenuStep::Into),
        (Key::ArrowLeft, egui::Modifiers::NONE, MenuStep::Back),
        (Key::Enter, egui::Modifiers::NONE, MenuStep::Run),
        (Key::Space, egui::Modifiers::NONE, MenuStep::Run),
        (Key::Escape, egui::Modifiers::NONE, MenuStep::Fold),
    ] {
        if ui.input_mut(|i| i.consume_key(mods, k)) {
            if k == Key::Escape && !mark.submenu_open() {
                return Some(false);
            }
            presses.push(MenuPress {
                step,
                repeat: false,
            });
        }
    }
    if ui.input(|i| {
        i.pointer.any_pressed()
            && i.pointer.interact_pos().is_some_and(|p| {
                !slot.contains(p)
                    && !anchor.contains(p)
                    && !mark.submenu_boxes().any(|(_, r)| r.contains(p))
            })
    }) {
        return Some(false);
    }
    let clip = ui.clip_rect().intersect(room);
    let mut u = ui.new_child(
        UiBuilder::new()
            .id_salt("tools_popup")
            .max_rect(slot.shrink(th.popup_content_margin().value()))
            .layout(Layout::top_down(Align::Min)),
    );
    u.shrink_clip_rect(clip);
    u.painter().rect(
        slot,
        th.menu_radius().value(),
        th.menu_bg().to_egui(),
        Stroke::new(th.border_width.value(), th.menu_border().to_egui()),
        egui::StrokeKind::Outside,
    );
    body.show(&mut u, th, MenuRoom { rect: room, clip }, mark, &presses)
        .map(|chosen| chosen == [at])
}
fn controls(ui: &mut Ui, th: &Theme, live: &mut Live) {
    let s = &mut live.sample;
    ui.label(format!(
        "Specimen controls · not part of the window · clock {}",
        clock(s.now)
    ));
    let button = |ui: &mut Ui, label: &str, enabled: bool| {
        Button::new(label)
            .size(ControlSize::Sm)
            .enabled(enabled)
            .show(ui, th)
            .clicked()
    };
    ui.horizontal_wrapped(|ui| {
        if button(ui, "Cut the hub", !s.down.contains(HUB)) {
            s.down.insert(HUB.into());
        }
        if button(ui, "Bring the hub back", s.down.contains(HUB)) {
            s.down.remove(HUB);
        }
        if button(ui, "One round of checks", true) {
            s.round()
        }
        if button(ui, "Finish configuring now", s.run.is_some()) {
            s.finish();
            live.finish_at = None
        }
        if button(ui, "Change desk's amounts", true) {
            s.load()
        }
        tasty_ui_widgets::switch(
            ui,
            th,
            &mut s.fail_next,
            Some("Next configuration fails"),
            true,
        );
        let was = s.budget_down;
        tasty_ui_widgets::switch(
            ui,
            th,
            &mut s.budget_down,
            Some("desk's budget can't be read"),
            true,
        );
        if was != s.budget_down {
            s.round()
        }
    });
    let choice = |ui: &mut Ui, label: &str, on: bool| {
        Button::new(label)
            .size(ControlSize::Sm)
            .variant(if on {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            })
            .show(ui, th)
            .clicked()
    };
    ui.horizontal_wrapped(|ui| {
        ui.label("this computer is");
        for role in [NetworkRole::Master, NetworkRole::Hub, NetworkRole::Leaf] {
            if choice(ui, copy(None).role(role), role == s.role) {
                s.role = role;
                if role != NetworkRole::Master {
                    s.run = None;
                    live.finish_at = None;
                }
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("status data");
        for (mode, label) in [
            (Status::Given, "given"),
            (Status::Null, "null"),
            (Status::Undefined, "undefined"),
            (Status::Empty, "{}"),
            (Status::Missing, "no entry for the hub"),
        ] {
            if choice(ui, label, live.status == mode) {
                live.status = mode
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        if button(ui, "Never configured", true) {
            *s = unconfigured();
            live.finish_at = None;
        }
        if button(ui, t("settings.appearance.colors.reset"), true) {
            *s = initial();
            live.finish_at = None;
            live.status = Status::Given;
            live.state = NetworkWindowState::default();
        }
    });
}
