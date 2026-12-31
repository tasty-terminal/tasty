//! 6단계의 흐름. Tasty Hub와 OS 인증은 대역이고, 설치는 임시 홈에 실제로 한다.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::app::plugins::plugin_glue::release_fetch::tests::FakeRelease;
use tasty_host_plugin::install_approval::AuthResult;
use tasty_host_plugin::official::OFFICIAL_PLUGIN_IDS;
use tasty_hub::HubError;
use tasty_ui_widgets::{SetupNotInstalled, SetupPluginMark, SetupPluginsAction};
use tasty_utils::local_path::LocalPathExt as _;

use super::plugins::{HubList, HubStep, Run};
use super::*;
use crate::app::plugins::plugin_glue::hub_fetch::{
    FetchError,
    tests::{FakeHub, wait_until},
};
use crate::view::plugins::ui::text_probe::visible_text_rects;

const BUNDLED: &str = "com.tasty.html";
const ONE: &str = "com.tasty.image";
const TWO: &str = "com.tasty.markdown";

/// OS가 한 번에 물은 플러그인들.
type Asked = Arc<Mutex<Vec<Vec<String>>>>;

struct Wizard {
    home: tempfile::TempDir,
    screen: Screen,
    asked: Asked,
}

fn wake() -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(|| {})
}

impl Wizard {
    /// 동봉 플러그인이 하나 있는 6단계.
    fn new(make: impl FnOnce(&Path) -> FakeHub, answer: AuthResult) -> Self {
        let mut wizard = Self::closed(make, answer);
        wizard.bundle(&[BUNDLED]);
        wizard.choose(SetupPluginsAction::Show);
        wizard
    }

    fn bundle(&mut self, ids: &[&str]) {
        for id in ids {
            let dir = self.home.path().join_local("bundle").join_local(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join_local("tasty-plugin.toml"),
                format!(
                    "manifest_version=1\nid=\"{id}\"\nname=\"HTML\"\nversion=\"1.0.0\"\n\
                 api_version=\"1\"\n[entry]\ntype=\"process\"\ncommand=\"viewer\"\n"
                ),
            )
            .unwrap();
            std::fs::write(dir.join_local("viewer"), "test").unwrap();
        }
        let root = self.home.path().join_local("bundle");
        self.screen.bundle = Some(Bundle::scan(self.home.path().to_owned(), Some(root)).unwrap());
    }

    fn without_bundle(make: impl FnOnce(&Path) -> FakeHub, answer: AuthResult) -> Self {
        let mut wizard = Self::closed(make, answer);
        wizard.choose(SetupPluginsAction::Show);
        wizard
    }

    fn choose(&mut self, action: SetupPluginsAction) {
        self.screen
            .plugins_pressed(action, &egui::Context::default());
        self.settle();
    }

    fn release(&mut self, hub: FakeHub) -> Arc<FakeRelease> {
        let release = Arc::new(FakeRelease {
            hub,
            ..Default::default()
        });
        self.screen.official.release = release.clone();
        release
    }

    fn closed(make: impl FnOnce(&Path) -> FakeHub, answer: AuthResult) -> Self {
        tasty_i18n::init("en");
        let home = tempfile::tempdir().unwrap();
        let mut screen = Screen::new(WizardOrigin::FirstRun, Settings::default());
        let asked = Asked::default();
        let log = asked.clone();
        screen.official = HubStep::new(Arc::new(make(home.path())));
        screen.official.authorize = Arc::new(move |request| {
            let ids = request.packages().keys().cloned().collect();
            log.lock().unwrap().push(ids);
            request.finish(answer.clone())
        });
        screen.bundle = Some(Bundle::scan(home.path().to_owned(), None).unwrap());
        while screen.wizard.step() != SetupStep::Plugins {
            screen.wizard.next();
        }
        screen.enter_plugins(wake());
        let mut wizard = Self {
            home,
            screen,
            asked,
        };
        wizard.settle();
        wizard
    }

    /// 읽기·받기·설치가 모두 끝날 때까지 거둔다.
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(self.screen.advance(None, wake()).is_none());
            let official = &self.screen.official;
            if self.screen.loading.is_none()
                && !matches!(official.list, HubList::Loading(_))
                && !matches!(official.run, Run::Fetching(_))
            {
                return;
            }
            assert!(Instant::now() < deadline, "the worker is stuck");
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
    }

    fn select(&mut self, ids: &[&str]) {
        self.screen.official.selected = ids.iter().map(|id| (*id).to_owned()).collect();
    }

    fn press(&mut self, action: SetupAction) {
        self.screen.action = action;
        self.settle();
    }

    fn asked(&self) -> Vec<Vec<String>> {
        self.asked.lock().unwrap().clone()
    }

    fn installed(&self, id: &str) -> bool {
        let dir = self.home.path().join_local("plugins").join_local(id);
        dir.join_local("tasty-plugin.toml").exists()
    }

    /// 받아서 푼 폴더가 남아 있지 않다.
    fn unpacked_nothing(&self) -> bool {
        std::fs::read_dir(self.home.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .all(|name| !name.to_string_lossy().contains("unpack"))
    }

    fn wait_until_discarded(&self) {
        wait_until("an unpacked folder stays", || self.unpacked_nothing());
    }

    /// 목록의 행마다 id와 표식, 다른 Tasty 버전 줄이 있는지.
    fn marks(&self) -> Vec<(String, SetupPluginMark, bool)> {
        let rows = self.screen.plugin_rows().into_iter();
        rows.map(|row| (row.id, row.mark, row.warning.is_some()))
            .collect()
    }

    /// 목록의 행이 보이는 버전.
    fn version(&self, id: &str) -> String {
        let rows = self.screen.plugin_rows();
        let row = rows.into_iter().find(|row| row.id == id);
        row.expect("listed").version
    }

    fn texts(&mut self) -> String {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        let ctx = tasty_egui_theme::new_context();
        let mut shown = String::new();
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            };
            let mut out = ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| self.screen.draw(ui))
                });
            });
            out.textures_delta.clear();
            let texts = visible_text_rects(&out, rect)
                .into_iter()
                .map(|(text, _)| text);
            shown = texts.collect::<Vec<_>>().join("\n");
        }
        shown
    }
}

fn two(home: &Path) -> FakeHub {
    FakeHub::new(home, &[(ONE, "1.0.0"), (TWO, "1.0.0")])
}

#[test]
fn chosen_and_bundled_plugins_install_with_one_prompt() {
    let mut w = Wizard::new(two, AuthResult::Approved);
    let texts = w.texts();
    // 동봉 플러그인은 고르지 않아도 고른 수에 든다.
    assert!(
        texts.contains("1 selected") && texts.contains("HTML"),
        "{texts}"
    );
    w.select(&[ONE]);
    w.press(SetupAction::Next);
    assert_eq!(w.asked(), [[BUNDLED, ONE]]);
    assert!(w.installed(BUNDLED) && w.installed(ONE) && !w.installed(TWO));
    w.wait_until_discarded();
    assert_eq!(
        w.screen.wizard.step(),
        SetupStep::Plugins,
        "the result stays"
    );
    assert!(w.texts().contains(t("setup.plugins_installed_note")));
    w.press(SetupAction::Next);
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
    let texts = w.texts();
    assert!(texts.contains("2 installed"), "{texts}");
    assert!(!texts.contains(t("setup.install_later")), "{texts}");
    assert_eq!(w.screen.installed_ids().count(), 2);
}

#[test]
fn skipping_still_installs_the_bundled_plugins() {
    let mut w = Wizard::new(two, AuthResult::Approved);
    w.select(&[ONE]);
    w.press(SetupAction::Skip);
    assert_eq!(w.asked(), [[BUNDLED]]);
    assert!(w.installed(BUNDLED) && !w.installed(ONE));
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
    assert!(w.screen.not_installed().is_empty());
}

#[test]
fn an_unreachable_hub_neither_stops_the_bundled_plugins_nor_the_wizard() {
    let mut w = Wizard::new(|_| FakeHub::default(), AuthResult::Approved);
    let text = w.texts();
    assert!(text.contains(t("hub.plugins.load_failed")));
    assert!(text.contains(t("hub.plugins.reason_unreachable")));
    assert!(text.contains(t("setup.plugins_sub")));
    w.press(SetupAction::Next);
    assert_eq!(w.asked(), [[BUNDLED]]);
    assert!(w.installed(BUNDLED));
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
}

#[test]
fn nothing_chosen_and_nothing_bundled_goes_on_without_a_prompt() {
    let mut w = Wizard::without_bundle(two, AuthResult::Approved);
    w.press(SetupAction::Next);
    assert!(w.asked().is_empty());
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
    let texts = w.texts();
    assert!(texts.contains("0 installed") && texts.contains(t("setup.install_later")));
}

#[test]
fn a_file_that_does_not_match_is_left_out_and_named_in_the_summary() {
    let broken = |home: &Path| two(home).failing(TWO, FetchError::Mismatch);
    let mut w = Wizard::new(broken, AuthResult::Approved);
    w.select(&[ONE, TWO]);
    w.press(SetupAction::Next);
    assert_eq!(w.asked(), [[BUNDLED, ONE]]);
    let texts = w.texts();
    assert!(texts.contains("2 installed, 1 not installed."), "{texts}");
    assert!(texts.contains(t("setup.try_again")), "{texts}");
    // 다시 시도는 되지 않은 것만 받는다.
    w.press(SetupAction::Retry);
    assert_eq!(w.asked().len(), 1);
    w.press(SetupAction::Next);
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
    let reason = t("setup.plugin_excluded_mismatch").to_owned();
    assert_eq!(
        w.screen.not_installed(),
        [SetupNotInstalled {
            name: format!("Name {TWO}"),
            reason,
            id_only: false
        }]
    );
    assert!(w.texts().contains("2 installed · 1 not installed"));
}

#[test]
fn when_no_file_arrives_the_system_is_not_asked() {
    let broken = |home: &Path| two(home).failing(ONE, FetchError::Unreachable);
    let mut w = Wizard::without_bundle(broken, AuthResult::Approved);
    w.select(&[ONE]);
    w.press(SetupAction::Next);
    assert!(w.asked().is_empty());
    let texts = w.texts();
    assert!(
        texts.contains(t("plugin_auth.nothing_installed")),
        "{texts}"
    );
    assert!(
        texts.contains(t("hub.plugins.reason_unreachable")),
        "{texts}"
    );
}

#[test]
fn a_refused_prompt_can_be_asked_again_or_passed_with_its_reason() {
    let mut w = Wizard::new(two, AuthResult::Cancelled);
    w.select(&[ONE]);
    w.press(SetupAction::Next);
    assert!(w.texts().contains(t("plugin_auth.canceled")));
    w.press(SetupAction::Next);
    assert_eq!(w.asked(), [[BUNDLED, ONE], [BUNDLED, ONE]]);
    assert!(!w.installed(BUNDLED) && !w.installed(ONE));
    w.press(SetupAction::Skip);
    assert_eq!(w.asked().len(), 2, "passing on does not ask again");
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
    let reason = t("plugin_auth.canceled").to_owned();
    assert_eq!(
        w.screen.not_installed(),
        [
            SetupNotInstalled {
                name: "HTML".into(),
                reason: reason.clone(),
                id_only: false
            },
            SetupNotInstalled {
                name: format!("Name {ONE}"),
                reason,
                id_only: false
            }
        ]
    );
}

/// 받은 뒤에 한 번 묻는다. 취소하면 푼 것을 지우고 목록으로 돌아가며, 계속하면 그대로 설치한다.
#[test]
fn plugins_for_another_tasty_ask_once_before_the_prompt() {
    let newer = |home: &Path| two(home).made_for(ONE, "99.0.0").made_for(TWO, "99.0.0");
    let mut w = Wizard::new(newer, AuthResult::Approved);
    w.select(&[ONE, TWO]);
    w.press(SetupAction::Next);
    assert!(w.screen.warns());
    let texts = w.texts();
    assert!(
        texts.contains(&format!("Name {ONE}, Name {TWO}")),
        "{texts}"
    );
    assert!(!w.unpacked_nothing());
    w.press(SetupAction::Skip);
    assert!(w.asked().is_empty(), "only the warning can be answered");
    w.screen.escape();
    w.settle();
    assert!(matches!(w.screen.official.run, Run::Rest));
    w.wait_until_discarded();

    w.press(SetupAction::Next);
    w.press(SetupAction::WarningGo);
    assert_eq!(w.asked(), [[BUNDLED, ONE, TWO]]);
    assert!(w.installed(ONE) && w.installed(TWO));
}

/// 받은 뒤 묻는 동안 폴더가 바뀐 것은 빼고 나머지만 한 묶음으로 묻는다.
#[test]
fn a_plugin_changed_after_the_download_is_left_out_of_the_batch() {
    let newer = |home: &Path| two(home).made_for(ONE, "99.0.0");
    let mut w = Wizard::new(newer, AuthResult::Approved);
    w.select(&[ONE, TWO]);
    w.press(SetupAction::Next);
    assert!(w.screen.warns());
    let dir = w.screen.official.received[TWO].package.dir();
    std::fs::write(dir.join_local("unused"), "changed").unwrap();
    w.press(SetupAction::WarningGo);
    assert_eq!(w.asked(), [[BUNDLED, ONE]]);
    assert!(w.installed(BUNDLED) && w.installed(ONE) && !w.installed(TWO));
    let names: Vec<_> = w
        .screen
        .not_installed()
        .into_iter()
        .map(|it| it.name)
        .collect();
    assert_eq!(names, [format!("Name {TWO}")]);
}

/// 경고에는 다른 버전용인 것만 나온다. hub에서 받은 것은 맞는 것도 최소 버전으로 거절하지 않고, 동봉본은 그대로다.
#[test]
fn the_minimum_version_is_lifted_only_for_what_came_from_the_hub() {
    let newer = |home: &Path| two(home).made_for(ONE, "99.0.0");
    let mut w = Wizard::new(newer, AuthResult::Approved);
    w.select(&[ONE, TWO]);
    w.press(SetupAction::Next);
    let texts = w.texts();
    assert!(
        !texts.contains(&format!("Name {ONE}, Name {TWO}")),
        "{texts}"
    );
    w.press(SetupAction::WarningGo);
    assert!(w.installed(ONE) && w.installed(TWO));
    let mut accepted = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(w.home.path().join_local("plugin-approvals")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|it| it == "json") {
            let bytes = std::fs::read(path).unwrap();
            let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let id = record["plugin_id"].as_str().unwrap().to_owned();
            accepted.insert(id, record["any_tasty"].as_bool().unwrap());
        }
    }
    let want = [(BUNDLED, false), (ONE, true), (TWO, true)];
    assert_eq!(accepted, want.map(|(id, any)| (id.to_owned(), any)).into());
}

/// 패치만 모자란 것은 묻지 않고 설치하고, 다음 실행에서도 읽는다.
#[test]
fn a_plugin_a_patch_ahead_installs_without_the_warning() {
    let ahead = |home: &Path| two(home).made_for(ONE, "1.0.1");
    let mut w = Wizard::new(ahead, AuthResult::Approved);
    w.select(&[ONE]);
    w.press(SetupAction::Next);
    assert!(!w.screen.warns());
    assert_eq!(w.asked(), [[BUNDLED, ONE]]);
    let dir = w.home.path().join_local("plugins").join_local(ONE);
    let loaded = tasty_host_plugin::install_approval::record::load_installed(&dir);
    assert_eq!(loaded.unwrap().id, ONE);
}

/// 동봉본은 hub에 더 높은 버전이 있어도 동봉본의 버전을, 받은 것은 받은 파일의 버전을 보인다.
#[test]
fn a_row_shows_the_version_that_is_installed() {
    let hub = |home: &Path| {
        FakeHub::new(home, &[(BUNDLED, "1.1.0"), (ONE, "1.0.0"), (TWO, "1.0.0")])
            .now_at(ONE, "1.2.0")
            .now_at(TWO, "1.2.0")
    };
    let mut w = Wizard::new(hub, AuthResult::Approved);
    assert_eq!(
        (w.version(BUNDLED), w.version(ONE)),
        ("1.0.0".into(), "1.0.0".into())
    );
    w.select(&[ONE]);
    w.press(SetupAction::Next);
    assert!(w.installed(BUNDLED) && w.installed(ONE));
    assert_eq!(
        (w.version(BUNDLED), w.version(ONE)),
        ("1.0.0".into(), "1.2.0".into())
    );
    assert_eq!(w.version(TWO), "1.0.0", "it is not received yet");
}

/// 마법사 전에 설치돼 있던 것은 설치본의 버전이고, 읽지 못하면 hub의 버전으로 채우지 않는다.
#[test]
fn a_plugin_that_was_there_shows_its_own_version() {
    let hub = |home: &Path| {
        let manifest = format!(
            "manifest_version=1\nid=\"{ONE}\"\nname=\"One\"\nversion=\"0.9.0\"\n\
             api_version=\"1\"\n[entry]\ntype=\"process\"\ncommand=\"viewer\"\n"
        );
        for (id, text) in [(ONE, manifest.as_str()), (TWO, "broken")] {
            let dir = home.join_local("plugins").join_local(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join_local("tasty-plugin.toml"), text).unwrap();
        }
        two(home)
    };
    let w = Wizard::without_bundle(hub, AuthResult::Approved);
    assert_eq!(
        (w.version(ONE), w.version(TWO)),
        ("0.9.0".into(), String::new())
    );
    assert!(
        w.marks()
            .iter()
            .all(|(_, mark, _)| *mark == SetupPluginMark::Done)
    );
}

/// 취소 버튼은 경고가 열린 첫 프레임에만 포커스를 받는다. 다시 열리면 다시 받는다.
#[test]
fn the_warning_focuses_cancel_once_each_time_it_opens() {
    let newer = |home: &Path| two(home).made_for(ONE, "99.0.0");
    let mut w = Wizard::new(newer, AuthResult::Approved);
    w.select(&[ONE]);
    for _ in 0..2 {
        w.press(SetupAction::Next);
        let focus: Vec<_> = (0..3).map(|_| w.screen.warning_focus_for_test()).collect();
        assert_eq!(focus, [Some(true), Some(false), Some(false)]);
        w.press(SetupAction::WarningCancel);
        assert_eq!(w.screen.warning_focus_for_test(), None);
    }
}

/// 작업 스레드가 묶음을 가져간 동안에도 동봉 행과 받은 행이 그대로다.
#[test]
fn the_rows_stay_while_the_system_asks_and_the_files_are_copied() {
    // 동봉 플러그인이 목록에 있을 때와 없을 때.
    for listed in [false, true] {
        let hub = move |home: &Path| {
            let mut plugins = vec![(ONE, "1.0.0"), (TWO, "1.0.0")];
            if listed {
                plugins.push((BUNDLED, "1.0.0"));
            }
            FakeHub::new(home, &plugins)
                .made_for(ONE, "99.0.0")
                .now_at(ONE, "1.2.0")
        };
        let mut w = Wizard::new(hub, AuthResult::Approved);
        let (asked_tx, asked) = std::sync::mpsc::channel();
        let (answer, answered) = std::sync::mpsc::channel::<()>();
        let answered = Mutex::new(answered);
        w.screen.official.authorize = Arc::new(move |request| {
            asked_tx.send(()).unwrap();
            let waited = answered
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(30));
            waited.expect("the test answers");
            request.finish(AuthResult::Approved)
        });
        w.select(&[ONE]);
        w.press(SetupAction::Next);
        w.screen.plugins_action(SetupAction::WarningGo, wake());
        asked.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(w.screen.bundle.is_none(), "the worker has it");
        let unchosen = SetupPluginMark::Choice {
            checked: false,
            enabled: false,
        };
        let want = [
            (ONE.to_owned(), SetupPluginMark::Done, true),
            (TWO.to_owned(), unchosen, false),
            (BUNDLED.to_owned(), SetupPluginMark::Fixed, false),
        ];
        assert_eq!(w.marks(), want);
        assert_eq!(w.version(ONE), "1.2.0");
        assert!(w.texts().contains("HTML") || listed);
        w.screen.loading.as_mut().expect("still running").0 = PluginJob::Install;
        assert_eq!(w.marks(), want);
        answer.send(()).unwrap();
        w.settle();
        assert!(w.screen.official.moved.is_none());
        let marks = w.marks();
        assert_eq!(marks[0].1, SetupPluginMark::Done);
        assert_eq!(marks[2].1, SetupPluginMark::Done);
    }
}

/// 미인증 플러그인은 마법사의 목록에도 없다.
#[test]
fn uncertified_plugins_are_not_offered() {
    let hub = |home: &Path| two(home).paged(1).uncertified(ONE);
    let w = Wizard::without_bundle(hub, AuthResult::Approved);
    let ids: Vec<_> = w.marks().into_iter().map(|(id, ..)| id).collect();
    assert_eq!(ids, [TWO]);
}

#[test]
fn entering_does_not_connect_and_get_all_disappears_when_nothing_is_missing() {
    let hub = FakeHub::default();
    let reads = hub.reads();
    let mut w = Wizard::closed(|_| hub, AuthResult::Approved);
    let release = w.release(two(w.home.path()));
    w.screen.enter_plugins(wake());
    w.settle();
    let text = w.texts();
    assert!(
        text.contains(t("setup.plugins_intro")) && text.contains(t("setup.plugins_show")),
        "{text}"
    );
    assert_eq!(
        text.contains(t("setup.plugins_get_all")),
        tasty_hub::current_platform().is_some(),
        "{text}"
    );
    assert_eq!(
        text.contains(t("setup.plugins_get_all_note")),
        w.screen.can_get_all(),
        "{text}"
    );
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        release
            .hub
            .reads()
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    w.bundle(OFFICIAL_PLUGIN_IDS);
    let text = w.texts();
    assert!(
        text.contains(t("setup.plugins_show")) && !text.contains(t("setup.plugins_get_all")),
        "{text}"
    );
    assert!(!text.contains(t("setup.plugins_get_all_note")));
    assert!(!w.screen.next_installs());
    w.screen.bundle = Some(Bundle::scan(w.home.path().to_owned(), None).unwrap());
    let bundle = w.screen.bundle.as_mut().unwrap();
    bundle
        .before
        .extend(OFFICIAL_PLUGIN_IDS.iter().map(|id| (id.to_string(), None)));
    let text = w.texts();
    assert!(!text.contains(t("setup.plugins_get_all")));
    assert!(!text.contains(t("setup.plugins_get_all_note")));
}

#[test]
fn get_all_skips_unknown_bundled_and_installed_and_asks_once() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    w.bundle(&[BUNDLED]);
    w.screen
        .bundle
        .as_mut()
        .unwrap()
        .before
        .insert(TWO.into(), None);
    let release = w.release(FakeHub::new(
        w.home.path(),
        &[(BUNDLED, "2"), (ONE, "1.0.0"), (TWO, "2"), ("other", "1")],
    ));
    w.choose(SetupPluginsAction::GetAll);
    assert_eq!(*release.fetched.lock().unwrap(), [ONE]);
    assert_eq!(w.asked(), [[BUNDLED, ONE]]);
    assert!(w.installed(BUNDLED) && w.installed(ONE));
    let dir = w.home.path().join_local("plugins").join_local(ONE);
    assert_eq!(
        tasty_host_plugin::install_approval::record::load_installed(&dir)
            .unwrap()
            .id,
        ONE
    );
    assert!(w.texts().contains(t("setup.plugins_installed_note")));
}

#[test]
fn release_list_failure_retries_the_release_or_allows_leaving() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    let release = w.release(FakeHub::default());
    w.choose(SetupPluginsAction::GetAll);
    let text = w.texts();
    assert!(text.contains(t("setup.plugins_release_unreachable")));
    assert!(!text.contains(t("hub.plugins.reason_unreachable")));
    w.choose(SetupPluginsAction::Retry);
    assert_eq!(
        release
            .hub
            .reads()
            .load(std::sync::atomic::Ordering::SeqCst),
        2
    );
    w.press(SetupAction::Back);
    w.press(SetupAction::Next);
    assert!(matches!(w.screen.official.list, HubList::Closed));
    assert!(w.texts().contains(t("setup.plugins_sub")));
    w.release(FakeHub::new(w.home.path(), &[("unknown", "1")]));
    w.choose(SetupPluginsAction::GetAll);
    let text = w.texts();
    assert!(text.contains(t("setup.plugins_release_nothing")), "{text}");
    assert!(text.contains(t("setup.plugins_show")));
    for key in [
        "setup.try_again",
        "setup.install_later",
        "setup.plugins_sub",
    ] {
        assert!(!text.contains(t(key)), "{text}");
    }
    w.press(SetupAction::Back);
    w.press(SetupAction::Next);
    assert!(matches!(w.screen.official.list, HubList::NothingToGet));
    w.press(SetupAction::Next);
    assert!(w.asked().is_empty());
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
}

#[test]
fn release_list_errors_show_the_github_reason_without_the_hub_subtitle() {
    for (error, key) in [
        (
            (|| HubError::Unreachable("dns".into())) as fn() -> HubError,
            "setup.plugins_release_unreachable",
        ),
        (
            || HubError::Timeout("slow".into()),
            "setup.plugins_release_timeout",
        ),
        (
            || HubError::Server("503".into()),
            "setup.plugins_release_server",
        ),
    ] {
        let mut w = Wizard::closed(two, AuthResult::Approved);
        w.screen.official.release = Arc::new(FakeRelease {
            list_error: Some(error),
            ..Default::default()
        });
        w.choose(SetupPluginsAction::GetAll);
        let text = w.texts();
        for expected in [
            key,
            "hub.plugins.load_failed",
            "setup.try_again",
            "setup.install_later",
            "setup.next",
        ] {
            assert!(text.contains(t(expected)), "{expected}: {text}");
        }
        assert!(!text.contains(t("setup.plugins_sub")), "{text}");
    }
}

#[test]
fn an_empty_release_can_switch_to_the_hub() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    w.release(FakeHub::new(w.home.path(), &[]));
    w.choose(SetupPluginsAction::GetAll);
    assert!(matches!(w.screen.official.list, HubList::NothingToGet));
    w.choose(SetupPluginsAction::Show);
    assert_eq!(w.marks().len(), 2);
    assert!(w.texts().contains(t("setup.plugins_sub")));
}

#[test]
fn release_rows_only_have_ids_until_the_packages_arrive() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    let gate = Arc::new(std::sync::Barrier::new(2));
    w.release(two(w.home.path()).held_by(gate.clone()));
    w.screen
        .plugins_pressed(SetupPluginsAction::GetAll, &egui::Context::default());
    let deadline = Instant::now() + Duration::from_secs(30);
    while matches!(w.screen.official.list, HubList::Loading(_)) {
        assert!(w.screen.advance(None, wake()).is_none());
        assert!(Instant::now() < deadline);
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
    let rows = w.screen.plugin_rows();
    gate.wait();
    gate.wait();
    w.settle();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].mark, SetupPluginMark::Running);
    assert_eq!(
        rows[1].mark,
        SetupPluginMark::Choice {
            checked: true,
            enabled: false
        }
    );
    for row in rows {
        assert!(row.id_only && row.id == row.name && row.detail.is_empty());
        assert!(row.tag.is_none() && row.warning.is_none());
    }
}

#[test]
fn a_release_timeout_keeps_the_id_and_reason_in_the_row_and_summary() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    w.release(two(w.home.path()).failing(TWO, FetchError::Timeout));
    w.choose(SetupPluginsAction::GetAll);
    let reason = tasty_i18n::t_fmt(
        "setup.plugin_download_failed",
        t("setup.plugins_release_timeout"),
    );
    let rows = w.screen.plugin_rows();
    assert!(!rows[0].id_only);
    assert_eq!(rows[0].name, ONE);
    assert!(rows[1].id_only);
    assert_eq!(rows[1].mark, SetupPluginMark::LeftOut);
    assert_eq!(rows[1].detail, reason);
    w.press(SetupAction::Next);
    assert_eq!(
        w.screen.not_installed(),
        [SetupNotInstalled {
            name: TWO.into(),
            reason,
            id_only: true
        }]
    );
}

#[test]
fn partial_release_retries_only_the_failed_file() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    let release = w.release(two(w.home.path()).failing(TWO, FetchError::Unreachable));
    w.choose(SetupPluginsAction::GetAll);
    assert_eq!(w.asked(), [[ONE]]);
    let texts = w.texts();
    assert!(texts.contains("1 installed, 1 not installed."), "{texts}");
    w.press(SetupAction::Retry);
    assert_eq!(*release.fetched.lock().unwrap(), [ONE, TWO, TWO]);
    assert_eq!(w.asked(), [[ONE]]);
    w.press(SetupAction::Next);
    assert_eq!(w.screen.not_installed()[0].name, TWO);
}

#[test]
fn failed_release_downloads_without_bundled_plugins_skip_approval() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    w.release(
        two(w.home.path())
            .failing(ONE, FetchError::Server)
            .failing(TWO, FetchError::Unreachable),
    );
    w.choose(SetupPluginsAction::GetAll);
    assert!(w.asked().is_empty());
    assert!(w.texts().contains(t("plugin_auth.nothing_installed")));
    w.press(SetupAction::Next);
    assert_eq!(w.screen.wizard.step(), SetupStep::Done);
}

#[test]
fn leaving_while_reading_drops_the_release_list_even_if_it_just_arrived() {
    for action in [SetupAction::Next, SetupAction::Back] {
        let mut w = Wizard::closed(two, AuthResult::Approved);
        let release = w.release(two(w.home.path()));
        let (tx, rx) = std::sync::mpsc::channel();
        w.screen.official.source = plugins::Source::Release;
        w.screen.official.list = HubList::Loading(rx);
        let list = || {
            Ok(plugins::Listed::Release(
                "v1.0.0".into(),
                vec![tasty_hub::ReleasePlugin {
                    id: ONE.into(),
                    version: "1".into(),
                    file: format!("item-{ONE}.tar.gz"),
                }],
            ))
        };
        if action == SetupAction::Next {
            tx.send(list()).unwrap();
        }
        w.press(action);
        assert!(tx.send(list()).is_err());
        assert!(release.fetched.lock().unwrap().is_empty());
        assert!(w.asked().is_empty());
    }
}

#[test]
fn get_all_warns_once_before_asking_for_the_whole_batch() {
    let mut w = Wizard::closed(two, AuthResult::Approved);
    w.bundle(&[BUNDLED]);
    w.release(
        two(w.home.path())
            .made_for(ONE, "1.1.0")
            .made_for(TWO, "2.0.0"),
    );
    w.choose(SetupPluginsAction::GetAll);
    assert!(w.screen.warns() && w.asked().is_empty());
    assert!(w.texts().contains(&format!("{ONE}, {TWO}")));
    w.press(SetupAction::WarningGo);
    assert_eq!(w.asked(), [[BUNDLED, ONE, TWO]]);
}
