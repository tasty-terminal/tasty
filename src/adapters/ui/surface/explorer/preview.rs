//! 목록 오른쪽 미리보기 패널. 시안 `YPreview`(갤러리 "Preview panel")를 따른다.
//! 폭은 `explorer_preview_width`(288)에서 시작해 경계선을 끌어 `explorer_preview_min_width`…`max_width`
//! 사이로 바꾸며 이 탐색기 동안 기억한다. 칸이 좁아 목록 최소 폭을 남기지 못하면 패널만 숨고 토글은 켜진 채다.
//! 선택이 하나일 때 그 항목을 보인다. 선택이 없으면 "Select a file", 여러 개면 개수와 하나를 고르라는 안내다. 새 선택은 이전 미리보기를 바로 지우고 읽기가 끝날 때까지 Loading 을 보인다.
//! 읽기는 read worker 가 맡는다(`local_reads::preview`). 원격 탐색기는 파일 내용을 받을 경로가 없어
//! 지원하지 않는 형식 상태를 보인다.

use std::path::PathBuf;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::state_screen;
use super::view::{DirEntryInfo, ExplorerView, human_size};
use crate::adapters::ui::chrome::icons;
use crate::app::files::local_reads::{
    self, MAX_DECODE_ALLOC, MAX_IMAGE_SIDE, PREVIEW_MAX_BYTES, PreviewData, Query, ReadRequests,
    TooLarge,
};
use crate::core::fs_list::ContentKey;
use crate::i18n::{t, t_count, t_fmt, t_fmt2};
use tasty_model::ExplorerPreview;

/// 패널 본문 상태.
enum Body {
    /// 선택이 없거나 둘 이상이다.
    NoTarget,
    Loading,
    Text(String),
    Image {
        image: Option<egui::ColorImage>,
        texture: Option<egui::TextureHandle>,
        size: [usize; 2],
    },
    Unsupported,
    TooLarge(TooLarge),
    Error(String),
}

/// 탐색기 하나의 미리보기 패널 상태.
pub struct PreviewPane {
    /// 토글. 칸이 좁아 패널이 숨어도 켜진 채다.
    pub open: bool,
    /// 사용자가 끌어 정한 폭을 UI 배율로 나눈 값. `None` 이면 토큰 기본값을 쓴다.
    width: Option<f32>,
    /// 지금 보이는 항목, 그 내용 키(수정 시각·크기·Unix 의 inode·ctime), 그림을 맞춘 최대 표시 폭(물리 px),
    /// 원격 여부. 파일이 바뀌거나 배율이 바뀌어 최대 표시 폭이 달라지면 다시 읽는다. 원격 여부가 바뀌면
    /// 같은 경로라도 다른 파일이다.
    shown: Option<(PathBuf, ContentKey, u32, bool)>,
    query: Option<Query<PreviewData>>,
    body: Body,
    /// view 와 model 이 마지막으로 같았던 값. 받아 오거나 model 에 남기면 갱신한다.
    /// model 이 이 값과 달라지면 다른 경로가 바꾼 것이므로 다시 받는다. 같은 surface id 로 kind 를
    /// 바꿨다 돌아와 새 `ExplorerPanel` 이 기본값으로 생긴 경우도 여기서 잡는다(view 는 id 로 남는다).
    known: Option<ExplorerPreview>,
    /// 사용자가 토글·폭을 바꿔 model 에 아직 남기지 않았다.
    changed: bool,
    /// 경계선을 끌어 폭을 바꿨고 그 끌기가 끝나지 않았다.
    resizing: bool,
}

impl Default for PreviewPane {
    fn default() -> Self {
        Self {
            open: false,
            width: None,
            shown: None,
            query: None,
            body: Body::NoTarget,
            known: None,
            changed: false,
            resizing: false,
        }
    }
}

impl PreviewPane {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.changed = true;
        if !self.open {
            self.shown = None;
            self.query = None;
            self.body = Body::NoTarget;
        }
    }

    /// model 값이 마지막으로 맞춘 값과 다를 때만 받는다. 처음 그릴 때는 레이아웃에서 복원한 값을 받는다.
    /// 끌기 중처럼 view 만 바뀐 동안에는 model 이 그대로라 덮어쓰지 않는다.
    pub(super) fn adopt(&mut self, model: &ExplorerPreview) {
        if self.known == Some(*model) {
            return;
        }
        self.known = Some(*model);
        self.changed = false;
        self.resizing = false;
        if self.open && !model.open {
            self.shown = None;
            self.query = None;
            self.body = Body::NoTarget;
        }
        self.open = model.open;
        self.width = model.width.map(LogicalPx::value);
    }

    /// 사용자가 바꾼 토글·폭이 있으면 model 에 남길 값을 꺼낸다.
    pub fn take_change(&mut self) -> Option<ExplorerPreview> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let preview = ExplorerPreview {
            open: self.open,
            width: self.width.map(LogicalPx),
        };
        // model 이 곧 이 값이 된다. 다음 프레임에 자기 변경을 다시 받지 않게 한다.
        self.known = Some(preview);
        Some(preview)
    }

    /// 경계선 끌기가 끝났으면 바꾼 폭을 한 번 남기게 한다. 폭이 바뀌지 않은 누름은 남길 것이 없다.
    pub(super) fn finish_resize(&mut self) {
        self.changed |= std::mem::take(&mut self.resizing);
    }

    pub(super) fn poll(&mut self, owner: &mut ReadRequests) -> bool {
        let Some(result) = self.query.as_mut().and_then(|q| q.poll(owner)) else {
            return false;
        };
        self.query = None;
        self.body = match result {
            Ok(PreviewData::Text(text)) => Body::Text(text),
            Ok(PreviewData::Image { image, size }) => Body::Image {
                size,
                image: Some(image),
                texture: None,
            },
            Ok(PreviewData::Unsupported) => Body::Unsupported,
            Ok(PreviewData::TooLarge(by)) => Body::TooLarge(by),
            Err(error) => Body::Error(error.to_string()),
        };
        true
    }

    /// 보일 항목이 바뀌었으면 이전 내용을 지우고 새로 읽는다.
    fn retarget(&mut self, target: Option<&DirEntryInfo>, remote: bool, fit_width: u32) {
        let key = target.map(|e| (e.path.clone(), e.content_key(), fit_width, remote));
        if key == self.shown {
            return;
        }
        self.shown = key;
        self.query = None;
        self.body = match target {
            None => Body::NoTarget,
            Some(e) if e.is_dir || remote => Body::Unsupported,
            Some(e) => {
                self.query = Some(local_reads::preview(e.path.clone(), fit_width));
                Body::Loading
            }
        };
    }
}

/// 패널이 켜져 있고 자리가 있으면 받은 ui 의 오른쪽에 패널과 경계선을 그리고, 목록을 그릴 왼쪽 ui 를 돌려준다.
/// 목록 영역을 키보드 이동·영역 선택에 남기고, 영역 선택의 자동 스크롤 양을 목록 스크롤 입력에 넣는다.
pub(super) fn split(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &mut ExplorerView,
    id_suffix: &str,
) -> egui::Ui {
    let list_ui = split_panel(ui, theme, view, id_suffix);
    view.list_rect = Some(list_ui.max_rect().intersect(list_ui.clip_rect()));
    view.list_layout = None;
    view.marquee.feed_scroll(&list_ui);
    list_ui
}

fn split_panel(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &mut ExplorerView,
    id_suffix: &str,
) -> egui::Ui {
    let full = ui.available_rect_before_wrap();
    // 자식 ui 는 부모 커서를 옮기지 않으므로 받은 영역 전체를 부모에 먼저 잡아 둔다.
    ui.advance_cursor_after_rect(full);
    let whole = |ui: &mut egui::Ui| {
        ui.new_child(
            egui::UiBuilder::new()
                .max_rect(full)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        )
    };
    if !view.preview.open {
        return whole(ui);
    }
    let min = theme.explorer_preview_min_width().value();
    let max = theme.explorer_preview_max_width().value();
    let line = theme.border_width.value();
    let list_min = theme.explorer_list_min_width().value();
    if full.width() < min + line + list_min {
        view.preview.finish_resize();
        return whole(ui);
    }
    let zoom = theme.ui_zoom;
    let wanted = view
        .preview
        .width
        .map_or(theme.explorer_preview_width().value(), |w| w * zoom);
    let width = wanted
        .clamp(min, max)
        .min(full.width() - line - list_min)
        .max(min);
    let panel = egui::Rect::from_min_max(egui::pos2(full.right() - width, full.top()), full.max);
    let edge_x = panel.left() - line / 2.0;

    let hit = crate::state::pointer::mouse::DIVIDER_HIT_THRESHOLD.value();
    let grip = egui::Rect::from_min_max(
        egui::pos2(edge_x - hit, full.top()),
        egui::pos2(edge_x + hit, full.bottom()),
    );
    let resp = ui.interact(
        grip,
        ui.scope_id().with(("explorer_preview_split", id_suffix)),
        egui::Sense::drag(),
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if resp.dragged() {
        let next = (width - resp.drag_delta().x).clamp(min, max);
        if next != width {
            view.preview.width = Some(next / zoom);
            view.preview.resizing = true;
        }
    } else {
        // 끌기가 끝나면 한 번만 model 에 남긴다. 모달이 열려 버려진 끌기는 `drag_stopped` 가 오지 않으므로 끄는
        // 중인지로 본다.
        view.preview.finish_resize();
    }
    ui.painter().vline(
        edge_x,
        full.y_range(),
        egui::Stroke::new(line, theme.separator.to_egui_premultiplied()),
    );

    let target = preview_target(view);
    let several = (view.selected.len() > 1).then(|| {
        let folders = view
            .shown()
            .filter(|e| e.is_dir && view.selected.contains(&e.path))
            .count();
        Several {
            count: view.selected.len(),
            folders,
        }
    });
    let remote = view.is_remote();
    // 그림은 패널이 가장 넓을 때의 그림 영역 폭(아래 draw_panel 의 body.shrink(spacing_md))에 맞춰 worker 에서
    // 줄인다. 패널을 줄이면 GPU 가 그만큼만 더 줄인다.
    let fit_width = (theme.explorer_preview_max_width() - theme.spacing_md * 2.0)
        .to_physical(ui.ctx().pixels_per_point())
        .value()
        .ceil() as u32;
    view.preview.retarget(target.as_ref(), remote, fit_width);
    let mut panel_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(panel)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    panel_ui.set_clip_rect(panel.intersect(ui.clip_rect()));
    draw_panel(
        &mut panel_ui,
        theme,
        &mut view.preview,
        target.as_ref(),
        several,
    );

    let list = egui::Rect::from_min_max(full.min, egui::pos2(panel.left() - line, full.bottom()));
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    list_ui.set_clip_rect(list.intersect(ui.clip_rect()));
    list_ui
}

/// 미리보기 대상: 선택이 정확히 하나일 때 그 항목. 하위 폴더 검색 결과도 대상이다.
pub(super) fn preview_target(view: &ExplorerView) -> Option<DirEntryInfo> {
    (view.selected.len() == 1)
        .then(|| view.selected_shown().next())
        .flatten()
        .cloned()
}

/// 여러 개를 골랐을 때의 수. 선택은 보이는 항목에만 남으므로 폴더는 보이는 항목에서 센다.
#[derive(Clone, Copy)]
struct Several {
    count: usize,
    folders: usize,
}

/// 한 항목의 머리 두 줄: 이름과 "종류 · [가로 × 세로 ·] 크기".
fn item_header(pane: &PreviewPane, e: &DirEntryInfo) -> (String, String) {
    let mut facts = super::kind_word(e);
    // 상한을 넘어 펼치지 않은 그림도 머리글에서 읽은 크기를 같은 자리에 보인다.
    let pixels = match &pane.body {
        Body::Image { size, .. } => Some([size[0] as u64, size[1] as u64]),
        Body::TooLarge(TooLarge::Pixels(Some([w, h]))) => Some([u64::from(*w), u64::from(*h)]),
        _ => None,
    };
    if let Some([w, h]) = pixels {
        facts = format!("{facts} · {w} × {h}");
    }
    if !e.is_dir {
        facts = format!("{facts} · {}", human_size(false, e.size));
    }
    (super::display_text::nfc(&e.name).into_owned(), facts)
}

/// 여러 개를 골랐을 때의 머리 두 줄: "N items" 와 "2 files, 1 folder".
fn several_header(several: Several) -> (String, String) {
    let files = several.count.saturating_sub(several.folders);
    (
        t_count(
            "explorer.properties.items",
            several.count as u64,
            &[&several.count.to_string()],
        ),
        crate::adapters::ui::popup::kinds::explorer_properties::kinds_text(files, several.folders),
    )
}

/// 머리 두 줄: 이름(body, 말줄임)과 사실 줄(caption muted).
fn header(ui: &egui::Ui, theme: &Theme, rect: egui::Rect, (name, facts): (String, String)) {
    let pad = theme.spacing_sm.value();
    let inner_w = (rect.width() - pad * 2.0).max(0.0);
    let line = |text: String, size: f32, color: egui::Color32| {
        let mut job =
            egui::text::LayoutJob::simple_singleline(text, egui::FontId::proportional(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(inner_w);
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let primary = theme.text_primary().to_egui();
    let muted = theme.text_muted().to_egui();
    let name = line(name, theme.font_size_body.value(), primary);
    let facts = line(facts, theme.font_size_caption.value(), muted);
    let top = rect.center().y - (name.rect.height() + facts.rect.height()) / 2.0;
    let name_h = name.rect.height();
    let p = ui.painter();
    p.galley(egui::pos2(rect.left() + pad, top), name, primary);
    p.galley(egui::pos2(rect.left() + pad, top + name_h), facts, muted);
}

fn draw_panel(
    ui: &mut egui::Ui,
    theme: &Theme,
    pane: &mut PreviewPane,
    target: Option<&DirEntryInfo>,
    several: Option<Several>,
) {
    let rect = ui.max_rect();
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, theme.bg_panel().to_egui());
    let head_h = theme.explorer_preview_header_height().value();
    let head = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), head_h));
    let sep = egui::Stroke::new(
        theme.border_width.value(),
        theme.separator.to_egui_premultiplied(),
    );
    if let Some(e) = target {
        header(ui, theme, head, item_header(pane, e));
    } else if let Some(several) = several {
        header(ui, theme, head, several_header(several));
    }
    if LogicalPx(rect.height()) - theme.explorer_preview_header_height()
        < theme.explorer_preview_body_min_height()
    {
        return;
    }
    p.hline(head.x_range(), head.bottom(), sep);
    let body = egui::Rect::from_min_max(egui::pos2(rect.left(), head.bottom()), rect.max);
    p.rect_filled(body, 0.0, theme.bg_sidebar().to_egui());
    let pad = theme.spacing_sm.value();
    let mut body_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body.shrink(pad))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    match &mut pane.body {
        Body::Text(text) => {
            let g = ui.painter().layout_no_wrap(
                super::display_text::nfc(text).into_owned(),
                egui::FontId::monospace(theme.font_size_caption.value()),
                theme.text_secondary().to_egui(),
            );
            let clip = body.shrink(pad);
            ui.painter()
                .with_clip_rect(clip.intersect(ui.clip_rect()))
                .galley(clip.min, g, theme.text_secondary().to_egui());
        }
        Body::Image {
            image,
            texture,
            size,
        } => {
            if let Some(img) = image.take() {
                *texture = Some(ui.ctx().load_texture(
                    "explorer_preview",
                    img,
                    egui::TextureOptions::LINEAR,
                ));
            }
            if let Some(tex) = texture {
                let area = body.shrink(theme.spacing_md.value());
                let native = super::thumbs::native_size(ui, *size);
                // 패널에 맞추되 원래 크기보다 키우지 않는다.
                let scale = (area.width() / native.x)
                    .min(area.height() / native.y)
                    .min(1.0);
                let shown = egui::Rect::from_center_size(area.center(), native * scale);
                egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                    .paint_at(ui, shown);
            }
        }
        Body::NoTarget => match several {
            Some(several) => {
                let title = several_title(several.count);
                state_screen::show_preview_state(
                    &mut body_ui,
                    theme,
                    state_screen::PreviewState::Sub(
                        icons::LAYERS,
                        &title,
                        t("explorer.preview.multi_sub"),
                        None,
                    ),
                );
            }
            None => state_screen::show_preview_state(
                &mut body_ui,
                theme,
                state_screen::PreviewState::Plain(icons::FILE, t("explorer.select_file")),
            ),
        },
        Body::Loading => state_screen::show_preview_state(
            &mut body_ui,
            theme,
            state_screen::PreviewState::Loading(t("explorer.preview.loading")),
        ),
        Body::Unsupported => state_screen::show_preview_state(
            &mut body_ui,
            theme,
            state_screen::PreviewState::Plain(icons::FILE, t("explorer.preview.unsupported")),
        ),
        Body::TooLarge(by) => {
            let (sub, reason) = match by {
                TooLarge::Bytes => (bytes_sub(), None),
                TooLarge::Pixels(size) => (pixels_sub(), size.map(pixel_size_text)),
            };
            state_screen::show_preview_state(
                &mut body_ui,
                theme,
                state_screen::PreviewState::Sub(
                    icons::FILE,
                    t("explorer.preview.too_large"),
                    &sub,
                    reason.as_deref(),
                ),
            )
        }
        Body::Error(reason) => state_screen::show_preview_state(
            &mut body_ui,
            theme,
            state_screen::PreviewState::Error(t("explorer.preview.unreadable"), reason),
        ),
    }
}

/// 여러 개 선택 제목. 번역문은 이름 붙은 `{n}` 자리로 개수를 받는다.
fn several_title(count: usize) -> String {
    t("explorer.preview.multi").replace("{n}", &count.to_string())
}

/// 이진 단위 크기. 숫자와 단위가 줄바꿈으로 갈리지 않게 NBSP 로 잇는다.
fn mib(bytes: u64) -> String {
    format!("{}\u{a0}MiB", bytes >> 20)
}

/// 바이트 상한 보조 줄("Over 1 MiB.").
fn bytes_sub() -> String {
    t_fmt("explorer.preview.too_large_sub", &mib(PREVIEW_MAX_BYTES))
}

/// 픽셀 상한 보조 줄. 디코딩 메모리는 이진 단위 MiB 로 쓴다.
fn pixels_sub() -> String {
    t_fmt2(
        "explorer.preview.too_large_pixels_sub",
        &MAX_IMAGE_SIDE.to_string(),
        &mib(MAX_DECODE_ALLOC),
    )
}

/// 상한을 넘은 그림의 실제 크기 줄.
fn pixel_size_text([w, h]: [u32; 2]) -> String {
    format!("{w} × {h}\u{a0}px")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn low_panel_hides_every_body_and_separator_at_the_exact_threshold() {
        let theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        for delta in [-1.0, 0.0, 1.0] {
            for body in [
                Body::Text("preview sentinel".into()),
                Body::Loading,
                Body::Unsupported,
                Body::TooLarge(TooLarge::Bytes),
                Body::Error("read sentinel".into()),
                Body::NoTarget,
                Body::Image {
                    image: None,
                    texture: None,
                    size: [10, 10],
                },
            ] {
                let ctx = tasty_egui_theme::new_context();
                let mut pane = PreviewPane {
                    body,
                    ..Default::default()
                };
                let height = theme.explorer_preview_header_height()
                    + theme.explorer_preview_body_min_height()
                    + LogicalPx(delta);
                let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let rect = egui::Rect::from_min_size(
                                    ui.min_rect().min,
                                    egui::vec2(
                                        theme.explorer_preview_width().value(),
                                        height.value(),
                                    ),
                                );
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                                draw_panel(&mut child, &theme, &mut pane, None, None);
                            })
                    });
                });
                output.textures_delta.clear();
                let separator = output.shapes.iter().any(|s| {
                    matches!(s.shape,
                    egui::Shape::LineSegment { points, .. }
                    if points[0].y == theme.explorer_preview_header_height().value()
                        && points[1].y == points[0].y)
                });
                assert_eq!(separator, delta >= 0.0, "body offset {delta}");
                if delta < 0.0 {
                    assert!(
                        !output
                            .shapes
                            .iter()
                            .any(|s| matches!(s.shape, egui::Shape::Text(_)))
                    );
                }
            }
        }
    }

    #[test]
    fn the_header_gives_the_real_size_of_a_picture_over_the_pixel_limit() {
        crate::i18n::init("en");
        let entry = DirEntryInfo {
            path: PathBuf::from("/srv/scan-poster.tif"),
            name: "scan-poster.tif".into(),
            is_dir: false,
            size: 2048,
            modified: None,
            ext: "tif".into(),
            ..Default::default()
        };
        let mut pane = PreviewPane {
            body: Body::TooLarge(TooLarge::Pixels(Some([20000, 14000]))),
            ..Default::default()
        };
        assert_eq!(
            item_header(&pane, &entry).1,
            "TIF image · 20000 × 14000 · 2.0 KB"
        );
        pane.body = Body::TooLarge(TooLarge::Pixels(None));
        assert_eq!(item_header(&pane, &entry).1, "TIF image · 2.0 KB");
    }

    #[test]
    fn several_selected_and_the_pixel_limit_have_their_own_lines() {
        crate::i18n::init("en");
        assert_eq!(several_title(3), "3 items selected");
        let (name, facts) = several_header(Several {
            count: 3,
            folders: 1,
        });
        assert_eq!(name, t_fmt("explorer.properties.items", "3"));
        assert_eq!(facts, "2 files, 1 folder");
        assert_eq!(
            pixels_sub(),
            "Over 16384\u{a0}px on a side, or needs more than 256\u{a0}MiB to decode."
        );
        assert_eq!(bytes_sub(), "Over 1\u{a0}MiB.");
        assert_eq!(pixel_size_text([20000, 14000]), "20000 × 14000\u{a0}px");
    }

    #[test]
    fn the_model_state_is_adopted_when_it_changes_and_user_changes_are_reported_once() {
        let mut pane = PreviewPane::default();
        let saved = ExplorerPreview {
            open: true,
            width: Some(LogicalPx(320.0)),
        };
        pane.adopt(&saved);
        assert!(pane.open);
        assert_eq!(pane.width, Some(320.0));
        assert_eq!(pane.take_change(), None, "restoring is not a user change");

        // model 이 그대로면 view 에서 바꾼 값을 덮어쓰지 않는다(끌기 중 등).
        pane.width = Some(400.0);
        pane.adopt(&saved);
        assert_eq!(pane.width, Some(400.0));

        pane.toggle();
        let reported = ExplorerPreview {
            open: false,
            width: Some(LogicalPx(400.0)),
        };
        assert_eq!(pane.take_change(), Some(reported));
        assert_eq!(pane.take_change(), None);
        // model 이 알린 값으로 바뀐 뒤에는 다시 받을 것이 없다.
        pane.adopt(&reported);
        assert!(!pane.open);

        // 다른 경로가 model 을 바꾸면 따라간다.
        pane.adopt(&saved);
        assert!(pane.open);
        assert_eq!(pane.width, Some(320.0));
        assert_eq!(pane.take_change(), None);
    }

    use super::super::view::{ExplorerViewStore, LoadState};
    use crate::app::files::local_reads::LocalReads;
    use std::path::Path;

    const FIT: u32 = 100;

    fn listed(path: &Path) -> DirEntryInfo {
        crate::core::fs_list::read_dir_entries(path.parent().unwrap())
            .unwrap()
            .into_iter()
            .find(|e| e.path == path)
            .expect("listed")
    }

    fn write_text(path: &Path, text: &str, at: u64) -> DirEntryInfo {
        std::fs::write(path, text).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at))
            .unwrap();
        drop(file);
        listed(path)
    }

    /// 요청을 worker 에 넘기기만 하고 끝나기를 기다린다. 결과는 받지 않은 채 영수증 채널에 남는다.
    fn submit_and_wait(pane: &mut PreviewPane, owner: &mut LocalReads) {
        owner.drive(|requests| {
            pane.poll(requests);
            true
        });
        owner.wait_idle();
    }

    /// 읽기가 끝날 때까지 받는다.
    fn settle(pane: &mut PreviewPane, owner: &mut LocalReads) {
        while pane.query.is_some() {
            owner.reap();
            owner.drive(|requests| {
                pane.poll(requests);
                true
            });
            std::thread::yield_now();
        }
    }

    fn text_of(pane: &PreviewPane) -> Option<&str> {
        match &pane.body {
            Body::Text(text) => Some(text),
            _ => None,
        }
    }

    fn shutdown(mut owner: LocalReads) {
        while owner.poll_shutdown() != 0 {
            std::thread::yield_now();
        }
    }

    /// 넓은 칸에 패널을 한 번 그린다. 그린 글자를 돌려준다.
    fn frame(view: &mut ExplorerView) -> Vec<String> {
        let theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        let ctx = tasty_egui_theme::new_context();
        let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        split(ui, &theme, view, "test");
                    })
            });
        });
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// 경계선을 끄는 시험의 창 폭. 패널은 오른쪽에 기본 폭으로 선다.
    const WIDE: f32 = 1000.0;

    /// 한 화면에 패널을 한 패스 그리고, 그 패스가 model 에 남기려는 값을 돌려준다.
    fn drag_frame(
        ctx: &egui::Context,
        view: &mut ExplorerView,
        events: Vec<egui::Event>,
    ) -> Option<ExplorerPreview> {
        let theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDE, 600.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        split(ui, &theme, view, "test");
                    })
            });
        })
        .textures_delta
        .clear();
        view.preview.take_change()
    }

    /// Given 미리보기 경계선을 누른 채(끌었거나 그대로), When 버튼을 떼거나 모달이 열려 포인터를 끝내면, Then 끈
    /// 때만 마지막으로 보인 폭이 한 번 나가고 끌지 않았으면 나가지 않는다.
    #[test]
    fn the_dragged_width_is_reported_once_however_the_drag_ends() {
        let start = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0)
            .explorer_preview_width()
            .value();
        let grip = egui::pos2(WIDE - start, 300.0);
        let button = |x: f32, pressed| egui::Event::PointerButton {
            pos: egui::pos2(x, grip.y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let moved = |x: f32| egui::Event::PointerMoved(egui::pos2(x, grip.y));
        for (modal, by) in [(false, 40.0), (true, 40.0), (false, 0.0), (true, 0.0)] {
            let mut store = ExplorerViewStore::default();
            let mut panel = tasty_model::ExplorerPanel::new(5, PathBuf::from("/w"));
            panel.preview.open = true;
            let view = store.get_or_init(&panel, None);
            let ctx = tasty_egui_theme::new_context();
            drag_frame(&ctx, view, vec![]);
            drag_frame(&ctx, view, vec![moved(grip.x)]);
            drag_frame(&ctx, view, vec![button(grip.x, true)]);
            if by != 0.0 {
                assert_eq!(drag_frame(&ctx, view, vec![moved(grip.x - by)]), None);
            }
            let mut events = vec![];
            if modal {
                let mut cuts =
                    crate::adapters::ui::popup::key_input::frame_keys::InputCuts::default();
                let mut popups = crate::adapters::ui::PopupManager::new();
                crate::gfx::gpu::pointer_end::end_pointer(
                    &ctx,
                    &mut events,
                    &mut cuts,
                    &mut popups,
                );
            } else {
                events.push(button(grip.x - by, false));
            }
            let mut sent = vec![drag_frame(&ctx, view, events)];
            sent.extend((0..3).map(|_| drag_frame(&ctx, view, vec![])));
            let sent: Vec<_> = sent.into_iter().flatten().collect();
            let want = ExplorerPreview {
                open: true,
                width: Some(LogicalPx(start + by)),
            };
            let want = if by == 0.0 { vec![] } else { vec![want] };
            assert_eq!(sent, want, "modal={modal} by={by}");
        }
    }

    #[test]
    fn a_late_result_for_the_previous_target_never_replaces_the_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let a = write_text(&dir.path().join_local("a.txt"), "alpha", 1_000_000);
        let b = write_text(&dir.path().join_local("b.txt"), "beta", 1_000_000);
        std::fs::create_dir(dir.path().join_local("sub")).unwrap();
        let sub = listed(&dir.path().join_local("sub"));
        let mut owner = LocalReads::default();
        let mut pane = PreviewPane::default();

        pane.retarget(Some(&a), false, FIT);
        submit_and_wait(&mut pane, &mut owner);
        pane.retarget(Some(&b), false, FIT);
        settle(&mut pane, &mut owner);
        assert_eq!(text_of(&pane), Some("beta"));

        // 새 대상이 읽지 않는 항목(폴더)이나 선택 없음이어도 앞 결과가 들어오지 않는다.
        for (label, next) in [("folder", Some(&sub)), ("none", None)] {
            pane.retarget(Some(&a), false, FIT);
            submit_and_wait(&mut pane, &mut owner);
            pane.retarget(next, false, FIT);
            let mut changed = false;
            owner.drive(|requests| {
                changed |= pane.poll(requests);
                true
            });
            assert!(!changed, "the old read is dropped for {label}");
            assert!(text_of(&pane).is_none());
        }
        shutdown(owner);
    }

    #[test]
    fn a_new_modified_time_reads_the_same_file_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("a.txt");
        let mut owner = LocalReads::default();
        let mut pane = PreviewPane::default();
        let old = write_text(&path, "first", 1_000_000);
        pane.retarget(Some(&old), false, FIT);
        settle(&mut pane, &mut owner);
        assert_eq!(text_of(&pane), Some("first"));

        let new = write_text(&path, "second", 2_000_000);
        pane.retarget(Some(&new), false, FIT);
        assert!(
            matches!(pane.body, Body::Loading),
            "the old text is cleared"
        );
        settle(&mut pane, &mut owner);
        assert_eq!(text_of(&pane), Some("second"));
        shutdown(owner);
    }

    /// 수정 시각을 되돌린 크기가 다른 교체. OS 값을 지워 크기만으로 가르는지 본다.
    #[test]
    fn a_replacement_with_the_same_modified_time_and_another_size_reads_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("a.txt");
        let mut owner = LocalReads::default();
        let mut pane = PreviewPane::default();
        let mut old = write_text(&path, "first", 1_000_000);
        old.change = None;
        pane.retarget(Some(&old), false, FIT);
        settle(&mut pane, &mut owner);

        let mut new = write_text(&path, "replaced", 1_000_000);
        new.change = None;
        assert_eq!(old.modified, new.modified);
        pane.retarget(Some(&new), false, FIT);
        assert!(
            matches!(pane.body, Body::Loading),
            "the old text is cleared"
        );
        settle(&mut pane, &mut owner);
        assert_eq!(text_of(&pane), Some("replaced"));
        shutdown(owner);
    }

    /// 크기도 수정 시각도 같은 교체는 Unix 에서 ctime 으로 가른다(같은 틱을 피해 잠깐 기다린다).
    #[cfg(unix)]
    #[test]
    fn a_replacement_with_the_same_size_and_modified_time_reads_again_on_unix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("a.txt");
        let mut owner = LocalReads::default();
        let mut pane = PreviewPane::default();
        let old = write_text(&path, "first", 1_000_000);
        pane.retarget(Some(&old), false, FIT);
        settle(&mut pane, &mut owner);

        tasty_utils::time::sleep(std::time::Duration::from_millis(50));
        let new = write_text(&path, "other", 1_000_000);
        assert_eq!((old.size, old.modified), (new.size, new.modified));
        pane.retarget(Some(&new), false, FIT);
        settle(&mut pane, &mut owner);
        assert_eq!(text_of(&pane), Some("other"));

        let again = listed(&path);
        pane.retarget(Some(&again), false, FIT);
        assert!(pane.query.is_none(), "an untouched file is not read again");
        shutdown(owner);
    }

    #[test]
    fn a_mirror_explorer_shows_unsupported_and_never_reads_the_local_file() {
        let dir = tempfile::tempdir().unwrap();
        let entry = write_text(&dir.path().join_local("a.txt"), "local", 1_000_000);
        let mut owner = LocalReads::default();
        let mut view = ExplorerView::new();
        view.entries = vec![entry.clone()].into();
        view.select_only(&entry.path);
        view.preview.open = true;
        view.mirror_ws_id = Some(3);
        frame(&mut view);
        assert!(matches!(view.preview.body, Body::Unsupported));
        assert!(view.preview.query.is_none(), "nothing is read for a mirror");

        // 같은 경로라도 로컬이면 읽고, 다시 mirror 가 되면 읽은 로컬 내용을 보이지 않는다.
        view.mirror_ws_id = None;
        frame(&mut view);
        assert!(view.preview.query.is_some(), "a local explorer reads it");
        settle(&mut view.preview, &mut owner);
        assert_eq!(text_of(&view.preview), Some("local"));
        view.mirror_ws_id = Some(3);
        let texts = frame(&mut view);
        assert!(matches!(view.preview.body, Body::Unsupported));
        assert!(!texts.iter().any(|t| t == "local"), "{texts:?}");
        shutdown(owner);
    }

    #[test]
    fn decomposed_text_and_name_are_drawn_composed_but_kept_as_read() {
        let dir = tempfile::tempdir().unwrap();
        let name = "cafe\u{301} \u{1100}\u{1161}.txt";
        let body = "e\u{301} \u{1100}\u{1161}";
        let entry = write_text(&dir.path().join_local(name), body, 1_000_000);
        let mut owner = LocalReads::default();
        let mut view = ExplorerView::new();
        view.entries = vec![entry.clone()].into();
        view.select_only(&entry.path);
        view.preview.open = true;
        frame(&mut view);
        settle(&mut view.preview, &mut owner);
        let texts = frame(&mut view);
        assert!(texts.iter().any(|t| t == "\u{e9} \u{ac00}"), "{texts:?}");
        assert!(
            texts.iter().any(|t| t == "caf\u{e9} \u{ac00}.txt"),
            "{texts:?}"
        );
        assert_eq!(
            text_of(&view.preview),
            Some(body),
            "the read text is unchanged"
        );
        assert_eq!(view.entries[0].name, name, "the entry keeps its name");
        assert_eq!(std::fs::read_to_string(&entry.path).unwrap(), body);
        shutdown(owner);
    }

    #[test]
    fn closing_the_tab_leaves_no_late_preview_of_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join_local("first");
        let second = dir.path().join_local("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let file = write_text(&first.join_local("a.txt"), "first tab", 1_000_000);
        let mut panel = tasty_model::ExplorerPanel::new(7, first.clone());
        panel.add_tab();
        panel.active_tab_mut().navigate_to(second.clone());
        panel.active = 0;
        let mut owner = LocalReads::default();
        let mut store = ExplorerViewStore::default();
        let loaded = |store: &mut ExplorerViewStore, owner: &mut LocalReads| loop {
            owner.reap();
            owner.drive(|requests| {
                store.poll_local_reads(requests);
                true
            });
            if !matches!(store.get(7).unwrap().state, LoadState::Loading) {
                return;
            }
            std::thread::yield_now();
        };
        store.get_or_init(&panel, None);
        loaded(&mut store, &mut owner);
        let view = store.get_mut(7).unwrap();
        view.select_only(&file.path);
        view.preview.open = true;
        frame(view);
        assert!(view.preview.query.is_some());
        submit_and_wait(&mut store.get_mut(7).unwrap().preview, &mut owner);

        panel.close_tab(0);
        store.get_or_init(&panel, None);
        loaded(&mut store, &mut owner);
        let view = store.get_mut(7).unwrap();
        let texts = frame(view);
        assert!(matches!(view.preview.body, Body::NoTarget));
        assert!(!texts.iter().any(|t| t.contains("first tab")), "{texts:?}");
        shutdown(owner);
    }

    #[test]
    fn closing_the_explorer_drops_its_reads_and_a_new_view_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join_local("photo.png");
        image::RgbImage::new(2, 2).save(&image).unwrap();
        let image = listed(&image);
        let text = write_text(&dir.path().join_local("a.txt"), "closed", 1_000_000);
        let panel = tasty_model::ExplorerPanel::new(7, dir.path().into());
        let mut owner = LocalReads::default();
        let mut store = ExplorerViewStore::default();
        let view = store.get_or_init(&panel, None);
        view.thumbs.want(&image, false);
        view.preview.open = true;
        view.preview.retarget(Some(&text), false, FIT);
        owner.drive(|requests| {
            store.poll_local_reads(requests);
            true
        });
        owner.wait_idle();

        store.drop_view(panel.id);
        let mut changed = false;
        owner.drive(|requests| {
            changed |= store.poll_local_reads(requests);
            true
        });
        assert!(!changed, "results of a closed explorer reach no view");
        let again = store.get_or_init(&panel, None);
        assert_eq!(again.thumbs.cached(), 0);
        assert!(again.preview.query.is_none());
        assert!(matches!(again.preview.body, Body::NoTarget));
        shutdown(owner);
    }
}
