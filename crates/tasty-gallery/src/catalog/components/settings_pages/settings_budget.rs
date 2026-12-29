//! 기타 › 리소스 한도 설정의 예제(디자인 `gallery/overlays-windows/settings-budget.jsx`). 실제 설정 저장은 하지 않는다.
//!
//! 칸과 그 아래 줄은 본체와 같은 공용 `budget_field` 로 그린다. 칸의 글자는 예제마다 고정한 값이고,
//! 읽기는 시안 kit 의 `parseCpu`·`parseMem` 과 같은 규칙을 여기서 따로 센다(갤러리는 장부 크레이트에 기대지 않는다).

use std::cell::RefCell;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    BudgetFieldCopy, BudgetFieldRead, BudgetMeasured, SettingsRow, budget_field,
    settings_info_note, settings_label_column, warning_callout,
};

use super::help_views::{HelpView, help_views};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::t;

use super::super::settings_pages::settings_remote_transfer::WIDTH;
use super::super::settings_pages::settings_task_pipeline::separator_line;

/// 좁은 페이지 예제의 폭. 이 구획의 전시 크기다.
const NARROW_WIDTH: LogicalPx = LogicalPx(320.0);

const CPU_MAX_M: u128 = 1_000_000;
const MEM_MAX_MIB: u128 = 4_294_967_295;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Cpu,
    Memory,
}

/// 칸의 글자를 읽는다(시안 `parseCpu`·`parseMem`). 상한을 넘으면 범위 문장을 싣는다.
fn read(axis: Axis, text: &str) -> BudgetFieldRead {
    let s = text.trim();
    if s.is_empty() {
        return BudgetFieldRead::Empty;
    }
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    let above = |max: &str, saved: &str| BudgetFieldRead::Above {
        note: tasty_i18n::fill_args(t("settings.number.range_at_most"), &[max, saved]),
    };
    match axis {
        Axis::Cpu => {
            let millis = match s.strip_suffix('m') {
                Some(m) if digits(m) => m.parse::<u128>().ok(),
                Some(_) => None,
                None => s
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0 && !s.contains(['e', 'E', '+']))
                    .map(|v| (v * 1000.0).floor() as u128),
            };
            match millis {
                Some(m) if m > CPU_MAX_M => above("1000000m", "1000"),
                Some(m) if m >= 1 => BudgetFieldRead::Value { zero: false },
                _ => BudgetFieldRead::Unreadable,
            }
        }
        Axis::Memory => {
            let (number, unit) = [
                ("Ki", 1u128 << 10),
                ("Mi", 1 << 20),
                ("Gi", 1 << 30),
                ("Ti", 1 << 40),
            ]
            .into_iter()
            .find_map(|(suffix, unit)| s.strip_suffix(suffix).map(|d| (d, unit)))
            .unwrap_or((s, 1));
            if !digits(number) {
                return BudgetFieldRead::Unreadable;
            }
            match number
                .parse::<u128>()
                .ok()
                .and_then(|n| n.checked_mul(unit))
            {
                Some(bytes) if bytes >> 20 > MEM_MAX_MIB => above("4294967295Mi", "4294967295Mi"),
                Some(bytes) => BudgetFieldRead::Value {
                    zero: bytes >> 20 == 0,
                },
                None => BudgetFieldRead::Unreadable,
            }
        }
    }
}

/// 예제 한 장의 고정 값.
#[derive(Clone)]
struct Page {
    label: &'static str,
    light: bool,
    /// 칸의 글자: 장비 CPU·메모리, Claude CPU·메모리, Codex CPU·메모리.
    texts: [&'static str; 6],
    /// 이 장비를 잴 수 있다.
    measured: bool,
    /// Claude 세션의 잰 평균이 있다.
    averages: bool,
    other_instance: bool,
    width: LogicalPx,
}

impl Page {
    const fn new(label: &'static str, light: bool) -> Self {
        Self {
            label,
            light,
            texts: [""; 6],
            measured: true,
            averages: false,
            other_instance: false,
            width: WIDTH,
        }
    }

    const fn texts(mut self, texts: [&'static str; 6]) -> Self {
        self.texts = texts;
        self
    }

    const fn averages(mut self) -> Self {
        self.averages = true;
        self
    }

    const fn unmeasured(mut self) -> Self {
        self.measured = false;
        self
    }

    const fn other_instance(mut self) -> Self {
        self.other_instance = true;
        self
    }

    const fn narrow(mut self) -> Self {
        self.width = NARROW_WIDTH;
        self
    }
}

thread_local! {
    /// 예제마다의 입력 버퍼. 키는 (spec, 장, 칸)이다.
    static BUFFERS: RefCell<std::collections::HashMap<(&'static str, usize, usize), String>> =
        RefCell::new(std::collections::HashMap::new());
}

fn themed(theme: &Theme, light: bool) -> Theme {
    let base = if light {
        crate::host_shell::latte_theme()
    } else {
        tasty_themes::mocha_fallback()
    };
    Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom)
}

fn pages(ui: &mut egui::Ui, theme: &Theme, spec_id: &'static str, pages: &[Page]) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (i, page) in pages.iter().enumerate() {
            let th = themed(theme, page.light);
            spec::wrap_item(ui, |ui| {
                ui.push_id((spec_id, i), |ui| frame(ui, &th, (spec_id, i), page));
            });
        }
    });
}

fn head(ui: &mut egui::Ui, th: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .family(tasty_ui_widgets::label_font_family())
            .size(th.font_size_micro.value())
            .color(th.text_muted().to_egui()),
    );
}

/// 칸 하나 — 버퍼를 꺼내 공용 칸으로 그린다.
fn field(
    ui: &mut egui::Ui,
    th: &Theme,
    key: (&'static str, usize, usize),
    (axis, seed): (Axis, &str),
    copy: &BudgetFieldCopy<'_>,
) {
    BUFFERS.with(|b| {
        let mut all = b.borrow_mut();
        let buf = all.entry(key).or_insert_with(|| seed.to_string());
        let read = read(axis, buf);
        budget_field(ui, th, buf, &read, copy);
    });
}

/// 장비 예산 칸의 문구.
fn machine_copy(measured: bool, value: &str) -> BudgetFieldCopy<'_> {
    BudgetFieldCopy {
        empty_word: t("settings.performance.no_limit"),
        measured_lead: Some(t("settings.budget.measured")),
        measured: if measured {
            BudgetMeasured::Value(value)
        } else {
            BudgetMeasured::None(t("settings.budget.unmeasurable"))
        },
        zero_warning: Some(t("settings.budget.rounds_to_zero")),
    }
}

/// 한 장의 설정 본문 — 안내, 경고, 장비 예산, 세션당 리소스.
fn frame(ui: &mut egui::Ui, th: &Theme, (spec_id, index): (&'static str, usize), page: &Page) {
    kit::frame_card_flat(ui, th, page.width, kit::panel_fill(th), |ui| {
        kit::region_sym(ui, th.spacing_lg, th.spacing_md, |ui| {
            ui.spacing_mut().item_spacing.y = th.settings_row_gap().value();
            ui.label(
                egui::RichText::new(page.label)
                    .size(th.font_size_caption.value())
                    .color(th.text_muted().to_egui()),
            );
            settings_info_note(ui, th, t("settings.budget.lower_note"));
            if page.other_instance {
                ui.scope(|ui| {
                    ui.set_max_width(th.measure_md.value().min(ui.available_width()));
                    warning_callout(
                        ui,
                        th,
                        t("settings.budget.other_instance"),
                        &|ui, rect, c| {
                            tasty_icons::ALERT_TRIANGLE
                                .image(rect.height(), c)
                                .paint_at(ui, rect);
                        },
                    );
                });
            }
            ui.add_space((th.spacing_xl - th.settings_row_gap()).value());

            head(ui, th, t("settings.budget.machine_section"));
            let rows = [
                SettingsRow::new(t("settings.budget.cpu")).hint(t("settings.budget.cpu_desc")),
                SettingsRow::new(t("settings.budget.memory"))
                    .hint(t("settings.budget.memory_desc")),
            ];
            let col = settings_label_column(ui, th, &rows);
            let [cpu_row, memory_row] = rows;
            let cores = t("settings.budget.measured_cores").replacen("{}", "16", 1);
            let total = t("settings.budget.measured_memory").replacen("{}", "62.7 GiB", 1);
            let machine = |value| machine_copy(page.measured, value);
            let (cpu_copy, memory_copy) = (machine(&cores), machine(&total));
            cpu_row.show(ui, th, col, |ui| {
                field(
                    ui,
                    th,
                    (spec_id, index, 0),
                    (Axis::Cpu, page.texts[0]),
                    &cpu_copy,
                );
            });
            separator_line(ui, th);
            memory_row.show(ui, th, col, |ui| {
                field(
                    ui,
                    th,
                    (spec_id, index, 1),
                    (Axis::Memory, page.texts[1]),
                    &memory_copy,
                );
            });
            ui.add_space((th.spacing_xl - th.settings_row_gap()).value());

            head(ui, th, t("settings.budget.sessions_section"));
            settings_info_note(
                ui,
                th,
                &format!(
                    "{} {}",
                    t("settings.budget.sessions_desc"),
                    t("settings.budget.sessions_apply")
                ),
            );
            let sessions = [
                ("settings.budget.claude_session", page.averages),
                ("settings.budget.codex_session", false),
            ];
            for (s, (title, averages)) in sessions.into_iter().enumerate() {
                if s > 0 {
                    separator_line(ui, th);
                }
                ui.label(
                    egui::RichText::new(t(title))
                        .size(th.font_size_body.value())
                        .color(th.text_primary().to_egui()),
                );
                let session = |value: &'static str| BudgetFieldCopy {
                    empty_word: t("settings.budget.unset"),
                    measured_lead: averages.then(|| t("settings.budget.average")),
                    measured: if averages {
                        BudgetMeasured::Value(value)
                    } else {
                        BudgetMeasured::None(t("settings.budget.average_none"))
                    },
                    zero_warning: None,
                };
                let (cpu_copy, memory_copy) = (session("850m"), session("1.2 GiB"));
                ui.push_id(("settings_budget_session", s), |ui| {
                    SettingsRow::new(t("settings.budget.cpu")).show(ui, th, col, |ui| {
                        let seed = (Axis::Cpu, page.texts[2 + s * 2]);
                        field(ui, th, (spec_id, index, 2 + s * 2), seed, &cpu_copy);
                    });
                    SettingsRow::new(t("settings.budget.memory")).show(ui, th, col, |ui| {
                        let seed = (Axis::Memory, page.texts[3 + s * 2]);
                        field(ui, th, (spec_id, index, 3 + s * 2), seed, &memory_copy);
                    });
                });
            }
        });
    });
}

const SET: [&str; 6] = ["12", "48Gi", "1", "2Gi", "", ""];

/// Spec 1 — 기본: 예산 없음, 세션마다 잰 값 없음.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    pages(
        ui,
        theme,
        "settings-budget",
        &[
            Page::new("Mocha \u{b7} default", false),
            Page::new("Latte \u{b7} default", true),
        ],
    );
    let views: Vec<_> = ["en", "ko", "ja", "zh-Hans"]
        .into_iter()
        .flat_map(|lang| {
            [
                HelpView::of(lang, "settings.budget.cpu", "settings.budget.cpu_desc"),
                HelpView::of(
                    lang,
                    "settings.budget.memory",
                    "settings.budget.memory_desc",
                ),
            ]
        })
        .collect();
    help_views(ui, theme, "budget_help", &views);

    spec::meta(
        ui,
        theme,
        &[
            (
                "L2 position",
                "Misc · Scripts → Task pipeline → Anomaly detection → Child graph → Resource budget",
            ),
            (
                "note",
                "info glyph icon-size-sm · caption settings-apply-note-fg · measure-md",
            ),
            (
                "sections",
                "mono micro caps heading · rows gap settings-row-gap · section gap space-xl",
            ),
            (
                "field",
                "the settings number field: Input mono, right-aligned, fits its text · one field per axis holding the text the CLI takes",
            ),
            ("empty machine field", "“no limit” after the field"),
            ("empty session field", "“counts as 0” after the field"),
            (
                "measured line",
                "under the field · lead text-muted · value mono text-secondary · read only, wraps",
            ),
            (
                "session kind",
                "body text-primary over its two rows · separator between kinds",
            ),
        ],
        &[
            TokenChip::new(
                "settings-apply-note-fg",
                "note text",
                theme.settings_apply_note_fg().to_egui(),
            ),
            TokenChip::new(
                "number-field-unit-fg",
                "no limit / counts as 0",
                theme.number_field_unit_fg().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "No new tokens. A measured value never fills a field and has no button to copy it in.",
    );
}

/// Spec 2 — 축마다 값 · 이 장비의 잰 값 · 잴 수 없음.
pub fn draw_values(ui: &mut egui::Ui, theme: &Theme) {
    pages(
        ui,
        theme,
        "settings-budget-values-and-measured",
        &[
            Page::new("Mocha \u{b7} CPU only (1500m)", false).texts(["1500m", "", "", "", "", ""]),
            Page::new("Latte \u{b7} Memory only (48Gi)", true).texts(["", "48Gi", "", "", "", ""]),
            Page::new(
                "Mocha \u{b7} both \u{b7} Claude set, its averages measured",
                false,
            )
            .texts(SET)
            .averages(),
            Page::new("Latte \u{b7} this machine cannot be measured", true)
                .texts(["8", "", "", "", "", ""])
                .unmeasured(),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            ("set", "text as committed · nothing after the field"),
            (
                "measured",
                "This machine: 16 logical cores · This machine: 62.7 GiB total",
            ),
            (
                "unavailable",
                "This machine: Measurement unavailable · text-muted, no mono",
            ),
        ],
        &[],
    );
}

/// Spec 3 — 상한 초과, 읽을 수 없는 글자, 0 으로 내림되는 값.
pub fn draw_bounds(ui: &mut egui::Ui, theme: &Theme) {
    pages(
        ui,
        theme,
        "settings-budget-bounds",
        &[
            Page::new("Mocha \u{b7} CPU 2000 typed (over the maximum)", false)
                .texts(["2000", "", "", "", "", ""]),
            Page::new("Latte \u{b7} Memory 512Ki (rounds to 0 MiB)", true)
                .texts(["", "512Ki", "", "", "", ""]),
            Page::new(
                "Mocha \u{b7} CPU \u{201c}4 cores\u{201d} typed (unreadable: no line)",
                false,
            )
            .texts(["4 cores", "", "", "", "", ""]),
            Page::new("Latte \u{b7} after Enter on 2000 \u{2192} 1000", true)
                .texts(["1000", "", "", "", "", ""]),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "over the maximum",
                "before commit: invalid edge + “At most 1000000m. Value to save: 1000.” · caption number-field-note-fg",
            ),
            (
                "commit",
                "Enter or blur · over → the maximum · unreadable → last value",
            ),
            (
                "rounds to 0",
                "Machine budget only · after the measured line · caption accent-warning-raised · the value is saved",
            ),
        ],
        &[
            TokenChip::new(
                "number-field-note-fg",
                "range line",
                theme.number_field_note_fg().to_egui(),
            ),
            TokenChip::new(
                "accent-warning-raised",
                "rounds-to-0 line",
                theme.accent_warning_raised().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "The field does not clamp or correct while typing, and text it cannot read gets no error line.",
    );
}

/// Spec 4 — 이 장비의 다른 Tasty 가 예산을 설정해 돌고 있다.
pub fn draw_other_instance(ui: &mut egui::Ui, theme: &Theme) {
    let texts = ["8", "32Gi", "", "", "", ""];
    pages(
        ui,
        theme,
        "settings-budget-another-instance",
        &[
            Page::new("Mocha \u{b7} another instance has a budget", false)
                .texts(texts)
                .other_instance(),
            Page::new("Latte \u{b7} another instance has a budget", true)
                .texts(texts)
                .other_instance(),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "callout",
                "tint-warning wash and edge · alertTriangle · caption text-secondary · measure-md",
            ),
            ("place", "under the note, above Machine budget"),
        ],
        &[],
    );
}

/// Spec 5 — 세션당 리소스: 값, 빈 칸, 잰 평균, 아직 없음.
pub fn draw_sessions(ui: &mut egui::Ui, theme: &Theme) {
    let texts = ["", "", "1", "2Gi", "", ""];
    pages(
        ui,
        theme,
        "settings-budget-sessions",
        &[
            Page::new(
                "Mocha \u{b7} Claude set + averages \u{b7} Codex empty",
                false,
            )
            .texts(texts)
            .averages(),
            Page::new(
                "Latte \u{b7} Claude set + averages \u{b7} Codex empty",
                true,
            )
            .texts(texts)
            .averages(),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            ("kinds", "Claude session · Codex session (two, fixed)"),
            ("empty", "counts as 0"),
            (
                "average",
                "Measured average: 850m · Measured average: 1.2 GiB · No measurements yet",
            ),
        ],
        &[],
    );
}

/// Spec 6 — 좁은 페이지: 행마다 쌓임 규칙을 따로 따른다.
pub fn draw_narrow(ui: &mut egui::Ui, theme: &Theme) {
    pages(
        ui,
        theme,
        "settings-budget-narrow",
        &[
            Page::new("Mocha \u{b7} 320 \u{b7} each row by the rule", false)
                .texts(["2000", "512Ki", "", "", "", ""])
                .other_instance()
                .narrow(),
            Page::new("Latte \u{b7} 320 \u{b7} nothing measured", true)
                .averages()
                .unmeasured()
                .narrow(),
        ],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시안 kit 의 `parseCpu`·`parseMem` 과 같은 판정.
    #[test]
    fn the_sample_reader_follows_the_kit_rules() {
        assert_eq!(read(Axis::Cpu, ""), BudgetFieldRead::Empty);
        assert_eq!(
            read(Axis::Cpu, "0.5"),
            BudgetFieldRead::Value { zero: false }
        );
        assert_eq!(read(Axis::Cpu, "4 cores"), BudgetFieldRead::Unreadable);
        assert_eq!(read(Axis::Cpu, "0.0001"), BudgetFieldRead::Unreadable);
        assert_eq!(
            read(Axis::Cpu, "2000"),
            BudgetFieldRead::Above {
                note: "At most 1000000m. Value to save: 1000.".into()
            }
        );
        assert_eq!(
            read(Axis::Memory, "512Ki"),
            BudgetFieldRead::Value { zero: true }
        );
        assert_eq!(
            read(Axis::Memory, "48Gi"),
            BudgetFieldRead::Value { zero: false }
        );
        assert_eq!(read(Axis::Memory, "48GB"), BudgetFieldRead::Unreadable);
    }
}
