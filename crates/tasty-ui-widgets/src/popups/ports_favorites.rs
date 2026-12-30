//! 포트 즐겨찾기 입력과 목록. 검증, 저장과 조회는 호출자가 맡는다.
use crate::{
    Button, ButtonVariant, CenterState, ControlSize, Ground, IconButton, Input, Spinner,
    StatusKind, status_dot,
};
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FavoriteStatus {
    Open,
    Closed,
    Checking,
    Failed,
}

pub struct PortFavoriteRow {
    pub port: u16,
    pub address: Option<String>,
    pub detail: String,
    pub status: FavoriteStatus,
    pub remove: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FavoriteFocus {
    Field,
    Delete(usize),
}

#[derive(Clone, Copy)]
pub enum FavoriteNote<'a> {
    Hint(&'a str),
    Invalid(&'a str),
    Duplicate(&'a str),
}

#[derive(Default)]
pub struct FavoriteResponse {
    pub changed: bool,
    pub submitted: bool,
    pub removed: Option<usize>,
}

pub struct PortsFavorites<'a> {
    pub placeholder: &'a str,
    pub add: &'a str,
    pub note: FavoriteNote<'a>,
    pub empty_title: &'a str,
    pub empty_sub: &'a str,
    pub any_address: &'a str,
    pub open: &'a str,
    pub closed: &'a str,
    pub checking: &'a str,
    pub failed: &'a str,
    pub rows: &'a [PortFavoriteRow],
    pub focus: Option<FavoriteFocus>,
    pub scroll_to_end: bool,
    pub reduced_motion: bool,
}

fn rule(ui: &egui::Ui, th: &Theme, rect: egui::Rect) {
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - th.border_width.value() * 0.5,
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
}

fn cell(ui: &mut egui::Ui, rect: egui::Rect) -> egui::Ui {
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    )
}

fn caption(ui: &mut egui::Ui, th: &Theme, word: &str, color: egui::Color32, mono: bool) {
    let mut text = egui::RichText::new(word)
        .size(th.font_size_caption.value())
        .color(color);
    if mono {
        text = text.monospace();
    }
    ui.add(egui::Label::new(text).truncate().selectable(false));
}

impl PortsFavorites<'_> {
    pub fn show(&self, ui: &mut egui::Ui, th: &Theme, draft: &mut String) -> FavoriteResponse {
        let mut out = FavoriteResponse::default();
        ui.spacing_mut().item_spacing.y = 0.0;
        let pad = th.ports_pad_x().value();
        let form_h = th.spacing_md
            + th.input_height()
            + th.port_favorites_note_height()
            + th.spacing_xs
            + th.border_width;
        let (form, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), form_h.value()),
            egui::Sense::hover(),
        );
        rule(ui, th, form);
        let top = form.top() + th.spacing_md.value();
        let line = egui::Rect::from_x_y_ranges(
            form.left() + pad..=form.right() - pad,
            top..=top + th.input_height().value(),
        );
        let mut controls = cell(ui, line);
        controls.spacing_mut().item_spacing.x = th.spacing_sm.value();
        let invalid = matches!(self.note, FavoriteNote::Invalid(_));
        let response = Input::new()
            .mono(true)
            .invalid(invalid)
            .placeholder(self.placeholder)
            .width(th.port_number_field_width().value())
            .show(&mut controls, th, draft);
        out.changed = response.changed();
        // 한 줄 입력은 Enter를 받으면 포커스를 내려놓는다. 잘못된 값도 바로 고쳐 쓸 수 있게 돌려준다.
        let enter = response.lost_focus() && controls.input(|i| i.key_pressed(egui::Key::Enter));
        if enter || self.focus == Some(FavoriteFocus::Field) {
            response.request_focus();
        }
        let add = Button::new(self.add)
            .variant(ButtonVariant::Secondary)
            .enabled(!invalid && !draft.trim().is_empty())
            .show(&mut controls, th);
        out.submitted = enter || add.clicked();
        let mut note = cell(
            ui,
            egui::Rect::from_x_y_ranges(
                line.x_range(),
                line.bottom()..=line.bottom() + th.port_favorites_note_height().value(),
            ),
        );
        note.spacing_mut().item_spacing.x = th.spacing_xs.value();
        let (word, ink) = match self.note {
            FavoriteNote::Hint(word) => (word, th.text_muted()),
            FavoriteNote::Duplicate(word) => (word, th.text_secondary()),
            FavoriteNote::Invalid(word) => {
                let ink = th.accent_danger_raised();
                note.add(icons::ALERT_CIRCLE.image(th.icon_glyph_size_sm.value(), ink.into()));
                (word, ink)
            }
        };
        caption(&mut note, th, word, ink.into(), false);
        if self.rows.is_empty() {
            let height = LogicalPx(ui.available_height());
            CenterState::empty(icons::STAR, self.empty_title)
                .sub_line(Some(self.empty_sub))
                .show(ui, th, Some(height));
        } else {
            egui::ScrollArea::vertical()
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                .id_salt("port_favorites")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (i, row) in self.rows.iter().enumerate() {
                        let delete = self.row(ui, th, row);
                        if self.focus == Some(FavoriteFocus::Delete(i)) {
                            delete.request_focus();
                        }
                        if self.scroll_to_end && i + 1 == self.rows.len() {
                            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                        } else if delete.gained_focus() {
                            delete.scroll_to_me(None);
                        }
                        if delete.clicked() {
                            out.removed = Some(i);
                        }
                    }
                });
        }
        out
    }

    fn row(&self, ui: &mut egui::Ui, th: &Theme, row: &PortFavoriteRow) -> egui::Response {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(
                ui.available_width(),
                th.port_favorites_list_row_height().value(),
            ),
            egui::Sense::hover(),
        );
        rule(ui, th, rect);
        let button = LogicalPx(ControlSize::Sm.height(th));
        let state = th.port_favorites_state_min_width();
        let flexible = (LogicalPx(rect.width())
            - th.ports_pad_x() * 2.0
            - th.spacing_md * 4.0
            - th.port_port_col_width()
            - button
            - state)
            .max(LogicalPx(0.0));
        let address = th.port_addr_col_min_width().min(flexible * 0.5);
        let mut x = rect.left() + th.ports_pad_x().value();
        let mut next = |width: LogicalPx| {
            let r = egui::Rect::from_x_y_ranges(x..=x + width.value(), rect.y_range());
            x += width.value() + th.spacing_md.value();
            cell(ui, r)
        };
        caption(
            &mut next(th.port_port_col_width()),
            th,
            &row.port.to_string(),
            th.text_primary().into(),
            true,
        );
        let mut addr = next(address);
        if let Some(value) = &row.address {
            caption(&mut addr, th, value, th.text_secondary().into(), true);
        } else {
            caption(
                &mut addr,
                th,
                self.any_address,
                th.text_muted().into(),
                false,
            );
        }
        caption(
            &mut next(flexible - address),
            th,
            &row.detail,
            th.text_muted().into(),
            false,
        );
        let mut status = next(state);
        let (kind, word) = match row.status {
            FavoriteStatus::Open => (StatusKind::Running, self.open),
            FavoriteStatus::Closed => (StatusKind::Idle, self.closed),
            FavoriteStatus::Failed => (StatusKind::Error, self.failed),
            FavoriteStatus::Checking => {
                status.spacing_mut().item_spacing.x = th.spacing_xs.value();
                Spinner::new()
                    .size(th.icon_glyph_size_sm.value())
                    .reduced_motion(self.reduced_motion)
                    .show(&mut status, th);
                caption(
                    &mut status,
                    th,
                    self.checking,
                    th.text_muted().into(),
                    false,
                );
                return delete_button(&mut next(button), th, &row.remove);
            }
        };
        status_dot(
            &mut status,
            th,
            kind,
            word,
            row.status == FavoriteStatus::Open,
            self.reduced_motion,
            Ground::Panel,
        );
        delete_button(&mut next(button), th, &row.remove)
    }
}

fn delete_button(ui: &mut egui::Ui, th: &Theme, label: &str) -> egui::Response {
    let response = IconButton::new()
        .size(ControlSize::Sm)
        .show(ui, th, &|ui, rect, c| {
            icons::TRASH
                .image(th.icon_glyph_size_sm.value(), c)
                .paint_at(ui, rect)
        });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    response.on_hover_text(label)
}
