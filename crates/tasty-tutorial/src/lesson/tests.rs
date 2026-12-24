use super::layout::{ItemKind, list_height};
use super::*;
use crate::overlay::{OverlayLayout, TutorialAction};
use crate::{
    CheckFailure, CheckState, ChoiceMove, MasterState, NetworkObservation, NetworkRole,
    PracticeContext, Reading, RemoteAnswer, Requirement, RunObservation, RunState,
    RunnerObservation, SetupError, TutorialRuntime, all_topics,
};
use std::collections::HashMap;
use tasty_type_appearance::theme::Theme;
use tasty_utils::local_path::LocalPathExt as _;

const WINDOW: egui::Vec2 = egui::vec2(1200.0, 800.0);
const BOUNDS: CardBounds = CardBounds {
    width: 1168.0,
    height: 768.0,
};

fn catalog(code: &str) -> HashMap<String, String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join_local(format!("../../lang/{code}.toml"));
    let doc: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut table = HashMap::new();
    tasty_i18n::flatten_catalog_toml("", &doc, &mut table);
    table
}

fn profile(name: &str, inactive: bool) -> AttachProfile {
    AttachProfile {
        name: name.into(),
        label: "office".into(),
        target: format!("mina@{name}:22"),
        inactive,
    }
}

fn profiles(count: usize) -> Reading<Vec<AttachProfile>> {
    Reading::Ready(
        (0..count)
            .map(|at| profile(&format!("host-{at}"), at == 1))
            .collect(),
    )
}

/// 상태마다 하나씩 만든 카드 전부.
fn every_card(tr: Translate<'_>) -> Vec<LessonCard> {
    let topic = all_topics().iter().find(|topic| topic.id == "network");
    let branches = topic.expect("network topic").branches;
    let mut cards = vec![
        LessonCard::situation(tr, branches, None),
        LessonCard::situation(tr, branches, Some(1)),
    ];
    for state in [
        Reading::Loading,
        Reading::Unavailable("no graph".into()),
        Reading::Ready(MasterState::Configured),
        Reading::Ready(MasterState::NotMaster),
        Reading::Ready(MasterState::NoConnectedNode),
    ] {
        cards.push(LessonCard::find(tr, (1, 8), &state));
    }
    let failures = [
        CheckFailure::NotMaster,
        CheckFailure::NoConnectedNode,
        CheckFailure::OldVersion,
        CheckFailure::Unreachable("no route to host ".repeat(30)),
        CheckFailure::TimedOut { secs: 20 },
    ];
    let checks = [
        CheckState::Idle,
        CheckState::Running,
        CheckState::Succeeded {
            connected: vec!["desk".into()],
        },
    ]
    .into_iter()
    .chain(failures.map(CheckState::Failed));
    for check in checks {
        cards.push(LessonCard::profile(
            tr,
            (2, 8),
            &ProfileState {
                profiles: &profiles(9),
                selected: Some("host-2"),
                check: &check,
            },
        ));
    }
    for listed in [Reading::Loading, profiles(0)] {
        cards.push(LessonCard::profile(
            tr,
            (2, 8),
            &ProfileState {
                profiles: &listed,
                selected: None,
                check: &CheckState::Idle,
            },
        ));
    }
    for master in [None, Some("studio-master")] {
        for state in [
            PrepareState::Idle,
            PrepareState::Creating,
            PrepareState::Connecting,
            PrepareState::Open,
            PrepareState::Failed(SetupError::CheckEnded),
            PrepareState::Failed(SetupError::TargetChanged),
            PrepareState::Failed(SetupError::AlreadyOpen),
            PrepareState::Failed(SetupError::NoAnswer),
            PrepareState::Failed(SetupError::Other(Some("disk full".into()))),
            PrepareState::Failed(SetupError::Other(None)),
        ] {
            cards.push(LessonCard::prepare(tr, (3, 8), master, &state));
        }
    }
    for command in [
        CommandStep::Connection,
        CommandStep::Register,
        CommandStep::Role,
        CommandStep::Configure,
        CommandStep::Runner,
        CommandStep::Hand,
        CommandStep::Where,
    ] {
        for state in [
            CommandState::Reading,
            CommandState::Waiting,
            CommandState::Done,
            CommandState::RanOn("render-machine-in-the-second-floor-east-wing".into()),
            CommandState::RanOnMaster,
            CommandState::RunFailed,
            CommandState::Unreadable("the connection to the host was lost".into()),
        ] {
            for handout in [
                Handout::Withheld,
                Handout::Offered { waiting_tasks: 0 },
                Handout::Offered { waiting_tasks: 1 },
                Handout::Offered { waiting_tasks: 3 },
            ] {
                cards.push(LessonCard::command(
                    tr,
                    (5, 8),
                    command,
                    CommandShell::WindowsPowerShell,
                    &state,
                    handout,
                ));
            }
        }
    }
    for (at, scene) in [Scene::Center, Scene::Join, Scene::Hand, Scene::Result]
        .into_iter()
        .enumerate()
    {
        cards.push(LessonCard::picture(tr, (at + 1, 4), scene));
    }
    cards
}

/// 카드에 보이는 글 전부.
fn words(card: &LessonCard) -> Vec<String> {
    let mut out = vec![card.title.clone(), card.body.clone()];
    for block in &card.blocks {
        match block {
            Block::Choices(rows) => {
                out.extend(rows.iter().flat_map(|r| [r.title.clone(), r.desc.clone()]));
            }
            Block::Profiles(_) => {}
            Block::Notice(_, text)
            | Block::Message(text, _)
            | Block::Command(text, _)
            | Block::Line(text) => out.push(text.clone()),
        }
    }
    if let Some(status) = &card.status {
        out.push(match &status.name {
            Some((slot, name)) => {
                let slot = format!("{{{slot}}}");
                assert!(status.text.contains(&slot), "{}: {slot}", status.text);
                status.text.replace(&slot, name)
            }
            None => status.text.clone(),
        });
        out.extend(status.detail.clone());
    }
    out
}

/// Given 내장 언어의 번역 파일, When 모든 상태의 카드를 만들면, Then 쓰는 키가 모두 있고 채우지 않은 자리가 없다.
#[test]
fn every_state_reads_existing_copy_in_every_language() {
    for code in tasty_i18n::BUILTIN_CODES {
        let table = catalog(code);
        let tr = |key: &str| {
            table
                .get(key)
                .unwrap_or_else(|| panic!("{code}: {key}"))
                .clone()
        };
        for card in every_card(&tr) {
            for text in words(&card) {
                for slot in ["{name}", "{profile}", "{secs}", "{n}", "{machine}", "{}"] {
                    assert!(!text.contains(slot), "{code}: {text}");
                }
            }
        }
    }
}

/// Given 작은 창과 큰 창, When 모든 카드를 배치하면, Then 카드가 창 안에 들고 버튼과 상태 줄이 밀려나지 않는다.
#[test]
fn cards_fit_the_window_in_every_language() {
    let theme = tasty_themes::mocha_fallback();
    for code in tasty_i18n::BUILTIN_CODES {
        let table = catalog(code);
        let cards = every_card(&|key| table[key].clone());
        for bounds in [
            BOUNDS,
            CardBounds {
                width: 288.0,
                height: 288.0,
            },
        ] {
            in_ui(|ui| {
                for card in &cards {
                    let layout = LessonLayout::new(ui, &theme, card, bounds);
                    assert!(
                        layout.size.x <= bounds.width && layout.size.y <= bounds.height,
                        "{code} {bounds:?} {:?}: {}",
                        layout.size,
                        card.title
                    );
                    for slot in &layout.buttons {
                        assert!(slot.rect.left() >= 0.0, "{code}: {}", slot.label);
                        assert!(slot.rect.right() <= layout.inner.x + 0.5, "{code}");
                    }
                }
            });
        }
    }
}

fn in_ui(mut draw: impl FnMut(&mut egui::Ui)) {
    let ctx = tasty_egui_theme::new_context();
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| draw(ui));
    })
    .textures_delta
    .clear();
}

/// 목록 하나만 스크롤한다: 넉넉하면 최대 높이까지, 짧으면 두 행까지 줄고, 더 짧으면 목록을 펴고 가운데가 스크롤한다.
#[test]
fn only_one_part_of_the_profile_card_scrolls() {
    let theme = tasty_themes::mocha_fallback();
    let table = catalog("en");
    let card = LessonCard::profile(
        &|key| table[key].clone(),
        (2, 8),
        &ProfileState {
            profiles: &profiles(9),
            selected: None,
            check: &CheckState::Idle,
        },
    );
    let mut seen = [0; 3];
    in_ui(|ui| {
        for height in (120..800).step_by(4) {
            let bounds = CardBounds {
                width: 1168.0,
                height: height as f32,
            };
            let layout = LessonLayout::new(ui, &theme, &card, bounds);
            let (rows, view) = layout
                .middle
                .iter()
                .find_map(|item| match &item.kind {
                    ItemKind::Rows { rows, view } => Some((rows, *view)),
                    _ => None,
                })
                .expect("rows");
            let full = list_height(&theme, rows);
            let most =
                theme.tutorial_profile_list_max_height().value() - theme.spacing_xs.value() * 2.0;
            let middle_scrolls = layout.middle_height > layout.middle_view;
            let list_scrolls = view < full;
            assert!(!(middle_scrolls && list_scrolls), "{height}");
            assert!(
                list_scrolls || middle_scrolls,
                "{height}: 아홉 행은 다 보이지 않는다"
            );
            if list_scrolls {
                assert!(view >= list_height(&theme, &rows[..2]) && view <= most);
            }
            seen[usize::from(list_scrolls) + usize::from(list_scrolls && view < most)] += 1;
        }
    });
    assert!(seen.iter().all(|count| *count > 0), "{seen:?}");
}

/// 실제 튜토리얼을 키와 포인터로 진행하는 판.
struct Bench {
    ctx: egui::Context,
    theme: Theme,
    tutorial: TutorialRuntime,
    table: HashMap<String, String>,
    window: egui::Vec2,
    time: f64,
    copied: Vec<String>,
    shapes: Vec<egui::Shape>,
}

impl Bench {
    fn start() -> Self {
        tasty_i18n::init("en");
        let ctx = tasty_egui_theme::new_context();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut tutorial = TutorialRuntime::default();
        let topic = all_topics()
            .iter()
            .position(|topic| topic.id == "network")
            .expect("network topic");
        tutorial.request_start(topic);
        tutorial.start_pending();
        let mut bench = Self {
            ctx,
            theme: tasty_themes::mocha_fallback(),
            tutorial,
            table: catalog("en"),
            window: WINDOW,
            time: 0.0,
            copied: Vec::new(),
            shapes: Vec::new(),
        };
        bench.settle();
        bench
    }

    fn pass(&mut self, events: Vec<egui::Event>) -> TutorialAction {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, self.window);
        let mut content = screen;
        content.min.x += 200.0;
        let mut action = TutorialAction::None;
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.time += 0.05;
        let (tutorial, theme) = (&mut self.tutorial, &self.theme);
        let mut out = self.ctx.run_pass(input, |ctx| {
            let layout = OverlayLayout {
                content,
                sidebar: [Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 700.0),
                    egui::vec2(200.0, 28.0),
                )); 4],
                categories_enabled: false,
                pane: Some(content),
                surface: Some(content),
                in_workspace: true,
                keyboard_focus: tutorial.keyboard_focus,
            };
            action = tutorial.draw(ctx, theme, layout, |_| None);
        });
        out.textures_delta.clear();
        for command in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text.clone());
            }
        }
        self.shapes = out
            .shapes
            .into_iter()
            .map(|clipped| clipped.shape)
            .collect();
        action
    }

    /// 새 Area는 첫 패스에 크기만 재므로 몇 번 그린다.
    fn settle(&mut self) {
        for _ in 0..3 {
            self.pass(Vec::new());
        }
    }

    fn key(&mut self, key: egui::Key) -> TutorialAction {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let action = self.pass(vec![event(true)]);
        let released = self.pass(vec![event(false)]);
        self.settle();
        if matches!(action, TutorialAction::None) {
            released
        } else {
            action
        }
    }

    fn click(&mut self, at: egui::Pos2) -> TutorialAction {
        let event = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(at)]);
        self.pass(vec![event(true)]);
        let action = self.pass(vec![event(false)]);
        self.settle();
        action
    }

    fn text(&self, key: &str) -> String {
        self.table[key].clone()
    }

    /// 화면에 그린 글과 그 자리.
    fn drawn(&self) -> Vec<(String, egui::Rect)> {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) => {
                    let rect = text.visual_bounding_rect();
                    out.push((text.galley.text().replace('\u{a0}', " "), rect));
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        self.shapes
            .iter()
            .for_each(|shape| collect(shape, &mut out));
        out
    }

    fn shows(&self, text: &str) -> bool {
        self.drawn().iter().any(|(drawn, _)| drawn == text)
    }

    fn place(&self, text: &str) -> egui::Rect {
        self.drawn()
            .into_iter()
            .find(|(drawn, _)| drawn == text)
            .unwrap_or_else(|| panic!("{text:?} in {:?}", self.drawn()))
            .1
    }

    fn press(&mut self, key: &str) -> TutorialAction {
        let at = self.place(&self.text(key)).center();
        self.click(at)
    }

    fn step(&self) -> &'static str {
        let active = self.tutorial.active.expect("active");
        self.tutorial.entry(active.topic).steps[active.step].id
    }

    fn observe(&mut self, change: impl FnOnce(&mut NetworkObservation)) {
        let mut network = self.tutorial.network().clone();
        change(&mut network);
        self.tutorial.observe_network(network);
        self.settle();
    }

    /// 다음을 눌러 `step`에 닿는다. 자리마다 단계 번호를 확인한다.
    fn next(&mut self, step: &str, number: Option<&str>) {
        assert!(self.tutorial.ready(), "{} is ready", self.step());
        self.press("tutorial.btn_next");
        assert_eq!(self.step(), step);
        if let Some(number) = number {
            assert!(self.shows(number), "{step}: {number}");
        }
    }

    /// 고른 프로필을 확인하고 마스터라는 답을 받는다.
    fn confirm_master(&mut self) {
        let TutorialAction::Check(ticket) = self.press("tutorial.net_confirm_btn") else {
            panic!("the button asks the host");
        };
        assert!(self.tutorial.finish_check(&ticket, Ok(master_answer())));
        self.settle();
    }

    fn open_practice(&mut self) {
        let action = self.press("tutorial.btn_prepare");
        assert!(matches!(action, TutorialAction::Prepare(_)));
        assert!(self.tutorial.preparing);
        self.tutorial.prepared(PracticeContext {
            workspace: 1,
            pane: 2,
            tab: 3,
        });
        self.settle();
        assert!(self.shows(&self.text("tutorial.action_done")));
    }

    fn run(&mut self, state: RunState, placed_on: Option<&str>) {
        let run = RunObservation {
            id: "new".into(),
            name: crate::PRACTICE_RUN_NAME.into(),
            state,
            placed_on: Reading::Ready(placed_on.map(str::to_owned)),
        };
        self.observe(|network| network.runs = Reading::Ready(vec![run]));
    }

    /// 러너 단계부터 끝까지.
    fn finish_practice(&mut self, [hand, place, wrap]: [&str; 3], numbers: [&str; 3]) {
        self.observe(|network| {
            network.runner = Reading::Ready(RunnerObservation {
                on: false,
                waiting: 3,
            });
            network.runs = Reading::Ready(Vec::new());
        });
        assert!(!self.tutorial.ready());
        assert!(self.shows("3 waiting tasks will start too."));
        self.observe(|network| {
            network.runner = Reading::Ready(RunnerObservation {
                on: true,
                waiting: 0,
            });
        });
        self.next(hand, Some(numbers[0]));
        assert!(!self.tutorial.ready());
        self.run(RunState::Running, None);
        self.next(place, Some(numbers[1]));
        self.run(RunState::Failed, None);
        assert!(self.shows(&self.text("tutorial.net_run_failed")));
        assert!(!self.tutorial.ready());
        self.run(RunState::Succeeded, Some("desk"));
        assert!(self.shows("It ran on desk."));
        self.next(wrap, Some(numbers[2]));
        self.press("tutorial.btn_done");
        assert!(self.tutorial.active.is_none());
    }
}

fn configured(network: &mut NetworkObservation) {
    network.role = NetworkRole::Master;
    network.connected = Reading::Ready(vec!["desk".into()]);
}

/// 구성된 마스터에서 (가) 갈래를 처음부터 끝까지. 프로필 고르기를 건너뛰어도 전체 수는 8이다.
#[test]
fn a_ready_network_goes_from_the_choice_to_the_end() {
    let mut bench = Bench::start();
    assert!(!bench.tutorial.ready());
    bench.press("tutorial.net_branch_ready_title");
    assert_eq!(bench.tutorial.selected_branch(), Some(0));
    assert_eq!(bench.step(), "choose", "고르기만 하고 넘어가지 않는다");
    bench.next("ready_find", Some("1 / 8"));
    bench.observe(configured);
    assert!(bench.shows(&bench.text("tutorial.net_here_master")));
    assert!(!bench.shows(&bench.text("tutorial.action_done")));
    bench.next("ready_prepare", Some("3 / 8"));
    bench.open_practice();
    bench.next("ready_center", Some("4 / 8"));
    bench.next("ready_runner", Some("5 / 8"));
    bench.finish_practice(
        ["ready_hand", "ready_where", "ready_wrap"],
        ["6 / 8", "7 / 8", "8 / 8"],
    );
}

/// 러너 단계까지 간 판. 러너와 실행은 아직 읽지 않았다.
fn at_runner() -> Bench {
    let mut bench = Bench::start();
    bench.press("tutorial.net_branch_ready_title");
    bench.next("ready_find", None);
    bench.observe(configured);
    bench.next("ready_prepare", None);
    bench.open_practice();
    bench.next("ready_center", None);
    bench.next("ready_runner", None);
    bench
}

impl Bench {
    /// 지금 카드가 명령이나 요청문을 내주는지. 직접 해보기도 그때만 있다.
    fn hands_out(&self) -> bool {
        let card = self
            .tutorial
            .lesson_card(&|key| self.text(key))
            .expect("a lesson card");
        let copies = card
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Command(..) | Block::Message(..)));
        assert_eq!(copies, card.buttons.try_it.is_some());
        copies
    }
}

/// 기다리는 task 수를 모르는 동안에는 러너를 켜는 명령을 내주지 않는다. 읽지 못한 것은 0건이 아니다.
#[test]
fn the_runner_command_waits_for_the_number_of_waiting_tasks() {
    let mut bench = at_runner();
    assert!(!bench.hands_out());
    assert!(bench.shows(&bench.text("tutorial.net_reading")));
    bench.observe(|network| network.runner = Reading::Unavailable("lost".into()));
    assert!(!bench.hands_out());
    assert!(bench.shows(&bench.text("tutorial.net_runner_unreadable")));
    bench.observe(|network| {
        network.runner = Reading::Ready(RunnerObservation {
            on: false,
            waiting: 0,
        });
    });
    assert!(bench.hands_out());
}

/// 전부터 있던 실행을 알기 전에는 일을 맡기는 명령과 요청문을 내주지 않는다. 첫 목록이 늦어도 그 뒤에 낸 실행은 새
/// 실행이다.
#[test]
fn the_hand_command_waits_for_the_runs_that_were_there_before() {
    let mut bench = at_runner();
    bench.observe(|network| {
        network.runner = Reading::Ready(RunnerObservation {
            on: true,
            waiting: 0,
        });
    });
    bench.next("ready_hand", None);
    assert!(!bench.hands_out());
    bench.observe(|network| network.runs = Reading::Unavailable("lost".into()));
    assert!(!bench.hands_out());
    bench.observe(|network| network.runs = Reading::Ready(Vec::new()));
    assert!(bench.hands_out());
    bench.run(RunState::Running, None);
    assert!(bench.tutorial.ready());
    // 한 번 기준을 얻으면 다시 읽지 못해도 명령은 남는다.
    bench.observe(|network| network.runs = Reading::Unavailable("lost".into()));
    assert!(bench.hands_out());
}

/// 구성하지 않은 컴퓨터에서 (나) 갈래를 처음부터 끝까지.
#[test]
fn an_unconfigured_network_is_set_up_step_by_step() {
    let mut bench = Bench::start();
    bench.press("tutorial.net_branch_setup_title");
    bench.next("setup_intro", Some("1 / 11"));
    bench.next("setup_prepare", Some("2 / 11"));
    bench.open_practice();
    bench.next("setup_profile", Some("3 / 11"));
    bench.observe(|network| network.profiles = profiles(0));
    assert!(bench.shows(&bench.text("tutorial.net_wait_profile")));
    bench.observe(|network| network.profiles = profiles(1));
    bench.next("setup_register", Some("4 / 11"));
    bench.observe(|network| network.machines = Reading::Ready(Vec::new()));
    assert!(!bench.tutorial.ready());
    bench.observe(|network| network.machines = Reading::Ready(vec!["desk".into()]));
    bench.next("setup_role", Some("5 / 11"));
    assert!(!bench.tutorial.ready());
    assert!(bench.shows(&bench.text("tutorial.net_real_setting")));
    bench.observe(|network| {
        network.role = NetworkRole::Master;
        network.connected = Reading::Ready(Vec::new());
    });
    bench.next("setup_configure", Some("6 / 11"));
    let waiting = bench.text("tutorial.net_none_connected").replace('`', "");
    assert!(bench.shows(&waiting));
    bench.observe(configured);
    bench.next("setup_center", Some("7 / 11"));
    bench.next("setup_runner", Some("8 / 11"));
    bench.finish_practice(
        ["setup_hand", "setup_where", "setup_wrap"],
        ["9 / 11", "10 / 11", "11 / 11"],
    );
}

/// 한 대뿐인 (다) 갈래는 그림 네 장을 넘긴다.
#[test]
fn a_single_computer_turns_four_pictures() {
    let mut bench = Bench::start();
    bench.press("tutorial.net_branch_single_title");
    bench.next("single_center", Some("1 / 4"));
    bench.next("single_join", Some("2 / 4"));
    bench.next("single_hand", Some("3 / 4"));
    bench.next("single_result", Some("4 / 4"));
    bench.press("tutorial.btn_done");
    assert!(bench.tutorial.active.is_none());
}

/// 고르기 카드는 열자마자 위아래 키를 받고 양 끝에서 멈춘다. Enter는 고른 것이 없으면 첫 행을, 있으면 다음을 누른다.
#[test]
fn the_choice_is_made_with_the_keyboard_alone() {
    let mut bench = Bench::start();
    bench.key(egui::Key::Enter);
    assert_eq!(bench.tutorial.selected_branch(), Some(0));
    bench.key(egui::Key::ArrowUp);
    assert_eq!(bench.tutorial.selected_branch(), Some(0));
    for expected in [1, 2, 2] {
        bench.key(egui::Key::ArrowDown);
        assert_eq!(bench.tutorial.selected_branch(), Some(expected));
    }
    assert_eq!(bench.step(), "choose");
    bench.key(egui::Key::Enter);
    assert_eq!(bench.step(), "single_center");
}

fn master_answer() -> RemoteAnswer {
    RemoteAnswer {
        role: Some(NetworkRole::Master),
        device: Some("master-id".into()),
        connected: vec!["desk".into()],
    }
}

fn at_profiles(count: usize) -> Bench {
    let mut bench = Bench::start();
    bench.observe(|network| network.profiles = profiles(count));
    bench.key(egui::Key::Enter);
    bench.key(egui::Key::Enter);
    assert!(bench.shows(&bench.text("tutorial.net_here_not_master")));
    bench.key(egui::Key::Enter);
    assert_eq!(bench.step(), "ready_confirm");
    bench
}

/// 확인이 실패하면 다시 시도하고, 취소하고, 다른 프로필로 바꿔 끝까지 간다. 키보드만 쓴다.
#[test]
fn a_failed_check_is_retried_and_leads_to_the_remote_practice() {
    let mut bench = at_profiles(4);
    bench.key(egui::Key::ArrowDown);
    assert_eq!(bench.tutorial.selected_profile(), Some("host-0"));
    let TutorialAction::Check(ticket) = bench.key(egui::Key::Enter) else {
        panic!("Enter asks the host");
    };
    assert!(bench.shows(&bench.text("remote_attach.cancel")));
    assert!(!bench.shows(&bench.text("tutorial.btn_back")));
    bench.key(egui::Key::ArrowDown);
    assert_eq!(bench.tutorial.selected_profile(), Some("host-0"));
    let failure = CheckFailure::Unreachable("no route to host".into());
    assert!(bench.tutorial.finish_check(&ticket, Err(failure)));
    bench.settle();
    assert!(bench.shows("Can't connect to host-0."));
    assert!(bench.shows("no route to host"));
    let TutorialAction::Check(again) = bench.press("remote_attach.retry") else {
        panic!("retry asks again");
    };
    bench.press("remote_attach.cancel");
    assert_eq!(*bench.tutorial.check_state(), CheckState::Idle);
    assert!(!bench.tutorial.finish_check(&again, Ok(master_answer())));
    // host-1은 꺼진 프로필이라 건너뛴다.
    bench.click(bench.place("host-2").center());
    assert_eq!(bench.tutorial.selected_profile(), Some("host-2"));
    bench.confirm_master();
    assert!(bench.shows("host-2 is the master."));
    bench.next("ready_prepare", Some("3 / 8"));
}

/// 만들지 못하면 까닭을 알리고, 다시 확인해야 하는 실패만 이전으로 갈 때 확인을 지운다.
#[test]
fn a_failed_preparation_is_retried_or_sends_back_to_the_check() {
    let mut bench = at_profiles(4);
    bench.click(bench.place("host-2").center());
    bench.confirm_master();
    bench.next("ready_prepare", Some("3 / 8"));
    let TutorialAction::Prepare(ticket) = bench.press("tutorial.btn_prepare") else {
        panic!("the button prepares");
    };
    assert!(bench.shows("Creating a practice workspace on host-2…"));
    bench.tutorial.preparation_connecting(&ticket);
    bench.settle();
    assert!(bench.shows(&bench.text("tutorial.net_connecting")));
    let no_answer = SetupError::Other(Some("no answer".into()));
    bench.tutorial.preparation_failed(no_answer);
    bench.settle();
    assert!(bench.shows(&bench.text("tutorial.net_open_failed")));
    assert!(bench.shows("no answer"));
    let action = bench.press("remote_attach.retry");
    assert!(matches!(action, TutorialAction::Prepare(_)));

    // 다시 시도하면 되는 실패는 확인한 마스터를 남긴다.
    bench.tutorial.preparation_failed(SetupError::NoAnswer);
    bench.settle();
    assert!(bench.shows(&bench.text("tutorial.net_why_no_answer")));
    bench.press("tutorial.btn_back");
    assert_eq!(bench.tutorial.remote_master(), Some("host-2"));

    // 실패한 화면은 이전으로 가기 전까지 그 마스터의 것으로 남는다.
    for (error, why) in [
        (SetupError::CheckEnded, "tutorial.net_why_check_ended"),
        (SetupError::TargetChanged, "tutorial.net_why_target_changed"),
    ] {
        bench.press("tutorial.btn_next");
        bench.press("tutorial.btn_prepare");
        bench.tutorial.preparation_failed(error);
        bench.settle();
        assert!(bench.shows(&bench.text(why)));
        assert_eq!(bench.tutorial.remote_master(), Some("host-2"));
        bench.press("tutorial.btn_back");
        assert_eq!(bench.tutorial.remote_master(), None);
        assert_eq!(bench.tutorial.selected_profile(), Some("host-2"));
        bench.confirm_master();
    }
}

/// 꺼진 프로필은 보이지만 고를 수 없다.
#[test]
fn an_inactive_profile_is_shown_but_not_chosen() {
    let mut bench = at_profiles(3);
    assert!(bench.shows(&bench.text("remote_attach.inactive")));
    bench.click(bench.place("host-1").center());
    assert_eq!(bench.tutorial.selected_profile(), None);
    bench.click(bench.place("host-0").center());
    bench.key(egui::Key::ArrowDown);
    assert_eq!(bench.tutorial.selected_profile(), Some("host-2"));
}

/// 키로 고른 프로필은 목록이 스크롤해 늘 카드 안에 보인다.
#[test]
fn the_profile_list_follows_the_chosen_row() {
    let mut bench = at_profiles(12);
    let last = "host-11";
    let card = bench.tutorial.callout_rect.expect("card");
    assert!(!card.contains_rect(bench.place(last)) || clipped_out(&bench, last));
    for _ in 0..12 {
        bench.key(egui::Key::ArrowDown);
    }
    assert_eq!(bench.tutorial.selected_profile(), Some(last));
    let button = bench.place(&bench.text("tutorial.net_confirm_btn"));
    let row = bench.place(last);
    assert!(
        card.contains_rect(row) && row.bottom() < button.top(),
        "{row:?}"
    );
    for _ in 0..12 {
        bench.key(egui::Key::ArrowUp);
    }
    let title = bench.place(&bench.text("tutorial.net_confirm_title"));
    assert!(bench.place("host-0").top() > title.bottom());
}

/// 목록 아래로 밀려나 버튼 줄보다 낮은 자리에 있다.
fn clipped_out(bench: &Bench, text: &str) -> bool {
    let button = bench.place(&bench.text("tutorial.net_confirm_btn"));
    bench.place(text).top() > button.top()
}

fn hand_step() -> usize {
    all_topics()
        .iter()
        .find(|topic| topic.id == "network")
        .expect("network topic")
        .steps
        .iter()
        .position(|step| step.requirement == Requirement::NewRun)
        .expect("hand step")
}

/// 명령은 원래의 한 줄, 문장은 백틱까지 그대로 복사한다. 복사한 뒤 2초 동안 표시가 바뀐다.
#[test]
fn the_copy_buttons_copy_the_original_text() {
    let mut bench = Bench::start();
    bench.tutorial.active.as_mut().expect("active").step = hand_step();
    bench.observe(|network| network.runs = Reading::Ready(Vec::new()));
    let command = r#"tasty agent task-create --name tutorial-where --command '{"kind":"run","command":["hostname"]}'"#;
    let message = bench.text("tutorial.net_hand_message");
    let right = bench.tutorial.callout_rect.expect("card").right();
    let side = bench.theme.spacing_lg.value() + bench.theme.spacing_md.value() + 6.0;
    for (drawn, copied) in [
        (command.to_owned(), command),
        (message.replace('`', ""), message.as_str()),
    ] {
        let block = bench.place(&drawn);
        bench.click(egui::pos2(right - side, block.top() + 6.0));
        assert_eq!(bench.copied.pop().as_deref(), Some(copied));
        assert!(bench.shows(&bench.text("tutorial.net_copied")));
        bench.time += 2.5;
        bench.settle();
        assert!(!bench.shows(&bench.text("tutorial.net_copied")));
    }
    assert!(bench.copied.is_empty());
}

/// 연습 터미널의 셸이 바뀌면 보이는 명령과 복사 값이 함께 바뀐다.
#[test]
fn the_drawn_and_copied_command_follow_the_practice_shell() {
    let mut bench = Bench::start();
    bench.tutorial.active.as_mut().expect("active").step = hand_step();
    bench.observe(|network| network.runs = Reading::Ready(Vec::new()));
    let side = bench.theme.spacing_lg.value() + bench.theme.spacing_md.value() + 6.0;
    for shell in [
        CommandShell::Standard,
        CommandShell::WindowsPowerShell,
        CommandShell::Cmd,
    ] {
        bench.tutorial.observe_practice_shell(shell);
        bench.settle();
        let command = shell.hand_command();
        let block = bench.place(&command);
        let right = bench.tutorial.callout_rect.expect("card").right();
        bench.click(egui::pos2(right - side, block.top() + 6.0));
        assert_eq!(bench.copied.pop(), Some(command));
        bench.time += 2.5;
        bench.settle();
    }
}

/// 기다린 시간은 10초부터 보이고, 기다리는 것이 바뀌면 다시 센다.
#[test]
fn a_long_wait_shows_how_long_it_has_been() {
    let mut bench = Bench::start();
    bench.press("tutorial.net_branch_ready_title");
    bench.next("ready_find", None);
    bench.observe(|network| network.role = NetworkRole::Master);
    bench.time += 5.0;
    bench.settle();
    assert!(
        !bench
            .drawn()
            .iter()
            .any(|(text, _)| text.ends_with('s') && text.len() <= 3)
    );
    bench.time += 60.0;
    bench.settle();
    assert!(bench.shows("1m 05s"), "{:?}", bench.drawn());
}

/// 직접 해보기는 키보드를 터미널에 돌려준다.
#[test]
fn trying_it_gives_the_keyboard_back() {
    let mut bench = Bench::start();
    bench.press("tutorial.net_branch_ready_title");
    bench.next("ready_find", None);
    bench.observe(configured);
    bench.next("ready_prepare", None);
    bench.open_practice();
    bench.next("ready_center", None);
    bench.next("ready_runner", None);
    bench.observe(|network| {
        network.runner = Reading::Ready(RunnerObservation {
            on: false,
            waiting: 0,
        });
    });
    assert!(bench.tutorial.keyboard_focus);
    bench.press("tutorial.btn_try");
    assert!(!bench.tutorial.keyboard_focus);
    assert!(!bench.tutorial.move_choice(ChoiceMove::Down));
}
