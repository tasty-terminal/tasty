//! 설정 › 일반 › 가져오기 / 내보내기(디자인 `gallery/overlays-windows/settings-share.jsx`). 본체와 같은 공용
//! `share_*` 화면을 그린다. 누른 것과 고른 것은 버리므로 표본은 처음 상태를 유지한다.

use std::collections::BTreeSet;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    ShareCopy, ShareExportCause, ShareExportPhase, ShareExportView, ShareFileError,
    ShareFileErrorView, ShareHomeView, ShareImportCause, ShareImportKind, ShareImportPhase,
    ShareImportRow, ShareImportView, ShareNotice, SharePage, SharePluginValues, ShareReady,
    ShareSource, ShareTheme, ShareThemeFolder, ShareTone, ShareUnreadable, ShareUnsavedFor,
    ShareUnsavedPhase, ShareWait, share_export, share_file_error, share_home, share_import,
    share_sections, share_unsaved,
};

use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::toast_card;
use crate::catalog::widgets::dialog as kit;
use crate::i18n::t_lang_fill;

/// 본문 칸 620과 좌우 여백 16씩. 본체에서 칸이 다 넓어졌을 때의 폭이다.
const WIDTH: LogicalPx = LogicalPx(652.0);
/// 화면의 위쪽에만 보이는 상태의 높이(디자인 `size-320`).
const TOP: LogicalPx = LogicalPx(320.0);
const FILE: &str = "tasty-settings-2026-12-23.toml";
const PATH: &str = "~/Documents/tasty-settings-2026-12-23.toml";
const LAPTOP: &str = "~/Downloads/settings-from-the-old-laptop.toml";
/// 시스템이 준 문구. 번역하지 않는다.
const DENIED: &str = "Permission denied (os error 13)";
const FULL_DISK: &str = "No space left on device (os error 28)";
const IO: &str = "Input/output error (os error 5)";
/// 기다린다는 문구가 나온 뒤의 모양.
const WAITED: ShareWait = ShareWait { shown: true };
const SOME: [&str; 3] = ["language", "theme", "keybindings"];
const LANGUAGES: [&str; 4] = ["en", "ko", "ja", "zh-Hans"];

/// 갤러리의 배율을 따르는 두 테마.
pub(super) fn themes(theme: &Theme) -> [(&'static str, Theme); 2] {
    let zoomed =
        |base: Theme| Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom);
    [
        ("Mocha", zoomed(tasty_themes::mocha_fallback())),
        ("Latte", zoomed(crate::host_shell::latte_theme())),
    ]
}

/// 한 언어의 문구로 그린다.
pub(super) fn with_copy<R>(lang: &str, draw: impl FnOnce(ShareCopy<'_>) -> R) -> R {
    let text = |key: &str, count: Option<u64>, args: &[&str]| t_lang_fill(lang, key, count, args);
    draw(ShareCopy { text: &text, lang })
}

/// 설정 창의 본문 바탕에 놓인 화면 하나.
pub(super) fn screen(
    ui: &mut egui::Ui,
    th: &Theme,
    caption: &str,
    height: LogicalPx,
    draw: impl FnOnce(&mut egui::Ui),
) {
    ui.vertical(|ui| {
        ui.label(
            egui::RichText::new(caption)
                .size(th.font_size_caption.value())
                .color(ui.visuals().weak_text_color()),
        );
        kit::frame_card_flat(ui, th, WIDTH, kit::panel_fill(th), |ui| {
            let size = egui::vec2(ui.available_width(), height.value() * th.ui_zoom);
            ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_min_size(size);
                draw(ui);
            });
        });
    });
}

/// 상태 하나를 두 테마로 그린다.
pub(super) fn pair(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    height: LogicalPx,
    draw: impl Fn(&mut egui::Ui, &Theme),
) {
    for (name, th) in themes(theme) {
        spec::wrap_item(ui, |ui| {
            ui.push_id((label, name), |ui| {
                let caption = format!("{name} \u{b7} {label}");
                screen(ui, &th, &caption, height, |ui| draw(ui, &th));
            });
        });
    }
}

fn export(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &str,
    phase: ShareExportPhase<'_>,
    selected: impl IntoIterator<Item = &'static str>,
) {
    let mut selected: BTreeSet<String> = selected.into_iter().map(str::to_owned).collect();
    let view = ShareExportView {
        phase,
        session: 0,
        reveal: false,
    };
    with_copy(lang, |copy| share_export(ui, th, copy, view, &mut selected));
}

fn import(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &str,
    rows: &[ShareImportRow],
    phase: ShareImportPhase<'_>,
    picked: Option<usize>,
) {
    let title = t_lang_fill(lang, "settings.share.import_screen", None, &[]);
    import_from(ui, th, lang, (&title, FILE), rows, phase, picked);
}

/// `title`의 화면에서 `source`에 든 것을 고른다.
pub(super) fn import_from(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &str,
    (title, source): (&str, &str),
    rows: &[ShareImportRow],
    phase: ShareImportPhase<'_>,
    picked: Option<usize>,
) {
    let mut selected: BTreeSet<String> = rows
        .iter()
        .filter(|row| matches!(row.kind, ShareImportKind::Ready(_)))
        .take(picked.unwrap_or(usize::MAX))
        .map(|row| row.id.clone())
        .collect();
    let view = ShareImportView {
        page: SharePage::Files,
        title,
        source,
        here: "linux",
        rows,
        phase,
        session: 0,
        reveal: false,
    };
    with_copy(lang, |copy| share_import(ui, th, copy, view, &mut selected));
}

fn from(platform: &str, version: &str, at: &str) -> ShareSource {
    ShareSource {
        platform: platform.to_owned(),
        version: version.to_owned(),
        at: at.to_owned(),
    }
}

fn linux() -> ShareSource {
    from("linux", "0.14.0", "2026-12-20 18:04")
}

fn mac(version: &str) -> ShareSource {
    from("macos", version, "2026-12-21 09:12")
}

fn phone() -> ShareSource {
    from("android", "0.6.0", "2026-12-18 22:40")
}

fn row(id: &str, from: ShareSource, kind: ShareImportKind) -> ShareImportRow {
    ShareImportRow {
        id: id.to_owned(),
        from,
        kind,
    }
}

fn changes(n: u64) -> ShareReady {
    ShareReady {
        changes: Some(n),
        ..ShareReady::default()
    }
}

fn values(values: u64, plugins: &[&str]) -> Option<SharePluginValues> {
    Some(SharePluginValues {
        values,
        plugins: plugins.iter().map(|name| (*name).to_owned()).collect(),
    })
}

fn theme_named(name: &str, is_new: bool, clears_edits: bool) -> ShareReady {
    ShareReady {
        theme: Some(ShareTheme {
            name: name.to_owned(),
            is_new,
            clears_edits,
        }),
        ..ShareReady::default()
    }
}

/// 디자인의 `SHARE_ROWS`.
pub(super) fn mixed_rows() -> Vec<ShareImportRow> {
    use ShareImportKind::{Ready, Unreadable, Unused};
    vec![
        row(
            "language",
            linux(),
            Ready(ShareReady {
                restart: true,
                ..changes(1)
            }),
        ),
        row(
            "general",
            mac("0.14.0"),
            Ready(ShareReady {
                reset: 2,
                unusable: 2,
                ..changes(6)
            }),
        ),
        row("notification", linux(), Ready(changes(0))),
        row(
            "terminal_input",
            from("linux", "0.12.0", "2026-12-20 18:04"),
            Ready(ShareReady {
                reset: 1,
                ..changes(2)
            }),
        ),
        row(
            "theme",
            mac("0.14.0"),
            Ready(theme_named("Harbor Night", true, true)),
        ),
        row("appearance", linux(), Ready(changes(3))),
        row(
            "keybindings",
            mac("0.14.0"),
            Ready(ShareReady {
                reset: 3,
                default_taken: 2,
                dropped: values(2, &["k8s-lens", "s3-browser"]),
                ..changes(14)
            }),
        ),
        row(
            "plugin_settings",
            linux(),
            Ready(ShareReady {
                dropped: values(3, &["k8s-lens"]),
                adjusted: values(2, &["markdown", "git-graph"]),
                ..changes(5)
            }),
        ),
        row("bars", mac("0.15.0"), Unreadable(ShareUnreadable::Newer)),
        row("overlay", linux(), Unreadable(ShareUnreadable::Value)),
        row(
            "pane_groups",
            mac("0.15.0"),
            Unreadable(ShareUnreadable::Unknown),
        ),
        row("easy_controls", phone(), Unused),
        row("key_remote", phone(), Unused),
        row("layouts", phone(), Unused),
    ]
}

/// 수가 하나인 문구와 이미 있는 테마.
fn single_rows() -> Vec<ShareImportRow> {
    use ShareImportKind::Ready;
    vec![
        row(
            "general",
            mac("0.14.0"),
            Ready(ShareReady {
                reset: 1,
                unusable: 1,
                ..changes(1)
            }),
        ),
        row(
            "theme",
            linux(),
            Ready(theme_named("Catppuccin Latte", false, false)),
        ),
        row(
            "keybindings",
            linux(),
            Ready(ShareReady {
                default_taken: 1,
                dropped: values(1, &["docker"]),
                ..changes(1)
            }),
        ),
        row(
            "plugin_settings",
            linux(),
            Ready(ShareReady {
                adjusted: values(1, &["markdown"]),
                ..changes(1)
            }),
        ),
    ]
}

fn themes_folder() -> ShareThemeFolder {
    ShareThemeFolder {
        folder: "~/.tasty/themes".to_owned(),
        words: DENIED.to_owned(),
    }
}

fn locked() -> ShareImportCause {
    ShareImportCause::Locked {
        path: "~/.tasty/config.toml".to_owned(),
        words: DENIED.to_owned(),
    }
}

fn import_failed(cause: ShareImportCause) -> ShareNotice {
    ShareNotice::ImportFailed {
        path: PATH.to_owned(),
        cause,
    }
}

fn export_failed(cause: ShareExportCause) -> ShareNotice {
    ShareNotice::ExportFailed {
        path: PATH.to_owned(),
        cause,
    }
}

fn exported(left_out: &[&str], repaired: &[&str]) -> ShareNotice {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
    ShareNotice::Exported {
        path: PATH.to_owned(),
        left_out: ids(left_out),
        repaired: ids(repaired),
    }
}

const LEFT_OUT: [&str; 2] = ["keybindings", "terminal_input"];
const REPAIRED: [&str; 3] = ["general", "appearance", "bars"];

fn unsure() -> ShareNotice {
    ShareNotice::ImportUnsure {
        words: Some(IO.to_owned()),
    }
}

fn not_applied() -> ShareNotice {
    ShareNotice::NotApplied {
        labels: vec!["Workspace categories (folders)".to_owned()],
    }
}

/// 설정 창이 닫힌 뒤 끝난 결과. 내보내기와 가져오기가 번갈아 온다.
fn closed() -> [ShareNotice; 6] {
    [
        ShareNotice::ExportUnsure {
            path: PATH.to_owned(),
        },
        import_failed(locked()),
        export_failed(ShareExportCause::DiskFull),
        import_failed(ShareImportCause::Changed),
        export_failed(ShareExportCause::Exists),
        ShareNotice::ImportFile {
            path: PATH.to_owned(),
            error: ShareFileError::Open(DENIED.to_owned()),
        },
    ]
}

/// 화면이 보이지 않을 때의 토스트가 말하는 알림. 제목마다 하나씩이다.
fn pointed() -> Vec<ShareNotice> {
    let [export_unsure, import_locked, export_full, .., import_file] = closed();
    vec![
        unsure(),
        ShareNotice::ImportDamaged,
        export_unsure,
        not_applied(),
        exported(&LEFT_OUT, &[]),
        exported(&[], &REPAIRED),
        export_full,
        import_locked,
        import_file,
    ]
}

/// 앞의 실패를 보기 전에 다음 내보내기를 시작했고 그것도 실패했다. 최신이 위다.
fn unseen() -> [ShareNotice; 2] {
    [
        ShareNotice::ExportFailed {
            path: format!("~/Backup/{FILE}"),
            cause: ShareExportCause::Denied,
        },
        export_failed(ShareExportCause::DiskFull),
    ]
}

fn home(ui: &mut egui::Ui, th: &Theme, lang: &str, notices: &[ShareNotice], reading: bool) {
    let notices: Vec<_> = (0..).zip(notices).collect();
    let view = ShareHomeView {
        notices: &notices,
        reading,
        ..ShareHomeView::default()
    };
    with_copy(lang, |copy| share_home(ui, th, copy, view));
}

fn file_error(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &str,
    path: &str,
    error: &ShareFileError,
    reading: bool,
) {
    let view = ShareFileErrorView {
        path,
        error,
        reading,
        session: 0,
    };
    with_copy(lang, |copy| share_file_error(ui, th, copy, view));
}

fn toast_list(ui: &mut egui::Ui, th: &Theme, lines: &[(toast_card::ToastKind, String)]) {
    kit::region_sym(ui, th.spacing_lg, th.spacing_lg, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
            ui.spacing_mut().item_spacing.y = th.spacing_sm.value();
            for (kind, line) in lines {
                toast_card::draw_single_card(ui, th, *kind, line, &[], 1.0);
            }
        });
    });
}

fn toasts(ui: &mut egui::Ui, th: &Theme, lang: &str) {
    let mut lines = vec![t_lang_fill(lang, "settings.share.exported", None, &[PATH])];
    with_copy(lang, |copy| {
        for n in [8, 1] {
            lines.extend([false, true].map(|restart| copy.imported(n, restart)));
        }
    });
    let success = |line| (toast_card::ToastKind::Success, line);
    let lines: Vec<_> = lines.into_iter().map(success).collect();
    toast_list(ui, th, &lines);
}

fn pointing_toasts(ui: &mut egui::Ui, th: &Theme, lang: &str) {
    let line = |notice: ShareNotice| {
        let kind = match notice.tone() {
            ShareTone::Danger => toast_card::ToastKind::Error,
            ShareTone::Warning => toast_card::ToastKind::Warning,
            ShareTone::Info => toast_card::ToastKind::Info,
        };
        (kind, with_copy(lang, |copy| copy.details(&notice)))
    };
    let lines: Vec<_> = pointed().into_iter().map(line).collect();
    toast_list(ui, th, &lines);
}

/// 적용했지만 저장하지 못한 설정의 토스트. 메인 창에 뜬다.
fn not_saved_toast(ui: &mut egui::Ui, th: &Theme, lang: &str) {
    let line = t_lang_fill(lang, "toast.settings_not_saved", None, &[FULL_DISK]);
    toast_list(ui, th, &[(toast_card::ToastKind::Warning, line)]);
}

/// 설정은 저장했지만 플러그인 단축키와 확장자 매핑은 저장하지 못했다.
pub(super) fn partly_saved(ui: &mut egui::Ui, th: &Theme, lang: &str, before: ShareUnsavedFor) {
    let name = |key| t_lang_fill(lang, key, None, &[]);
    let left = [
        name("settings.share.part_plugin_shortcuts"),
        name("settings.file_handler.sub.extension_mapping"),
    ];
    let phase = ShareUnsavedPhase::Failed {
        left: &left,
        words: Some(FULL_DISK),
    };
    unsaved(ui, th, lang, before, phase);
}

pub(super) fn unsaved(
    ui: &mut egui::Ui,
    th: &Theme,
    lang: &str,
    before: ShareUnsavedFor,
    phase: ShareUnsavedPhase<'_>,
) {
    kit::region_sym(ui, th.spacing_lg, th.spacing_lg, |ui| {
        ui.vertical_centered(|ui| {
            let width = th.info_modal_width();
            kit::frame_card(ui, th, width, kit::panel_fill(th), |ui| {
                with_copy(lang, |copy| {
                    share_unsaved(ui, th, copy, before, phase, false)
                });
            });
        });
    });
}

pub(super) const NOT_SAVED: ShareUnsavedPhase<'static> = ShareUnsavedPhase::Failed {
    left: &[],
    words: Some(DENIED),
};

/// Spec 1: 첫 화면과 저장하지 않은 편집의 질문.
pub fn draw_page(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        pair(ui, theme, "page", LogicalPx(240.0), |ui, th| {
            home(ui, th, "en", &[], false);
        });
        for (label, height, phase) in [
            ("unsaved edits", LogicalPx(200.0), ShareUnsavedPhase::Ask),
            (
                "saving",
                LogicalPx(200.0),
                ShareUnsavedPhase::Saving(WAITED),
            ),
            ("not saved", LogicalPx(300.0), NOT_SAVED),
        ] {
            pair(ui, theme, label, height, |ui, th| {
                unsaved(ui, th, "en", ShareUnsavedFor::Files, phase);
            });
        }
        pair(ui, theme, "some saved", LogicalPx(340.0), |ui, th| {
            partly_saved(ui, th, "en", ShareUnsavedFor::Files);
        });
        pair(
            ui,
            theme,
            "in effect, not saved",
            LogicalPx(120.0),
            |ui, th| not_saved_toast(ui, th, "en"),
        );
        pair(ui, theme, "reading", LogicalPx(240.0), |ui, th| {
            home(ui, th, "en", &[], true);
        });
        pair(
            ui,
            theme,
            "reading another file",
            LogicalPx(200.0),
            |ui, th| {
                let path = "~/Downloads/notes.toml";
                file_error(ui, th, "en", path, &ShareFileError::NotToml, true);
            },
        );
        let themes = import_failed(ShareImportCause::Themes(themes_folder()));
        let [first, second, third, fourth, fifth, sixth] = closed();
        for (label, notices) in [
            ("import not known", vec![unsure()]),
            ("not known, then failed", vec![unsure(), themes]),
            ("cannot be undone", vec![ShareNotice::ImportDamaged]),
            ("not applied", vec![not_applied()]),
            ("left out", vec![exported(&LEFT_OUT, &[])]),
            ("values changed", vec![exported(&[], &REPAIRED)]),
            ("left out and changed", vec![exported(&LEFT_OUT, &REPAIRED)]),
            ("export not known, import failed", vec![first, second]),
            ("not written, the list no longer held", vec![third, fourth]),
            ("the name exists, the file not read", vec![fifth, sixth]),
            ("two failures not seen", unseen().into()),
        ] {
            let height = LogicalPx(if notices.len() > 1 { 560.0 } else { 420.0 });
            pair(ui, theme, label, height, |ui, th| {
                home(ui, th, "en", &notices, false);
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "place",
                "General L2, last, one separator above Import / Export \u{b7} hidden while filtering",
            ),
            (
                "column",
                "settings-content-max-width 620, inset space-lg 16",
            ),
            (
                "rows",
                "glyph icon-size-md \u{b7} title body \u{b7} description caption muted, measure-md \u{b7} Button secondary sm at the right \u{b7} separator above, between and under",
            ),
            (
                "unsaved edits",
                "Export\u{2026} and Import\u{2026} ask first: Cancel ghost \u{b7} Discard changes secondary \u{b7} Save changes primary, first focus \u{b7} the press then goes on",
            ),
            ("Enter, Esc", "Save changes \u{b7} Cancel"),
            (
                "Save changes in the question",
                "all three buttons disabled at once, Saving\u{2026} at the left after 200ms, Esc does nothing \u{b7} not saved: danger notice in the question, the edits stay in the window, focus on Save changes \u{b7} some saved and some not: its own title and text, which name the edits that are still not saved, in the order of the tabs",
            ),
            (
                "in effect, not saved",
                "warning toast in the main window \u{b7} the values work now, are not in the file, and Tasty tries once more when it quits \u{b7} if that fails as well, the log only",
            ),
            (
                "in effect, never to be saved",
                "file rules or hook handlers that could not be turned into file text: the notice File changes were not saved instead",
            ),
            (
                "reading a file",
                "nothing for 200ms, then the Working line left of Import\u{2026} \u{b7} the buttons stay on, the file chosen last is the one read",
            ),
            (
                "result notices",
                "first on the page: the import that is not known or cannot be undone, then the exports, then the imports, newest first in each \u{b7} Close secondary sm under the tint \u{b7} an import not known has no Close",
            ),
            (
                "how long a result stays",
                "until Close, or, once seen, until the next export or import of its direction starts or Settings closes \u{b7} seen: its title was on screen in the focused Settings window with no popup or file picker over it",
            ),
            (
                "another tab, or Settings closed",
                "a toast that names the notice and this page, in the notice's tone \u{b7} the notice waits on this page until it is seen",
            ),
            (
                "file name",
                "tasty-settings-<YYYY-MM-DD>.toml, filter .toml",
            ),
            (
                "success",
                "the window's success toast with the path, back on the page",
            ),
        ],
        &[],
    );
    spec::note(
        ui,
        theme,
        "Export and import act at once. The window's Save and Cancel are for the other settings.",
    );
}

/// Spec 2: 내보낼 섹션을 고르는 화면.
pub fn draw_export(ui: &mut egui::Ui, theme: &Theme) {
    let whole = LogicalPx(960.0);
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        pair(ui, theme, "all", whole, |ui, th| {
            export(ui, th, "en", ShareExportPhase::Choose, share_sections());
        });
        pair(ui, theme, "some", whole, |ui, th| {
            export(ui, th, "en", ShareExportPhase::Choose, SOME);
        });
        pair(ui, theme, "none", whole, |ui, th| {
            export(ui, th, "en", ShareExportPhase::Choose, []);
        });
        pair(ui, theme, "writing", TOP, |ui, th| {
            let phase = ShareExportPhase::Writing(WAITED);
            export(ui, th, "en", phase, share_sections());
        });
        for (label, cause) in [
            ("read-only", ShareExportCause::ReadOnly),
            ("no permission", ShareExportCause::Denied),
            ("disk full", ShareExportCause::DiskFull),
            ("not ready", ShareExportCause::NotStarted),
            ("theme folder", ShareExportCause::Themes(themes_folder())),
            ("no section exported", ShareExportCause::Nothing),
            ("another cause", ShareExportCause::Other(IO.to_owned())),
        ] {
            pair(ui, theme, label, TOP, |ui, th| {
                let phase = ShareExportPhase::Failed {
                    path: PATH,
                    cause: &cause,
                };
                export(ui, th, "en", phase, share_sections());
            });
        }
        pair(ui, theme, "failed, none selected", TOP, |ui, th| {
            let phase = ShareExportPhase::Failed {
                path: PATH,
                cause: &ShareExportCause::Denied,
            };
            export(ui, th, "en", phase, []);
        });
        pair(ui, theme, "unsure", TOP, |ui, th| {
            let phase = ShareExportPhase::Unsure { path: PATH };
            export(ui, th, "en", phase, share_sections());
        });
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "back bar",
                "DrillDown \u{b7} Back \u{b7} title \u{b7} Working line \u{b7} Export\u{2026} primary sm",
            ),
            ("Select all", "row 32, separator under, count at the right"),
            (
                "group",
                "heading micro caps, box in front when the group has more than one section, its sections indented by the box",
            ),
            (
                "section row",
                "min 32, padding space-xs 4 \u{b7} Checkbox with the name \u{b7} second line caption muted under the name \u{b7} no hover, no row press",
            ),
            (
                "disabled",
                "no section selected: button disabled, tooltip and a line under the list \u{b7} writing: list and button disabled",
            ),
            (
                "failure",
                "danger notice first in the column, its buttons under the tint: Try again (same path) secondary, Choose another location\u{2026} ghost",
            ),
        ],
        &[],
    );
}

/// Spec 3: 가져오기 미리보기.
pub fn draw_import(ui: &mut egui::Ui, theme: &Theme) {
    let whole = LogicalPx(1080.0);
    let mixed = mixed_rows();
    let all: Vec<ShareImportRow> = share_sections()
        .enumerate()
        .map(|(i, id)| row(id, linux(), ShareImportKind::Ready(changes(i as u64 % 4))))
        .collect();
    let nothing: Vec<ShareImportRow> = mixed
        .iter()
        .filter(|row| !matches!(row.kind, ShareImportKind::Ready(_)))
        .cloned()
        .collect();
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let choose = ShareImportPhase::Choose;
        pair(ui, theme, "mixed", whole, |ui, th| {
            import(ui, th, "en", &mixed, choose, None);
        });
        pair(ui, theme, "some", whole, |ui, th| {
            import(ui, th, "en", &mixed, choose, Some(3));
        });
        pair(ui, theme, "counts of one", LogicalPx(480.0), |ui, th| {
            import(ui, th, "en", &single_rows(), choose, None);
        });
        pair(ui, theme, "nothing", LogicalPx(560.0), |ui, th| {
            import(ui, th, "en", &nothing, choose, None);
        });
        pair(ui, theme, "importing", TOP, |ui, th| {
            import(
                ui,
                th,
                "en",
                &mixed,
                ShareImportPhase::Importing(WAITED),
                None,
            );
        });
        for (label, cause) in [
            ("failed", ShareImportCause::Write("plugins.toml".to_owned())),
            ("another import", ShareImportCause::Busy),
            ("not ready", ShareImportCause::NotStarted),
            ("a file of Tasty cannot be opened", locked()),
            ("theme folder", ShareImportCause::Themes(themes_folder())),
            (
                "another cause",
                ShareImportCause::Other(Some(IO.to_owned())),
            ),
        ] {
            pair(ui, theme, label, TOP, |ui, th| {
                import(ui, th, "en", &mixed, ShareImportPhase::Failed(&cause), None);
            });
        }
        pair(ui, theme, "failed, none selected", TOP, |ui, th| {
            let phase = ShareImportPhase::Failed(&ShareImportCause::Busy);
            import(ui, th, "en", &mixed, phase, Some(0));
        });
        let changed = ["theme", "keybindings"].map(str::to_owned);
        pair(ui, theme, "updated", whole, |ui, th| {
            let phase = ShareImportPhase::Updated(&changed);
            import(ui, th, "en", &mixed, phase, Some(3));
        });
        pair(ui, theme, "all seventeen", LogicalPx(1000.0), |ui, th| {
            import(ui, th, "en", &all, choose, None);
        });
        pair(ui, theme, "toasts", LogicalPx(300.0), |ui, th| {
            toasts(ui, th, "en");
        });
        pair(
            ui,
            theme,
            "toasts off the page",
            LogicalPx(560.0),
            |ui, th| {
                pointing_toasts(ui, th, "en");
            },
        );
        let not_listed = ShareFileError::NotListed;
        for (label, error) in [
            ("not read", ShareFileError::Open(DENIED.to_owned())),
            ("not TOML", ShareFileError::NotToml),
            ("not a settings file", ShareFileError::NotSettings),
            ("a newer format", ShareFileError::Newer),
            ("over 4 MiB", ShareFileError::TooLarge),
            (
                "no list: not ready",
                not_listed(ShareImportCause::NotStarted),
            ),
            (
                "no list: theme folder",
                not_listed(ShareImportCause::Themes(themes_folder())),
            ),
            (
                "no list: another cause",
                not_listed(ShareImportCause::Other(Some(
                    "sidebar_width: 0 is out of range".to_owned(),
                ))),
            ),
        ] {
            pair(ui, theme, label, LogicalPx(220.0), |ui, th| {
                file_error(ui, th, "en", LAPTOP, &error, false);
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "order",
                "source \u{b7} Can be imported \u{b7} Can't be read \u{b7} Not used on this platform \u{b7} a group with nothing is left out",
            ),
            (
                "source line",
                "platform (Tag info when it is not this computer's) \u{b7} version \u{b7} time, caption, mono numbers, wraps under the name when narrow",
            ),
            (
                "second lines",
                "values changed or No changes \u{b7} how many of them go back to their defaults because the section does not have them \u{b7} how many actions it does not have end without some or all of their default shortcuts, as other actions of the section use them \u{b7} theme added or selected, then that the colors changed by hand are cleared, only when there are any \u{b7} values dropped, with the names of the plugins not installed here \u{b7} values dropped for another reason: actions and modifier keys this platform does not have, values this Tasty does not know \u{b7} plugin values set to their defaults, with the plugin names",
            ),
            (
                "tags",
                "Some values reset, then After restart \u{b7} neutral, after the name",
            ),
            (
                "values changed",
                "a setting or command of a plugin that is not stored counts as the default its plugin declares, so storing or removing that default is no change \u{b7} a plugin command counts as one value \u{b7} one that its plugin no longer declares counts when it is stored, changed or removed \u{b7} with none the row says No changes, though what is stored may differ",
            ),
            (
                "back to their defaults",
                "whoever saved the section: an older Tasty, another platform, or a computer without the plugin \u{b7} counts the changed values that the section does not have, so a value already at its default is not counted, and with none there is no line \u{b7} only a value that ends at its real default: an action whose default shortcut is used by another action of the section is in the line about that instead, also when it has its default shortcut now and loses it, but not when nothing changes \u{b7} a missing group counts the values under it that change, never one more for itself \u{b7} a font that follows the default font, a toolbar that the new layout does not have and a theme are not counted \u{b7} a plugin's setting or command is compared with the default the plugin declares, so one that is there already is not counted, and a command counts as one value \u{b7} a setting or command its plugin no longer declares has no default to go back to, so its removal is in the values changed, not here \u{b7} a value in the line about dropped values or a plugin's rules is not counted again \u{b7} no Tag and no warning color",
            ),
            (
                "language",
                "a section without a language code was saved where Tasty follows the device's language \u{b7} Tasty on a computer can't follow it, so the language here stays: No changes, no line about defaults and no After restart",
            ),
            ("unknown section", "the file's own key as its name"),
            (
                "failure",
                "danger notice first in the column, Try again \u{b7} Tasty's own sentence, then the system's words in mono for one of Tasty's files, the theme folder and another cause",
            ),
            (
                "the list no longer holds",
                "nothing is imported, the list is made again and the warning notice names the sections that differ",
            ),
        ],
        &[
            TokenChip::new(
                "accent-warning-raised",
                "Can't be read glyph",
                theme.accent_warning_raised().to_egui(),
            ),
            TokenChip::new(
                "text-muted",
                "not used names, source, second lines",
                theme.text_muted().to_egui(),
            ),
        ],
    );
}

/// Spec 4: 네 언어의 같은 화면.
pub fn draw_languages(ui: &mut egui::Ui, theme: &Theme) {
    let mixed = mixed_rows();
    let [(_, mocha), (_, latte)] = themes(theme);
    let denied = ShareExportPhase::Failed {
        path: PATH,
        cause: &ShareExportCause::Denied,
    };
    type Draw<'a> = &'a dyn Fn(&mut egui::Ui, &Theme, &'static str);
    let warnings = [
        unsure(),
        ShareNotice::ImportDamaged,
        not_applied(),
        exported(&LEFT_OUT, &REPAIRED),
        exported(&[], &REPAIRED),
    ];
    let failures = [
        export_failed(ShareExportCause::NotStarted),
        export_failed(ShareExportCause::Themes(themes_folder())),
        export_failed(ShareExportCause::Nothing),
        import_failed(ShareImportCause::Busy),
        import_failed(ShareImportCause::NotStarted),
        import_failed(ShareImportCause::Themes(themes_folder())),
        import_failed(ShareImportCause::Other(None)),
    ];
    let open = ShareFileError::Open(DENIED.to_owned());
    let changed = ["theme", "keybindings"].map(str::to_owned);
    let views: [(&str, LogicalPx, Draw<'_>); 15] = [
        ("export", LogicalPx(1220.0), &|ui, th, lang| {
            export(ui, th, lang, denied, SOME);
        }),
        ("import", LogicalPx(1080.0), &|ui, th, lang| {
            import(ui, th, lang, &mixed, ShareImportPhase::Choose, None);
        }),
        ("page", LogicalPx(260.0), &|ui, th, lang| {
            home(ui, th, lang, &[], false);
        }),
        ("toasts", LogicalPx(320.0), &|ui, th, lang| {
            toasts(ui, th, lang)
        }),
        ("unsaved edits", LogicalPx(220.0), &|ui, th, lang| {
            unsaved(ui, th, lang, ShareUnsavedFor::Files, ShareUnsavedPhase::Ask);
        }),
        ("results", LogicalPx(1100.0), &|ui, th, lang| {
            home(ui, th, lang, &warnings, false);
        }),
        (
            "results, Settings closed",
            LogicalPx(1180.0),
            &|ui, th, lang| {
                home(ui, th, lang, &closed(), false);
            },
        ),
        ("failures", LogicalPx(1240.0), &|ui, th, lang| {
            home(ui, th, lang, &failures, false);
        }),
        ("updated", TOP, &|ui, th, lang| {
            import(
                ui,
                th,
                lang,
                &mixed,
                ShareImportPhase::Updated(&changed),
                None,
            );
        }),
        ("reading another file", LogicalPx(240.0), &|ui, th, lang| {
            file_error(ui, th, lang, "~/Downloads/notes.toml", &open, true);
        }),
        ("not saved", LogicalPx(320.0), &|ui, th, lang| {
            unsaved(ui, th, lang, ShareUnsavedFor::Files, NOT_SAVED);
        }),
        ("some saved", LogicalPx(360.0), &|ui, th, lang| {
            partly_saved(ui, th, lang, ShareUnsavedFor::Files);
        }),
        ("in effect, not saved", LogicalPx(140.0), &|ui, th, lang| {
            not_saved_toast(ui, th, lang)
        }),
        ("saving", LogicalPx(220.0), &|ui, th, lang| {
            unsaved(
                ui,
                th,
                lang,
                ShareUnsavedFor::Files,
                ShareUnsavedPhase::Saving(WAITED),
            );
        }),
        ("toasts off the page", LogicalPx(600.0), &|ui, th, lang| {
            pointing_toasts(ui, th, lang);
        }),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, height, draw) in views {
            for (i, lang) in LANGUAGES.into_iter().enumerate() {
                let th = if i % 2 == 0 { &mocha } else { &latte };
                spec::wrap_item(ui, |ui| {
                    ui.push_id((label, lang), |ui| {
                        let caption = format!("{lang} \u{b7} {label}");
                        screen(ui, th, &caption, height, |ui| draw(ui, th, lang));
                    });
                });
            }
        }
    });
}
