//! 카드 그리기와 입력. 자리는 [`LessonLayout`]이 정한다.
use super::layout::{
    ButtonSlot, Item, ItemKind, Role, Row, StatusLayout, button, list_height, row_inset,
};
use super::{CopyLabels, LessonCard, LessonLayout, Preview, StatusKind, Tone, text};
use crate::ChoiceMove;
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    ControlSize, IconButton, Spinner, Tooltip, TooltipPlacement, UiCodeContainer,
    hover_tooltip_above_end, hover_tooltip_toward, paint_control_ring, paint_ui_copy,
};

/// 복사한 뒤 확인 표시를 보이는 초.
const COPIED_SECS: f64 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LessonEvent {
    #[default]
    None,
    /// 그 번호의 행을 골랐다.
    Choose(usize),
    Move(ChoiceMove),
    Primary,
    Cancel,
    Back,
    Topics,
    Practice,
}

pub struct LessonResponse {
    pub event: LessonEvent,
    pub rect: egui::Rect,
    /// `focus`를 받아 포커스를 준 것이 있다.
    pub focused: bool,
}

struct Painter<'a> {
    theme: &'a Theme,
    id: egui::Id,
    preview: Preview,
    /// 이번 패스에 처음 포커스를 준다.
    focus: bool,
    focused: bool,
    primary_ready: bool,
    event: LessonEvent,
}

/// 카드를 그린다. `id`는 카드마다 다르고, 단계가 바뀌면 함께 바뀌어야 한다. `focus`면 고를 행이 있으면 행 묶음에, 없으면
/// 누를 수 있는 primary에 포커스를 준다.
pub fn draw_card(
    ui: &mut egui::Ui,
    theme: &Theme,
    card: &LessonCard,
    layout: &LessonLayout,
    id: egui::Id,
    focus: bool,
) -> LessonResponse {
    let mut painter = Painter {
        theme,
        id,
        preview: card.preview,
        focus,
        focused: false,
        primary_ready: card.buttons.ready,
        event: LessonEvent::None,
    };
    let rect = crate::callout::callout_frame(theme)
        .show(ui, |ui| {
            let (inner, _) = ui.allocate_exact_size(layout.inner, egui::Sense::hover());
            painter.contents(ui, layout, inner);
        })
        .response
        .rect;
    LessonResponse {
        event: painter.event,
        rect,
        focused: painter.focused,
    }
}

fn child(ui: &mut egui::Ui, id: egui::Id, rect: egui::Rect) -> egui::Ui {
    ui.new_child(egui::UiBuilder::new().scope_id(id).max_rect(rect))
}

impl Painter<'_> {
    fn contents(&mut self, ui: &mut egui::Ui, layout: &LessonLayout, inner: egui::Rect) {
        let gap = self.theme.spacing_sm.value();
        let mut top = inner.min;
        if let Some(number) = &layout.number {
            let ink = self.theme.accent_primary_raised().to_egui();
            ui.painter().galley(top, number.clone(), ink);
            top.y += number.size().y + gap;
        }
        let view = egui::Rect::from_min_size(top, egui::vec2(inner.width(), layout.middle_view));
        if layout.middle_height > layout.middle_view {
            let id = self.id.with("middle");
            self.scrolled(ui, id, view, layout.middle_height, |this, ui, top| {
                this.items(ui, &layout.middle, top);
            });
        } else {
            self.items(ui, &layout.middle, view);
        }
        top.y += layout.middle_view + gap;
        if let Some(status) = &layout.status {
            let size = egui::vec2(inner.width(), status.height);
            self.status(ui, status, egui::Rect::from_min_size(top, size));
        }
        let buttons = egui::pos2(inner.left(), inner.bottom() - layout.buttons_height);
        for slot in &layout.buttons {
            self.button(ui, slot, slot.rect.translate(buttons.to_vec2()));
        }
    }

    /// `view` 안에서 세로로 스크롤한다. 포커스 링이 잘리지 않게 둘레로 `space-xs`만큼 넓게 자른다.
    fn scrolled(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        view: egui::Rect,
        height: f32,
        content: impl FnOnce(&mut Self, &mut egui::Ui, egui::Rect),
    ) {
        let pad = self.theme.spacing_xs.value();
        let outer = view.expand(pad);
        let mut ui = child(ui, id, outer);
        ui.set_clip_rect(ui.clip_rect().intersect(outer));
        egui::ScrollArea::vertical()
            .id_salt("scroll")
            .max_height(outer.height())
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..Default::default()
            })
            .show(&mut ui, |ui| {
                let size = egui::vec2(outer.width(), height + pad * 2.0);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                content(self, ui, rect.shrink(pad));
            });
    }

    fn items(&mut self, ui: &mut egui::Ui, items: &[Item], area: egui::Rect) {
        for (at, item) in items.iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(area.left(), area.top() + item.y),
                egui::vec2(area.width(), item.height),
            );
            match &item.kind {
                ItemKind::Title(galley) => {
                    let ink = self.theme.text_primary().to_egui();
                    ui.painter().galley(rect.min, galley.clone(), ink);
                }
                ItemKind::Rich(galley) => {
                    let ground = UiCodeContainer::Raised;
                    paint_ui_copy(ui.painter(), self.theme, ground, rect.min, galley.clone());
                }
                ItemKind::Picture {
                    scene,
                    alt,
                    drawn_width,
                } => self.picture(ui, rect, *scene, alt, *drawn_width),
                ItemKind::Rows { rows, view } => {
                    let full = list_height(self.theme, rows);
                    let scroll = (full > *view).then(|| self.id.with("rows"));
                    self.rows(ui, rows, rect, full, scroll);
                }
                ItemKind::Notice { tone, text } => self.notice(ui, rect, *tone, text),
                ItemKind::Copy {
                    message,
                    galley,
                    text,
                    labels,
                } => {
                    // 표본의 복사 상태는 카드의 첫 블록에만 보인다.
                    let first = !items[..at]
                        .iter()
                        .any(|item| matches!(item.kind, ItemKind::Copy { .. }));
                    self.copy_block(ui, rect, (*message, first), galley, text, labels);
                }
            }
        }
    }

    fn icon(&self, ui: &egui::Ui, icon: icons::Icon, center: egui::Pos2, ink: egui::Color32) {
        let size = self.theme.icon_glyph_size_sm.value();
        let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(size));
        icon.image(size, ink).paint_at(ui, rect);
    }

    /// 글 첫 줄의 왼쪽에 놓는 글리프의 가운데.
    fn mark_center(&self, top_left: egui::Pos2) -> egui::Pos2 {
        top_left
            + egui::vec2(
                self.theme.icon_glyph_size_sm.value() / 2.0,
                text::line_height(self.theme) / 2.0,
            )
    }

    fn picture(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        scene: super::Scene,
        alt: &str,
        drawn_width: f32,
    ) {
        let theme = self.theme;
        let radius = theme.corner_radius.value();
        let texture = scene.texture(ui.ctx(), theme);
        // 카드가 그림의 최소 폭보다 좁으면 오른쪽을 자른다.
        let right = rect.width() / drawn_width;
        egui::Image::new(egui::load::SizedTexture::new(texture.id(), rect.size()))
            .uv(egui::Rect::from_min_max(
                egui::Pos2::ZERO,
                egui::pos2(right, 1.0),
            ))
            .corner_radius(radius)
            .paint_at(ui, rect);
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(theme.border_width.value(), theme.border_frame().to_egui()),
            egui::StrokeKind::Inside,
        );
        let response = ui.interact(rect, self.id.with("picture"), egui::Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, alt));
    }

    fn rows(
        &mut self,
        ui: &mut egui::Ui,
        rows: &[Row],
        rect: egui::Rect,
        full: f32,
        scroll: Option<egui::Id>,
    ) {
        let selected = rows.iter().position(|row| row.selected);
        let entry = selected.or_else(|| rows.iter().position(|row| !row.disabled));
        let group_id = self.id.with("choices");
        let group = ui.interact(rect, group_id, egui::Sense::focusable_noninteractive());
        if self.focus && entry.is_some() {
            group.request_focus();
            self.focused = true;
        }
        if group.has_focus() {
            self.keys(ui, group_id, entry, selected.is_some());
        }
        let ring = self
            .preview
            .focused_row
            .or(entry.filter(|_| group.has_focus()));
        // 키로 고른 행이 보이는 범위 밖이면 스크롤이 따라간다.
        let shown = ui.data_mut(|data| data.get_temp::<Option<usize>>(group_id).flatten());
        ui.data_mut(|data| data.insert_temp(group_id, selected));
        let follow = selected.filter(|_| shown != selected);
        match scroll {
            Some(id) => self.scrolled(ui, id, rect, full, |this, ui, area| {
                this.row_list(ui, rows, area, ring, follow);
            }),
            None => self.row_list(ui, rows, rect, ring, follow),
        }
    }

    fn keys(&mut self, ui: &egui::Ui, id: egui::Id, entry: Option<usize>, chosen: bool) {
        ui.memory_mut(|memory| {
            let filter = egui::EventFilter {
                vertical_arrows: true,
                ..Default::default()
            };
            memory.set_focus_lock_filter(id, filter);
        });
        let pressed = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if modifiers.is_none() => match key {
                    egui::Key::ArrowUp => Some(LessonEvent::Move(ChoiceMove::Up)),
                    egui::Key::ArrowDown => Some(LessonEvent::Move(ChoiceMove::Down)),
                    // 누르고 있는 키는 다음 동작으로 이어지지 않는다.
                    egui::Key::Enter if !repeat && chosen => {
                        self.primary_ready.then_some(LessonEvent::Primary)
                    }
                    egui::Key::Enter | egui::Key::Space if !repeat && !chosen => {
                        entry.map(LessonEvent::Choose)
                    }
                    _ => None,
                },
                _ => None,
            })
        });
        if let Some(event) = pressed {
            self.event = event;
        }
    }

    fn row_list(
        &mut self,
        ui: &mut egui::Ui,
        rows: &[Row],
        area: egui::Rect,
        ring: Option<usize>,
        follow: Option<usize>,
    ) {
        let mut top = area.min;
        for (at, row) in rows.iter().enumerate() {
            let rect = egui::Rect::from_min_size(top, egui::vec2(area.width(), row.height));
            self.row(ui, at, row, rect, ring == Some(at));
            if follow == Some(at) {
                let pad = self.theme.spacing_xs.value();
                ui.scroll_to_rect(rect.expand(pad), None);
            }
            top.y = rect.bottom() + self.theme.spacing_xs.value();
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, at: usize, row: &Row, rect: egui::Rect, ring: bool) {
        let theme = self.theme;
        // 행은 묶음으로 포커스를 받으므로 저마다 Tab 자리를 차지하지 않는다.
        let sense = if row.disabled {
            egui::Sense::hover()
        } else {
            egui::Sense::CLICK
        };
        let response = ui.interact(rect, self.id.with(("row", at)), sense);
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::RadioButton,
                !row.disabled,
                row.selected,
                &row.label,
            )
        });
        if response.clicked() {
            self.event = LessonEvent::Choose(at);
        }
        if let Some(tip) = &row.tip {
            tooltip_on_top(ui, &response, |ui, response| {
                hover_tooltip_toward(ui, theme, response, tip, TooltipPlacement::Top)
            });
        }
        let hovered = !row.disabled
            && !row.selected
            && (response.hovered() || self.preview.hovered_row == Some(at));
        let radius = theme.corner_radius.value();
        if row.selected {
            let fill = theme.surface_active().to_egui();
            ui.painter().rect_filled(rect, radius, fill);
        } else if hovered {
            let fill = theme.overlay_hover().to_egui_premultiplied();
            ui.painter().rect_filled(rect, radius, fill);
        }
        let edge = if row.selected {
            theme.tutorial_topic_selected_border()
        } else if row.disabled {
            theme.border_strong()
        } else if hovered {
            theme.text_muted_raised()
        } else {
            theme.border_control_raised()
        };
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(theme.border_width.value(), edge.to_egui()),
            egui::StrokeKind::Inside,
        );
        if ring {
            paint_control_ring(
                ui.painter(),
                theme,
                rect,
                radius,
                theme.focus_ring_offset,
                theme.border_focus().to_egui(),
            );
        }

        let content = rect.shrink(row_inset(theme));
        let paint = |galley: &std::sync::Arc<egui::Galley>, at: egui::Pos2| {
            let ink = theme.text_on_active().to_egui();
            if hovered {
                ui.painter()
                    .galley_with_override_text_color(at, galley.clone(), ink);
            } else {
                ui.painter().galley(at, galley.clone(), ink);
            }
        };
        paint(&row.title, content.min);
        if let Some(extra) = &row.extra {
            let gap = theme.spacing_sm.value();
            let drop = baseline(&row.title) - baseline(extra);
            let offset = egui::vec2(row.title.size().x + gap, drop);
            paint(extra, content.min + offset);
        }
        paint(&row.sub, content.min + egui::vec2(0.0, row.title.size().y));

        if let Some(mark) = &row.mark {
            let width = tasty_ui_widgets::tag_width(ui, theme, mark);
            let place = egui::Rect::from_min_max(
                egui::pos2(content.right() - width, content.top()),
                content.max,
            );
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .scope_id(self.id.with(("mark", at)))
                    .max_rect(place)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            tasty_ui_widgets::tag_disabled(
                &mut ui,
                theme,
                mark,
                false,
                tasty_ui_widgets::Ground::Raised,
            );
        } else if row.selected {
            let half = theme.icon_glyph_size_sm.value() / 2.0;
            let center = egui::pos2(content.right() - half, content.center().y);
            let ink = theme.accent_primary_on_active().to_egui();
            self.icon(ui, icons::CHECK, center, ink);
        }
    }

    fn notice(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        tone: Tone,
        text: &std::sync::Arc<egui::Galley>,
    ) {
        let theme = self.theme;
        let (fill, edge, ink, icon) = match tone {
            Tone::Info => (
                theme.tint_info_bg(),
                theme.tint_info_border(),
                theme.accent_info_raised(),
                icons::INFO,
            ),
            Tone::Warning => (
                theme.tint_warning_bg(),
                theme.tint_warning_border(),
                theme.accent_warning_raised(),
                icons::ALERT_CIRCLE,
            ),
        };
        let border = theme.border_width.value();
        ui.painter().rect(
            rect,
            theme.corner_radius.value(),
            fill.to_egui(),
            egui::Stroke::new(border, edge.to_egui()),
            egui::StrokeKind::Inside,
        );
        let inset = egui::vec2(
            theme.spacing_sm.value() + border,
            theme.spacing_xs.value() + border,
        );
        let top = rect.min + inset;
        self.icon(ui, icon, self.mark_center(top), ink.to_egui());
        let at = top + egui::vec2((theme.icon_glyph_size_sm + theme.spacing_sm).value(), 0.0);
        paint_ui_copy(
            ui.painter(),
            theme,
            UiCodeContainer::Raised,
            at,
            text.clone(),
        );
    }

    fn copy_block(
        &self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        (message, first): (bool, bool),
        galley: &std::sync::Arc<egui::Galley>,
        value: &str,
        labels: &CopyLabels,
    ) {
        let theme = self.theme;
        let (xs, sm) = (theme.spacing_xs.value(), theme.spacing_sm.value());
        ui.painter().rect_filled(
            rect,
            theme.corner_radius.value(),
            theme.ui_code_bg_on_raised().to_egui(),
        );
        let top = rect.min + egui::vec2(sm, xs * 2.0);
        let (icon, ink) = if message {
            (icons::AGENT, theme.accent_agent())
        } else {
            (icons::TERMINAL, theme.text_secondary())
        };
        self.icon(ui, icon, self.mark_center(top), ink.to_egui());
        let at = top + egui::vec2(theme.icon_glyph_size_sm.value() + sm, 0.0);
        paint_ui_copy_or_plain(ui.painter(), theme, message, at, galley.clone());

        let id = self.id.with(("copy", message));
        let copied_at = ui.data(|data| data.get_temp::<f64>(id));
        let now = ui.input(|input| input.time);
        let left = copied_at.map_or(0.0, |at| at + COPIED_SECS - now);
        let copied = left > 0.0 || (first && self.preview.copied);
        if left > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        let side = ControlSize::Sm.height(theme);
        let place = egui::Rect::from_min_size(
            egui::pos2(rect.right() - xs - side, rect.top() + xs),
            egui::Vec2::splat(side),
        );
        let hovered = first && self.preview.copy_hovered;
        if hovered {
            ui.painter().rect_filled(
                place,
                theme.icon_button_radius().value(),
                theme.icon_button_overlay_hover().to_egui_premultiplied(),
            );
        }
        let mut ui = child(ui, id.with("button"), place);
        let done = theme.accent_success_raised().to_egui();
        let response =
            IconButton::new()
                .size(ControlSize::Sm)
                .show(&mut ui, theme, &|ui, rect, ink| {
                    let (icon, ink) = if copied {
                        (icons::CHECK, done)
                    } else {
                        (icons::COPY, ink)
                    };
                    icon.image(rect.height(), ink).paint_at(ui, rect);
                });
        let label = if copied { &labels.copied } else { &labels.copy };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        if response.clicked() {
            ui.ctx().copy_text(value.to_owned());
            ui.data_mut(|data| data.insert_temp(id, now));
        }
        // 툴팁은 다른 레이어라 버튼이 스크롤로 가려져도 잘리지 않는다.
        if !ui.is_rect_visible(response.rect) {
            return;
        }
        if copied || hovered {
            let source = ("tutorial_copied", id);
            Tooltip::new(label)
                .id_source(source)
                .above_end(ui.ctx(), theme, response.rect)
                .show(&ui, theme, response.rect);
            raise(ui.ctx(), egui::Id::unique(source));
        } else {
            tooltip_on_top(&ui, &response, |ui, response| {
                hover_tooltip_above_end(ui, theme, response, label)
            });
        }
    }

    fn status(&self, ui: &mut egui::Ui, status: &StatusLayout, rect: egui::Rect) {
        let theme = self.theme;
        let center = self.mark_center(rect.min);
        let glyph = theme.icon_glyph_size_sm.value();
        match status.kind {
            StatusKind::Wait => {
                let place = egui::Rect::from_center_size(center, egui::Vec2::splat(glyph));
                Spinner::new().size(glyph).paint_in(ui, theme, place);
            }
            StatusKind::Done => {
                let ink = theme.accent_success_raised().to_egui();
                self.icon(ui, icons::CHECK, center, ink);
            }
            StatusKind::Answer => {
                let ink = theme.accent_info_raised().to_egui();
                self.icon(ui, icons::INFO, center, ink);
            }
            StatusKind::Error => {
                let ink = theme.accent_danger().to_egui();
                self.icon(ui, icons::ALERT_TRIANGLE, center, ink);
            }
        }
        let mut at = rect.min + egui::vec2(glyph + theme.spacing_sm.value(), 0.0);
        let ground = UiCodeContainer::Raised;
        paint_ui_copy(ui.painter(), theme, ground, at, status.text.clone());
        at.y += status.text.size().y;
        if let Some(detail) = &status.detail {
            paint_ui_copy(ui.painter(), theme, ground, at, detail.clone());
            at.y += detail.size().y;
        }
        if let Some((galley, whole)) = &status.reason {
            let ink = theme.text_muted_raised().to_egui();
            ui.painter().galley(at, galley.clone(), ink);
            if galley.elided {
                let place = egui::Rect::from_min_size(at, galley.size());
                let id = self.id.with("reason");
                let response = ui.interact(place, id, egui::Sense::hover());
                tooltip_on_top(ui, &response, |ui, response| {
                    hover_tooltip_toward(ui, theme, response, whole, TooltipPlacement::Top)
                });
            }
        }
        if let Some(elapsed) = &status.elapsed {
            let ink = theme.text_muted_raised().to_egui();
            let at = egui::pos2(rect.right() - elapsed.size().x, rect.top());
            ui.painter().galley(at, elapsed.clone(), ink);
        }
    }

    fn button(&mut self, ui: &mut egui::Ui, slot: &ButtonSlot, rect: egui::Rect) {
        let enabled = slot.role != Role::Primary || self.primary_ready;
        // 고를 행이 있으면 행 묶음이 먼저 포커스를 받았다.
        let focus = self.focus && !self.focused && slot.role == Role::Primary && enabled;
        self.focused |= focus;
        let mut ui = child(ui, self.id.with(slot.role), rect);
        let clicked = button(slot.role, &slot.label, enabled)
            .request_focus(focus)
            .show(&mut ui, self.theme)
            .clicked();
        if clicked {
            self.event = match slot.role {
                Role::Try => LessonEvent::Practice,
                Role::Topics => LessonEvent::Topics,
                Role::Back => LessonEvent::Back,
                Role::Cancel => LessonEvent::Cancel,
                Role::Primary => LessonEvent::Primary,
            };
        }
    }
}

/// 문장의 코드 칩은 블록 바탕보다 한 단계 밝다. 명령은 전체가 고정폭이라 칩을 칠하지 않는다.
fn paint_ui_copy_or_plain(
    painter: &egui::Painter,
    theme: &Theme,
    message: bool,
    at: egui::Pos2,
    galley: std::sync::Arc<egui::Galley>,
) {
    if message {
        paint_ui_copy(painter, theme, UiCodeContainer::Panel, at, galley);
    } else {
        painter.galley(at, galley, theme.text_primary().to_egui());
    }
}

/// 첫 줄 글자의 기준선.
fn baseline(galley: &egui::Galley) -> f32 {
    galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first().map(|glyph| row.pos.y + glyph.pos.y))
        .unwrap_or_default()
}

/// 카드와 툴팁은 같은 순서의 레이어다. 카드를 누르면 카드가 맨 위로 오므로 툴팁을 다시 올린다.
fn raise(ctx: &egui::Context, id: egui::Id) {
    ctx.move_to_top(egui::LayerId::new(egui::Order::Tooltip, id));
}

fn tooltip_on_top(
    ui: &egui::Ui,
    response: &egui::Response,
    show: impl FnOnce(&egui::Ui, &egui::Response) -> Option<egui::Rect>,
) {
    if show(ui, response).is_some() {
        raise(
            ui.ctx(),
            egui::Id::unique(("tasty_hover_tooltip", response.id)),
        );
    }
}
