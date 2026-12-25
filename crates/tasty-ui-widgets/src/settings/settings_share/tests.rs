//! 화면이 받은 상태를 어떻게 보이고 무엇을 돌려주는지 본다. 문구 대신 키를 그려 어느 문구가 어디에 있는지 찾는다.

use std::collections::BTreeSet;

use super::*;

const SIZE: egui::Vec2 = egui::vec2(700.0, 1600.0);

/// 키, 수, 값을 이은 글.
fn keys(key: &str, count: Option<u64>, args: &[&str]) -> String {
    let short = key.strip_prefix("settings.share.").unwrap_or(key);
    match (count, args) {
        (None, []) => short.to_owned(),
        _ => format!("{short}({})", args.join("|")),
    }
}

/// 키를 그대로 보이는 문구.
const COPY: ShareCopy<'static> = ShareCopy {
    text: &keys,
    lang: "en",
};

const WAIT: ShareWait = ShareWait { shown: true };

struct Window {
    ctx: egui::Context,
    /// 마지막으로 그린 글과 그 자리.
    texts: Vec<(String, egui::Rect)>,
}

impl Window {
    fn new() -> Self {
        Self {
            ctx: tasty_egui_theme::new_context(),
            texts: Vec::new(),
        }
    }

    fn pass<R>(
        &mut self,
        events: Vec<egui::Event>,
        draw: &mut dyn FnMut(&mut egui::Ui, &Theme, ShareCopy<'_>) -> R,
    ) -> R {
        let theme = tasty_themes::mocha_fallback();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            events,
            ..Default::default()
        };
        let mut result = None;
        let mut out = self.ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    result = Some(draw(ui, &theme, COPY));
                })
            });
        });
        out.textures_delta.clear();
        self.texts.clear();
        for clipped in &out.shapes {
            collect(&clipped.shape, &mut self.texts);
        }
        result.expect("the panel was drawn")
    }

    /// `label`이 적힌 자리를 누른다. 누른 결과를 돌려준다.
    fn click<R>(
        &mut self,
        label: &str,
        draw: &mut dyn FnMut(&mut egui::Ui, &Theme, ShareCopy<'_>) -> R,
    ) -> R {
        self.pass(Vec::new(), draw);
        self.pass(Vec::new(), draw);
        let pos = self.rect(label).center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(pos), button(true)], draw);
        self.pass(vec![button(false)], draw)
    }

    fn rect(&self, label: &str) -> egui::Rect {
        self.texts
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label:?} is not drawn: {:?}", self.words()))
            .1
    }

    fn words(&self) -> Vec<&str> {
        self.texts.iter().map(|(text, _)| text.as_str()).collect()
    }

    fn shows(&self, label: &str) -> bool {
        self.words().contains(&label)
    }
}

fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
        egui::Shape::Text(text) => {
            out.push((text.galley.text().to_owned(), text.visual_bounding_rect()));
        }
        _ => {}
    }
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn source(platform: &str) -> ShareSource {
    ShareSource {
        platform: platform.to_owned(),
        version: "1.0.0".to_owned(),
        at: "2026-12-24 09:00".to_owned(),
    }
}

fn row(id: &str, platform: &str, kind: ShareImportKind) -> ShareImportRow {
    ShareImportRow {
        id: id.to_owned(),
        from: source(platform),
        kind,
    }
}

fn ready(id: &str) -> ShareImportRow {
    row(id, "linux", ShareImportKind::Ready(ShareReady::default()))
}

fn import_view<'a>(rows: &'a [ShareImportRow], phase: ShareImportPhase<'a>) -> ShareImportView<'a> {
    ShareImportView {
        page: SharePage::Files,
        title: "import_screen",
        source: "settings.toml",
        here: "linux",
        rows,
        phase,
        session: 0,
        reveal: false,
    }
}

fn export_view(phase: ShareExportPhase<'_>) -> ShareExportView<'_> {
    ShareExportView {
        phase,
        session: 0,
        reveal: false,
    }
}

#[test]
fn a_select_all_box_is_mixed_only_while_some_of_its_sections_are_selected() {
    let ids = ["theme", "appearance", "bars"];
    assert_eq!(parts::select_state(&ids, &set(&[])), (false, false));
    assert_eq!(
        parts::select_state(&ids, &set(&["language"])),
        (false, false)
    );
    assert_eq!(parts::select_state(&ids, &set(&["bars"])), (false, true));
    assert_eq!(parts::select_state(&ids, &set(&ids)), (true, false));
}

#[test]
fn pressing_a_mixed_box_selects_everything_and_pressing_a_full_box_clears_it() {
    let mut window = Window::new();
    let mut selected = set(&["language", "bars"]);
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        share_export(
            ui,
            theme,
            copy,
            export_view(ShareExportPhase::Choose),
            &mut selected,
        );
        selected.len()
    };
    assert_eq!(window.click("select_all", &mut draw), 17);
    assert_eq!(window.click("select_all", &mut draw), 0);
}

#[test]
fn a_group_box_changes_only_its_own_sections() {
    let mut window = Window::new();
    let mut selected = set(&["language", "bars"]);
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        share_export(
            ui,
            theme,
            copy,
            export_view(ShareExportPhase::Choose),
            &mut selected,
        );
        selected.clone()
    };
    window.pass(Vec::new(), &mut draw);
    window.pass(Vec::new(), &mut draw);
    // 묶음 상자는 글이 없어 제목 왼쪽을 누른다.
    let heading = window.rect("GROUP_APPEARANCE");
    let pos = pos2(heading.left() - 12.0, heading.center().y);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    window.pass(
        vec![egui::Event::PointerMoved(pos), button(true)],
        &mut draw,
    );
    let after = window.pass(vec![button(false)], &mut draw);
    assert_eq!(after, set(&["language", "theme", "appearance", "bars"]));
}

#[test]
fn export_waits_for_a_selection_and_for_the_write_to_end() {
    for (phase, picked, expected) in [
        (
            ShareExportPhase::Choose,
            &["bars"][..],
            Some(ShareExportAction::Export),
        ),
        (ShareExportPhase::Choose, &[], None),
        (
            ShareExportPhase::Writing(ShareWait { shown: false }),
            &["bars"],
            None,
        ),
        (ShareExportPhase::Writing(WAIT), &["bars"], None),
    ] {
        let mut window = Window::new();
        let mut selected = set(picked);
        let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
            share_export(ui, theme, copy, export_view(phase), &mut selected)
        };
        assert_eq!(
            window.click("export_button", &mut draw),
            expected,
            "{phase:?}"
        );
        assert_eq!(window.shows("none_selected"), picked.is_empty());
        assert_eq!(
            window.shows("exporting"),
            phase == ShareExportPhase::Writing(WAIT)
        );
    }
}

fn themes() -> ShareThemeFolder {
    ShareThemeFolder {
        folder: "~/themes".to_owned(),
        words: "os error 5".to_owned(),
    }
}

#[test]
fn each_export_failure_says_its_cause_and_shows_the_system_text_when_it_has_one() {
    let other = ShareExportCause::Other("os error 5".to_owned());
    for (cause, line, words) in [
        (ShareExportCause::ReadOnly, "export_readonly", false),
        (ShareExportCause::Denied, "export_denied", false),
        (ShareExportCause::DiskFull, "export_space", false),
        (ShareExportCause::NotStarted, "export_not_started", false),
        (ShareExportCause::Nothing, "export_none", false),
        (
            ShareExportCause::Themes(themes()),
            "export_themes(~/themes)",
            true,
        ),
        (other, "export_other", true),
    ] {
        let mut window = Window::new();
        let mut selected = set(&["bars"]);
        let phase = ShareExportPhase::Failed {
            path: "/a/b.toml",
            cause: &cause,
        };
        let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
            share_export(ui, theme, copy, export_view(phase), &mut selected)
        };
        assert_eq!(
            window.click("try_again", &mut draw),
            Some(ShareExportAction::Retry)
        );
        assert!(window.shows("export_failed") && window.shows("/a/b.toml"));
        assert!(window.shows(line), "{:?}", window.words());
        assert_eq!(window.shows("os error 5"), words, "{line}");
        let elsewhere = window.click("other_location", &mut draw);
        assert_eq!(elsewhere, Some(ShareExportAction::Export));
    }
}

#[test]
fn the_import_preview_puts_the_classes_in_order_and_leaves_out_empty_ones() {
    let rows = [
        row("layouts", "android", ShareImportKind::Unused),
        row(
            "pane_groups",
            "macos",
            ShareImportKind::Unreadable(ShareUnreadable::Unknown),
        ),
        ready("bars"),
    ];
    let mut window = Window::new();
    let mut selected = set(&["bars"]);
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        let view = import_view(&rows, ShareImportPhase::Choose);
        share_import(ui, theme, copy, view, &mut selected)
    };
    window.pass(Vec::new(), &mut draw);
    window.pass(Vec::new(), &mut draw);
    let tops = [
        "class_ready",
        "section.bars",
        "class_unreadable",
        // 이 앱이 모르는 섹션은 파일에 적힌 키로 보인다.
        "pane_groups",
        "reason_unknown",
        "class_unused",
        "section.layouts",
    ]
    .map(|label| window.rect(label).top());
    assert!(tops.is_sorted(), "{tops:?}");

    let rows = [ready("bars")];
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        let view = import_view(&rows, ShareImportPhase::Choose);
        share_import(ui, theme, copy, view, &mut selected)
    };
    window.pass(Vec::new(), &mut draw);
    assert!(window.shows("class_ready"));
    assert!(!window.shows("class_unreadable") && !window.shows("class_unused"));
}

#[test]
fn a_file_with_nothing_to_import_has_no_import_button() {
    let rows = [row("layouts", "android", ShareImportKind::Unused)];
    let mut window = Window::new();
    let mut selected = BTreeSet::new();
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        let view = import_view(&rows, ShareImportPhase::Choose);
        share_import(ui, theme, copy, view, &mut selected)
    };
    window.pass(Vec::new(), &mut draw);
    assert!(window.shows("nothing_title") && window.shows("class_unused"));
    assert!(!window.shows("import_action") && !window.shows("overwrite_note"));
}

#[test]
fn an_import_in_progress_takes_neither_a_second_press_nor_back() {
    let rows = [ready("bars")];
    for (phase, expected) in [
        (ShareImportPhase::Choose, Some(ShareImportAction::Import)),
        (
            ShareImportPhase::Importing(ShareWait { shown: false }),
            None,
        ),
        (ShareImportPhase::Importing(WAIT), None),
    ] {
        let mut window = Window::new();
        let mut selected = set(&["bars"]);
        let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
            share_import(ui, theme, copy, import_view(&rows, phase), &mut selected)
        };
        assert_eq!(
            window.click("import_action", &mut draw),
            expected,
            "{phase:?}"
        );
        // 뒤로 가기 버튼은 글이 없어 화면 제목 왼쪽을 누른다.
        let title = window.rect("import_screen");
        let pos = pos2(title.left() - 16.0, title.center().y);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        window.pass(
            vec![egui::Event::PointerMoved(pos), button(true)],
            &mut draw,
        );
        let back = window.pass(vec![button(false)], &mut draw);
        assert_eq!(back, expected.map(|_| ShareImportAction::Back), "{phase:?}");
    }
}

#[test]
fn a_ready_section_lists_what_it_changes_then_what_it_drops_and_resets() {
    let plugins = |values, names: &[&str]| {
        Some(SharePluginValues {
            values,
            plugins: names.iter().map(|name| (*name).to_owned()).collect(),
        })
    };
    let section = ShareReady {
        changes: Some(5),
        reset: 3,
        default_taken: 1,
        theme: Some(ShareTheme {
            name: "Harbor".to_owned(),
            is_new: true,
            clears_edits: true,
        }),
        dropped: plugins(3, &["a", "b"]),
        unusable: 2,
        adjusted: plugins(1, &["c"]),
        restart: true,
    };
    let copy = COPY;
    assert_eq!(
        section.lines(copy),
        [
            "changes(5)",
            "reset(3)",
            "default_taken(1)",
            "theme_new(Harbor)",
            "theme_edited",
            "dropped(3|a, b)",
            "unusable(2)",
            "adjusted(1|c)",
        ]
    );
    assert_eq!(section.tags(copy), ["adjusted_tag", "after_restart"]);
    let unchanged = ShareReady {
        changes: Some(0),
        ..ShareReady::default()
    };
    assert_eq!(unchanged.lines(copy), ["no_changes"]);
    assert!(unchanged.tags(copy).is_empty());
}

#[test]
fn each_import_failure_says_its_cause_and_shows_the_system_text_when_it_has_one() {
    let rows = [ready("bars")];
    let locked = ShareImportCause::Locked {
        path: "~/plugins.toml".to_owned(),
        words: "os error 5".to_owned(),
    };
    for (cause, line, words) in [
        (
            ShareImportCause::Write("plugins.toml".to_owned()),
            "import_failed_desc(plugins.toml)",
            false,
        ),
        (locked, "import_locked(~/plugins.toml)", true),
        (
            ShareImportCause::Themes(themes()),
            "import_themes(~/themes)",
            true,
        ),
        (ShareImportCause::Busy, "import_busy", false),
        (ShareImportCause::NotStarted, "import_not_started", false),
        (
            ShareImportCause::Other(Some("os error 5".to_owned())),
            "import_other",
            true,
        ),
        (ShareImportCause::Other(None), "import_other", false),
    ] {
        let mut window = Window::new();
        let mut selected = set(&["bars"]);
        let phase = ShareImportPhase::Failed(&cause);
        let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
            share_import(ui, theme, copy, import_view(&rows, phase), &mut selected)
        };
        assert_eq!(
            window.click("try_again", &mut draw),
            Some(ShareImportAction::Import)
        );
        assert!(
            window.shows("import_failed") && window.shows(line),
            "{line}"
        );
        assert_eq!(window.shows("os error 5"), words, "{line}");
    }
}

/// 달라진 목록의 알림은 버튼 없이 섹션 이름을 화면의 순서로 한 번씩 적고, 포커스를 뒤로 가기에 둔다.
#[test]
fn an_updated_list_names_the_changed_sections_and_focuses_back() {
    let rows = [ready("bars"), ready("overlay")];
    let changed = ["bars", "language", "bars"].map(str::to_owned);
    let mut window = Window::new();
    let mut selected = set(&["bars"]);
    let mut focused = Vec::new();
    for reveal in [false, true, false] {
        let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
            let view = ShareImportView {
                page: SharePage::Files,
                reveal,
                ..import_view(&rows, ShareImportPhase::Updated(&changed))
            };
            share_import(ui, theme, copy, view, &mut selected)
        };
        assert_eq!(window.pass(Vec::new(), &mut draw), None);
        focused.push(window.ctx.memory(|memory| memory.focused()));
    }
    assert!(window.shows("list_updated"));
    assert!(window.shows("list_updated_desc(section.language, section.bars)"));
    assert!(!window.shows("try_again"));
    assert!(focused[0].is_none() && focused[2].is_some());
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        let view = import_view(&rows, ShareImportPhase::Updated(&changed));
        share_import(ui, theme, copy, view, &mut selected)
    };
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let pressed = window.pass(vec![enter], &mut draw);
    assert_eq!(pressed, Some(ShareImportAction::Back));
}

/// 고른 섹션이 없으면 알림의 버튼도 화면의 동작 버튼처럼 눌리지 않는다.
#[test]
fn the_buttons_of_a_failure_wait_for_a_selection() {
    let failed = ShareExportPhase::Failed {
        path: "/a/b.toml",
        cause: &ShareExportCause::DiskFull,
    };
    let unsure = ShareExportPhase::Unsure { path: "/a/b.toml" };
    for (phase, label) in [
        (failed, "try_again"),
        (failed, "other_location"),
        (unsure, "try_again"),
    ] {
        for picked in [&["bars"][..], &[]] {
            let mut window = Window::new();
            let mut selected = set(picked);
            let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
                share_export(ui, theme, copy, export_view(phase), &mut selected)
            };
            let pressed = window.click(label, &mut draw);
            assert_eq!(pressed.is_some(), !picked.is_empty(), "{phase:?} {label}");
        }
    }
    let rows = [ready("bars")];
    let mut window = Window::new();
    let mut selected = BTreeSet::new();
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        let phase = ShareImportPhase::Failed(&ShareImportCause::Busy);
        share_import(ui, theme, copy, import_view(&rows, phase), &mut selected)
    };
    assert_eq!(window.click("try_again", &mut draw), None);
}

/// 파일의 잘못이 아니면 같은 파일을 다시 읽을 수 있다.
#[test]
fn each_file_error_has_its_own_words() {
    let not_listed = |cause| ShareFileError::NotListed(cause);
    for (error, title, line) in [
        (
            ShareFileError::Open("os error 5".to_owned()),
            "file_unreadable",
            "file_open",
        ),
        (ShareFileError::NotToml, "file_unreadable", "file_not_toml"),
        (
            ShareFileError::NotSettings,
            "file_unreadable",
            "file_not_settings",
        ),
        (ShareFileError::Newer, "file_newer", "file_newer_desc"),
        (
            ShareFileError::TooLarge,
            "file_unreadable",
            "file_too_large",
        ),
        (
            not_listed(ShareImportCause::NotStarted),
            "import_failed",
            "import_not_started",
        ),
        (
            not_listed(ShareImportCause::Themes(themes())),
            "import_failed",
            "import_themes(~/themes)",
        ),
        (
            not_listed(ShareImportCause::Other(Some("os error 5".to_owned()))),
            "import_failed",
            "import_other",
        ),
    ] {
        let mut window = Window::new();
        for reading in [false, true] {
            let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
                let view = ShareFileErrorView {
                    path: "/a/b.toml",
                    error: &error,
                    reading,
                    session: 0,
                };
                share_file_error(ui, theme, copy, view)
            };
            // 읽는 동안에도 다른 파일을 고를 수 있다.
            let pressed = window.click("choose_another", &mut draw);
            assert_eq!(pressed, Some(ShareImportAction::ChooseAnother));
            assert!(window.shows(title) && window.shows(line) && window.shows("/a/b.toml"));
            assert!(!window.shows("import_action"));
            assert_eq!(window.shows("reading"), reading);
            let again = title == "import_failed";
            assert_eq!(window.shows("try_again"), again, "{line}");
            if again {
                let pressed = window.click("try_again", &mut draw);
                assert_eq!(pressed, Some(ShareImportAction::ReadAgain));
            }
        }
        let words = matches!(
            line,
            "file_open" | "import_themes(~/themes)" | "import_other"
        );
        assert_eq!(window.shows("os error 5"), words, "{line}");
    }
}

fn exported(left_out: &[&str], repaired: &[&str]) -> ShareNotice {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
    ShareNotice::Exported {
        path: "/a/b.toml".to_owned(),
        left_out: ids(left_out),
        repaired: ids(repaired),
    }
}

/// 첫 화면의 알림마다 제목과 본문, 종류가 있고, 끝났는지 모르는 가져오기만 닫을 수 없다.
#[test]
fn each_notice_has_its_own_words_and_tone() {
    let path = || "/a/b.toml".to_owned();
    for (notice, title, lines, tone) in [
        (
            ShareNotice::ImportUnsure {
                words: Some("os error 5".to_owned()),
            },
            "import_unsure",
            &["import_unsure_desc", "os error 5"][..],
            ShareTone::Warning,
        ),
        (
            ShareNotice::ImportDamaged,
            "import_damaged",
            &["import_damaged_desc"],
            ShareTone::Warning,
        ),
        (
            ShareNotice::NotApplied {
                labels: vec!["A".to_owned(), "B".to_owned()],
            },
            "not_applied",
            &["not_applied_desc(A, B)"],
            ShareTone::Warning,
        ),
        (
            ShareNotice::ImportFailed {
                path: path(),
                cause: ShareImportCause::Changed,
            },
            "import_failed",
            &["/a/b.toml", "import_changed"],
            ShareTone::Danger,
        ),
        (
            ShareNotice::ImportFile {
                path: path(),
                error: ShareFileError::Newer,
            },
            "file_newer",
            &["/a/b.toml", "file_newer_desc"],
            ShareTone::Danger,
        ),
        (
            exported(&["bars"], &["overlay", "language"]),
            "left_out",
            &[
                "/a/b.toml",
                "left_out_desc(section.bars)",
                "repaired_desc(section.language, section.overlay)",
            ],
            ShareTone::Warning,
        ),
        (
            exported(&[], &["bars"]),
            "repaired",
            &["/a/b.toml", "repaired_desc(section.bars)"],
            ShareTone::Info,
        ),
        (
            ShareNotice::ExportUnsure { path: path() },
            "export_unsure",
            &["/a/b.toml", "export_unsure_desc"],
            ShareTone::Warning,
        ),
        (
            ShareNotice::ExportFailed {
                path: path(),
                cause: ShareExportCause::Exists,
            },
            "export_failed",
            &["/a/b.toml", "export_exists"],
            ShareTone::Danger,
        ),
    ] {
        assert_eq!(notice.tone(), tone, "{title}");
        assert_eq!(COPY.details(&notice), format!("toast_details({title}|l2)"));
        let mut window = Window::new();
        let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
            let view = ShareHomeView {
                notices: &[(0, &ShareNotice::ImportDamaged), (7, &notice)],
                ..Default::default()
            };
            share_home(ui, theme, copy, view).action
        };
        window.pass(Vec::new(), &mut draw);
        assert!(window.shows(title), "{title}");
        for line in lines {
            assert!(window.shows(line), "{title}: {line} {:?}", window.words());
        }
        let buttons = window
            .words()
            .iter()
            .filter(|word| **word == "close")
            .count();
        let closes = !matches!(notice, ShareNotice::ImportUnsure { .. });
        assert_eq!(buttons, 1 + usize::from(closes), "{title}");
        let first = window.click("close", &mut draw);
        assert_eq!(first, Some(ShareHomeAction::Dismiss(0)));
    }
}

/// 이름의 목록은 일본어와 중국어에서 다른 부호로 잇는다.
#[test]
fn names_are_joined_in_the_way_of_each_language() {
    let ids = ["bars", "language"].map(str::to_owned);
    for (lang, joined) in [
        ("en", "section.language, section.bars"),
        ("ko", "section.language, section.bars"),
        ("ja", "section.language、section.bars"),
        ("zh-Hans", "section.language、section.bars"),
    ] {
        assert_eq!(ShareCopy { lang, ..COPY }.sections(&ids), joined, "{lang}");
    }
}

/// 스크롤 밖에 있는 알림은 보인 것으로 돌려주지 않는다. 닫기는 누른 알림의 번호를 돌려준다.
#[test]
fn only_titles_inside_the_scroll_are_reported() {
    let notice = |at: u64| ShareNotice::ExportUnsure {
        path: format!("/{at}.toml"),
    };
    let kept: Vec<_> = (0..40).map(|at| (100 - at, notice(at))).collect();
    let notices: Vec<_> = kept.iter().map(|(id, notice)| (*id, notice)).collect();
    let mut window = Window::new();
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        let view = ShareHomeView {
            notices: &notices,
            ..Default::default()
        };
        share_home(ui, theme, copy, view)
    };
    window.pass(Vec::new(), &mut draw);
    let shown = window.pass(Vec::new(), &mut draw).shown;
    let expected: Vec<u64> = kept.iter().map(|(id, _)| *id).take(shown.len()).collect();
    assert_eq!(shown, expected);
    assert!(shown.len() > 3 && shown.len() < kept.len(), "{shown:?}");
    let first = window.click("close", &mut draw).action;
    assert_eq!(first, Some(ShareHomeAction::Dismiss(100)));
}

/// 읽는 동안에도 두 버튼은 켜져 있다.
#[test]
fn reading_a_file_keeps_the_first_page_buttons_on() {
    let mut window = Window::new();
    let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
        let view = ShareHomeView {
            reading: true,
            ..Default::default()
        };
        share_home(ui, theme, copy, view).action
    };
    for (label, direction) in [
        ("import_button", ShareDirection::Import),
        ("export_button", ShareDirection::Export),
    ] {
        let pressed = window.click(label, &mut draw);
        assert_eq!(pressed, Some(ShareHomeAction::Open(direction)));
    }
    let (word, button) = (window.rect("reading"), window.rect("import_button"));
    assert!(word.right() < button.left() && word.y_range().contains(button.center().y));
}

/// 저장하는 동안 세 버튼이 모두 꺼지고, 저장하지 못하면 이유를 보이며 다시 켜진다.
#[test]
fn the_question_waits_for_the_save_and_tells_why_it_failed() {
    let left = ["A", "B"].map(str::to_owned);
    let partial = ShareUnsavedPhase::Failed {
        left: &left,
        words: Some("os error 5"),
    };
    let failed = ShareUnsavedPhase::Failed {
        left: &[],
        words: Some("os error 5"),
    };
    let mut heights = Vec::new();
    for (phase, on) in [
        (ShareUnsavedPhase::Ask, true),
        (ShareUnsavedPhase::Saving(ShareWait { shown: false }), false),
        (ShareUnsavedPhase::Saving(WAIT), false),
        (failed, true),
        (partial, true),
    ] {
        for (label, answer) in [
            ("unsaved_save", ShareUnsaved::Save),
            ("unsaved_discard", ShareUnsaved::Discard),
            ("cancel", ShareUnsaved::Cancel),
        ] {
            let mut window = Window::new();
            let mut height = 0.0;
            let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
                height =
                    share_unsaved_height(ui, theme, copy, ShareUnsavedFor::Files, phase, 440.0);
                share_unsaved(ui, theme, copy, ShareUnsavedFor::Files, phase, false)
            };
            let pressed = window.click(label, &mut draw);
            assert_eq!(pressed, on.then_some(answer), "{phase:?}");
            assert_eq!(
                window.shows("unsaved_saving"),
                phase == ShareUnsavedPhase::Saving(WAIT)
            );
            assert_eq!(window.shows("unsaved_failed_desc"), phase == failed);
            let some = phase == partial;
            assert_eq!(window.shows("unsaved_partial"), some);
            assert_eq!(window.shows("unsaved_partial_desc(A, B)"), some);
            assert_eq!(window.shows("os error 5"), some || phase == failed);
            heights.push(height);
        }
    }
    assert!(heights[0] > 0.0 && heights[0] == heights[6] && heights[9] > heights[0]);
}

#[test]
fn the_screen_order_holds_every_section_once() {
    let ids: Vec<&str> = share_sections().collect();
    assert_eq!(ids.len(), 17);
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 17);
    assert!(share_section_rank("language") < share_section_rank("plugin_settings"));
    assert!(share_section_rank("plugin_settings") < share_section_rank("layouts"));
    assert_eq!(share_section_rank("pane_groups"), None);
}

/// 단축키 진입 화면은 누른 방향을 돌려주고, 파일에 담지 않는 것의 안내는 보이지 않는다.
#[test]
fn the_shortcuts_entry_returns_the_pressed_direction() {
    for (button, direction) in [
        ("kb_export_button", ShareDirection::Export),
        ("kb_import_button", ShareDirection::Import),
    ] {
        let mut window = Window::new();
        assert_eq!(
            window.click(button, &mut share_shortcuts_entry),
            Some(direction)
        );
        assert!(window.shows("kb_intro") && !window.shows("not_included"));
    }
}

/// 잰 높이만큼 있으면 스크롤하지 않는다. 그보다 낮으면 제목과 버튼은 그 자리에 있고, 사이는 맨 위에서 시작해 버튼에 포커스를 둔 채
/// 키로 움직인다.
#[test]
fn a_low_question_scrolls_between_the_title_and_the_buttons() {
    const LABELS: [&str; 4] = [
        "unsaved_title",
        "unsaved_save",
        "unsaved_discard",
        "settings.hub.unsaved_body",
    ];
    let left: Vec<String> = (0..60).map(|n| format!("edit {n}")).collect();
    let phase = ShareUnsavedPhase::Failed {
        left: &left,
        words: Some("os error 5"),
    };
    let before = ShareUnsavedFor::Slots;
    for lower in [0.0, 60.0] {
        let first = std::cell::Cell::new(true);
        let mut end = 0.0;
        let mut draw = |ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>| {
            let height = share_unsaved_height(ui, theme, copy, before, phase, 440.0) - lower;
            let room = Rect::from_min_size(ui.max_rect().min, vec2(440.0, height));
            end = room.bottom();
            let mut popup = ui.new_child(UiBuilder::new().max_rect(room));
            share_unsaved(&mut popup, theme, copy, before, phase, first.replace(false));
            let used = popup.min_rect().height();
            assert!((used - height).abs() < 1.0, "{lower}: {used} {height}");
            // 뒤의 페이지에는 화살표로 갈 수 있는 것이 있다.
            let under = room.translate(vec2(0.0, height));
            ui.interact(under, ui.scope_id().with("under"), egui::Sense::click());
            ui.memory(|memory| memory.focused())
        };
        let mut window = Window::new();
        window.pass(Vec::new(), &mut draw);
        let focused = window.pass(Vec::new(), &mut draw);
        assert!(focused.is_some());
        let tops = |window: &Window| LABELS.map(|label| window.rect(label).top());
        let start = tops(&window);
        let mut key = |key| {
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            window.pass(vec![event(true)], &mut draw);
            let now = window.pass(vec![event(false)], &mut draw);
            let tops = tops(&window);
            assert_eq!(tops[..3], start[..3], "{lower}: {key:?}");
            (start[3] - tops[3], now == focused)
        };
        assert!(key(egui::Key::PageUp).0.abs() < 0.1, "it starts at the top");
        if lower == 0.0 {
            assert!(key(egui::Key::PageDown).0.abs() < 0.1);
        } else {
            let (line, kept) = key(egui::Key::ArrowDown);
            assert!(line > 0.0 && line < lower && kept, "{line}");
            let (all, kept) = key(egui::Key::PageDown);
            assert!((all - lower).abs() < 1.0 && kept, "{all}");
            assert!(key(egui::Key::PageUp).0.abs() < 1.0);
        }
        assert!(window.rect("unsaved_save").bottom() < end);
    }
}
