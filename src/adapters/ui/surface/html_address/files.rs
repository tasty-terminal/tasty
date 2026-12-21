//! 확정된 로컬 주소의 폴더만 읽는다. 폴더가 바뀌면 이전 작업의 수신기도 버린다.
use super::*;
use tasty_ui_widgets::{ControlSize, IconButton};

#[derive(Default)]
pub(super) struct Files {
    pub(super) open: bool,
    folder: Option<PathBuf>,
    pending: Option<mpsc::Receiver<Vec<PathBuf>>>,
    paths: Vec<PathBuf>,
    current: Option<usize>,
    cursor: usize,
    step: Option<bool>,
}

fn scan(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().and_then(|x| x.to_str()).is_some_and(|x| {
                ["htm", "html", "svg"]
                    .iter()
                    .any(|e| x.eq_ignore_ascii_case(e))
            }) && p.is_file()
        })
        .collect();
    paths.sort();
    paths
}

impl HtmlAddressBands {
    pub(crate) fn step(&mut self, sid: u32, forward: bool) -> bool {
        let Some(b) = self.bands.get_mut(&sid) else {
            return false;
        };
        if b.files.current.is_none() || b.files.paths.len() < 2 {
            return false;
        }
        b.files.step = Some(forward);
        true
    }
}

impl Files {
    pub(super) fn observe(&mut self, ui: &egui::Ui, document: Option<&str>) {
        let path = document
            .and_then(|s| resolve_html_address(s, None, None, None).ok())
            .and_then(|t| t.local_path);
        let folder = path.as_deref().and_then(Path::parent);
        if folder != self.folder.as_deref() {
            *self = Self::default();
            if let Some(folder) = folder {
                self.folder = Some(folder.to_owned());
                let dir = folder.to_owned();
                let (tx, rx) = mpsc::channel();
                self.pending = Some(rx);
                if let Err(err) =
                    std::thread::Builder::new()
                        .name("html-files".into())
                        .spawn(move || {
                            drop(tx.send(scan(&dir))); // reason: 폴더가 바뀌거나 화면이 닫히면 이전 결과는 버린다.
                        })
                {
                    tracing::warn!("HTML folder scan: {err}");
                }
            }
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(paths) => {
                    self.paths = paths;
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(LOOKUP_POLL),
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
            }
        }
        let current = path.and_then(|p| self.paths.binary_search(&p).ok());
        if current != self.current {
            self.step = None;
        }
        self.current = current;
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        rect: egui::Rect,
    ) -> (egui::Rect, Option<String>) {
        let size = ControlSize::Sm.height(theme);
        let gap = theme.html_address_bar_nav_gap().value();
        let width = (size + gap) * 3.0 + theme.html_address_bar_padding_x().value();
        self.open = false;
        let mut bar = rect;
        let mut selected = None;
        let n = self.paths.len();
        let enabled = self.current.is_some() && n > 1;
        if rect.width() > width + theme.html_address_field_min_width().value() + size * 3.0 {
            bar.max.x -= width;
            let strip = egui::Rect::from_min_max(
                bar.right_top(),
                egui::pos2(
                    rect.right(),
                    rect.top() + theme.html_address_bar_height().value(),
                ),
            );
            ui.painter()
                .rect_filled(strip, 0.0, theme.html_address_bar_bg().to_egui());
            ui.painter().hline(
                strip.x_range(),
                strip.bottom() - theme.border_width.value() / 2.0,
                egui::Stroke::new(
                    theme.border_width.value(),
                    theme.html_address_bar_border().to_egui_premultiplied(),
                ),
            );
            let mut x = bar.right();
            let y = bar.top() + (theme.html_address_bar_height().value() - size) / 2.0;
            for (index, (icon, label)) in [
                (
                    tasty_icons::CHEVRON_LEFT,
                    "settings.keybindings.viewer_prev_label",
                ),
                (tasty_icons::LIST, "settings.keybindings.viewer_files"),
                (
                    tasty_icons::CHEVRON_RIGHT,
                    "settings.keybindings.viewer_next_label",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let cell = egui::Rect::from_min_size(egui::pos2(x, y), egui::Vec2::splat(size));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("files", index))
                        .max_rect(cell),
                );
                let response = IconButton::new()
                    .size(ControlSize::Sm)
                    .enabled(enabled)
                    .show(&mut child, theme, &|ui, r, c| {
                        icon.image(r.height(), c).paint_at(ui, r)
                    })
                    .on_hover_text(crate::i18n::t(label));
                if index == 1 {
                    selected = file_menu(
                        ui,
                        theme,
                        &response,
                        &self.paths,
                        self.current.unwrap_or_default(),
                        &mut self.cursor,
                    );
                    self.open = egui::Popup::is_id_open(ui.ctx(), response.id.with("folder-files"));
                } else if response.clicked() && enabled {
                    self.step = Some(index == 2);
                }
                x += size + gap;
            }
        }
        if let Some(forward) = self.step.take()
            && let Some(i) = self.current
            && enabled
        {
            selected = Some(if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            });
        }
        (
            bar,
            selected
                .and_then(|i| url::Url::from_file_path(&self.paths[i]).ok())
                .map(|u| u.to_string()),
        )
    }
}
fn file_menu(
    ui: &mut egui::Ui,
    theme: &Theme,
    response: &egui::Response,
    files: &[impl AsRef<std::path::Path>],
    current: usize,
    cursor: &mut usize,
) -> Option<usize> {
    let id = response.id.with("folder-files");
    let opened = response.clicked();
    if opened {
        *cursor = current;
        egui::Popup::toggle_id(ui.ctx(), id);
    }
    if !egui::Popup::is_id_open(ui.ctx(), id) {
        return None;
    }
    if files.len() < 2
        || !response.enabled()
        || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        egui::Popup::close_all(ui.ctx());
        return None;
    }
    let mut picked = None;
    *cursor = (*cursor).min(files.len() - 1);
    let key = |k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    let up = key(egui::Key::ArrowUp);
    let down = key(egui::Key::ArrowDown);
    if up {
        *cursor = (*cursor + files.len() - 1) % files.len();
    }
    if down {
        *cursor = (*cursor + 1) % files.len();
    }
    if !opened && key(egui::Key::Enter) {
        picked = Some(*cursor);
    }
    tasty_egui_theme::with_popover_frame(ui, theme, |ui| {
        tasty_egui_theme::popup_below_widget(
            ui,
            id,
            response,
            egui::PopupCloseBehavior::CloseOnClick,
            |ui| {
                egui::ScrollArea::vertical()
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .max_height(ui.ctx().viewport_rect().height() / 2.0)
                    .show(ui, |ui| {
                        for (index, path) in files.iter().enumerate() {
                            let Some(name) = path.as_ref().file_name() else {
                                continue;
                            };
                            let row = tasty_ui_widgets::menu_option(
                                ui,
                                theme,
                                &name.to_string_lossy(),
                                index == current,
                            );
                            if index == *cursor {
                                tasty_ui_widgets::paint_inset_ring(
                                    ui.painter(),
                                    theme,
                                    row.rect,
                                    theme.border_width,
                                    theme.border_focus().to_egui(),
                                );
                                if opened || up || down {
                                    row.scroll_to_me(Some(egui::Align::Center));
                                }
                            }
                            if row.clicked() {
                                picked = Some(index);
                            }
                        }
                    });
            },
        );
    });
    if picked.is_some() {
        egui::Popup::close_all(ui.ctx());
    }
    picked.filter(|&index| index != current)
}
