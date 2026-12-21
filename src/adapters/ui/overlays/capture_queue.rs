//! Window-local thumbnail cache and selection. The App owns files and paste order.
pub(crate) mod selector;
use super::super::popup::PopupAction;
use crate::app::files::local_reads::{self, PreviewData, Query, ReadRequests};
use crate::app::screenshot::screenshot_queue::{
    ItemId, ItemView, Place, QueueEvent, ScreenshotQueue,
};
use crate::i18n::t;
use std::collections::HashMap;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize};
use tasty_ui_widgets::{capture_tile_size, paint_capture_tile};

pub(crate) const ID: &str = "screenshot_queue";
pub(crate) fn size(th: &crate::theme::Theme) -> egui::Vec2 {
    egui::vec2(
        th.capq_popup_width().value(),
        2. * capture_tile_size(th).y + 12. * th.capq_pad().value() + 4. * th.capq_gap().value(),
    )
}

enum Picture {
    Thumb(Query<egui::ColorImage>),
    Full(Query<PreviewData>),
    Decoded(egui::ColorImage),
    Ready(egui::TextureHandle),
    Failed,
}
impl Picture {
    fn poll(&mut self, requests: &mut ReadRequests) -> bool {
        let result = match self {
            Self::Thumb(q) => q.poll(requests).map(Result::ok),
            Self::Full(q) => q.poll(requests).map(|r| match r {
                Ok(PreviewData::Image { image, .. }) => Some(image),
                _ => None,
            }),
            _ => None,
        };
        let Some(img) = result else { return false };
        *self = img.map_or(Self::Failed, Self::Decoded);
        true
    }
    fn show(&mut self, ui: &egui::Ui, bed: egui::Rect, id: ItemId) {
        if matches!(self, Self::Decoded(_))
            && let Self::Decoded(image) = std::mem::replace(self, Self::Failed)
        {
            *self = Self::Ready(ui.ctx().load_texture(
                format!("screenshot-{id:?}"),
                image,
                egui::TextureOptions::LINEAR,
            ));
        }
        if let Self::Ready(texture) = self {
            let dims = texture.size_vec2();
            let scale = (bed.width() / dims.x).min(bed.height() / dims.y);
            egui::Image::new(&*texture)
                .paint_at(ui, egui::Rect::from_center_size(bed.center(), dims * scale));
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Remove(ItemId),
    Insert(ItemId, usize),
}

#[derive(Default)]
pub(crate) struct Panel {
    pub(crate) selector: Option<selector::Selector>,
    queue: Vec<ItemView>,
    history: Vec<ItemView>,
    limit: usize,
    seq: Option<u64>,
    selected: Option<ItemId>,
    pictures: HashMap<ItemId, Picture>,
    viewer: Option<(ItemId, Picture)>,
    pub(crate) action: Option<Action>,
    follow: [bool; 2],
}

impl Panel {
    pub(crate) fn sync(&mut self, store: &ScreenshotQueue, limit: usize) -> bool {
        let (events, seq) = store.events_since(self.seq.unwrap_or_default());
        if self.seq == Some(seq) && self.limit == limit {
            return false;
        }
        self.follow[0] |= events.iter().any(|e| matches!(e, QueueEvent::Added(_)));
        self.follow[1] |= events
            .iter()
            .any(|e| matches!(e, QueueEvent::MovedToHistory(_)));
        self.seq = Some(seq);
        self.limit = limit;
        self.queue = store
            .queue()
            .iter()
            .filter_map(|&id| store.item(id))
            .collect();
        self.history = store
            .history()
            .iter()
            .filter_map(|&id| store.item(id))
            .collect();
        self.pictures.retain(|id, _| store.item(*id).is_some());
        self.selected = self.selected.filter(|id| store.item(*id).is_some());
        true
    }

    pub(crate) fn poll(&mut self, requests: &mut ReadRequests) -> bool {
        let mut dirty = false;
        for picture in self.pictures.values_mut() {
            dirty |= picture.poll(requests);
        }
        if let Some((_, picture)) = &mut self.viewer {
            dirty |= picture.poll(requests);
        }
        dirty
    }

    pub(crate) fn draw(&mut self, ui: &mut egui::Ui) -> PopupAction {
        let th = crate::theme::theme();
        let pad = th.capq_pad().value();
        egui::Frame::new().inner_margin(pad).show(ui, |ui| {
            if let Some((id, picture)) = &mut self.viewer {
                for (items, key) in [
                    (&self.queue, "screenshot_queue.viewer_title_queue"),
                    (&self.history, "screenshot_queue.viewer_title_history"),
                ] {
                    if let Some(index) = items.iter().position(|item| item.id == *id) {
                        ui.label(crate::i18n::t_fmt2(
                            key,
                            &(index + 1).to_string(),
                            &items.len().to_string(),
                        ));
                        break;
                    }
                }
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                picture.show(ui, rect, *id);
                if response.clicked() {
                    self.viewer = None;
                }
                return;
            }
            ui.spacing_mut().item_spacing.y = th.capq_gap().value();
            self.strip(ui, false);
            self.strip(ui, true);
            self.delete_button(ui);
        });
        PopupAction::None
    }

    fn delete_button(&mut self, ui: &mut egui::Ui) {
        let th = crate::theme::theme();
        let removable = self.selected.filter(|id| {
            self.queue
                .iter()
                .chain(&self.history)
                .any(|i| i.id == *id && !matches!(i.place, Place::InFlight(_)))
        });
        if Button::new(t("screenshot_queue.delete"))
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .enabled(removable.is_some())
            .show(ui, &th)
            .clicked()
        {
            self.action = removable.map(Action::Remove);
        }
    }
    fn strip(&mut self, ui: &mut egui::Ui, history: bool) {
        let th = crate::theme::theme();
        let gap = th.capq_gap().value();
        let items = if history { &self.history } else { &self.queue };
        let label = if history {
            format!(
                "{}  {} / {}",
                t("screenshot_queue.history_heading"),
                items.len(),
                self.limit
            )
        } else {
            if self.selector.is_some() {
                crate::i18n::t_fmt("screenshot_queue.queue_count", &items.len().to_string())
            } else {
                format!("{}  {}", t("screenshot_queue.queue_heading"), items.len())
            }
        };
        ui.label(
            egui::RichText::new(label)
                .color(th.text_primary())
                .size(th.font_size_body.value()),
        );
        let tile = capture_tile_size(&th);
        let follow = std::mem::take(&mut self.follow[usize::from(history)]);
        let mut visible = Vec::new();
        let output = egui::ScrollArea::horizontal()
            .id_salt((ID, history))
            .auto_shrink([false, true])
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.horizontal(|ui| {
                    ui.set_min_height(tile.y);
                    if items.is_empty() {
                        let key = match (history, self.limit) {
                            (false, _) if self.selector.is_some() => {
                                "screenshot_queue.capture_empty"
                            }
                            (false, _) => "screenshot_queue.queue_empty",
                            (true, 0) => "screenshot_queue.history_off",
                            _ => "screenshot_queue.history_empty",
                        };
                        ui.label(
                            egui::RichText::new(t(key))
                                .color(th.text_secondary())
                                .size(th.font_size_body.value()),
                        );
                    }
                    for (index, item) in items.iter().enumerate() {
                        let (rect, response) =
                            ui.allocate_exact_size(tile, egui::Sense::click_and_drag());
                        if follow && index + 1 == items.len() {
                            response.scroll_to_me(Some(egui::Align::Max));
                        }
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        visible.push((index, rect));
                        let busy = matches!(item.place, Place::InFlight(_));
                        if response.clicked() {
                            self.selected = Some(item.id);
                        }
                        if response.double_clicked() {
                            self.viewer = Some((
                                item.id,
                                Picture::Full(local_reads::preview(
                                    item.original.clone(),
                                    ui.input(|i| i.max_texture_side as u32),
                                )),
                            ));
                        }
                        if !busy {
                            response.dnd_set_drag_payload(item.id);
                        }
                        let selected = self.selected == Some(item.id);
                        let status = if busy {
                            "…"
                        } else if item.result_unknown {
                            "?"
                        } else {
                            ""
                        };
                        let text = if history {
                            status.to_owned()
                        } else {
                            format!("{} {status}", index + 1)
                        };
                        let bed = paint_capture_tile(
                            ui,
                            &th,
                            rect,
                            selected || response.hovered(),
                            &text,
                        );
                        self.pictures
                            .entry(item.id)
                            .or_insert_with(|| {
                                Picture::Thumb(local_reads::thumbnail(item.original.clone()))
                            })
                            .show(ui, bed, item.id);
                        if busy {
                            response.on_hover_text(t("screenshot_queue.in_flight"));
                        } else if item.result_unknown {
                            response.on_hover_text(t("screenshot_queue.result_unknown"));
                        }
                    }
                });
            });
        if !history {
            self.drop_into_queue(ui, output.inner_rect, &visible);
        }
    }

    fn drop_into_queue(&mut self, ui: &egui::Ui, row: egui::Rect, tiles: &[(usize, egui::Rect)]) {
        let Some(id) = egui::DragAndDrop::payload::<ItemId>(ui.ctx()) else {
            return;
        };
        let Some(point) = ui.ctx().pointer_interact_pos().filter(|p| row.contains(*p)) else {
            return;
        };
        let mut index = tiles.last().map_or(0, |(i, _)| i + 1);
        let mut x = tiles.last().map_or(row.left(), |(_, r)| r.right());
        if let Some((i, r)) = tiles.iter().find(|(_, r)| point.x < r.center().x) {
            index = *i;
            x = r.left();
        }
        let th = crate::theme::theme();
        ui.painter().vline(
            x,
            row.y_range(),
            egui::Stroke::new(th.capq_drop_mark_width().value(), th.accent_primary()),
        );
        if ui.input(|i| i.pointer.any_released()) {
            if self
                .queue
                .iter()
                .position(|it| it.id == *id)
                .is_some_and(|from| from < index)
            {
                index -= 1;
            }
            self.action = Some(Action::Insert(*id, index));
            egui::DragAndDrop::clear_payload(ui.ctx());
        }
    }
}
