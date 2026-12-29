//! Tasty Hub의 테마 영역(디자인 `gallery/overlays-windows/settings-hub-themes.jsx`와
//! `gallery/loading/setup-wizard.jsx`의 `setup-wizard-hub-themes`). 본체와 같은 공용 `hub_themes`를 그리며 네트워크에는
//! 접속하지 않는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    HubListContent, HubListLabels, HubThemeFailure, HubThemeRow, HubThemesLabels, HubThemesView,
    SetupPanel, hub_rule, hub_themes, setup_theme_card, setup_wizard_panel, setup_wizard_size,
};

use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::t;

/// 설정 본문 예제의 폭. 두 테마를 나란히 두는 전시 크기다.
const WIDTH: LogicalPx = LogicalPx(560.0);

fn row(id: usize) -> HubThemeRow<'static> {
    let (id, name, summary, author, version) = [
        (
            "harbor-night",
            "Harbor Night",
            "Deep blue with soft signal lights.",
            "mina",
            "1.2.0",
        ),
        (
            "paper-desk",
            "Paper Desk",
            "Warm light theme for long reading, with dark ink and muted accents.",
            "oakfield",
            "2.0.1",
        ),
        (
            "dawn-mist",
            "새벽 안개",
            "눈부심을 줄인 차분한 회청색 테마",
            "haneul",
            "0.9.0",
        ),
        (
            "ink-wash",
            "水墨",
            "以黑白灰为主的深色主题。",
            "lin",
            "1.1.0",
        ),
        (
            "long-name",
            "Quiet Evening at the Observatory, High Contrast Edition for Bright Rooms",
            "A high contrast dark theme tuned for bright rooms, projectors and screens with a low black level.",
            "observatory-color-group",
            "3.14.2",
        ),
    ][id];
    HubThemeRow {
        id,
        name,
        summary,
        author,
        version,
        installed: None,
        in_use: false,
        busy: None,
        failed: None,
    }
}

fn labels() -> HubThemesLabels<'static> {
    HubThemesLabels {
        list: HubListLabels {
            intro: t("hub.themes.intro"),
            find: t("hub.themes.find"),
            search_placeholder: t("hub.themes.search_placeholder"),
            loading: t("hub.themes.loading"),
            no_match_title: t("hub.themes.no_match_title"),
            no_match_hint: t("hub.themes.no_match_hint"),
            empty_title: t("hub.themes.empty_title"),
            load_failed: t("hub.themes.load_failed"),
            try_again: t("hub.themes.try_again"),
            previous_page: t("hub.themes.previous_page"),
            next_page: t("hub.themes.next_page"),
        },
        install: t("hub.themes.install"),
        update: t("hub.themes.update"),
        remove: t("hub.themes.remove"),
        installed: t("hub.themes.installed"),
        in_use: t("hub.themes.in_use"),
        in_use_hint: t("hub.themes.in_use_hint"),
    }
}

/// 실패 줄의 문구: 설치, 업데이트, 제거.
type FailureLines = [String; 3];

fn failure_lines() -> FailureLines {
    let line = |key, reason| tasty_i18n::fill_args(t(key), &[reason]);
    [
        line("hub.themes.install_failed", t("hub.themes.reason_mismatch")),
        line(
            "hub.themes.update_failed",
            t("hub.themes.reason_unreachable"),
        ),
        line(
            "hub.themes.remove_failed",
            "Permission denied (os error 13)",
        ),
    ]
}

/// 고정한 상태 하나.
#[derive(Clone, Copy)]
enum Sample {
    Closed,
    Loading,
    NoMatch,
    Empty,
    Failed,
    Rows(for<'a> fn(&'a FailureLines) -> Vec<HubThemeRow<'a>>),
}

/// 누른 것은 버린다.
fn area(ui: &mut egui::Ui, th: &Theme, heading: egui::RichText, case: &Case) {
    let sample = case.sample;
    let (page, pages) = case.pages;
    let lines = failure_lines();
    let rows = match sample {
        Sample::Rows(rows) => rows(&lines),
        _ => Vec::new(),
    };
    let content = match sample {
        Sample::Closed => None,
        Sample::Loading => Some(HubListContent::Loading),
        Sample::NoMatch => Some(HubListContent::NoMatch),
        Sample::Empty => Some(HubListContent::Empty),
        Sample::Failed => Some(HubListContent::Failed {
            reason: t("hub.themes.reason_unreachable"),
            note: None,
        }),
        Sample::Rows(_) => Some(HubListContent::List),
    };
    let view = HubThemesView {
        heading,
        labels: labels(),
        settings_note: true,
        content,
        rows: &rows,
        page,
        pages,
        locked: case.changing_elsewhere || rows.iter().any(|row| row.busy.is_some()),
    };
    hub_themes(ui, th, view, &mut case.query.to_owned());
}

struct Case {
    label: &'static str,
    sample: Sample,
    pages: (u32, u32),
    query: &'static str,
    /// 이 쪽에 없는 항목을 설치하거나 제거하는 중이다.
    changing_elsewhere: bool,
}

const fn case(label: &'static str, sample: Sample) -> Case {
    Case {
        label,
        sample,
        pages: (1, 1),
        query: "",
        changing_elsewhere: false,
    }
}

fn themed(theme: &Theme, light: bool) -> Theme {
    let base = if light {
        crate::host_shell::latte_theme()
    } else {
        tasty_themes::mocha_fallback()
    };
    Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom)
}

fn cases(ui: &mut egui::Ui, theme: &Theme, spec_id: &'static str, cases: &[Case]) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (i, case) in cases.iter().enumerate() {
            for (name, light) in [("Mocha", false), ("Latte", true)] {
                let th = themed(theme, light);
                spec::wrap_item(ui, |ui| {
                    ui.push_id((spec_id, i, light), |ui| {
                        kit::frame_card_flat(ui, &th, WIDTH, kit::panel_fill(&th), |ui| {
                            kit::region_sym(ui, th.spacing_lg, th.spacing_lg, |ui| {
                                caption(ui, &th, &format!("{name} \u{b7} {}", case.label));
                                ui.add_space(th.spacing_sm.value());
                                let heading = egui::RichText::new(t("hub.themes.title"))
                                    .strong()
                                    .color(th.text_primary());
                                area(ui, &th, heading, case);
                            });
                        });
                    });
                });
            }
        }
    });
}

fn caption(ui: &mut egui::Ui, th: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(th.font_size_caption.value())
            .color(th.text_muted().to_egui()),
    );
}

fn every_state(_: &FailureLines) -> Vec<HubThemeRow<'_>> {
    vec![
        row(0),
        HubThemeRow {
            installed: Some("2.0.1"),
            ..row(1)
        },
        HubThemeRow {
            installed: Some("0.8.2"),
            ..row(2)
        },
        HubThemeRow {
            installed: Some("1.1.0"),
            in_use: true,
            ..row(3)
        },
        row(4),
    ]
}

fn installing(_: &FailureLines) -> Vec<HubThemeRow<'_>> {
    vec![
        HubThemeRow {
            busy: Some(t("hub.themes.installing")),
            ..row(0)
        },
        HubThemeRow {
            installed: Some("0.8.2"),
            ..row(2)
        },
    ]
}

fn failed<'a>([install, update, remove]: &'a FailureLines) -> Vec<HubThemeRow<'a>> {
    let failure = |removing, line: &'a String| Some(HubThemeFailure { removing, line });
    vec![
        HubThemeRow {
            failed: failure(false, install),
            ..row(0)
        },
        HubThemeRow {
            installed: Some("0.8.2"),
            failed: failure(false, update),
            ..row(2)
        },
        HubThemeRow {
            installed: Some("2.0.1"),
            failed: failure(true, remove),
            ..row(1)
        },
    ]
}

/// Spec 1: 목록이 바뀌는 동안의 영역.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    cases(
        ui,
        theme,
        "settings-hub-themes-list",
        &[
            case("closed", Sample::Closed),
            Case {
                pages: (2, 3),
                ..case("page 2 asked", Sample::Loading)
            },
            Case {
                query: "solarized",
                ..case("no match", Sample::NoMatch)
            },
            case("no themes", Sample::Empty),
            case("not loaded", Sample::Failed),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "closed",
                "heading left, Button secondary sm with the search glyph right · intro info note (settings-apply-note-*), measure-md; the setup wizard keeps it as a caption",
            ),
            (
                "search line",
                "Input with the search glyph · page control only with more than one page · Enter searches from page 1",
            ),
            (
                "results",
                "CenterState natural: loading, empty, error + Try again",
            ),
        ],
        &[],
    );
    spec::note(
        ui,
        theme,
        "Nothing is fetched before the button is pressed. The search line keeps its place while the list under it changes.",
    );
}

/// Spec 2: 한 행의 모든 상태.
pub fn draw_rows(ui: &mut egui::Ui, theme: &Theme) {
    cases(
        ui,
        theme,
        "settings-hub-themes-row",
        &[
            Case {
                pages: (1, 3),
                ..case(
                    "not installed \u{b7} installed \u{b7} newer version \u{b7} in use \u{b7} long text",
                    Sample::Rows(every_state),
                )
            },
            case("installing", Sample::Rows(installing)),
            Case {
                pages: (2, 3),
                changing_elsewhere: true,
                ..case("a theme on another page changes", Sample::Rows(every_state))
            },
            case("failed", Sample::Rows(failed)),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "row",
                "space-sm above and below · separator over the first and under every row · no hover, no row click",
            ),
            (
                "text",
                "name body text-primary · summary, author \u{b7} version caption text-muted · each line elides, the version does not",
            ),
            (
                "buttons",
                "Install, Update, Try again: secondary sm · Remove: ghost sm · disabled in every row while any theme changes, on this page or not",
            ),
            (
                "in use",
                "Tag with a dot · Remove disabled, tooltip says why",
            ),
        ],
        &[TokenChip::new(
            "accent-danger-raised",
            "failure line",
            theme.accent_danger_raised().to_egui(),
        )],
    );
}

/// Spec 3: 첫 실행 마법사의 외관 단계. 설치한 테마는 바로 고른 상태가 된다.
pub fn draw_setup(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (i, sample) in [Sample::Closed, Sample::Rows(just_installed)]
            .into_iter()
            .enumerate()
        {
            let th = themed(theme, i == 1);
            spec::wrap_item(ui, |ui| {
                ui.push_id(("setup-wizard-hub-themes", i), |ui| setup(ui, &th, sample));
            });
        }
    });
    spec::note(
        ui,
        theme,
        "The area is last in the step and opens downward. Installing a theme selects its card at once.",
    );
}

fn just_installed(_: &FailureLines) -> Vec<HubThemeRow<'_>> {
    vec![
        HubThemeRow {
            installed: Some("1.2.0"),
            in_use: true,
            ..row(0)
        },
        row(1),
    ]
}

fn setup(ui: &mut egui::Ui, th: &Theme, sample: Sample) {
    let panel = SetupPanel {
        steps: [
            "setup.step_language",
            "setup.step_appearance",
            "setup.step_keybindings",
            "setup.step_shell",
            "setup.step_cli",
            "setup.step_plugins",
            "setup.step_finish",
        ]
        .map(t),
        step: 1,
        title: t("setup.appearance_title"),
        subtitle: t("setup.appearance_sub"),
        quit: t("setup.quit"),
        back: t("setup.back"),
        primary: t("setup.next"),
        skip: None,
        primary_locks: false,
        retry: None,
        pinned: None,
        busy: false,
        can_advance: true,
    };
    let (rect, _) = ui.allocate_exact_size(setup_wizard_size(th), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, th.bg_app().to_egui());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    // 본체는 창 전체의 egui 글자색이 이 테마다. 갤러리 창의 테마와 다른 칸에서도 같게 한다.
    child.visuals_mut().override_text_color = Some(th.text_primary().to_egui());
    let installed = matches!(sample, Sample::Rows(_));
    let (mocha, latte) = (themed(th, false), themed(th, true));
    setup_wizard_panel(&mut child, th, &panel, |ui| {
        ui.label(t("setup.theme_label"));
        ui.columns(2, |columns| {
            let dark = t("settings.appearance.theme.dark");
            let light = t("settings.appearance.theme.light");
            setup_theme_card(&mut columns[0], th, dark, &mocha, !installed);
            setup_theme_card(&mut columns[1], th, light, &latte, false);
            if installed {
                setup_theme_card(&mut columns[0], th, row(0).name, &mocha, true);
            }
        });
        let gap = (th.spacing_md - th.setup_gap()).value();
        ui.add_space(gap);
        hub_rule(ui, th);
        ui.add_space(gap);
        let heading = egui::RichText::new(t("hub.themes.title"));
        area(ui, th, heading, &case("", sample));
    });
}
