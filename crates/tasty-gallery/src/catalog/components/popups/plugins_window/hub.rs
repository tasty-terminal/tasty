//! Tasty Hub 탭과 업데이트 확인 띠(디자인 `gallery/overlays-windows/plugins-hub.jsx`). 본체와 같은 공용 위젯을
//! 고정한 값으로 그리며 네트워크에는 접속하지 않는다. 정본의 "Tasty X용" 표시는 hub의 목록에 값이 없어 그리지 않는다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubListContent, HubListLabels, HubPager, HubPluginJob, HubPluginRow, HubPluginUninstall,
    HubPluginsLabels, HubPluginsView, PluginStatus, PluginUpdateCheckView, StatusTone,
    VersionWarningView, hub_plugins, plugin_update_check, plugin_update_check_height,
};

use super::installed::{Detail, Update, UpdateJob};
use super::{Tab, window};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::{current_language, t_lang};

const PKEXEC: &str = "pkexec exited with status 127";
const NO_AGENT: &str = "no authentication agent is running";

/// 정본 표본의 플러그인: id, 이름, 설명, hub의 버전.
const PLUGINS: [(&str, &str, &str, &str); 8] = [
    (
        "com.tasty.claude",
        "Claude Code",
        "Runs Claude Code sessions in Tasty surfaces.",
        "0.15.0",
    ),
    (
        "com.tasty.codex",
        "Codex",
        "Runs Codex sessions in Tasty surfaces.",
        "0.15.0",
    ),
    (
        "com.tasty.explorer",
        "Explorer",
        "File manager surface.",
        "0.15.1",
    ),
    (
        "com.tasty.markdown",
        "Markdown viewer",
        "Markdown surface.",
        "0.15.0",
    ),
    (
        "com.tasty.git-viewer",
        "Git viewer",
        "Worktrees and diffs.",
        "0.14.3",
    ),
    (
        "com.tasty.clipboard",
        "Clipboard viewer",
        "Clipboard history.",
        "0.15.0",
    ),
    (
        "git-helper",
        "git-helper",
        "Inline git status, blame, and one-key staging inside any terminal surface.",
        "1.5.0",
    ),
    (
        "com.tasty.long-name",
        "Remote session recorder and playback surface for long-running agent workspaces",
        "Records what an agent's terminal shows, keeps it next to the workspace, and plays it back at any speed with a searchable timeline.",
        "10.12.104",
    ),
];
const CLAUDE: usize = 0;
const CODEX: usize = 1;
const EXPLORER: usize = 2;
const MARKDOWN: usize = 3;
const GIT: usize = 4;
const LONG: usize = 7;

/// 정본이 실행 중이라고 두는 Tasty.
const RUNNING_TASTY: &str = "0.15";

/// 행의 작업이나 그 결과.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Job {
    None,
    Downloading,
    Waiting,
    Installing,
    /// 설치나 업데이트가 되지 않았다. 사유의 번역 키를 든다.
    Failed(&'static str),
    Canceled,
    AuthFailed,
    Unavailable,
    Warning,
    AskUninstall,
    UninstallWaiting,
    Uninstalling,
    UninstallCanceled,
}

#[derive(Clone, Copy)]
pub(super) struct Row {
    plugin: usize,
    installed: Option<&'static str>,
    job: Job,
}

const fn row(plugin: usize) -> Row {
    Row {
        plugin,
        installed: None,
        job: Job::None,
    }
}

const fn on(plugin: usize, installed: &'static str) -> Row {
    Row {
        installed: Some(installed),
        ..row(plugin)
    }
}

impl Row {
    const fn job(self, job: Job) -> Self {
        Self { job, ..self }
    }
    fn update(&self) -> bool {
        self.installed
            .is_some_and(|version| version != PLUGINS[self.plugin].3)
    }
}

const ROWS: &[Row] = &[
    row(CLAUDE),
    on(CODEX, "0.15.0"),
    on(EXPLORER, "0.14.2"),
    row(GIT),
    row(LONG),
];

/// 목록 자리에 보이는 것.
#[derive(Clone, Copy)]
pub(super) enum Content {
    Closed,
    Loading,
    NoMatch,
    Empty,
    Failed(&'static str),
    Rows(&'static [Row]),
}

#[derive(Clone, Copy)]
pub(super) struct Sample {
    content: Content,
    query: &'static str,
    page: u32,
    pages: u32,
}

const fn sample(content: Content) -> Sample {
    Sample {
        content,
        query: "",
        page: 1,
        pages: 1,
    }
}

impl PartialEq for Sample {
    fn eq(&self, other: &Self) -> bool {
        std::mem::discriminant(&self.content) == std::mem::discriminant(&other.content)
            && (self.query, self.page, self.pages) == (other.query, other.page, other.pages)
    }
}
impl Eq for Sample {}

pub(super) const LIST: Sample = Sample {
    pages: 3,
    ..sample(Content::Rows(ROWS))
};

fn fill(lang: &'static str, key: &'static str, args: &[&str]) -> String {
    tasty_i18n::fill_args(t_lang(lang, key), args)
}

fn labels(lang: &'static str) -> HubPluginsLabels<'static> {
    let t = |key| t_lang(lang, key);
    HubPluginsLabels {
        list: HubListLabels {
            intro: t("hub.plugins.intro"),
            find: t("hub.plugins.find"),
            search_placeholder: t("hub.plugins.search_placeholder"),
            loading: t("hub.plugins.loading"),
            no_match_title: t("hub.plugins.no_match_title"),
            no_match_hint: t("hub.plugins.no_match_hint"),
            empty_title: t("hub.plugins.empty_title"),
            load_failed: t("hub.plugins.load_failed"),
            try_again: t("hub.plugins.try_again"),
            previous_page: t("hub.plugins.previous_page"),
            next_page: t("hub.plugins.next_page"),
        },
        install: t("hub.plugins.install"),
        update: t("hub.plugins.update"),
        uninstall: t("plugins.uninstall"),
        cancel: t("button.cancel"),
        certified: t("setup.plugin_certified"),
        installed: t("hub.plugins.installed"),
        update_available: t("hub.plugins.update_available"),
    }
}

/// OS 인증이 승인으로 끝나지 않은 줄과, 그래서 무엇이 되지 않았는지.
pub(super) fn refused(lang: &'static str, job: Job) -> (StatusTone, String) {
    let nothing = t_lang(
        lang,
        if job == Job::UninstallCanceled {
            "plugin_auth.nothing_removed"
        } else {
            "plugin_auth.nothing_installed"
        },
    );
    let (tone, line) = match job {
        Job::AuthFailed => (
            StatusTone::Danger,
            fill(lang, "plugin_auth.failed", &[PKEXEC]),
        ),
        Job::Unavailable => (
            StatusTone::Warning,
            fill(lang, "plugin_auth.unavailable", &[NO_AGENT]),
        ),
        _ => (
            StatusTone::Info,
            t_lang(lang, "plugin_auth.canceled").to_owned(),
        ),
    };
    (tone, format!("{line} {nothing}"))
}

/// 행의 작업이 빌려 쓰는 문구.
struct Texts {
    title: String,
    line: String,
    tone: StatusTone,
}

fn texts(lang: &'static str, row: &Row) -> Texts {
    let name = PLUGINS[row.plugin].1;
    let mut texts = Texts {
        title: fill(lang, "plugins.uninstall_confirm_title", &[name]),
        line: String::new(),
        tone: StatusTone::Danger,
    };
    match row.job {
        Job::Failed(reason) => {
            let key = if row.installed.is_some() {
                "hub.plugins.update_failed"
            } else {
                "hub.plugins.install_failed"
            };
            texts.line = fill(lang, key, &[t_lang(lang, reason)]);
        }
        Job::Warning => {
            texts.line = fill(
                lang,
                "hub.plugins.version_warn_body",
                &["0.14", RUNNING_TASTY],
            );
        }
        job => (texts.tone, texts.line) = refused(lang, job),
    }
    texts
}

fn job<'a>(lang: &'static str, row: &Row, texts: &'a Texts) -> Option<HubPluginJob<'a>> {
    let t = |key| t_lang(lang, key);
    let line = PluginStatus::Line {
        tone: texts.tone,
        text: &texts.line,
    };
    let waiting = PluginStatus::Waiting {
        text: t("plugin_auth.waiting"),
        note: t("plugin_auth.waiting_note"),
    };
    let uninstall = |status, running| {
        HubPluginJob::Uninstall(HubPluginUninstall {
            title: &texts.title,
            note: t("plugins.uninstall_note"),
            needs_confirm: t("plugin_auth.needs_confirm"),
            status,
            running,
            // 정적 예제라 포커스를 옮기지 않는다.
            focus_cancel: false,
        })
    };
    let (status, running) = match row.job {
        Job::None => return None,
        Job::Warning => {
            return Some(HubPluginJob::Warning(VersionWarningView {
                title: t("hub.plugins.version_warn_title"),
                body: &texts.line,
                cancel: t("button.cancel"),
                go: t(if row.installed.is_some() {
                    "hub.plugins.update_anyway"
                } else {
                    "hub.plugins.install_anyway"
                }),
                plain: false,
                focus_cancel: false,
            }));
        }
        Job::AskUninstall => return Some(uninstall(None, false)),
        Job::UninstallWaiting => return Some(uninstall(Some(waiting), true)),
        Job::Uninstalling => {
            let working = PluginStatus::Working(t("plugin_auth.uninstalling"));
            return Some(uninstall(Some(working), true));
        }
        Job::UninstallCanceled => return Some(uninstall(Some(line), false)),
        Job::Downloading => (PluginStatus::Progress(t("hub.plugins.downloading")), true),
        Job::Waiting => (waiting, true),
        Job::Installing => (PluginStatus::Working(t("plugin_auth.installing")), true),
        Job::Failed(_) | Job::Canceled | Job::AuthFailed | Job::Unavailable => (line, false),
    };
    Some(HubPluginJob::Status { status, running })
}

/// 탭의 내용. 누른 것은 버린다.
fn list(ui: &mut egui::Ui, th: &Theme, lang: &'static str, sample: Sample) {
    let rows = match sample.content {
        Content::Rows(rows) => rows,
        _ => &[],
    };
    let texts: Vec<_> = rows.iter().map(|row| texts(lang, row)).collect();
    let locked = rows.iter().any(|row| {
        matches!(
            row.job,
            Job::Downloading
                | Job::Waiting
                | Job::Installing
                | Job::UninstallWaiting
                | Job::Uninstalling
        )
    });
    let views: Vec<_> = rows
        .iter()
        .zip(&texts)
        .map(|(row, texts)| {
            let (id, name, summary, version) = PLUGINS[row.plugin];
            HubPluginRow {
                id,
                name,
                summary,
                author: "tasty-labs",
                version,
                certified: true,
                installed: row.installed,
                update: row.update(),
                job: job(lang, row, texts),
            }
        })
        .collect();
    let content = match sample.content {
        Content::Closed => None,
        Content::Loading => Some(HubListContent::Loading),
        Content::NoMatch => Some(HubListContent::NoMatch),
        Content::Empty => Some(HubListContent::Empty),
        Content::Failed(reason) => Some(HubListContent::Failed {
            reason: t_lang(lang, reason),
            note: Some(t_lang(lang, "hub.plugins.offline_note")),
        }),
        Content::Rows(_) => Some(HubListContent::List),
    };
    let view = HubPluginsView {
        heading: egui::RichText::new(t_lang(lang, "hub.plugins.title").to_uppercase())
            .size(th.font_size_micro.value())
            .color(th.text_muted().to_egui()),
        labels: labels(lang),
        content,
        rows: &views,
        pager: HubPager::new(sample.page, sample.pages),
        locked,
    };
    hub_plugins(ui, th, view, &mut sample.query.to_owned());
}

/// 창의 Tasty Hub 탭 본문. 본체처럼 한 열을 여백 안에 둔다.
pub(super) fn pane(ui: &mut egui::Ui, th: &Theme, rect: egui::Rect, sample: Sample) {
    ui.painter_at(rect)
        .rect_filled(rect, 0.0, th.bg_panel().to_egui());
    let mut inner = rect.shrink2(egui::vec2(th.spacing_xl.value(), 0.0));
    inner.min.y += th.plugins_add_pad_y().value();
    inner.max.y -= th.plugins_add_pad_bottom().value();
    inner.max.x = inner.max.x.min(inner.min.x + th.measure_xl.value());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    list(&mut child, th, current_language(), sample);
}

fn themed(theme: &Theme, light: bool) -> Theme {
    let base = if light {
        crate::host_shell::latte_theme()
    } else {
        tasty_themes::mocha_fallback()
    };
    Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom)
}

/// 이 칸의 글자색이 갤러리 창이 아니라 `th`를 따르게 한다.
fn inked(ui: &mut egui::Ui, th: &Theme, draw: impl FnOnce(&mut egui::Ui)) {
    ui.scope(|ui| {
        ui.visuals_mut().override_text_color = Some(th.text_primary().to_egui());
        draw(ui);
    });
}

/// 탭의 열 하나. 바탕은 `bg-panel`이고 폭은 열의 한도와 양옆 여백이다.
fn column(ui: &mut egui::Ui, th: &Theme, label: &str, draw: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(th.font_size_caption.value())
                .color(ui.visuals().weak_text_color()),
        );
        egui::Frame::new()
            .fill(th.bg_panel().to_egui())
            .stroke(egui::Stroke::new(
                th.border_width.value(),
                th.border_frame().to_egui(),
            ))
            .corner_radius(th.corner_radius.value())
            .inner_margin(egui::Margin {
                left: th.spacing_xl.value() as i8,
                right: th.spacing_xl.value() as i8,
                top: th.plugins_add_pad_y().value() as i8,
                bottom: th.plugins_add_pad_bottom().value() as i8,
            })
            .show(ui, |ui| {
                ui.set_width(th.measure_xl.value());
                inked(ui, th, draw);
            });
    });
}

fn columns(ui: &mut egui::Ui, theme: &Theme, spec_id: &str, samples: &[(&str, Sample)]) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (i, (label, sample)) in samples.iter().enumerate() {
            for (name, light) in [("Mocha", false), ("Latte", true)] {
                let th = themed(theme, light);
                spec::wrap_item(ui, |ui| {
                    ui.push_id((spec_id, i, light), |ui| {
                        column(ui, &th, &format!("{name} \u{b7} {label}"), |ui| {
                            list(ui, &th, current_language(), *sample);
                        });
                    });
                });
            }
        }
    });
}

fn windows(ui: &mut egui::Ui, theme: &Theme, spec_id: &str, frames: &[(&str, Tab)]) {
    for (i, (label, tab)) in frames.iter().enumerate() {
        for (name, light) in [("Mocha", false), ("Latte", true)] {
            let th = themed(theme, light);
            spec::cluster(ui, theme, &format!("{name} \u{b7} {label}"), |ui| {
                spec::stage(ui, theme, StageVariant::Solo, |ui| {
                    ui.push_id((spec_id, i, light), |ui| {
                        inked(ui, &th, |ui| window(ui, &th, *tab));
                    });
                });
            });
        }
    }
}

/// Spec `plugins-hub-tab`.
pub fn draw_tab(ui: &mut egui::Ui, theme: &Theme) {
    windows(
        ui,
        theme,
        "plugins-hub-tab",
        &[
            ("closed", Tab::Hub(sample(Content::Closed))),
            ("list", Tab::Hub(LIST)),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "tab",
                "third of four: Installed · Attention · Tasty Hub · Add plugin · no count · a product name, the same in every language",
            ),
            (
                "content",
                "one column on bg-panel · plugins-add-pad-y above, plugins-add-pad-bottom below, space-xl at the sides, measure-xl at most",
            ),
            ("heading", "micro 10, caps, text-muted"),
            (
                "kept",
                "the list, a running job and the result of a check outlive a tab change · an open question goes with the tab",
            ),
        ],
        &[
            TokenChip::without_color("plugins-add-pad-y", "above the column"),
            TokenChip::without_color("measure-xl", "column cap"),
        ],
    );
    spec::dont(
        ui,
        theme,
        "Don't connect to Tasty Hub when the window opens or the tab is picked.",
    );
}

/// Spec `plugins-hub-list`.
pub fn draw_list(ui: &mut egui::Ui, theme: &Theme) {
    const FIRST: &[Row] = &[row(CLAUDE), row(CODEX)];
    const LAST: &[Row] = &[row(MARKDOWN), row(GIT), row(5)];
    columns(
        ui,
        theme,
        "plugins-hub-list",
        &[
            ("first load", sample(Content::Loading)),
            (
                "page 2 asked",
                Sample {
                    page: 2,
                    pages: 3,
                    ..sample(Content::Loading)
                },
            ),
            (
                "no match",
                Sample {
                    query: "kubernetes",
                    ..sample(Content::NoMatch)
                },
            ),
            ("empty", sample(Content::Empty)),
            (
                "unreachable",
                sample(Content::Failed("hub.plugins.reason_unreachable")),
            ),
            (
                "server error on page 2",
                Sample {
                    page: 2,
                    pages: 3,
                    ..sample(Content::Failed("hub.plugins.reason_server"))
                },
            ),
            (
                "page 1",
                Sample {
                    pages: 3,
                    ..sample(Content::Rows(FIRST))
                },
            ),
            (
                "page 3, a search in the field",
                Sample {
                    query: "viewer",
                    page: 3,
                    pages: 3,
                    ..sample(Content::Rows(LAST))
                },
            ),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "search line",
                "Input with the search glyph · page control only with more than one page, ten plugins to a page · Enter searches from page 1",
            ),
            (
                "results",
                "CenterState natural: loading, no match, no plugins, error + Try again",
            ),
            (
                "not reached",
                "the reason sentence, Try again, and under it offline_note, caption text-muted, centered",
            ),
        ],
        &[],
    );
}

/// Spec `plugins-hub-row`.
pub fn draw_rows(ui: &mut egui::Ui, theme: &Theme) {
    const REST: [Row; 3] = [on(CODEX, "0.15.0"), on(EXPLORER, "0.14.2"), row(MARKDOWN)];
    macro_rules! first {
        ($job:expr) => {
            sample(Content::Rows(
                const { &[row(CLAUDE).job($job), REST[0], REST[1], REST[2]] },
            ))
        };
    }
    macro_rules! uninstall {
        ($job:expr) => {
            sample(Content::Rows(
                const { &[on(CODEX, "0.15.0").job($job), row(CLAUDE)] },
            ))
        };
    }
    const MISMATCH: &[Row] = &[
        row(CLAUDE).job(Job::Failed("hub.plugins.reason_mismatch")),
        on(EXPLORER, "0.14.2").job(Job::Failed("hub.plugins.reason_mismatch")),
    ];
    const FAILED: &[Row] = &[
        row(CLAUDE).job(Job::Failed("hub.plugins.reason_unreachable")),
        on(EXPLORER, "0.14.2").job(Job::Failed("hub.plugins.reason_server")),
        row(CODEX).job(Job::Failed("hub.plugins.reason_write")),
    ];
    const PROMPT: &[Row] = &[
        row(CLAUDE).job(Job::Canceled),
        row(CODEX).job(Job::AuthFailed),
        row(EXPLORER).job(Job::Unavailable),
    ];
    const INSTALLED: &[Row] = &[on(CLAUDE, "0.15.0"), REST[0], REST[1], REST[2]];
    columns(
        ui,
        theme,
        "plugins-hub-row",
        &[
            (
                "not installed \u{b7} installed \u{b7} new version \u{b7} long text",
                sample(Content::Rows(ROWS)),
            ),
            ("downloading", first!(Job::Downloading)),
            ("waiting for the system prompt", first!(Job::Waiting)),
            ("installing", first!(Job::Installing)),
            ("the hash differs", sample(Content::Rows(MISMATCH))),
            (
                "unreachable \u{b7} server error \u{b7} can't save",
                sample(Content::Rows(FAILED)),
            ),
            (
                "prompt canceled \u{b7} failed \u{b7} no way to confirm",
                sample(Content::Rows(PROMPT)),
            ),
            ("just installed", sample(Content::Rows(INSTALLED))),
            ("uninstall confirm", uninstall!(Job::AskUninstall)),
            ("uninstall waiting", uninstall!(Job::UninstallWaiting)),
            ("uninstalling", uninstall!(Job::Uninstalling)),
            ("uninstall canceled", uninstall!(Job::UninstallCanceled)),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "row",
                "space-sm above and below · separator over the first and under every row · avatar 32, gap space-md · no hover, no row click",
            ),
            (
                "text",
                "name body text-primary · summary, author \u{b7} version caption text-muted · each line elides, the version does not",
            ),
            (
                "tags",
                "Certified and Installed: success · Update available: info",
            ),
            (
                "buttons",
                "Install, Update, Try again: secondary sm with the lock · Uninstall: ghost sm · every row's buttons are off while one plugin changes",
            ),
            (
                "uninstall",
                "under the row: the question, the note, the system prompt line · Cancel ghost sm (first focus, Esc) · Uninstall danger sm with the lock",
            ),
        ],
        &[
            TokenChip::new(
                "accent-danger-raised",
                "failure line",
                theme.accent_danger_raised().to_egui(),
            ),
            TokenChip::new(
                "accent-attention-raised",
                "uninstall glyph",
                theme.accent_attention_raised().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "The design's \u{201c}For Tasty 0.15\u{201d} on the third line is not drawn: the hub's list does not say which Tasty a plugin is made for.",
    );
}

/// Spec `plugins-hub-version-warning`.
pub fn draw_warning(ui: &mut egui::Ui, theme: &Theme) {
    const INSTALL: &[Row] = &[row(GIT).job(Job::Warning), row(CLAUDE)];
    const UPDATE: &[Row] = &[on(GIT, "0.13.0").job(Job::Warning), row(CLAUDE)];
    columns(
        ui,
        theme,
        "plugins-hub-version-warning",
        &[
            ("install", sample(Content::Rows(INSTALL))),
            ("update", sample(Content::Rows(UPDATE))),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "when",
                "major.minor of the plugin's Tasty version differs from the running Tasty's · asked after the download and before the system prompt",
            ),
            (
                "box",
                "tint-warning fill and 1px edge, radius 4 · space-sm \u{d7} space-md, gap space-xs · alertTriangle 16 with the title, then the text",
            ),
            (
                "buttons",
                "under the box, right · Cancel: ghost sm, first focus, Esc · Install anyway or Update anyway: secondary sm with the lock",
            ),
        ],
        &[
            TokenChip::new(
                "tint-warning-bg",
                "box fill",
                theme.tint_warning_bg().to_egui(),
            ),
            TokenChip::new(
                "accent-warning-glyph",
                "glyph",
                theme.accent_warning_glyph().to_egui(),
            ),
        ],
    );
}

/// 업데이트 확인의 상태.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    Rest,
    Checking,
    None,
    Found(usize),
    /// 사유의 번역 키.
    Failed(&'static str),
}

/// 띠를 `width` 폭으로 바닥이 `bottom`인 자리에 그리고 높이를 돌려준다.
pub(super) fn strip(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &'static str,
    check: Check,
    area: egui::Rect,
) -> f32 {
    let t = |key| t_lang(lang, key);
    let text = match check {
        Check::Rest => String::new(),
        Check::Checking => t("hub.plugins.checking").to_owned(),
        Check::None => t("hub.plugins.up_to_date").to_owned(),
        Check::Found(count) => fill(lang, "hub.plugins.updates_found", &[&count.to_string()]),
        Check::Failed(reason) => fill(lang, "hub.plugins.check_failed", &[t(reason)]),
    };
    let line = |tone| Some(PluginStatus::Line { tone, text: &text });
    let view = PluginUpdateCheckView {
        status: match check {
            Check::Rest => None,
            Check::Checking => Some(PluginStatus::Progress(&text)),
            Check::None => line(StatusTone::Success),
            Check::Found(_) => line(StatusTone::Info),
            Check::Failed(_) => line(StatusTone::Danger),
        },
        button: t(if matches!(check, Check::Failed(_)) {
            "hub.plugins.try_again"
        } else {
            "hub.plugins.check_updates"
        }),
        enabled: check != Check::Checking,
    };
    let height = plugin_update_check_height(ui, th, &view, area.width());
    let rect = egui::Rect::from_min_max(egui::pos2(area.min.x, area.max.y - height), area.max);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    plugin_update_check(&mut child, th, &view);
    height
}

/// 띠 하나만 목록 열의 폭과 바탕으로.
fn strip_alone(ui: &mut egui::Ui, th: &Theme, lang: &'static str, check: Check) {
    // 사유가 가장 긴 언어도 드는 높이. 띠는 바닥에 붙는다.
    let size = egui::vec2(
        th.plugins_list_width().value(),
        th.plugins_header_height().value() * 2.0,
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, th.bg_sidebar().to_egui());
    strip(ui, th, lang, check, rect);
}

/// Spec `plugins-update-check`.
pub fn draw_updates(ui: &mut egui::Ui, theme: &Theme) {
    const REST: Update = Update {
        check: Check::Rest,
        found: false,
        selected: 2,
        job: UpdateJob::None,
    };
    const FOUND: Update = Update {
        check: Check::Found(1),
        found: true,
        ..REST
    };
    macro_rules! tab {
        ($update:expr) => {
            Tab::Installed {
                detail: Detail::Update(const { $update }),
            }
        };
    }
    macro_rules! updating {
        ($job:expr) => {
            tab!(Update { job: $job, ..FOUND })
        };
    }
    const UNREACHABLE: Check = Check::Failed("hub.plugins.reason_unreachable");
    windows(
        ui,
        theme,
        "plugins-update-check",
        &[
            ("rest", tab!(REST)),
            (
                "checking",
                tab!(Update {
                    check: Check::Checking,
                    ..REST
                }),
            ),
            (
                "none",
                tab!(Update {
                    check: Check::None,
                    ..REST
                }),
            ),
            ("found", tab!(FOUND)),
            (
                "found, not selected",
                tab!(Update {
                    selected: 0,
                    ..FOUND
                }),
            ),
            ("downloading", updating!(UpdateJob::Downloading)),
            ("waiting", updating!(UpdateJob::Waiting)),
            ("installing", updating!(UpdateJob::Installing)),
            ("version warning", updating!(UpdateJob::Warning)),
            ("hash differs", updating!(UpdateJob::Failed)),
            (
                "unreachable",
                tab!(Update {
                    check: UNREACHABLE,
                    ..REST
                }),
            ),
            (
                "checking again",
                tab!(Update {
                    check: Check::Checking,
                    job: UpdateJob::Warning,
                    ..FOUND
                }),
            ),
            (
                "failed again",
                tab!(Update {
                    check: UNREACHABLE,
                    ..FOUND
                }),
            ),
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "strip",
                "under the scrolling list, on its mantle · separator above, padding and gap space-sm · the result above the button, so the button does not move",
            ),
            (
                "button",
                "secondary sm, refresh glyph · off while checking, while a plugin changes, and with nothing installed · Try again after a failed check",
            ),
            (
                "list row",
                "old \u{2192} new in place of the version · micro update_tag right",
            ),
            (
                "action bar",
                "Update: secondary with the lock, left of Configure · its status takes the switch's place · the version warning takes the whole bar",
            ),
            (
                "checked again",
                "what the last successful check found stays while another runs and after another fails",
            ),
        ],
        &[
            TokenChip::new(
                "accent-info-raised",
                "update label",
                theme.accent_info_raised().to_egui(),
            ),
            TokenChip::new(
                "text-on-active",
                "update label, selected row",
                theme.text_on_active().to_egui(),
            ),
        ],
    );
    spec::dont(
        ui,
        theme,
        "Don't check when the window opens, at startup or on a timer.",
    );
}

/// Spec `plugins-hub-languages`.
pub fn draw_languages(ui: &mut egui::Ui, theme: &Theme) {
    const LONGEST: &[Row] = &[
        on(EXPLORER, "0.14.2").job(Job::Failed("hub.plugins.reason_mismatch")),
        row(GIT).job(Job::Warning),
        on(CODEX, "0.15.0").job(Job::AskUninstall),
        on(LONG, "9.8.0"),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (i, lang) in tasty_i18n::BUILTIN_CODES.into_iter().enumerate() {
            let th = themed(theme, i % 2 == 1);
            spec::wrap_item(ui, |ui| {
                ui.push_id(("plugins-hub-languages", lang), |ui| {
                    column(ui, &th, lang, |ui| {
                        let samples = [
                            sample(Content::Closed),
                            Sample {
                                pages: 3,
                                ..sample(Content::Rows(LONGEST))
                            },
                            sample(Content::Failed("hub.plugins.reason_unreachable")),
                        ];
                        for (n, sample) in samples.into_iter().enumerate() {
                            ui.push_id(n, |ui| list(ui, &th, lang, sample));
                            ui.add_space(th.spacing_xl.value());
                        }
                        ui.horizontal_wrapped(|ui| {
                            for check in [
                                Check::Found(3),
                                Check::None,
                                Check::Failed("hub.plugins.reason_server"),
                            ] {
                                strip_alone(ui, &th, lang, check);
                            }
                        });
                    });
                });
            });
        }
    });
    spec::note(
        ui,
        theme,
        "Plugin names and descriptions come from the plugins and are not translated here.",
    );
}
