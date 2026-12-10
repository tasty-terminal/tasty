//! Layouts › Dividers & surfaces(시안 Surface focus states 절)의 `empty-surface-reason`.
//! 시안 `layouts/empty-surface.jsx`의 Spec과 view 12개를 같은 이름으로 옮긴다. 바탕·사유 문장·
//! 버튼은 본체와 같은 `tasty_ui_widgets::empty_surface`로 그리고, 문구는 본체와 같은
//! `lang/*.toml`에서 읽는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{EmptySurfaceView, empty_reason_line_fit, empty_surface};

use crate::catalog::spec::{StageVariant, TokenChip, cluster, meta, note, stage};
use crate::i18n::{t_lang, translated_languages};

/// 시안 무대 크기. 네 칸 무대는 300 × 200, view 는 360 × 220, 좁은 분할은 한 칸 180.
const STAGE_W: LogicalPx = LogicalPx(300.0);
const STAGE_H: LogicalPx = LogicalPx(200.0);
const VIEW_W: LogicalPx = LogicalPx(360.0);
const VIEW_H: LogicalPx = LogicalPx(220.0);
const SPLIT_W: LogicalPx = LogicalPx(180.0);
/// 긴 이름 좁은 분할 view 의 높이(시안 `h={170}`): 다 들어가지 않아 잘리는 칸.
const SPLIT_LOW_H: LogicalPx = LogicalPx(170.0);
/// 낮은 surface view 두 높이(시안 `h={100}`·`h={64}`): 한 줄, 그리고 한 줄도 안 들어가는 칸.
const SHORT_H: LogicalPx = LogicalPx(100.0);
const TOO_SHORT_H: LogicalPx = LogicalPx(64.0);

/// 사유 종류. 시안 `reason.kind`.
#[derive(Clone, Copy)]
enum Kind {
    Disabled,
    Removed,
    Disconnected,
}

#[derive(Clone, Copy)]
struct Reason {
    kind: Kind,
    plugin: &'static str,
}

const MD: Reason = Reason {
    kind: Kind::Disabled,
    plugin: "Markdown Viewer",
};
const LONG: Reason = Reason {
    kind: Kind::Disconnected,
    plugin: "Acme Corporation Internal Observability Dashboards and Trace Explorer (beta build)",
};

fn sentence(lang: &str, reason: Reason) -> String {
    let template = match reason.kind {
        Kind::Disabled => t_lang(lang, "empty_surface.reason_plugin_disabled"),
        Kind::Removed => t_lang(lang, "empty_surface.reason_plugin_removed"),
        Kind::Disconnected => t_lang(lang, "empty_surface.reason_plugin_disconnected"),
    };
    tasty_i18n::fill_args(template, &[reason.plugin])
}

/// 빈 surface 한 칸(시안 `EmptySurface`).
fn surface(
    ui: &mut egui::Ui,
    theme: &Theme,
    lang: &str,
    focused: bool,
    reason: Option<Reason>,
    w: LogicalPx,
    h: LogicalPx,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w.value(), h.value()), egui::Sense::hover());
    let text = reason.map(|r| sentence(lang, r));
    empty_surface(
        ui,
        theme,
        rect,
        &EmptySurfaceView {
            focused,
            button_label: t_lang(lang, "convert_popup.title"),
            reason: text.as_deref(),
        },
    );
}

/// 한 분할의 두 빈 surface 와 그 사이 분할선(시안 `Split`).
fn split(ui: &mut egui::Ui, theme: &Theme, reason: Reason, h: LogicalPx) {
    let line = theme.border_width.value();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(SPLIT_W.value() * 2.0 + line, h.value()),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, 0.0, theme.border_frame().to_egui());
    for (i, focused) in [true, false].into_iter().enumerate() {
        let left = rect.left() + i as f32 * (SPLIT_W.value() + line);
        let cell = egui::Rect::from_min_size(
            egui::pos2(left, rect.top()),
            egui::vec2(SPLIT_W.value(), h.value()),
        );
        let text = sentence("en", reason);
        empty_surface(
            ui,
            theme,
            cell,
            &EmptySurfaceView {
                focused,
                button_label: t_lang("en", "convert_popup.title"),
                reason: Some(&text),
            },
        );
    }
}

fn view(ui: &mut egui::Ui, theme: &Theme, name: &str, add: impl FnOnce(&mut egui::Ui)) {
    cluster(ui, theme, name, add);
}

/// Spec `empty-surface-reason`.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, focused, reason) in [
            ("no reason · focused", true, None),
            ("no reason · unfocused", false, None),
            ("reason · focused", true, Some(MD)),
            ("reason · unfocused", false, Some(MD)),
        ] {
            cluster(ui, theme, label, |ui| {
                surface(ui, theme, "en", focused, reason, STAGE_W, STAGE_H)
            });
        }
    });
    stage(ui, theme, StageVariant::Wrap, |ui| {
        let one = |kind, plugin| Some(Reason { kind, plugin });
        for (name, focused, reason) in [
            ("empty-surface-no-reason-focused", true, None),
            ("empty-surface-no-reason-unfocused", false, None),
            ("empty-surface-reason-disabled-focused", true, Some(MD)),
            ("empty-surface-reason-disabled-unfocused", false, Some(MD)),
            (
                "empty-surface-reason-removed",
                true,
                one(Kind::Removed, "Git Viewer"),
            ),
            (
                "empty-surface-reason-disconnected",
                false,
                one(Kind::Disconnected, "HTML Viewer"),
            ),
            ("empty-surface-reason-long-name", true, Some(LONG)),
        ] {
            view(ui, theme, name, |ui| {
                surface(ui, theme, "en", focused, reason, VIEW_W, VIEW_H)
            });
        }
        view(ui, theme, "empty-surface-reason-narrow-split", |ui| {
            split(ui, theme, MD, VIEW_H)
        });
        view(ui, theme, "empty-surface-reason-long-name-narrow", |ui| {
            split(ui, theme, LONG, SPLIT_LOW_H)
        });
        view(ui, theme, "empty-surface-reason-short", |ui| {
            surface(ui, theme, "en", true, Some(MD), VIEW_W, SHORT_H)
        });
        view(ui, theme, "empty-surface-reason-too-short", |ui| {
            surface(ui, theme, "en", true, Some(MD), VIEW_W, TOO_SHORT_H)
        });
        view(ui, theme, "empty-surface-reason-languages", |ui| {
            for lang in translated_languages() {
                surface(ui, theme, lang, true, Some(MD), STAGE_W, STAGE_H);
            }
        });
    });
    let short = format!(
        "{} tall: {} line fits above the button · {} tall: {} lines fit, the text is gone and the sentence is the button's tooltip",
        SHORT_H.value(),
        empty_reason_line_fit(theme, SHORT_H.value(), ui.ctx().pixels_per_point()),
        TOO_SHORT_H.value(),
        empty_reason_line_fit(theme, TOO_SHORT_H.value(), ui.ctx().pixels_per_point()),
    );
    meta(
        ui,
        theme,
        &[
            (
                "no reason",
                "no area · the button alone at the centre, as the app draws it today",
            ),
            (
                "block",
                "reason · empty-surface-reason-gap 12 · button, centred together; empty-surface-padding 16 kept clear on every side",
            ),
            (
                "reason",
                "body 13 · line-height-ui · empty-surface-reason-fg (text-secondary) on both beds · centred · balanced wrap · breaks inside a word only when one word is longer than the line",
            ),
            (
                "line",
                "empty-surface-reason-max-width 300, or the bed less 16 on each side, whichever is narrower",
            ),
            (
                "lines shown",
                "as many as fit between the top padding and the button · the last that fits ends in … · the whole sentence is the tooltip of the text · none fits: no text, the sentence is the tooltip of the button",
            ),
            ("short", short.as_str()),
            (
                "button",
                "convert_popup.title · Button secondary md 28 · unchanged, with or without a reason",
            ),
            (
                "plugin name",
                "the manifest display name, as given, quoted by each language's sentence · no length limit, so the wrap and the cut above take it",
            ),
            (
                "kinds",
                "disabled · uninstalled · stopped responding — one sentence each, one {} each",
            ),
            ("lasts", "until the surface turns into another kind"),
            (
                "focus",
                "the bed swaps as on every bed kind · the sentence keeps one ink on both beds",
            ),
        ],
        &[
            TokenChip::new(
                "empty-surface-reason-fg",
                "the sentence (→ text-secondary)",
                theme.empty_surface_reason_fg().to_egui(),
            ),
            TokenChip::without_color("empty-surface-reason-max-width", "the line, 300"),
            TokenChip::without_color("empty-surface-reason-gap", "reason → button, 12"),
            TokenChip::without_color("empty-surface-padding", "clear on every side, 16"),
            TokenChip::new(
                "surface-bed-focused",
                "bed, focused",
                tasty_ui_widgets::surface_bed(theme, true),
            ),
            TokenChip::new(
                "surface-bed-unfocused",
                "bed, unfocused",
                tasty_ui_widgets::surface_bed(theme, false),
            ),
        ],
    );
    note(
        ui,
        theme,
        "Strings under [empty_surface], with {} the plugin's display name: reason_plugin_disabled · reason_plugin_removed · reason_plugin_disconnected, one per reason kind.",
    );
    note(
        ui,
        theme,
        "No button for the plugin itself (turn it back on, reinstall) sits next to Surface Type: whether the screen offers one is a product decision not made, so the screen only says why.",
    );
}
