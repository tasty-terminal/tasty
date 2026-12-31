//! 첫 실행 마법사의 6·7단계(디자인 `gallery/loading/setup-wizard.jsx`의 `setup-wizard-plugins`,
//! `setup-wizard-plugin-review`, `setup-wizard-finish`). 본체와 같은 공용 위젯을 고정한 값으로 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Input, PluginStatus, SetupGetAll, SetupNotInstalled, SetupPanel, SetupPinned, SetupPluginMark,
    SetupPluginRow, SetupPluginsAll, SetupPluginsContent, SetupPluginsView, SetupSummary,
    SetupSummaryRow, StatusTone, VersionWarningView, hub_rule, setup_plugins, setup_summary,
    setup_wizard_panel_whole, switch,
};

use super::settings_titlebar_linux::Bar;
use super::setup_window::wizard;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::{t, t_fmt, t_fmt2};

const POLKIT: &str = "polkit agent exited with status 127";
const NO_AGENT: &str = "no authentication agent is running";

/// 정본 표본의 플러그인: 이름, 설명, 버전, 다른 Tasty용이면 그 판.
const PLUGINS: [(&str, &str, &str, Option<&str>); 8] = [
    (
        "Claude Code",
        "Runs Claude Code sessions in Tasty surfaces.",
        "0.15.0",
        None,
    ),
    (
        "Codex",
        "Runs Codex sessions in Tasty surfaces.",
        "0.15.0",
        None,
    ),
    ("Explorer", "File manager surface.", "0.15.1", None),
    ("Markdown viewer", "Markdown surface.", "0.15.0", None),
    ("Git viewer", "Worktrees and diffs.", "0.14.3", Some("0.14")),
    ("Clipboard viewer", "Clipboard history.", "0.15.0", None),
    (
        "git-helper",
        "Inline git status, blame, and one-key staging inside any terminal surface.",
        "1.5.0",
        Some("0.16"),
    ),
    (
        "Remote session recorder and playback surface for long-running agent workspaces",
        "Records what an agent's terminal shows, keeps it next to the workspace, and plays it back at any speed with a searchable timeline.",
        "10.12.104",
        None,
    ),
];
/// 정본 표본이 고르는 넷(앞의 넷)과, 다른 Tasty용이 섞인 셋.
const CHOSEN: &[usize] = &[0, 1, 2, 3];
const RELEASE_IDS: [&str; 4] = [
    "com.tasty.claude",
    "com.tasty.codex",
    "com.tasty.explorer",
    "com.tasty.markdown",
];
const MIXED: &[usize] = &[0, 4, 6];
const EVERY: &[usize] = &[0, 1, 2, 3, 4, 5, 6, 7];

/// 6단계의 상태. 이름은 정본의 `phase`를 따른다.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Closed,
    AllBundled,
    ReleaseDownloading,
    ReleaseFailed(&'static str),
    NothingToGet,
    ReleasePartial,
    ReleaseNone,
    Loading,
    Empty,
    Unreachable,
    Select(&'static [usize]),
    /// 동봉된 앞의 넷이 고른 채로 고정돼 있다. 정본에는 없고 본체에만 있다.
    Bundled,
    Warning,
    Downloading,
    Waiting,
    Installing,
    Installed,
    Partial,
    NoneDownloaded,
    Canceled,
    Failed,
    Unavailable,
    Reopen,
}

impl Phase {
    fn release(self) -> bool {
        matches!(
            self,
            Self::ReleaseDownloading
                | Self::ReleaseFailed(_)
                | Self::NothingToGet
                | Self::ReleasePartial
                | Self::ReleaseNone
        )
    }

    fn picked(self) -> &'static [usize] {
        match self {
            Self::Select(picked) => picked,
            Self::Warning => MIXED,
            Self::Reopen | Self::Closed | Self::AllBundled => &[],
            _ => CHOSEN,
        }
    }

    /// 목록을 고칠 수 있는 상태인지.
    fn resting(self) -> bool {
        matches!(
            self,
            Self::Select(_)
                | Self::Bundled
                | Self::Canceled
                | Self::Failed
                | Self::Unavailable
                | Self::Reopen
        )
    }

    fn refused(self) -> bool {
        matches!(self, Self::Canceled | Self::Failed | Self::Unavailable)
    }

    fn busy(self) -> bool {
        matches!(
            self,
            Self::Warning
                | Self::Downloading
                | Self::ReleaseDownloading
                | Self::Waiting
                | Self::Installing
        )
    }

    fn mark(self, row: usize) -> SetupPluginMark {
        use SetupPluginMark as Mark;
        let picked = self.picked().contains(&row);
        match (self, row) {
            (Self::ReleaseDownloading, 0) | (Self::ReleasePartial, 0..=1) => Mark::Done,
            (Self::ReleaseDownloading, 1) => Mark::Running,
            (Self::ReleasePartial | Self::ReleaseNone, _) => Mark::LeftOut,
            (Self::Bundled, 0..=3) => Mark::Fixed,
            (Self::Reopen, 0..=3) => Mark::Done,
            (Self::Downloading | Self::Partial, 1) | (Self::Partial, 2) => Mark::LeftOut,
            (Self::NoneDownloaded, 0..=3) => Mark::LeftOut,
            (Self::Downloading, 0) => Mark::Done,
            (Self::Downloading, 2) => Mark::Running,
            (Self::Waiting | Self::Installing | Self::Installed | Self::Partial, _) if picked => {
                Mark::Done
            }
            (Self::Installed | Self::Partial | Self::NoneDownloaded, _) => Mark::None,
            _ => Mark::Choice {
                checked: picked,
                enabled: self.resting(),
            },
        }
    }

    fn installed(self, row: usize) -> bool {
        match self {
            Self::Installed | Self::Reopen => row < 4,
            Self::ReleasePartial => row < 2,
            Self::Partial => matches!(row, 0 | 3),
            _ => false,
        }
    }
}

fn left_out(phase: Phase, row: usize) -> String {
    if phase.release() {
        let reason = match (phase, row) {
            (Phase::ReleasePartial, 2) => "setup.plugins_release_timeout",
            (Phase::ReleasePartial, _) => "setup.plugins_release_server",
            _ => "setup.plugins_release_unreachable",
        };
        t_fmt("setup.plugin_download_failed", t(reason))
    } else if row == 1 && phase != Phase::NoneDownloaded {
        t("setup.plugin_excluded_mismatch").to_owned()
    } else {
        unreachable()
    }
}

fn unreachable() -> String {
    t_fmt(
        "setup.plugin_download_failed",
        t("hub.plugins.reason_unreachable"),
    )
}

/// OS 인증이 승인으로 끝나지 않은 줄.
fn refusal(phase: Phase) -> (StatusTone, String) {
    match phase {
        Phase::Failed => (StatusTone::Danger, t_fmt("plugin_auth.failed", POLKIT)),
        Phase::Unavailable => (
            StatusTone::Warning,
            t_fmt("plugin_auth.unavailable", NO_AGENT),
        ),
        _ => (StatusTone::Info, t("plugin_auth.canceled").to_owned()),
    }
}

/// 6단계의 본문. 누른 것은 버린다.
fn plugins(ui: &mut egui::Ui, th: &Theme, phase: Phase) {
    let plugins = if phase.release() {
        &PLUGINS[..RELEASE_IDS.len()]
    } else {
        &PLUGINS[..]
    };
    let texts: Vec<(String, Option<String>)> = plugins
        .iter()
        .enumerate()
        .map(|(i, (_, summary, _, target))| {
            let detail = if phase.mark(i) == SetupPluginMark::LeftOut {
                left_out(phase, i)
            } else {
                (*summary).to_owned()
            };
            let warning =
                target.map(|target| t_fmt2("hub.plugins.version_warn_body", target, "0.15"));
            (detail, warning)
        })
        .collect();
    let rows: Vec<_> = plugins
        .iter()
        .zip(&texts)
        .enumerate()
        .map(|(i, ((name, _, version, _), (detail, warning)))| {
            let mark = phase.mark(i);
            let id = if phase.release() {
                RELEASE_IDS[i]
            } else {
                *name
            };
            let id_only = phase.release() && mark != SetupPluginMark::Done;
            SetupPluginRow {
                id,
                id_only,
                name: if id_only { id } else { name },
                version,
                tag: if phase.installed(i) {
                    Some(t("setup.plugin_installed"))
                } else {
                    (!phase.release() && mark != SetupPluginMark::LeftOut)
                        .then(|| t("setup.plugin_certified"))
                },
                detail: if id_only && mark != SetupPluginMark::LeftOut {
                    ""
                } else {
                    detail
                },
                warning: warning.as_deref(),
                mark,
            }
        })
        .collect();
    let picked = phase.picked().len();
    let choices = if matches!(phase, Phase::Bundled | Phase::Reopen) {
        PLUGINS.len() - 4
    } else {
        PLUGINS.len()
    };
    let count = t_fmt("setup.plugins_selected", &picked.to_string());
    let own = if phase == Phase::Bundled { 0 } else { picked };
    let later = t("setup.install_later");
    let content = match phase {
        Phase::Closed | Phase::AllBundled => SetupPluginsContent::Closed {
            intro: t("setup.plugins_intro"),
            show: t("setup.plugins_show"),
            get_all: (phase == Phase::Closed).then(|| SetupGetAll {
                label: t("setup.plugins_get_all"),
                note: t("setup.plugins_get_all_note"),
            }),
        },
        Phase::NothingToGet => SetupPluginsContent::NothingToGet {
            title: t("setup.plugins_release_nothing"),
            show: t("setup.plugins_show"),
        },
        Phase::Loading => SetupPluginsContent::Loading {
            title: t("hub.plugins.loading"),
        },
        Phase::Empty => SetupPluginsContent::Empty {
            title: t("hub.plugins.empty_title"),
            later,
        },
        Phase::Unreachable | Phase::ReleaseFailed(_) => SetupPluginsContent::Unreachable {
            title: t("hub.plugins.load_failed"),
            reason: t(match phase {
                Phase::ReleaseFailed(key) => key,
                _ => "hub.plugins.reason_unreachable",
            }),
            try_again: t("setup.try_again"),
            later,
        },
        _ => SetupPluginsContent::List {
            all: phase.resting().then(|| SetupPluginsAll {
                label: t("setup.plugins_all_official"),
                count: &count,
                checked: own == choices,
                mixed: own > 0 && own < choices,
            }),
            rows: &rows,
        },
    };
    let refused = phase.refused().then(|| {
        let (tone, line) = refusal(phase);
        (
            tone,
            format!("{line} {}", t("plugin_auth.nothing_installed")),
        )
    });
    let result = match &refused {
        Some((tone, text)) => Some(PluginStatus::Line { tone: *tone, text }),
        None => (phase == Phase::Installed).then(|| PluginStatus::Line {
            tone: StatusTone::Success,
            text: t("setup.plugins_installed_note"),
        }),
    };
    let asks = phase.resting() && !phase.refused() && picked > 0;
    let view = SetupPluginsView {
        content,
        needs_confirm: asks.then(|| t("plugin_auth.needs_confirm")),
        result,
    };
    setup_plugins(ui, th, &view);
}

fn panel<'a>(step: usize, title: &'a str, subtitle: &'a str) -> SetupPanel<'a> {
    SetupPanel {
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
        step,
        title,
        subtitle,
        quit: t("setup.quit"),
        back: t("setup.back"),
        primary: t("setup.next"),
        primary_locks: false,
        skip: None,
        retry: None,
        pinned: None,
        busy: false,
        can_advance: true,
    }
}

/// 판의 높이를 내용에 맞춰 그린다. 틀은 정본 표본의 `Tall`과 같다.
fn wizard_whole(
    ui: &mut egui::Ui,
    th: &Theme,
    view: &SetupPanel<'_>,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(th.bg_panel().to_egui())
        .stroke(egui::Stroke::new(
            th.border_width.value(),
            th.border_frame().to_egui(),
        ))
        .corner_radius(th.corner_radius.value())
        .show(ui, |ui| {
            ui.visuals_mut().override_text_color = Some(th.text_primary().to_egui());
            setup_wizard_panel_whole(ui, th, view, body);
        });
}

/// 플러그인을 설치하는 6단계. 창 표본이 제목 줄과 함께 그린다.
pub(super) fn installing_step(ui: &mut egui::Ui, th: &Theme, titlebar: Option<&Bar<'_>>) {
    step_six(ui, th, titlebar, Phase::Installing, false);
}

/// 설정을 저장하는 7단계. 정본의 창 표본처럼 다시 연 마법사이고, 창 표본이 제목 줄과 함께 그린다.
pub(super) fn saving_step(ui: &mut egui::Ui, th: &Theme, titlebar: Option<&Bar<'_>>) {
    step_seven(ui, th, titlebar, Finish::ReopenSaving);
}

fn step_six(ui: &mut egui::Ui, th: &Theme, titlebar: Option<&Bar<'_>>, phase: Phase, whole: bool) {
    let subtitle = if phase.release() {
        ""
    } else {
        t("setup.plugins_sub")
    };
    let mut view = panel(5, t("setup.plugins_title"), subtitle);
    let names = MIXED[1..].iter().map(|i| PLUGINS[*i].0).collect::<Vec<_>>();
    let warning = t_fmt("setup.plugins_version_warn", &names.join(", "));
    let current = if phase.release() { "2" } else { "3" };
    let progress = t_fmt2("setup.plugins_downloading", current, "4");
    let partial = t_fmt2("setup.plugins_partial", "2", "2");
    let line = |tone, text| Some(SetupPinned::Status(PluginStatus::Line { tone, text }));
    view.pinned = match phase {
        Phase::Warning => Some(SetupPinned::Warning(VersionWarningView {
            title: t("hub.plugins.version_warn_title"),
            body: &warning,
            cancel: t("button.cancel"),
            go: t("hub.plugins.install_anyway"),
            plain: true,
            focus_cancel: false,
        })),
        Phase::Downloading | Phase::ReleaseDownloading => {
            Some(SetupPinned::Status(PluginStatus::Progress(&progress)))
        }
        Phase::Waiting => Some(SetupPinned::Status(PluginStatus::Waiting {
            text: t("plugin_auth.waiting"),
            note: t("plugin_auth.waiting_note"),
        })),
        Phase::Installing => Some(SetupPinned::Status(PluginStatus::Working(t(
            "plugin_auth.installing",
        )))),
        Phase::Partial | Phase::ReleasePartial => line(StatusTone::Warning, &partial),
        Phase::NoneDownloaded | Phase::ReleaseNone => {
            line(StatusTone::Danger, t("plugin_auth.nothing_installed"))
        }
        _ => None,
    };
    let picks = phase.resting() && !phase.picked().is_empty();
    if picks || phase.busy() {
        view.primary = t(if phase.refused() {
            "setup.try_again"
        } else {
            "setup.plugins_install"
        });
        view.primary_locks = true;
        view.skip = Some(t("setup.plugins_skip"));
    }
    view.retry = matches!(
        phase,
        Phase::Partial | Phase::NoneDownloaded | Phase::ReleasePartial | Phase::ReleaseNone
    )
    .then(|| t("setup.try_again"));
    view.busy = phase.busy();
    let body = |ui: &mut egui::Ui| plugins(ui, th, phase);
    if whole {
        wizard_whole(ui, th, &view, body);
    } else {
        wizard(ui, th, titlebar, &view, body);
    }
}

/// 단계의 본문을 스크롤 없이 전부 보인다. 폭은 판의 내용 칸과 같다.
fn whole(ui: &mut egui::Ui, th: &Theme, draw: impl FnOnce(&mut egui::Ui)) {
    let pad = th.setup_pad().value();
    egui::Frame::new()
        .fill(th.bg_app().to_egui())
        .inner_margin(pad)
        .show(ui, |ui| {
            ui.set_width((th.setup_wizard_width() - th.setup_rail_width()).value() - pad * 2.0);
            ui.visuals_mut().override_text_color = Some(th.text_primary().to_egui());
            ui.spacing_mut().item_spacing.y = th.setup_gap().value();
            draw(ui);
        });
}

fn themed(theme: &Theme, light: bool) -> Theme {
    let base = if light {
        crate::host_shell::latte_theme()
    } else {
        tasty_themes::mocha_fallback()
    };
    Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom)
}

/// 표본마다 두 테마로 그린다.
fn frames<T: Copy>(
    ui: &mut egui::Ui,
    theme: &Theme,
    spec_id: &str,
    samples: &[(&str, T)],
    draw: impl Fn(&mut egui::Ui, &Theme, T),
) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (i, (label, sample)) in samples.iter().enumerate() {
            for (name, light) in [("Mocha", false), ("Latte", true)] {
                let th = themed(theme, light);
                spec::wrap_item(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(format!("{name} \u{b7} {label}"))
                                .size(theme.font_size_caption.value())
                                .color(theme.text_muted().to_egui()),
                        );
                        ui.push_id((spec_id, i, light), |ui| draw(ui, &th, *sample));
                    });
                });
            }
        }
    });
}

/// Spec `setup-wizard-plugins`.
pub fn draw_plugins(ui: &mut egui::Ui, theme: &Theme) {
    let id = "setup-wizard-plugins";
    frames(
        ui,
        theme,
        id,
        &[
            ("closed — both choices", Phase::Closed),
            (
                "All official plugins already available locally — only the Hub button",
                Phase::AllBundled,
            ),
            (
                "GitHub release — first package downloaded, second downloading, two pending",
                Phase::ReleaseDownloading,
            ),
            (
                "GitHub release list — connection failed",
                Phase::ReleaseFailed("setup.plugins_release_unreachable"),
            ),
            (
                "GitHub release list — timeout",
                Phase::ReleaseFailed("setup.plugins_release_timeout"),
            ),
            (
                "GitHub release list — server error",
                Phase::ReleaseFailed("setup.plugins_release_server"),
            ),
            (
                "Nothing new in the latest release — show the Hub list or continue",
                Phase::NothingToGet,
            ),
            (
                "GitHub release — two installed, one timeout and one server error",
                Phase::ReleasePartial,
            ),
            (
                "GitHub unreachable after the list loaded — all four downloads failed",
                Phase::ReleaseNone,
            ),
            ("loading", Phase::Loading),
            ("nothing selected", Phase::Select(&[])),
            ("some selected", Phase::Select(CHOSEN)),
            ("all selected", Phase::Select(EVERY)),
            ("bundled plugins (the app only)", Phase::Bundled),
            ("unreachable", Phase::Unreachable),
            ("no plugins", Phase::Empty),
            ("version warning", Phase::Warning),
            ("downloading the third of four", Phase::Downloading),
            ("waiting for the system prompt", Phase::Waiting),
            ("installing", Phase::Installing),
            ("some did not go through", Phase::Partial),
            ("none downloaded", Phase::NoneDownloaded),
            ("reopened", Phase::Reopen),
        ],
        |ui, th, phase| step_six(ui, th, None, phase, false),
    );
    frames(
        ui,
        theme,
        "setup-wizard-plugins-whole",
        &[
            ("the whole list", Phase::Select(CHOSEN)),
            ("installed", Phase::Installed),
            ("prompt canceled", Phase::Canceled),
            ("prompt failed", Phase::Failed),
            ("no way to confirm", Phase::Unavailable),
        ],
        |ui, th, phase| step_six(ui, th, None, phase, true),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "phase closed",
                "setup.plugins_intro then setup.plugins_get_all_note in muted captions · secondary sm buttons plugins_show (search) and plugins_get_all (download), wrap with setup-gap 8 · getAll false hides the note and download button together · footer Next",
            ),
            (
                "get all",
                "source release hides setup.plugins_sub · download missing official plugins from the latest GitHub release without a Hub hash check · no Certified tag · source hub is the default",
            ),
            (
                "get all, not reached",
                "CenterState natural error · hub.plugins.load_failed with setup.plugins_release_unreachable, setup.plugins_release_timeout or setup.plugins_release_server · Try again · setup.install_later below · footer Next",
            ),
            (
                "get all, nothing to get",
                "nothingToGet · CenterState natural with plug glyph and setup.plugins_release_nothing · secondary sm plugins_show with search glyph · no install_later · footer Next",
            ),
            (
                "loading · empty · not reached",
                "CenterState natural in the list's place · hub.plugins.loading for both sources · Hub errors offer Try again · Hub empty and error states show setup.install_later below · Next enabled in all three",
            ),
            (
                "header",
                "Checkbox All official plugins: checked, mixed or clear \u{b7} n selected, caption muted, right \u{b7} gone while a run goes on and after it",
            ),
            (
                "row",
                "slot 16: Checkbox \u{b7} Spinner \u{b7} check \u{b7} alertCircle \u{b7} name body \u{b7} version mono caption \u{b7} tag right \u{b7} rule under each",
            ),
            (
                "row, id only",
                "idOnly · ID in mono body text-primary, text-secondary on failure · version in muted mono caption · no description, tag or version warning · checked disabled checkbox while pending, Spinner while downloading, alertCircle and reason on failure · name and description appear once downloaded",
            ),
            (
                "did not go through",
                "name or ID text-secondary · reason in caption accent-danger-raised · plugin_excluded_mismatch for a Hub hash mismatch, otherwise plugin_download_failed with the Hub or GitHub reason · both use hub.plugins.reason_write for a save failure · excluded from the system prompt",
            ),
            (
                "pinned strip",
                "above the footer: version warning without its box, download count, system prompt, installing, partial, nothing installed",
            ),
            (
                "footer",
                "Next with nothing selected \u{b7} Skip and Install with the lock \u{b7} Try again (secondary, lock) and Next after a partial run \u{b7} Next alone once installed \u{b7} Skip and Try again (primary, lock) after a refused prompt",
            ),
        ],
        &[
            TokenChip::new(
                "accent-danger",
                "left-out glyph",
                theme.accent_danger().to_egui(),
            ),
            TokenChip::new(
                "accent-success-raised",
                "downloaded, installed",
                theme.accent_success_raised().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "Bundled plugins have checked, disabled checkboxes. Get all and its GitHub note are hidden when every official plugin is bundled or installed.",
    );
}

/// Spec `setup-wizard-plugin-review`. 항목은 플러그인이 선언한 것이라 번역 키가 아니다.
pub fn draw_review(ui: &mut egui::Ui, theme: &Theme) {
    frames(
        ui,
        theme,
        "setup-wizard-plugin-review",
        &[("settings", false), ("a value outside the range", true)],
        |ui, th, invalid| {
            let title = t_fmt("setup.review_title", PLUGINS[0].0);
            let view = panel(5, &title, t("setup.review_sub"));
            wizard(ui, th, None, &view, |ui| review(ui, th, invalid));
        },
    );
    spec::meta(
        ui,
        theme,
        &[
            ("title", "setup.review_title with the plugin name"),
            (
                "items",
                "the plugin's declared items as on its Settings page \u{b7} rule under each",
            ),
            (
                "rule message",
                "the Settings number message in accent-danger-raised under the label \u{b7} Input invalid",
            ),
        ],
        &[],
    );
}

fn review(ui: &mut egui::Ui, th: &Theme, invalid: bool) {
    let text = |ui: &mut egui::Ui, text: &str, color: egui::Color32, body: bool| {
        let size = if body {
            th.font_size_body
        } else {
            th.font_size_caption
        };
        ui.label(egui::RichText::new(text).size(size.value()).color(color));
    };
    let item = |ui: &mut egui::Ui,
                label: &str,
                note: Option<(&str, egui::Color32)>,
                control: &mut dyn FnMut(&mut egui::Ui)| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            control(ui);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                text(ui, label, th.text_primary().to_egui(), true);
                if let Some((note, color)) = note {
                    text(ui, note, color, false);
                }
            });
        });
        hub_rule(ui, th);
    };
    let row = th.setup_gap().value() * 6.0;
    let sized = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
        ui.allocate_ui(egui::vec2(ui.available_width(), row), |ui| add(ui));
    };
    hub_rule(ui, th);
    sized(ui, &mut |ui| {
        item(
            ui,
            "Attach --dangerously-skip-permissions",
            Some((
                "Off by default. On: new sessions start without permission prompts.",
                th.text_muted().to_egui(),
            )),
            &mut |ui| {
                switch(ui, th, &mut false, None, true);
            },
        );
    });
    let message = tasty_i18n::fill_args(t("settings.number.range_between"), &["0", "10", "10"]);
    sized(ui, &mut |ui| {
        item(
            ui,
            "Restart attempts",
            invalid.then(|| (message.as_str(), th.accent_danger_raised().to_egui())),
            &mut |ui| {
                Input::new()
                    .mono(true)
                    .invalid(invalid)
                    .width(th.field_width_xs.value())
                    .show(ui, th, &mut if invalid { "40" } else { "3" }.to_owned());
            },
        );
    });
}

/// 7단계의 상태.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    FirstRun,
    NotInstalled,
    GetAllFailed,
    PromptFailed,
    PromptCanceled,
    NoPlugins,
    Reopen,
    Saving,
    ReopenSaving,
    ReopenFailed,
    Failed,
}

fn summary(ui: &mut egui::Ui, th: &Theme, state: Finish) {
    let named = |rows: &[usize], reason: &dyn Fn(usize) -> String| -> Vec<SetupNotInstalled> {
        rows.iter()
            .map(|i| SetupNotInstalled {
                name: PLUGINS[*i].0.to_owned(),
                reason: reason(*i),
                id_only: false,
            })
            .collect()
    };
    let (installed, not_installed) = match state {
        Finish::GetAllFailed => (
            3,
            vec![SetupNotInstalled {
                name: RELEASE_IDS[1].to_owned(),
                reason: t_fmt(
                    "setup.plugin_download_failed",
                    t("setup.plugins_release_timeout"),
                ),
                id_only: true,
            }],
        ),
        Finish::NotInstalled => (2, named(&[1, 2], &|i| left_out(Phase::Partial, i))),
        Finish::PromptFailed => (0, named(CHOSEN, &|_| refusal(Phase::Failed).1)),
        Finish::PromptCanceled => (
            0,
            named(CHOSEN, &|i| match i {
                1 => left_out(Phase::Partial, i),
                _ => refusal(Phase::Canceled).1,
            }),
        ),
        Finish::NoPlugins => (0, Vec::new()),
        Finish::Reopen => (6, Vec::new()),
        _ => (4, Vec::new()),
    };
    let mut plugins = t_fmt("setup.summary_installed", &installed.to_string());
    if !not_installed.is_empty() {
        let count = not_installed.len().to_string();
        let line = t_fmt("setup.summary_not_installed", &count);
        plugins.push_str(&format!(" \u{b7} {line}"));
    }
    let reopened = state == Finish::Reopen;
    let (appearance, preset) = if reopened {
        ("Light \u{b7} D2Coding \u{b7} 13 pt", "macOS")
    } else {
        ("Dark \u{b7} D2Coding \u{b7} 14 pt", "Linux")
    };
    let cli = t(if reopened {
        "setup.summary_cli_not_set"
    } else {
        "setup.summary_cli_ready"
    });
    let rows = [
        ("setup.step_language", "English", false),
        ("setup.step_appearance", appearance, false),
        ("setup.step_keybindings", preset, false),
        ("setup.step_shell", "/bin/zsh", true),
        ("setup.step_cli", cli, false),
        ("setup.step_plugins", plugins.as_str(), false),
    ]
    .map(|(label, value, mono)| SetupSummaryRow {
        label: t(label),
        value,
        mono,
    });
    let later = installed == 0 || !not_installed.is_empty();
    let view = SetupSummary {
        rows: &rows,
        later: later.then(|| t("setup.install_later")),
        not_installed: &not_installed,
    };
    setup_summary(ui, th, &view);
}

fn step_seven(ui: &mut egui::Ui, th: &Theme, titlebar: Option<&Bar<'_>>, state: Finish) {
    let failed = t_fmt("setup.save_failed", "the settings file changed on disk");
    let mut view = panel(6, t("setup.finish_title"), t("setup.finish_sub"));
    if matches!(
        state,
        Finish::Reopen | Finish::ReopenSaving | Finish::ReopenFailed
    ) {
        view.quit = t("setup.cancel");
        view.primary = t("setup.finish");
    } else {
        view.primary = t("setup.start");
    }
    view.busy = matches!(state, Finish::Saving | Finish::ReopenSaving);
    view.pinned = match state {
        Finish::Saving | Finish::ReopenSaving => Some(SetupPinned::Status(PluginStatus::Working(
            t("setup.saving"),
        ))),
        Finish::Failed | Finish::ReopenFailed => Some(SetupPinned::Status(PluginStatus::Line {
            tone: StatusTone::Danger,
            text: &failed,
        })),
        _ => None,
    };
    wizard(ui, th, titlebar, &view, |ui| summary(ui, th, state));
}

/// Spec `setup-wizard-finish`.
pub fn draw_finish(ui: &mut egui::Ui, theme: &Theme) {
    frames(
        ui,
        theme,
        "setup-wizard-finish",
        &[
            ("first run", Finish::FirstRun),
            ("two did not go through", Finish::NotInstalled),
            (
                "GitHub download timed out — plugin ID and reason under the counts",
                Finish::GetAllFailed,
            ),
            ("without plugins", Finish::NoPlugins),
            ("reopened", Finish::Reopen),
            ("saving", Finish::Saving),
            ("the save failed", Finish::Failed),
            ("reopened, the save failed", Finish::ReopenFailed),
        ],
        |ui, th, state| step_seven(ui, th, None, state),
    );
    frames(
        ui,
        theme,
        "setup-wizard-finish-whole",
        &[
            ("the prompt failed, then Skip", Finish::PromptFailed),
            ("the prompt was canceled, then Skip", Finish::PromptCanceled),
        ],
        |ui, th, state| whole(ui, th, |ui| summary(ui, th, state)),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "summary row",
                "step label body text-muted, 120 column \u{b7} value body text-primary \u{b7} shell path mono \u{b7} rule under each",
            ),
            (
                "plugins row",
                "the counts \u{b7} install_later when none was installed or some did not go through \u{b7} then each of those by name or mono ID with its reason",
            ),
            (
                "saving, failed",
                "in the pinned strip above the footer \u{b7} while saving every button is off",
            ),
        ],
        &[],
    );
}
