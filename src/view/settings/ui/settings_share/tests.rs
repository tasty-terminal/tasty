//! 설정 창 전체를 그려 가져오기 / 내보내기 화면을 누른다. App의 일은 화면이 낸 부탁과 돌려준 결과로 대신한다.

use serde_json::json;

use super::super::*;
use super::*;
use crate::adapters::ui::ToastKind;
use crate::app::settings::settings_export::{ExportJob, WriteCause};
use crate::app::settings::settings_import::OUTCOME_UNKNOWN;
use crate::i18n::{t_args, t_count};
use crate::runtime::file_catalog::HandlerCatalog as FileHandlerRegistry;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use crate::view::window_input::tests::Harness;
use tasty_utils::local_path::LocalPathExt as _;

const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(800.0, 600.0),
};

/// 설정 창 전체. 다른 페이지의 시험도 쓴다.
pub(in crate::view::settings::ui) struct Window {
    pub(in crate::view::settings::ui) h: Harness,
    opened: Settings,
    settings: Settings,
    pub(in crate::view::settings::ui) st: SettingsUiState,
    formats: FileFormatRegistry,
    handlers: FileHandlerRegistry,
}

impl Window {
    fn open() -> Self {
        Self::open_on(GeneralSubTab::ImportExport)
    }

    pub(in crate::view::settings::ui) fn open_on(page: GeneralSubTab) -> Self {
        crate::i18n::init("en");
        let mut st = SettingsUiState::new();
        st.font_families = Some(Vec::new());
        st.general_sub_tab = page;
        let mut window = Self {
            h: Harness::new(),
            opened: Settings::default(),
            settings: Settings::default(),
            st,
            formats: FileFormatRegistry::new(Default::default()),
            handlers: FileHandlerRegistry::new(Default::default()),
        };
        window.draw();
        window
    }

    /// 남은 입력을 모두 그리고, 다시 그릴 것이 없을 때까지 그린다.
    pub(in crate::view::settings::ui) fn draw(&mut self) -> egui::FullOutput {
        let mut quiet = 0;
        loop {
            let more = self.h.has_input();
            let (settings, tap) = (&mut self.settings, &mut None);
            let (formats, handlers) = (&self.formats, &self.handlers);
            let mut out = self.h.run_pass(&mut self.st, |ctx, pass| {
                let panel = SettingsPanelCtx {
                    settings: &mut *settings,
                    ui_state: &mut *pass.state,
                    captured_double_tap: &mut *tap,
                    file_format: formats,
                    file_handler: handlers,
                };
                assert_eq!(draw_settings_panel(ctx, panel), None);
            });
            out.textures_delta.clear();
            let changed = self
                .st
                .settle_share(&self.opened, &mut self.settings, &self.formats);
            quiet = if more || changed { 0 } else { quiet + 1 };
            if quiet == 2 {
                return out;
            }
        }
    }

    pub(in crate::view::settings::ui) fn texts(&mut self) -> Vec<String> {
        let out = self.draw();
        visible_text_rects(&out, SCREEN)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    pub(in crate::view::settings::ui) fn shows(&mut self, key: &str) -> bool {
        let text = t(key);
        self.texts().iter().any(|shown| shown == text)
    }

    /// `key` 문구가 있는 마지막 자리. 버튼과 같은 글의 제목이 있으면 버튼이 뒤에 온다.
    pub(in crate::view::settings::ui) fn at(&mut self, key: &str) -> egui::Pos2 {
        let (text, out) = (t(key), self.draw());
        visible_text_rects(&out, SCREEN)
            .into_iter()
            .rev()
            .find(|(shown, _)| shown == text)
            .map(|(_, rect)| rect.center())
            .unwrap_or_else(|| panic!("{key} is not drawn"))
    }

    /// `key` 문구가 있는 첫 자리.
    pub(in crate::view::settings::ui) fn first_at(&mut self, key: &str) -> egui::Pos2 {
        let (text, out) = (t(key), self.draw());
        let texts = visible_text_rects(&out, SCREEN);
        let first = texts.iter().find(|(shown, _)| shown == text);
        first
            .unwrap_or_else(|| panic!("{key} is not drawn"))
            .1
            .center()
    }

    pub(in crate::view::settings::ui) fn click(&mut self, at: egui::Pos2) {
        self.h.click(&mut self.st, at);
        self.draw();
    }

    /// 내용 칸을 `by`만큼 내린다. 휠 스크롤은 여러 패스에 나뉘어 들어간다.
    pub(in crate::view::settings::ui) fn scroll_down(&mut self, by: f32) {
        let at = egui::pos2(500.0, 300.0);
        self.h.wheel(at, egui::vec2(0.0, -by));
        for _ in 0..15 {
            self.draw();
        }
    }

    /// 뒤로 가기 버튼은 글이 없어 화면 제목 왼쪽을 누른다.
    pub(in crate::view::settings::ui) fn press_back(&mut self, title: &str) {
        let out = self.draw();
        let texts = visible_text_rects(&out, SCREEN);
        let title = texts.iter().find(|(shown, _)| shown == title);
        let title = title.expect("the title").1;
        let at = egui::pos2(title.left() - 16.0, title.center().y);
        self.h.click(&mut self.st, at);
        self.draw();
    }

    pub(in crate::view::settings::ui) fn press(&mut self, key: &str) {
        let at = self.at(key);
        self.h.click(&mut self.st, at);
        self.draw();
    }

    pub(in crate::view::settings::ui) fn key(&mut self, key: egui::Key) {
        self.h.key(&mut self.st, key, None);
        self.draw();
        // 뗐다. 누르고 있으면 다음 누름이 되풀이로 읽힌다.
        self.h.ctx.input_mut(|input| input.keys_down.remove(&key));
    }

    pub(in crate::view::settings::ui) fn edit(&mut self) {
        let draft = self.st.draft_mut().expect("draft");
        draft.appearance.ligatures = !draft.appearance.ligatures;
    }

    pub(in crate::view::settings::ui) fn edited(&self) -> bool {
        self.st.has_unsaved_edits(&self.opened, &self.formats)
    }

    fn chooses_a_file(&self) -> bool {
        self.st.popups.is_open(FILE_PICKER_POPUP_ID)
    }

    pub(in crate::view::settings::ui) fn asks(&self) -> bool {
        self.st.popups.is_open(UNSAVED_POPUP_ID)
    }

    pub(in crate::view::settings::ui) fn requests(&mut self) -> Vec<ShareRequest> {
        self.st.share.take_requests()
    }

    /// 파일을 골라 읽기를 맡기고 부탁의 번호를 돌려준다.
    pub(in crate::view::settings::ui) fn choose_file(&mut self) -> u64 {
        // intent-exempt: 시험에서 파일 선택 창을 닫는다.
        self.st.popups.close(FILE_PICKER_POPUP_ID);
        self.st.share.read(PathBuf::from("/tmp/settings.toml"));
        let [ShareRequest::Read { ticket, .. }] = self.requests()[..] else {
            panic!("one read");
        };
        ticket
    }

    /// 두 섹션이 든 파일의 미리보기.
    fn preview(&mut self) {
        let ticket = self.choose_file();
        self.finish(ticket, ShareResult::Imported(Ok(report())));
    }

    /// 기다린다는 표시가 나올 만큼 그린다. 시험의 시계는 패스마다 1/60초씩 간다.
    pub(in crate::view::settings::ui) fn wait(&mut self) {
        for _ in 0..10 {
            self.draw();
        }
    }

    /// 앱이 받은 부탁 하나의 번호.
    pub(in crate::view::settings::ui) fn ticket(&mut self) -> u64 {
        match &self.requests()[..] {
            [
                ShareRequest::Export { ticket, .. }
                | ShareRequest::Read { ticket, .. }
                | ShareRequest::Import { ticket, .. },
            ] => *ticket,
            other => panic!("{other:?}"),
        }
    }

    pub(in crate::view::settings::ui) fn toasts(&mut self) -> Vec<Toast> {
        self.st.share.take_toasts()
    }

    /// 설정 창의 다른 페이지로 옮기거나 돌아온다.
    pub(in crate::view::settings::ui) fn show_page(&mut self, shown: bool) {
        self.st.active_tab = if shown {
            SettingsTab::General
        } else {
            SettingsTab::Keybindings
        };
        self.draw();
    }

    /// Keybindings › Import / Export에서 누른다. L2는 검색으로 걸러 둔다.
    fn press_in_shortcuts(&mut self, key: &str) {
        self.show_page(false);
        self.st.keybindings_sub_tab = KeybindingsSubTab::ImportExport;
        self.st.l2_filter = "import".to_owned();
        self.press(key);
    }

    /// 두 섹션을 가져오는 중으로 만들고 부탁의 번호를 돌려준다.
    fn importing(&mut self) -> u64 {
        self.preview();
        self.press("settings.share.import_action");
        self.ticket()
    }

    /// 모든 섹션을 쓰는 중으로 만들고 부탁의 번호를 돌려준다.
    fn exporting(&mut self) -> u64 {
        self.press("settings.share.export_button");
        self.st.share_proceed(ShareNext::Write(target(false)));
        self.draw();
        self.ticket()
    }

    pub(in crate::view::settings::ui) fn finish(&mut self, ticket: u64, result: ShareResult) {
        self.st.accept_share(ticket, result);
        self.draw();
    }
}

/// 두 섹션이 든 문서를 읽은 결과.
pub(in crate::view::settings::ui) fn report() -> Value {
    let section = |name: &str| {
        json!({
            "name": name, "platform": "macos", "app_version": "0.14.0",
            "saved_at": "2026-12-20T18:04:30Z", "state": "available",
        })
    };
    json!({
        "document_sections": [section("language"), section("overlay")],
        "sections": [
            { "name": "language", "changed": ["general.language"], "changes": 1 },
            { "name": "overlay", "changed": [], "changes": 0 },
        ],
        "restart_required": ["general.language"],
    })
}

fn target(overwrite: bool) -> SaveTarget {
    SaveTarget {
        path: "/tmp/out.toml".into(),
        overwrite,
    }
}

pub(in crate::view::settings::ui) fn import_failure(details: Value) -> ShareResult {
    ShareResult::Imported(Err(Failure {
        details,
        ..Failure::before("the system text")
    }))
}

fn export_failure(reason: &'static str, cause: Option<WriteCause>) -> ShareResult {
    ShareResult::Exported(Err(ExportFailure {
        cause,
        ..ExportFailure::new(reason, "the system text")
    }))
}

/// 알림의 제목과 볼 곳을 말하는 토스트.
fn details_of(title: &str) -> String {
    t_args(
        "settings.share.toast_details",
        &[t(title), t("settings.share.l2")],
    )
}

#[test]
fn a_press_opens_the_file_dialog_when_nothing_is_unsaved() {
    let mut window = Window::open();
    window.press("settings.share.import_button");
    assert!(window.chooses_a_file() && !window.asks());
    let mut window = Window::open();
    window.press("settings.share.export_button");
    assert!(window.shows("settings.share.plain_note"));
    window.press("settings.share.export_button");
    assert!(window.chooses_a_file() && !window.asks());
}

/// 저장하지 않은 편집이 있으면 파일 창보다 먼저 묻고, 답마다 편집과 그다음 일이 다르다.
#[test]
fn unsaved_edits_are_settled_before_the_file_dialog() {
    let mut window = Window::open();
    window.edit();
    window.press("settings.share.import_button");
    assert!(window.asks() && !window.chooses_a_file());
    window.press("settings.share.cancel");
    assert!(!window.asks() && !window.chooses_a_file() && window.edited());
    assert!(window.requests().is_empty());

    window.press("settings.share.import_button");
    window.key(egui::Key::Escape);
    assert!(!window.asks() && !window.chooses_a_file() && window.edited());

    window.press("settings.share.import_button");
    window.press("settings.share.unsaved_discard");
    assert!(!window.asks() && window.chooses_a_file() && !window.edited());
    assert!(window.requests().is_empty());
}

/// Enter는 저장이다. 저장은 App이 하므로 질문은 그 결과를 기다리고, 버튼은 바로, 문구는 잠시 뒤에 바뀐다.
#[test]
fn the_question_waits_for_the_save_before_the_next_step() {
    let mut window = Window::open();
    window.edit();
    window.press("settings.share.import_button");
    window.key(egui::Key::Enter);
    assert!(window.asks() && !window.chooses_a_file());
    assert!(matches!(&window.requests()[..], [ShareRequest::Save]));
    assert!(!window.shows("settings.share.unsaved_saving"));
    // 버튼도 Esc도 받지 않는다.
    window.press("settings.share.unsaved_discard");
    window.press("settings.share.unsaved_save");
    window.key(egui::Key::Escape);
    assert!(window.asks() && window.edited() && window.requests().is_empty());
    window.wait();
    assert!(window.shows("settings.share.unsaved_saving"));
    // App은 저장한 값을 창의 기준으로 옮긴 뒤에 결과를 돌려준다.
    window.opened = window.st.draft_mut().expect("draft").clone();
    window.st.share.saved(Ok(()));
    window.draw();
    assert!(!window.asks() && window.chooses_a_file());
}

/// 저장하지 못하면 질문이 그 자리에서 이유를 보이고, 다시 저장하거나 버리거나 취소할 수 있다. 편집은 남는다.
#[test]
fn a_failed_save_stays_in_the_question() {
    for answer in [
        "settings.share.unsaved_save",
        "settings.share.unsaved_discard",
        "settings.share.cancel",
    ] {
        let mut window = Window::open();
        window.edit();
        window.press("settings.share.import_button");
        window.press("settings.share.unsaved_save");
        window.requests();
        window.st.share.saved(Err(SaveFailure {
            words: Some("the system text".to_owned()),
            ..Default::default()
        }));
        assert!(window.shows("settings.share.unsaved_failed"));
        assert!(window.shows("settings.share.unsaved_failed_desc"));
        assert!(window.texts().iter().any(|text| text == "the system text"));
        assert!(window.asks() && window.edited() && !window.chooses_a_file());
        window.press(answer);
        let saves = answer == "settings.share.unsaved_save";
        assert_eq!(window.asks(), saves, "{answer}");
        assert_eq!(window.requests().len(), usize::from(saves), "{answer}");
        let discards = answer == "settings.share.unsaved_discard";
        assert_eq!(window.chooses_a_file(), discards, "{answer}");
        assert_eq!(window.edited(), !discards, "{answer}");
    }
}

/// 일부만 저장했으면 저장하지 못한 편집의 이름을 설정에 보이는 라벨로 말한다.
#[test]
fn a_partial_save_names_what_is_left() {
    let mut window = Window::open();
    window.edit();
    window.press("settings.share.import_button");
    window.press("settings.share.unsaved_save");
    let left = vec![
        EditPart::Categories,
        EditPart::PluginShortcuts,
        EditPart::Extensions,
        EditPart::Detectors,
        EditPart::Handlers,
        EditPart::Hooks,
    ];
    let words = Some("the system text".to_owned());
    window.st.share.saved(Err(SaveFailure { left, words }));
    assert!(window.shows("settings.share.unsaved_partial"));
    assert!(!window.shows("settings.share.unsaved_failed"));
    let names = "Workspace categories (folders), Plugin shortcuts, File Extension Mapping, \
                 File Detectors, File Handlers, Hook Handlers";
    let body = t_args("settings.share.unsaved_partial_desc", &[names]);
    let texts = window.texts();
    assert!(texts.contains(&body), "{texts:?}");
    assert!(texts.iter().any(|text| text == "the system text"));
}

/// 질문은 창 위아래에 여백을 남긴다. 다 들어가지 않으면 사이만 스크롤하고, 창 크기나 내용이 바뀌면 다시 맞춘다.
#[test]
fn a_question_stays_inside_the_window() {
    const SAVE: &str = "settings.share.unsaved_save";
    let theme = tasty_themes::mocha_fallback();
    let (gap, bar) = (theme.spacing_lg.value(), theme.titlebar_height.value());
    let mut window = Window::open();
    window.edit();
    window.press("settings.share.import_button");
    let rect = |window: &Window| {
        let shown = window.st.popups.visible_rect(UNSAVED_POPUP_ID);
        shown.expect("a question")
    };
    let asked = rect(&window);
    window.press(SAVE);
    let left = vec![EditPart::Extensions, EditPart::Hooks];
    let words = Some("the system text ".repeat(20));
    window.st.share.saved(Err(SaveFailure { left, words }));
    window.draw();
    window.draw();
    let whole = rect(&window);
    assert!(
        whole.height() > asked.height() + 50.0,
        "{asked:?} {whole:?}"
    );
    for height in [300.0, 220.0, 600.0] {
        window.h.size.y = height;
        window.draw();
        window.draw();
        let now = rect(&window);
        let room = height - bar - 2.0 * gap;
        assert!(
            (now.height() - whole.height().min(room)).abs() < 1.0,
            "{height}: {now:?} {whole:?}"
        );
        assert!(
            now.top() >= bar + gap - 1.0 && now.bottom() <= height - gap + 1.0,
            "{height}: {now:?}"
        );
        for key in ["settings.share.cancel", SAVE] {
            let at = window.at(key);
            assert!(now.contains(at), "{height}: {key} {at:?} {now:?}");
        }
    }
}

/// 미리보기를 연 뒤에 한 편집도 가져오기 전에 묻는다. 묻지 않으면 가져온 설정이 편집을 덮는다.
#[test]
fn edits_made_after_the_preview_are_settled_before_the_import() {
    let mut window = Window::open();
    window.preview();
    window.edit();
    window.press("settings.share.import_action");
    assert!(window.asks() && window.requests().is_empty());
    window.press("settings.share.unsaved_discard");
    assert!(!window.edited());
    let requests = window.requests();
    assert!(
        matches!(&requests[..], [ShareRequest::Import { .. }]),
        "{requests:?}"
    );
}

/// 설정 값이 아닌 편집도 저장하지 않은 편집이다. 화면을 여느라 만든 확장자 표는 아니다.
#[test]
fn edits_outside_the_settings_count_as_unsaved() {
    let mut window = Window::open();
    assert!(!window.edited());
    window.st.extension_priority_draft = Some(Default::default());
    assert!(!window.edited());
    let key = ("com.example.a".to_owned(), "open".to_owned());
    window.st.plugin_shortcuts_draft.insert(key, None);
    assert!(window.edited());
    window.st.discard_edits();
    assert!(!window.edited());
    window.st.extension_priority_draft = Some(
        [("md".to_owned(), vec![DetectorId::new("a")])]
            .into_iter()
            .collect(),
    );
    assert!(window.edited());
}

#[test]
fn an_export_is_written_once_and_ends_on_the_first_page() {
    let mut window = Window::open();
    window.press("settings.share.export_button");
    window.st.share_proceed(ShareNext::Write(target(false)));
    window.st.share_proceed(ShareNext::Write(target(false)));
    window.draw();
    window.press("settings.share.export_button");
    assert!(!window.chooses_a_file());
    let requests = window.requests();
    let [
        ShareRequest::Export {
            ticket, sections, ..
        },
    ] = &requests[..]
    else {
        panic!("{requests:?}");
    };
    assert_eq!(sections.len(), 17);
    let ticket = *ticket;
    window.finish(ticket, ShareResult::Exported(Ok(json!({}))));
    assert!(window.shows("settings.share.not_included"));
    let toast = t_args("settings.share.exported", &["/tmp/out.toml"]);
    assert_eq!(window.toasts(), [(toast, ToastKind::Success)]);
}

/// 파일 창이 덮어쓴다고 알린 이름만 덮어쓰기로 보낸다. 필터가 가린 파일과 목록을 읽은 뒤 생긴 파일도 알린다.
#[test]
fn only_a_name_the_dialog_warned_about_replaces_a_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dir = dir.path().to_owned();
    for name in ["old.toml", "notes.txt", "Case.toml"] {
        std::fs::write(dir.join_local(name), "mine").expect("write");
    }
    let folds = std::fs::symlink_metadata(dir.join_local("case.toml")).is_ok();
    for (name, exists) in [
        ("old.toml", true),
        ("notes.txt", true),
        ("case.toml", folds),
        ("later.toml", false),
        ("new.toml", false),
    ] {
        let mut window = Window::open();
        window.press("settings.share.export_button");
        window.press("settings.share.export_button");
        assert!(window.chooses_a_file());
        window.st.file_chooser.begin_at(
            super::EXPORT_CONSUMER,
            FileChooserMode::Save {
                default_name: name.to_owned(),
            },
            vec!["toml".to_owned()],
            dir.clone(),
        );
        window.st.file_chooser.read_now_for_test();
        let warned = window.shows("filepicker.save.overwrite_button");
        assert_eq!(warned, exists, "{name}");
        if !warned {
            window.press("filepicker.save.save_button");
            assert!(window.requests().is_empty(), "{name}: not checked yet");
            if name == "later.toml" {
                std::fs::write(dir.join_local(name), "mine").expect("write");
            }
            window.st.file_chooser.read_now_for_test();
            window.draw();
        }
        let overwrite = exists || name == "later.toml";
        assert_eq!(window.chooses_a_file(), overwrite, "{name}");
        if overwrite {
            assert!(window.requests().is_empty(), "{name}");
            window.press("filepicker.save.overwrite_button");
        }
        let requests = window.requests();
        let [
            ShareRequest::Export {
                target, sections, ..
            },
        ] = &requests[..]
        else {
            panic!("{name}: {requests:?}");
        };
        assert_eq!(target.path, dir.join_local(name));
        assert_eq!(target.overwrite, overwrite, "{name}");
        ExportJob {
            path: target.path.clone(),
            overwrite: target.overwrite,
            sections: sections.clone(),
            device_name: None,
            settings: Settings::default(),
            shortcuts: Default::default(),
        }
        .run()
        .expect("written");
        let written = std::fs::read_to_string(dir.join_local(name)).expect("file");
        assert_ne!(written, "mine", "{name}");
    }
    let case = std::fs::read_to_string(dir.join_local("Case.toml")).expect("file");
    assert_eq!(case == "mine", !folds);
}

/// 쓰는 사이 파일이 생겨 거절되면 같은 폴더와 이름으로 창을 다시 열어 덮어쓸지 정하게 한다. 고른 섹션은 남는다.
#[test]
fn a_file_that_appeared_reopens_the_dialog_as_an_overwrite() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join_local("out.toml");
    for on_home in [false, true] {
        let mut window = Window::open();
        window.press("settings.share.export_button");
        window.st.share.sections.remove("overlay");
        window.st.share_proceed(ShareNext::Write(SaveTarget {
            path: path.clone(),
            overwrite: false,
        }));
        let ticket = window.ticket();
        if on_home {
            window.st.share.go_home(ShareDirection::Export);
        }
        window.finish(ticket, export_failure("file_exists", None));
        assert!(window.chooses_a_file() && window.toasts().is_empty());
        // 다시 읽은 목록에 없어도 물어야 할 이름이다.
        window.st.file_chooser.read_now_for_test();
        window.press("filepicker.save.overwrite_button");
        let requests = window.requests();
        let [
            ShareRequest::Export {
                target, sections, ..
            },
        ] = &requests[..]
        else {
            panic!("{requests:?}");
        };
        let expected = SaveTarget {
            path: path.clone(),
            overwrite: true,
        };
        assert_eq!(target, &expected);
        assert_eq!(sections.len(), 16);
    }
}

/// 원인마다 문구가 다르고, 같은 자리에 다시 쓴다. 쓰는 동안 첫 화면으로 돌아갔어도 실패가 보인다.
#[test]
fn a_failed_export_says_why_and_can_be_written_again() {
    let mut window = Window::open();
    window.press("settings.share.export_button");
    window.st.share_proceed(ShareNext::Write(target(true)));
    window.draw();
    for (reason, cause, key) in [
        (
            "not_saved",
            Some(WriteCause::ReadOnly),
            "settings.share.export_readonly",
        ),
        (
            "not_saved",
            Some(WriteCause::PermissionDenied),
            "settings.share.export_denied",
        ),
        (
            "not_saved",
            Some(WriteCause::DiskFull),
            "settings.share.export_space",
        ),
        ("not_saved", None, "settings.share.export_other"),
        ("not_exportable", None, "settings.share.export_none"),
        ("not_ready", None, "settings.share.export_not_started"),
        (OUTCOME_UNKNOWN, None, "settings.share.export_unsure_desc"),
    ] {
        let requests = window.requests();
        let [
            ShareRequest::Export {
                ticket,
                target: written,
                ..
            },
        ] = &requests[..]
        else {
            panic!("{requests:?}");
        };
        // 다시 쓸 때도 처음에 덮어쓰기를 확인했는지를 그대로 보낸다.
        assert_eq!(written, &target(true));
        window.st.share.go_home(ShareDirection::Export);
        window.finish(*ticket, export_failure(reason, cause));
        assert!(window.shows(key), "{key}");
        let system_text = window.texts().iter().any(|text| text == "the system text");
        assert_eq!(system_text, key == "settings.share.export_other", "{key}");
        window.press("settings.share.try_again");
    }
}

/// 가져오는 동안의 두 번째 누름은 부탁을 더 내지 않고, 끝나면 재시작이 필요한지 알린다.
#[test]
fn an_import_starts_once_and_reports_a_restart() {
    let mut window = Window::open();
    window.preview();
    window.press("settings.share.import_action");
    window.press("settings.share.import_action");
    window.key(egui::Key::Enter);
    let requests = window.requests();
    let [
        ShareRequest::Import {
            ticket, sections, ..
        },
    ] = &requests[..]
    else {
        panic!("{requests:?}");
    };
    assert_eq!(sections, &[SectionKind::Language, SectionKind::Overlay]);
    let ticket = *ticket;
    let report = json!({
        "sections": [{ "name": "language" }, { "name": "overlay" }],
        "restart_required": ["general.language"],
    });
    window.finish(ticket, ShareResult::Imported(Ok(report)));
    let expected = t_count("settings.share.imported_restart", 2, &["2"]);
    assert_eq!(window.toasts(), [(expected, ToastKind::Success)]);
    assert!(window.shows("settings.share.not_included"));
}

/// 한 프레임에 같은 동작이 두 번 이어져도 부탁은 하나다. 첫 부탁을 App이 받기 전이라 화면은 아직 다시 그려지지
/// 않았다.
#[test]
fn the_same_step_twice_in_one_frame_asks_once() {
    let mut window = Window::open();
    window.preview();
    window.st.share_proceed(ShareNext::Import);
    window.st.share_proceed(ShareNext::Import);
    assert_eq!(window.requests().len(), 1);

    let mut window = Window::open();
    window.preview();
    let at = window.at("settings.share.import_action");
    window.h.click(&mut window.st, at);
    window.h.click(&mut window.st, at);
    window.draw();
    assert_eq!(window.requests().len(), 1);

    let mut window = Window::open();
    window.st.share_proceed(ShareNext::Write(target(false)));
    window.st.share_proceed(ShareNext::Write(target(false)));
    assert_eq!(window.requests().len(), 0, "no section is selected yet");
    window.press("settings.share.export_button");
    window.st.share_proceed(ShareNext::Write(target(false)));
    window.st.share_proceed(ShareNext::Write(target(false)));
    assert_eq!(window.requests().len(), 1);
}

/// 쓰지 못한 파일이 있을 때만 되돌렸다고 말한다. 고른 것은 남고 다시 가져올 수 있다.
#[test]
fn a_failed_import_keeps_the_selection_and_can_be_tried_again() {
    let mut window = Window::open();
    window.preview();
    let pane = window.st.share.pane().expect("the preview");
    pane.picked.remove("overlay");
    window.press("settings.share.import_action");
    for (details, text) in [
        (
            json!({ "reason": "not_saved", "file": "plugins.toml" }),
            t_args("settings.share.import_failed_desc", &["plugins.toml"]),
        ),
        (
            json!({ "reason": "busy" }),
            t("settings.share.import_busy").to_owned(),
        ),
        (
            json!({ "reason": "not_saved", "not_opened": "/tmp/config.toml" }),
            t_args("settings.share.import_locked", &["/tmp/config.toml"]),
        ),
    ] {
        let requests = window.requests();
        let [
            ShareRequest::Import {
                ticket, sections, ..
            },
        ] = &requests[..]
        else {
            panic!("{requests:?}");
        };
        assert_eq!(sections, &[SectionKind::Language]);
        window.finish(*ticket, import_failure(details));
        assert!(window.shows("settings.share.import_failed"));
        assert!(window.texts().contains(&text), "{text}");
        window.press("settings.share.try_again");
    }
}

/// 미리보기와 다른 결과면 새 미리보기를 보이고, 아직 가져올 수 있는 것만 고른 채로 둔다. 다음 부탁은 새 미리보기를
/// 들고 간다.
#[test]
fn a_result_that_differs_from_the_preview_shows_the_new_preview() {
    let mut window = Window::open();
    window.preview();
    window.press("settings.share.import_action");
    let requests = window.requests();
    let [
        ShareRequest::Import {
            ticket, preview, ..
        },
    ] = &requests[..]
    else {
        panic!("{requests:?}");
    };
    let mut renewed = preview.clone();
    renewed["reason"] = json!("preview_changed");
    renewed["document_sections"][0]["state"] = json!("not_on_this_platform");
    renewed["changed_sections"] = json!(["overlay"]);
    renewed["sections"][1]["changed"] = json!(["overlay.a", "overlay.b"]);
    renewed["sections"][1]["changes"] = json!(2);
    window.finish(*ticket, import_failure(renewed.clone()));
    let two = t_count("settings.share.changes", 2, &["2"]);
    assert!(window.texts().contains(&two), "{:?}", window.texts());
    assert!(window.shows("settings.share.list_updated"));
    assert!(!window.shows("settings.share.import_failed"));
    let section = t("settings.share.section.overlay");
    let body = t_args("settings.share.list_updated_desc", &[section]);
    assert!(window.texts().contains(&body), "{:?}", window.texts());
    window.press("settings.share.import_action");
    let requests = window.requests();
    let [
        ShareRequest::Import {
            sections, preview, ..
        },
    ] = &requests[..]
    else {
        panic!("{requests:?}");
    };
    assert_eq!(sections, &[SectionKind::Overlay]);
    assert_eq!(preview, &renewed);
}

/// 마지막에 고른 파일만 보인다. 읽지 못한 파일은 다른 파일을 고를 수 있다.
#[test]
fn only_the_last_chosen_file_is_shown() {
    let mut window = Window::open();
    window.st.share.read("/tmp/first.toml".into());
    window.st.share.read("/tmp/second.toml".into());
    let tickets: Vec<u64> = window
        .requests()
        .iter()
        .map(|request| match request {
            ShareRequest::Read { ticket, .. } => *ticket,
            other => panic!("{other:?}"),
        })
        .collect();
    let newer = || import_failure(json!({ "reason": "newer_version" }));
    window.finish(tickets[0], newer());
    assert!(window.shows("settings.share.not_included"));
    window.finish(tickets[1], newer());
    assert!(window.shows("settings.share.file_newer"));
    assert!(window.texts().iter().any(|text| text == "/tmp/second.toml"));
    window.press("settings.share.choose_another");
    assert!(window.chooses_a_file());
}

/// 버튼은 누르는 즉시 멈추고 기다린다는 문구는 잠시 뒤에 나온다. 파일을 읽는 동안에는 버튼을 쓸 수 있고, 다른 파일을
/// 고르면 처음부터 다시 센다.
#[test]
fn the_waiting_words_come_late() {
    let mut window = Window::open();
    window.exporting();
    assert!(!window.shows("settings.share.exporting"));
    window.press("settings.share.export_button");
    assert!(!window.chooses_a_file());
    window.wait();
    assert!(window.shows("settings.share.exporting"));

    let mut window = Window::open();
    window.importing();
    assert!(!window.shows("settings.share.importing"));
    window.wait();
    assert!(window.shows("settings.share.importing"));

    let mut window = Window::open();
    window.st.share.read("/tmp/first.toml".into());
    assert!(!window.shows("settings.share.reading"));
    window.wait();
    assert!(window.shows("settings.share.reading"));
    window.st.share.read("/tmp/second.toml".into());
    assert!(!window.shows("settings.share.reading"));
    window.press("settings.share.import_button");
    assert!(window.chooses_a_file());
    let mut window = Window::open();
    window.st.share.read("/tmp/first.toml".into());
    // 다른 페이지로 옮기면 읽던 파일은 없던 것이다.
    window.show_page(false);
    window.show_page(true);
    window.wait();
    assert!(!window.shows("settings.share.reading"));
}

/// 결과를 모르는 가져오기는 경고로 첫 화면에 남는다. 다음 실패가 밀어내지 않고, 닫을 수 없고, 성공하면 사라진다.
#[test]
fn an_import_without_a_known_result_stays_as_a_warning() {
    let mut window = Window::open();
    let ticket = window.importing();
    window.finish(ticket, import_failure(json!({ "reason": OUTCOME_UNKNOWN })));
    assert!(window.shows("settings.share.import_unsure"));
    assert!(window.shows("settings.share.not_included"));
    assert!(!window.shows("settings.share.close") && window.toasts().is_empty());

    // 다음 가져오기가 다른 페이지에 있는 동안 실패한다.
    let ticket = window.importing();
    window.show_page(false);
    window.finish(ticket, import_failure(json!({ "reason": "busy" })));
    let toast = details_of("settings.share.import_failed");
    assert_eq!(window.toasts(), [(toast, ToastKind::Error)]);
    window.show_page(true);
    assert!(window.shows("settings.share.import_unsure"));
    assert!(window.shows("settings.share.import_busy"));
    window.press("settings.share.close");
    assert!(!window.shows("settings.share.import_failed"));
    assert!(window.shows("settings.share.import_unsure"));

    // 창이 닫혀도 남고, 되돌렸으면 사라진다.
    window.st.share.notices.window_closed();
    assert!(window.shows("settings.share.import_unsure"));
    window.st.share.notices.sure();
    assert!(!window.shows("settings.share.import_unsure"));

    // 손상 경고가 자리를 이어받고, 닫을 수 있다.
    window.st.share.notices.unsure(Some("why".to_owned()));
    assert!(window.texts().iter().any(|text| text == "why"));
    window.st.share.notices.damaged();
    window.st.unfinished_changed();
    assert!(window.shows("settings.share.import_damaged"));
    assert!(!window.shows("settings.share.import_unsure"));
    window.st.share.notices.sure();
    assert!(window.shows("settings.share.import_damaged"));
    assert!(window.toasts().is_empty());
    window.press("settings.share.close");
    assert!(!window.shows("settings.share.import_damaged"));
}

/// 다른 페이지를 보는 동안 끝난 일은 토스트가 볼 곳을 말하고, 첫 화면에 알림이 남는다. 알림은 본 뒤 창을 닫으면
/// 사라진다.
#[test]
fn a_result_behind_another_page_leaves_a_notice() {
    let unsure = || import_failure(json!({ "reason": OUTCOME_UNKNOWN }));
    let gone = || import_failure(json!({ "reason": "newer_version" }));
    let changed = || import_failure(json!({ "reason": "preview_changed" }));
    let kept = ShareResult::Imported(Ok(json!({
        "sections": [{ "name": "language" }],
        "not_applied": [{ "path": "general.workspace_categories_enabled" }],
    })));
    let left_out = ShareResult::Exported(Ok(json!({
        "skipped": [{ "name": "overlay", "error": "bad" }],
    })));
    for (exports, result, title, kind) in [
        (
            true,
            left_out,
            "settings.share.left_out",
            ToastKind::Warning,
        ),
        (
            true,
            export_failure(OUTCOME_UNKNOWN, None),
            "settings.share.export_unsure",
            ToastKind::Warning,
        ),
        (
            true,
            export_failure("not_saved", Some(WriteCause::DiskFull)),
            "settings.share.export_failed",
            ToastKind::Error,
        ),
        (
            false,
            kept,
            "settings.share.not_applied",
            ToastKind::Warning,
        ),
        (
            false,
            unsure(),
            "settings.share.import_unsure",
            ToastKind::Warning,
        ),
        (false, gone(), "settings.share.file_newer", ToastKind::Error),
        (
            false,
            changed(),
            "settings.share.import_failed",
            ToastKind::Error,
        ),
    ] {
        let mut window = Window::open();
        let ticket = if exports {
            window.exporting()
        } else {
            window.importing()
        };
        window.show_page(false);
        window.finish(ticket, result);
        assert_eq!(window.toasts(), [(details_of(title), kind)], "{title}");
        window.st.share.notices.window_closed();
        window.show_page(true);
        assert!(window.shows("settings.share.not_included"), "{title}");
        assert!(window.shows(title), "{title}");
        window.st.share.notices.window_closed();
        let stays = title == "settings.share.import_unsure";
        assert_eq!(window.shows(title), stays, "{title}");
    }
}

/// 알릴 것이 있는 성공은 토스트와 첫 화면의 알림을 함께 보인다. 같은 방향의 새 일을 시작하면 알림이 사라진다.
#[test]
fn a_success_with_a_notice_shows_both_until_the_next_one() {
    let mut window = Window::open();
    let ticket = window.exporting();
    let report = json!({ "repaired": ["overlay.a"], "skipped": [] });
    window.finish(ticket, ShareResult::Exported(Ok(report)));
    assert_eq!(window.toasts().len(), 1);
    assert!(window.shows("settings.share.repaired"));
    // 다른 방향의 일은 이 알림을 지우지 않는다.
    let ticket = window.importing();
    window.finish(ticket, ShareResult::Imported(Ok(json!({}))));
    assert!(window.shows("settings.share.repaired"));
    let ticket = window.exporting();
    window.finish(ticket, ShareResult::Exported(Ok(json!({}))));
    assert!(!window.shows("settings.share.repaired"));
}

/// 보지 않은 내보내기의 실패는 다음 내보내기가 성공해도 실패해도 남고, 최신이 위에 온다. 닫기는 누른 것만 지운다.
#[test]
fn a_failure_nobody_saw_outlives_the_next_export() {
    for fails in [false, true] {
        let mut window = Window::open();
        let ticket = window.exporting();
        window.show_page(false);
        let denied = export_failure("not_saved", Some(WriteCause::PermissionDenied));
        window.finish(ticket, denied);
        // 첫 화면을 거치지 않고 새로 내보낸다.
        window.press_in_shortcuts("settings.share.kb_export_button");
        window.st.share_proceed(ShareNext::Write(target(false)));
        window.draw();
        let ticket = window.ticket();
        if fails {
            window.show_page(false);
            let full = export_failure("not_saved", Some(WriteCause::DiskFull));
            window.finish(ticket, full);
            window.show_page(true);
            let (new, old) = (
                window.at("settings.share.export_space"),
                window.at("settings.share.export_denied"),
            );
            assert!(new.y < old.y);
            // 마지막 닫기는 아래의 알림 것이다.
            window.press("settings.share.close");
            assert!(window.shows("settings.share.export_space"));
            assert!(!window.shows("settings.share.export_denied"));
        } else {
            window.finish(ticket, ShareResult::Exported(Ok(json!({}))));
            assert!(window.shows("settings.share.not_included"));
            assert!(window.shows("settings.share.export_denied"));
            // 이제 보았으므로 다음 내보내기가 지운다.
            let ticket = window.exporting();
            window.finish(ticket, ShareResult::Exported(Ok(json!({}))));
            assert!(!window.shows("settings.share.export_failed"));
        }
    }
}

/// 가져오기도 같다. 내보내기의 새 일은 가져오기의 결과를 지우지 않는다.
#[test]
fn a_failure_nobody_saw_outlives_the_next_import() {
    let mut window = Window::open();
    let ticket = window.importing();
    window.show_page(false);
    window.finish(ticket, import_failure(json!({ "reason": "busy" })));
    window.preview();
    window.show_page(true);
    window.press("settings.share.import_action");
    let ticket = window.ticket();
    let done = json!({ "sections": [{ "name": "language" }] });
    window.finish(ticket, ShareResult::Imported(Ok(done)));
    assert!(window.shows("settings.share.not_included"));
    assert!(window.shows("settings.share.import_busy"));
    let ticket = window.exporting();
    window.finish(ticket, ShareResult::Exported(Ok(json!({}))));
    assert!(window.shows("settings.share.import_busy"));
    let ticket = window.importing();
    window.finish(ticket, ShareResult::Imported(Ok(json!({}))));
    assert!(!window.shows("settings.share.import_failed"));
}

/// 포커스가 없는 창에 그려졌거나 팝업과 파일 선택 창이 덮은 알림은 본 것이 아니다.
#[test]
fn a_notice_is_seen_only_in_the_focused_uncovered_window() {
    type Cover = fn(&mut Window);
    let covers: [(&str, bool, Cover, Cover); 3] = [
        (
            "no focus",
            false,
            |_| {},
            |window| {
                window.h.focused = true;
            },
        ),
        (
            "the file dialog",
            true,
            |window| window.press("settings.share.import_button"),
            |window| window.key(egui::Key::Escape),
        ),
        (
            "the question",
            true,
            |window| {
                window.edit();
                window.press("settings.share.import_button");
            },
            |window| window.key(egui::Key::Escape),
        ),
    ];
    for (what, focused, cover, uncover) in covers {
        let mut window = Window::open();
        window.h.focused = focused;
        cover(&mut window);
        let notices = window.st.share.notices.clone();
        let path = "~/out.toml".to_owned();
        notices.put(ShareDirection::Export, ShareNotice::ExportUnsure { path });
        assert!(window.shows("settings.share.export_unsure"), "{what}");
        notices.start(ShareDirection::Export);
        notices.window_closed();
        assert_eq!(notices.list().len(), 1, "{what}");
        uncover(&mut window);
        window.draw();
        notices.start(ShareDirection::Import);
        assert_eq!(notices.list().len(), 1, "{what}");
        notices.start(ShareDirection::Export);
        assert_eq!(notices.list().len(), 0, "{what}");
    }
}

/// 가져오기를 누른 뒤 파일을 읽을 수 없게 되면 읽지 못한 파일의 화면이 되고 다른 파일만 고를 수 있다. 파일의 잘못이
/// 아닌 이유로 목록을 만들지 못했으면 같은 파일을 다시 읽을 수 있다.
#[test]
fn a_file_lost_after_the_preview_can_be_read_again() {
    let mut window = Window::open();
    let ticket = window.importing();
    window.finish(
        ticket,
        import_failure(json!({ "reason": "file_unreadable" })),
    );
    assert!(window.shows("settings.share.file_open"));
    assert!(!window.shows("settings.share.try_again"));

    let mut window = Window::open();
    window.st.share.read("/tmp/settings.toml".into());
    let ticket = window.ticket();
    window.finish(ticket, import_failure(json!({ "reason": "not_ready" })));
    assert!(window.shows("settings.share.import_not_started"));
    window.press("settings.share.try_again");
    let requests = window.requests();
    assert!(
        matches!(&requests[..], [ShareRequest::Read { from: ImportFrom::File(path), .. }] if path.ends_with("settings.toml")),
        "{requests:?}"
    );
}

/// 단축키 탭의 두 버튼은 이 페이지로 온다. 내보내기는 앞서 무엇을 골랐든 단축키만 고른 채로 열고, 가져오기는 앞서 연
/// 파일 대신 첫 화면을 연다. 파일은 아직 고르지 않는다. L2 검색은 지워 옮겨 간 자리가 목록에 보이게 한다.
#[test]
fn the_shortcuts_tab_leads_to_only_the_shortcuts() {
    let mut window = Window::open();
    window.press("settings.share.export_button");
    window.press_in_shortcuts("settings.share.kb_export_button");
    assert!(window.st.shows_share_page() && window.st.l2_filter.is_empty());
    assert!(window.shows("settings.share.plain_note") && !window.chooses_a_file());
    window.press("settings.share.export_button");
    assert!(window.chooses_a_file());
    window.st.share_proceed(ShareNext::Write(target(false)));
    let requests = window.requests();
    assert!(
        matches!(&requests[..], [ShareRequest::Export { sections, .. }] if sections[..] == [SectionKind::Keybindings]),
        "{requests:?}"
    );

    let mut window = Window::open();
    window.preview();
    window.press_in_shortcuts("settings.share.kb_import_button");
    assert!(window.st.shows_share_page() && window.st.l2_filter.is_empty());
    assert!(window.shows("settings.share.not_included") && !window.chooses_a_file());
}

/// 쓰거나 가져오는 중에 단축키 탭에서 오면 하던 일의 화면을 그대로 보이고, 그 결과도 그대로 받는다.
#[test]
fn coming_from_the_shortcuts_tab_keeps_the_work_in_progress() {
    for button in [
        "settings.share.kb_export_button",
        "settings.share.kb_import_button",
    ] {
        let mut window = Window::open();
        let ticket = window.exporting();
        window.press_in_shortcuts(button);
        assert!(window.shows("settings.share.plain_note"), "{button}");
        assert_eq!(window.st.share.sections.len(), 17, "{button}");
        assert!(window.requests().is_empty());
        window.finish(ticket, ShareResult::Exported(Ok(json!({}))));
        assert_eq!(window.toasts().len(), 1, "{button}");

        let mut window = Window::open();
        let ticket = window.importing();
        window.press_in_shortcuts(button);
        assert!(window.shows("settings.share.import_action"), "{button}");
        assert!(window.requests().is_empty());
        let done = json!({ "sections": [{ "name": "language" }] });
        window.finish(ticket, ShareResult::Imported(Ok(done)));
        assert!(window.shows("settings.share.not_included"), "{button}");
        assert_eq!(window.toasts().len(), 1);
    }
}

/// 파일의 페이지와 Tasty Hub는 일반의 맨 끝에 구분선 하나 뒤에 이 순서로 있다.
#[test]
fn sharing_settings_comes_last_in_general_behind_a_separator() {
    let mut st = SettingsUiState::new();
    let sections = build_l2_sections(&mut st);
    let separated: Vec<usize> = (0..sections.len())
        .filter(|&at| sections[at].separated)
        .collect();
    let first = sections.len() - 2;
    assert_eq!(separated, [first]);
    assert!(matches!(
        [&sections[first].select, &sections[first + 1].select],
        [
            L2Select::General(GeneralSubTab::ImportExport),
            L2Select::General(GeneralSubTab::TastyHub),
        ]
    ));
}
