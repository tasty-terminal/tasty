//! hub 대역으로 목록·작업·업데이트 확인의 상태 전이를 확인한다.

use super::*;
use crate::app::plugins::plugin_glue::hub_fetch::tests::{FakeHub, wait_until};

const ONE: &str = "com.tasty.image";
const TWO: &str = "com.tasty.markdown";
const THREE: &str = "com.tasty.claude";

struct Harness {
    home: tempfile::TempDir,
    ctx: egui::Context,
    plugins: HubPlugins,
    actions: Vec<PluginsAction>,
}

impl Harness {
    fn new(make: impl FnOnce(&std::path::Path) -> FakeHub) -> Self {
        tasty_i18n::init("en");
        let home = tempfile::tempdir().unwrap();
        let hub = make(home.path());
        Self {
            plugins: HubPlugins::with_hub(Arc::new(hub)),
            home,
            ctx: tasty_egui_theme::new_context(),
            actions: Vec::new(),
        }
    }
    fn two() -> Self {
        Self::new(|home| FakeHub::new(home, &[(ONE, "1.10.0"), (TWO, "1.0.0")]))
    }
    /// 도는 읽기와 받기가 끝날 때까지 거둔다.
    fn settle(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            self.plugins.poll(&mut self.actions, &self.ctx);
            let downloads = matches!(
                self.plugins.job.as_ref().map(|job| &job.step),
                Some(Step::Downloading(_))
            );
            if self.plugins.loading.is_none()
                && !downloads
                && !matches!(self.plugins.check, Check::Running(_))
            {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "the worker is stuck");
            tasty_utils::time::sleep(std::time::Duration::from_millis(5));
        }
    }
    fn open(&mut self) {
        self.plugins.load(1, &self.ctx);
        self.settle();
    }
    fn install(&mut self, id: &str) {
        let item = self.plugins.listed(&format!("item-{id}")).expect("listed");
        self.plugins.start(&item, None, &self.ctx);
    }
    fn status(&self) -> Option<String> {
        let text = self.plugins.job.as_ref()?.text();
        Some(match text {
            JobText::None => "question".to_owned(),
            JobText::Downloading => "downloading".to_owned(),
            JobText::Waiting => "waiting".to_owned(),
            JobText::Working(text) => text.to_owned(),
            JobText::Line(_, line) => line,
        })
    }
    /// 받아 둔 폴더의 수.
    fn unpacked(&self) -> usize {
        std::fs::read_dir(self.home.path()).unwrap().count()
    }
    fn wait_until_discarded(&self) {
        wait_until("the unpacked folder stays", || self.unpacked() == 0);
    }
}

#[test]
fn the_list_loads_pages_and_searches() {
    let mut h = Harness::new(|home| {
        FakeHub::new(home, &[(ONE, "1.0.0"), (TWO, "1.0.0"), (THREE, "1.0.0")]).paged(2)
    });
    assert!(matches!(h.plugins.listing, Listing::Closed));
    h.open();
    assert_eq!((h.plugins.page, h.plugins.pages), (1, 2));
    h.plugins.load(2, &h.ctx);
    assert!(matches!(h.plugins.listing, Listing::Loading));
    assert_eq!(h.plugins.pages, 2, "the pager keeps its place");
    h.settle();
    assert!(h.plugins.listed(&format!("item-{THREE}")).is_some());
    h.plugins.searched = "markdown".into();
    h.open();
    assert!(h.plugins.listed(&format!("item-{TWO}")).is_some());
    assert!(h.plugins.listed(&format!("item-{ONE}")).is_none());
    h.plugins.searched = "nothing".into();
    h.open();
    assert!(matches!(&h.plugins.listing, Listing::Ready(page) if page.plugins.is_empty()));
}

#[test]
fn an_unreachable_hub_fails_the_list_and_the_check() {
    let mut h = Harness::new(|_| FakeHub::default());
    h.open();
    assert!(matches!(
        h.plugins.listing,
        Listing::Failed(FetchError::Unreachable)
    ));
    h.plugins.check_updates(&h.ctx);
    h.settle();
    assert!(matches!(
        h.plugins.check,
        Check::Failed(FetchError::Unreachable)
    ));
    let line = h
        .plugins
        .check_line(&InstalledVersions::from([(ONE, "1.0.0")]));
    assert_eq!(
        line.text,
        "Could not check for updates. Tasty Hub is unreachable."
    );
    assert_eq!(line.button, "Try again");
}

/// 하나가 도는 동안에는 다른 것을 시작하지 않고, 받은 것은 App에 넘긴다.
#[test]
fn one_job_at_a_time_goes_from_the_download_to_the_app() {
    let mut h = Harness::two();
    h.open();
    h.install(ONE);
    assert!(h.plugins.busy());
    h.install(TWO);
    h.plugins.drop_idle_job();
    assert_eq!(h.plugins.job.as_ref().unwrap().plugin_id, ONE);
    h.settle();
    let [PluginsAction::HubInstall(install)] = &h.actions[..] else {
        panic!("{:?}", h.actions);
    };
    assert_eq!(install.package.id(), ONE);
    assert!(install.any_tasty, "it fits this Tasty");
    assert_eq!(h.status().as_deref(), Some("waiting"));
    install.progress.answered(AuthResult::Approved);
    assert_eq!(h.status().as_deref(), Some("Installing…"));
    let told = h.plugins.finish_job(None);
    assert_eq!(told, Some((format!("Installed Name {ONE}"), true)));
    assert!(h.plugins.job.is_none());
}

#[test]
fn a_refused_or_failed_job_says_why_and_nothing_else_changes() {
    for (answer, want) in [
        (
            AuthResult::Cancelled,
            "Confirmation canceled. Nothing was installed.",
        ),
        (
            AuthResult::Approved,
            "Could not install the plugin. The plugin file cannot be saved on this computer.",
        ),
    ] {
        let mut h = Harness::two();
        h.open();
        h.install(ONE);
        h.settle();
        let Some(PluginsAction::HubInstall(install)) = h.actions.pop() else {
            panic!("no install");
        };
        install.progress.answered(answer);
        drop(install);
        assert_eq!(h.plugins.finish_job(Some("raw".into())), None);
        assert_eq!(h.status().as_deref(), Some(want));
        assert!(!h.plugins.busy() && !h.plugins.takes_escape());
        h.wait_until_discarded();
    }
}

#[test]
fn a_download_that_does_not_match_is_never_handed_over() {
    let mut h = Harness::new(|home| {
        FakeHub::new(home, &[(ONE, "1.0.0")]).failing(ONE, FetchError::Mismatch)
    });
    h.open();
    h.install(ONE);
    h.settle();
    assert!(h.actions.is_empty());
    let line = h.status().unwrap();
    assert!(line.contains(t("hub.plugins.reason_mismatch")), "{line}");
}

/// 다른 Tasty 버전용이면 받은 뒤에 묻는다. 취소하면 푼 폴더도 지우고, 계속하면 그 사실을 함께 넘긴다.
#[test]
fn a_package_for_another_tasty_asks_before_it_goes_on() {
    let mut h = Harness::new(|home| FakeHub::new(home, &[(ONE, "1.0.0")]).made_for(ONE, "99.0.0"));
    h.open();
    h.install(ONE);
    h.settle();
    assert!(h.actions.is_empty() && h.plugins.takes_escape());
    assert_eq!(h.unpacked(), 1);
    h.plugins.drop_idle_job();
    h.wait_until_discarded();

    h.install(ONE);
    h.settle();
    h.plugins.proceed(&mut h.actions, &h.ctx);
    let [PluginsAction::HubInstall(install)] = &h.actions[..] else {
        panic!("{:?}", h.actions);
    };
    assert!(install.any_tasty);
    // 도는 작업은 질문이 아니라 남는다.
    h.plugins.drop_idle_job();
    assert!(h.plugins.busy());
}

#[test]
fn a_new_list_closes_a_question_but_not_a_running_job() {
    let mut h = Harness::new(|home| FakeHub::new(home, &[(ONE, "1.0.0")]).made_for(ONE, "99.0.0"));
    h.open();
    h.install(ONE);
    h.settle();
    h.open();
    assert!(h.plugins.job.is_none());
    h.install(ONE);
    h.plugins.load(1, &h.ctx);
    assert!(h.plugins.busy());
    h.settle();
}

/// 받는 동안 검색이나 쪽 이동이 행을 가렸으면, 물어야 하는 것과 실패는 버리고 물을 것이 없는 것은 계속한다.
#[test]
fn a_download_whose_row_was_hidden_never_asks_or_fails_later() {
    let hides: [fn(&mut Harness); 2] = [
        |h| {
            h.plugins.query = "nothing".into();
            h.plugins.search(&h.ctx);
        },
        |h| h.plugins.load(2, &h.ctx),
    ];
    let hub =
        |home: &std::path::Path| FakeHub::new(home, &[(ONE, "2.0.0"), (TWO, "1.0.0")]).paged(1);
    for hide in hides {
        for installed in [None, Some("1.0.0")] {
            let run = |make: &dyn Fn(FakeHub) -> FakeHub| {
                let mut h = Harness::new(|home| make(hub(home)));
                h.open();
                let item = h.plugins.listed(&format!("item-{ONE}")).unwrap();
                h.plugins.start(&item, installed, &h.ctx);
                hide(&mut h);
                assert!(h.plugins.busy(), "the download goes on");
                h.settle();
                h
            };
            for h in [
                run(&|hub| hub.made_for(ONE, "99.0.0")),
                run(&|hub| hub.failing(ONE, FetchError::Mismatch)),
            ] {
                assert!(h.plugins.job.is_none() && !h.plugins.takes_escape());
                assert!(h.actions.is_empty(), "{:?}", h.actions);
                h.wait_until_discarded();
            }
            let h = run(&|hub| hub);
            assert!(h.plugins.busy());
            match (&h.actions[..], installed) {
                ([PluginsAction::HubInstall(_)], None)
                | ([PluginsAction::HubUpdate(_)], Some(_)) => {}
                other => panic!("{other:?}"),
            }
        }
    }
}

/// Esc는 자리를 가리지 않으므로 받은 뒤의 경고가 그대로 뜬다.
#[test]
fn escape_during_a_download_does_not_drop_its_question() {
    let mut h = Harness::new(|home| FakeHub::new(home, &[(ONE, "1.0.0")]).made_for(ONE, "99.0.0"));
    h.open();
    h.install(ONE);
    h.plugins.dismiss();
    h.settle();
    assert_eq!(h.status().as_deref(), Some("question"));
    assert!(h.plugins.takes_escape());
}

/// 미인증 플러그인은 목록에도 업데이트 확인에도 나오지 않고, 그것뿐인 쪽은 건너뛴다.
#[test]
fn uncertified_plugins_are_never_shown_or_counted() {
    let mut h = Harness::new(|home| {
        FakeHub::new(home, &[(ONE, "2.0.0"), (TWO, "2.0.0")])
            .paged(1)
            .uncertified(ONE)
    });
    h.open();
    assert_eq!((h.plugins.page, h.plugins.pages), (2, 2));
    assert!(h.plugins.listed(&format!("item-{ONE}")).is_none());
    assert!(h.plugins.listed(&format!("item-{TWO}")).is_some());
    h.plugins.load(1, &h.ctx);
    h.settle();
    assert_eq!(h.plugins.page, 2, "the page that is on screen");
    h.plugins.check_updates(&h.ctx);
    h.settle();
    assert_eq!(h.plugins.update_for(ONE, "1.0.0"), None);
    assert_eq!(h.plugins.update_for(TWO, "1.0.0"), Some("2.0.0"));
}

/// 목록을 본 뒤 hub의 최신이 설치된 것보다 높지 않게 바뀌었으면, 어느 탭에서 눌렀든 묻지 않고 실패로 끝난다.
#[test]
fn an_update_that_is_not_newer_ends_before_any_question() {
    for now in ["1.0.0", "0.9.0"] {
        for from_check in [false, true] {
            let mut h = Harness::new(|home| {
                FakeHub::new(home, &[(ONE, "2.0.0")])
                    .now_at(ONE, now)
                    .made_for(ONE, "99.0.0")
            });
            if from_check {
                h.plugins.check_updates(&h.ctx);
                h.settle();
                h.plugins.start_update(ONE, "1.0.0", &h.ctx);
            } else {
                h.open();
                let item = h.plugins.listed(&format!("item-{ONE}")).unwrap();
                h.plugins.start(&item, Some("1.0.0"), &h.ctx);
            }
            assert!(h.plugins.busy());
            h.settle();
            assert!(h.actions.is_empty(), "{:?}", h.actions);
            assert!(!h.plugins.takes_escape(), "no version warning");
            let want = t_fmt("hub.plugins.update_failed", t("hub.plugins.reason_server"));
            assert_eq!(h.status(), Some(want));
            h.wait_until_discarded();
        }
    }
}

#[test]
fn a_file_of_another_plugin_is_never_handed_over() {
    let mut h =
        Harness::new(|home| FakeHub::new(home, &[(ONE, "1.0.0")]).packed_as(ONE, "org.example.x"));
    h.open();
    h.install(ONE);
    h.settle();
    assert!(h.actions.is_empty());
    let want = t_fmt("hub.plugins.install_failed", t("hub.plugins.reason_server"));
    assert_eq!(h.status(), Some(want));
}

#[test]
fn a_failed_uninstall_asks_again_or_is_told_in_a_toast() {
    let mut h = Harness::two();
    let running = |h: &mut Harness| {
        let progress = HubProgress::new(wake(&h.ctx));
        h.plugins.job = Some(Job {
            change: Change::Uninstall,
            plugin_id: ONE.into(),
            name: "One".into(),
            installed: None,
            hidden: false,
            step: Step::Running(progress.clone()),
        });
        progress
    };
    running(&mut h).answered(AuthResult::Cancelled);
    assert_eq!(h.plugins.finish_job(Some("raw".into())), None);
    assert_eq!(
        h.status().as_deref(),
        Some("Confirmation canceled. Nothing was removed.")
    );
    assert!(h.plugins.takes_escape(), "the question is open again");
    running(&mut h).answered(AuthResult::Approved);
    let told = h.plugins.finish_job(Some("raw".into()));
    assert_eq!(told, Some(("raw".into(), false)));
    assert!(h.plugins.job.is_none());
}

/// 가려진 뒤에 취소된 제거는 질문을 다시 열지 않는다. 인증 뒤의 제거 실패는 가려졌어도 토스트로 알린다.
#[test]
fn a_hidden_uninstall_never_asks_again() {
    for (answer, told) in [
        (AuthResult::Cancelled, None),
        (AuthResult::Approved, Some(("raw".to_owned(), false))),
    ] {
        let mut h = Harness::two();
        let progress = HubProgress::new(wake(&h.ctx));
        h.plugins.job = Some(Job {
            change: Change::Uninstall,
            plugin_id: ONE.into(),
            name: "One".into(),
            installed: None,
            hidden: false,
            step: Step::Running(progress.clone()),
        });
        h.plugins.drop_idle_job();
        assert!(h.plugins.busy(), "the job goes on");
        progress.answered(answer);
        assert_eq!(h.plugins.finish_job(Some("raw".into())), told);
        assert!(h.plugins.job.is_none() && !h.plugins.takes_escape());
    }
}

#[test]
fn a_hidden_install_that_is_refused_or_fails_is_dropped() {
    for answer in [AuthResult::Cancelled, AuthResult::Approved] {
        let mut h = Harness::two();
        h.open();
        h.install(ONE);
        h.settle();
        let Some(PluginsAction::HubInstall(install)) = h.actions.pop() else {
            panic!("no install");
        };
        h.plugins.drop_idle_job();
        assert!(h.plugins.busy(), "the job goes on");
        install.progress.answered(answer);
        drop(install);
        assert_eq!(h.plugins.finish_job(Some("raw".into())), None);
        assert!(h.plugins.job.is_none() && !h.plugins.takes_escape());
        h.wait_until_discarded();
    }
}

#[test]
fn the_check_counts_what_is_newer_and_keeps_it_when_the_next_one_fails() {
    let mut h = Harness::two();
    let installed = InstalledVersions::from([(ONE, "1.9.0"), (TWO, "1.0.0"), ("other", "0.1.0")]);
    let line = h.plugins.check_line(&installed);
    assert!(line.view().status.is_none() && line.enabled);
    h.plugins.check_updates(&h.ctx);
    let line = h.plugins.check_line(&installed);
    assert_eq!((line.text.as_str(), line.enabled), ("Checking…", false));
    h.settle();
    assert_eq!(
        h.plugins.check_line(&installed).text,
        "Updates available: 1"
    );
    assert_eq!(h.plugins.update_for(ONE, "1.9.0"), Some("1.10.0"));
    assert_eq!(h.plugins.update_for(TWO, "1.0.0"), None);
    let current = InstalledVersions::from([(ONE, "1.10.0")]);
    let line = h.plugins.check_line(&current);
    assert_eq!(line.text, "No new versions on Tasty Hub.");
    assert!(!h.plugins.check_line(&InstalledVersions::new()).enabled);

    h.plugins.hub = Arc::new(FakeHub::default());
    h.plugins.check_updates(&h.ctx);
    h.settle();
    assert!(matches!(h.plugins.check, Check::Failed(_)));
    assert_eq!(h.plugins.update_for(ONE, "1.9.0"), Some("1.10.0"));
}

/// 패치만 모자란 것은 맞는 것이라 묻지 않고, 최소 버전으로 거절하지 않게 넘긴다.
#[test]
fn a_package_a_patch_ahead_goes_on_without_a_question() {
    let mut h = Harness::new(|home| FakeHub::new(home, &[(ONE, "2.0.0")]).made_for(ONE, "1.0.1"));
    h.open();
    let item = h.plugins.listed(&format!("item-{ONE}")).unwrap();
    for installed in [None, Some("1.0.0")] {
        h.plugins.job = None;
        h.plugins.start(&item, installed, &h.ctx);
        h.settle();
        let (install, update) = match h.actions.pop() {
            Some(PluginsAction::HubInstall(install)) => (install, false),
            Some(PluginsAction::HubUpdate(install)) => (install, true),
            other => panic!("{other:?}"),
        };
        assert_eq!(update, installed.is_some());
        assert!(install.any_tasty);
    }
}

/// 한 쪽에 하나씩 세 쪽이고 `certified`쪽만 인증된 목록.
fn three_pages(certified: u32) -> Harness {
    Harness::new(|home| {
        let ids = [ONE, TWO, THREE];
        let hub = FakeHub::new(home, &ids.map(|id| (id, "1.0.0"))).paged(1);
        (1..)
            .zip(ids)
            .filter(|(n, _)| *n != certified)
            .fold(hub, |hub, (_, id)| hub.uncertified(id))
    })
}

/// 이전과 다음 버튼이 켜졌는지.
fn steps(h: &Harness) -> (bool, bool) {
    let pager = h.plugins.pager();
    assert_eq!(pager.pages, 3, "the hub's own count stays");
    (pager.previous, pager.next)
}

/// 읽어 보고 빈 것을 안 방향의 버튼은 꺼진다. 새로 찾으면 다시 켜진다.
#[test]
fn the_pager_stops_where_the_rest_is_known_to_be_empty() {
    let mut h = three_pages(1);
    h.open();
    assert_eq!(steps(&h), (false, true), "nothing is read ahead");
    h.plugins.load(2, &h.ctx);
    h.settle();
    assert_eq!((h.plugins.page, steps(&h)), (1, (false, false)));
    h.plugins.query = "Name".into();
    h.plugins.search(&h.ctx);
    h.settle();
    assert_eq!(steps(&h), (false, true), "a new search forgets it");

    let mut h = three_pages(3);
    h.open();
    assert_eq!((h.plugins.page, steps(&h)), (3, (false, false)));

    let mut h = three_pages(3);
    h.plugins.load(3, &h.ctx);
    h.settle();
    assert_eq!(steps(&h), (true, false));
    h.plugins.load(2, &h.ctx);
    h.settle();
    assert_eq!((h.plugins.page, steps(&h)), (3, (false, false)));

    let mut h = three_pages(0);
    h.open();
    assert_eq!((h.plugins.page, steps(&h)), (1, (false, false)));
}

/// 가운데의 빈 쪽을 건너뛴 것으로는 양 끝을 줄이지 않는다.
#[test]
fn a_gap_in_the_middle_does_not_narrow_the_pager() {
    let mut h = Harness::new(|home| {
        FakeHub::new(home, &[(ONE, "1.0.0"), (TWO, "1.0.0"), (THREE, "1.0.0")])
            .paged(1)
            .uncertified(TWO)
    });
    h.open();
    h.plugins.load(2, &h.ctx);
    h.settle();
    assert_eq!((h.plugins.page, steps(&h)), (3, (true, false)));
    h.plugins.load(2, &h.ctx);
    h.settle();
    assert_eq!((h.plugins.page, steps(&h)), (1, (false, true)));
}
