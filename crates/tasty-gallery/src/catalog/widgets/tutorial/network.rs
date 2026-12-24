//! 네트워크 주제의 카드. 본체와 같은 `LessonCard` 빌더와 `draw_card`로 그리고, 상태는 지어낸 값으로 만든다.
use super::{paint_marker, spec};
use crate::catalog::spec::{StageVariant, TokenChip};
use tasty_tutorial::{
    AttachProfile, Branch, CardBounds, CheckFailure, CheckState, CommandShell, CommandState,
    CommandStep, Handout, LessonCard, LessonLayout, PrepareState, Preview, ProfileState, Reading,
    Scene, SetupError, draw_card,
};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// 좁은 창 표본의 카드 폭.
const NARROW: LogicalPx = LogicalPx(240.0);
/// 짧은 창 표본의 카드 높이. 프로필 목록이 줄어드는 높이와 가운데가 스크롤하는 높이다.
const SHORT_LIST: LogicalPx = LogicalPx(300.0);
const SHORT_MIDDLE: LogicalPx = LogicalPx(256.0);
/// 그림이 줄어드는 폭과 오른쪽이 잘리는 폭.
const PICTURE_SCALED: LogicalPx = LogicalPx(520.0);
const PICTURE_CUT: LogicalPx = LogicalPx(360.0);
/// 제자리 표본의 무대. 왼쪽 띠는 사이드바 자리다.
const PLACE_W: LogicalPx = LogicalPx(700.0);
const PLACE_H: LogicalPx = LogicalPx(440.0);
const PLACE_SIDEBAR: LogicalPx = LogicalPx(120.0);

const LONG_REASON: &str = "ssh: connect to host 10.0.4.12 port 22: No route to host. The profile uses the SSH config file at ~/.ssh/config, line 14, and its ProxyJump host gate.example.com answered before the connection to 10.0.4.12 was given up after 3 attempts";
const LONG_NAME: &str = "studio-master-second-floor-east";
const LONG_MACHINE: &str = "render-node-second-floor-east-rack-04.internal.example.com";

fn tr(lang: &str) -> impl Fn(&str) -> String + '_ {
    move |key| crate::i18n::t_lang_key(lang, key)
}

/// 표본 하나. 이름은 본체의 카드와 겹치지 않는 id가 된다.
struct Frame<'a> {
    name: &'a str,
    label: &'a str,
    card: LessonCard,
    width: Option<LogicalPx>,
    height: Option<LogicalPx>,
}

impl<'a> Frame<'a> {
    fn new(name: &'a str, label: &'a str, card: LessonCard) -> Self {
        Self {
            name,
            label,
            card,
            width: None,
            height: None,
        }
    }

    fn width(mut self, width: LogicalPx) -> Self {
        self.width = Some(width);
        self
    }

    fn height(mut self, height: LogicalPx) -> Self {
        self.height = Some(height);
        self
    }

    fn preview(mut self, preview: Preview) -> Self {
        self.card.preview = preview;
        self
    }
}

fn paint(ui: &mut egui::Ui, theme: &Theme, name: &str, card: &LessonCard, bounds: CardBounds) {
    let layout = LessonLayout::new(ui, theme, card, bounds);
    let id = egui::Id::unique(("gallery_network_card", name));
    draw_card(ui, theme, card, &layout, id, false);
}

fn show(ui: &mut egui::Ui, theme: &Theme, frames: Vec<Frame<'_>>) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let column = spec::body_column_width(ui);
        for frame in frames {
            spec::cluster(ui, theme, frame.label, |ui| {
                let bounds = CardBounds {
                    width: frame.width.map_or(column, LogicalPx::value).min(column),
                    height: frame.height.map_or(f32::INFINITY, LogicalPx::value),
                };
                paint(ui, theme, frame.name, &frame.card, bounds);
            });
        }
    });
}

/// 네 언어를 나란히 그린다.
fn languages(ui: &mut egui::Ui, theme: &Theme, name: &str, card: impl Fn(&str) -> LessonCard) {
    let names: Vec<(&str, String)> = tasty_i18n::BUILTIN_CODES
        .into_iter()
        .map(|code| (code, format!("{name}-{code}")))
        .collect();
    let frames = names
        .iter()
        .map(|(code, name)| Frame::new(name, code, card(code)))
        .collect();
    show(ui, theme, frames);
}

fn branches() -> &'static [Branch] {
    tasty_tutorial::all_topics()
        .iter()
        .find(|topic| topic.id == "network")
        .expect("network topic")
        .branches
}

fn situation(lang: &str, selected: Option<usize>) -> LessonCard {
    LessonCard::situation(&tr(lang), branches(), selected)
}

fn attach(name: &str, label: &str, target: &str) -> AttachProfile {
    AttachProfile {
        name: name.into(),
        label: label.into(),
        target: target.into(),
        inactive: false,
    }
}

fn few() -> Vec<AttachProfile> {
    vec![
        attach("studio-master", "office", "mina@10.0.4.12:22"),
        attach("desk", "", "→ desk-ssh"),
        AttachProfile {
            inactive: true,
            ..attach("old-laptop", "", "→ old-laptop-ssh")
        },
    ]
}

fn many() -> Vec<AttachProfile> {
    let mut rows = few();
    rows.extend([
        attach("render-01", "lab", "render@10.0.4.31:22"),
        attach("render-02", "lab", "render@10.0.4.32:22"),
        attach("nas", "", "→ nas-ssh"),
    ]);
    rows
}

fn long() -> AttachProfile {
    attach(
        LONG_NAME,
        "design team, shared",
        "mina.operations@studio-master.internal.example.com:22022",
    )
}

fn with_long() -> Vec<AttachProfile> {
    let mut rows = vec![long()];
    rows.extend(few());
    rows
}

fn profile(
    lang: &str,
    rows: Vec<AttachProfile>,
    selected: Option<&str>,
    check: CheckState,
) -> LessonCard {
    profile_reading(lang, Reading::Ready(rows), selected, check)
}

fn profile_reading(
    lang: &str,
    profiles: Reading<Vec<AttachProfile>>,
    selected: Option<&str>,
    check: CheckState,
) -> LessonCard {
    let state = ProfileState {
        profiles: &profiles,
        selected,
        check: &check,
    };
    LessonCard::profile(&tr(lang), (2, 8), &state)
}

fn checked(selected: &str, check: CheckState) -> LessonCard {
    profile("en", few(), Some(selected), check)
}

fn failed(selected: &str, failure: CheckFailure) -> LessonCard {
    checked(selected, CheckState::Failed(failure))
}

fn prepare(lang: &str, state: PrepareState) -> LessonCard {
    LessonCard::prepare(&tr(lang), (3, 8), Some("studio-master"), &state)
}

fn command(lang: &str, step: CommandStep, state: CommandState, waiting: usize) -> LessonCard {
    let number = match step {
        CommandStep::Connection => (3, 11),
        CommandStep::Register => (4, 11),
        CommandStep::Role => (5, 11),
        CommandStep::Configure => (6, 11),
        CommandStep::Runner => (5, 8),
        CommandStep::Hand => (6, 8),
        CommandStep::Where => (7, 8),
    };
    // 러너의 상태를 모르면 앱은 명령을 내주지 않는다.
    let unread = matches!(state, CommandState::Reading | CommandState::Unreadable(_));
    let handout = if step == CommandStep::Runner && unread {
        Handout::Withheld
    } else {
        Handout::Offered {
            waiting_tasks: waiting,
        }
    };
    LessonCard::command(
        &tr(lang),
        number,
        step,
        CommandShell::Standard,
        &state,
        handout,
    )
}

fn waiting(step: CommandStep) -> LessonCard {
    command("en", step, CommandState::Waiting, 0)
}

fn picture(lang: &str, scene: Scene) -> LessonCard {
    let number = match scene {
        Scene::Center => 1,
        Scene::Join => 2,
        Scene::Hand => 3,
        Scene::Result => 4,
    };
    LessonCard::picture(&tr(lang), (number, 4), scene)
}

pub fn draw_situation(ui: &mut egui::Ui, theme: &Theme) {
    let frames = vec![
        Frame::new("situation", "chosen", situation("en", Some(0))),
        Frame::new(
            "situation-none",
            "nothing chosen, Next disabled",
            situation("en", None),
        ),
        Frame::new(
            "situation-hover",
            "hover on the second row",
            situation("en", None),
        )
        .preview(Preview {
            hovered_row: Some(1),
            ..Preview::default()
        }),
        Frame::new(
            "situation-focus",
            "keyboard focus, nothing chosen yet",
            situation("en", None),
        )
        .preview(Preview {
            focused_row: Some(0),
            ..Preview::default()
        }),
        Frame::new(
            "situation-chosen-focus",
            "keyboard focus on the chosen row",
            situation("en", Some(1)),
        )
        .preview(Preview {
            focused_row: Some(1),
            ..Preview::default()
        }),
        Frame::new(
            "situation-narrow",
            "narrow window, 240 wide",
            situation("en", Some(1)),
        )
        .width(NARROW),
    ];
    show(ui, theme, frames);
    languages(ui, theme, "situation", |lang| situation(lang, Some(0)));
    spec::meta(
        ui,
        theme,
        &[
            ("card width", "tutorial-callout-wide-width (320)"),
            ("check slot", "14 at the row's end, reserved on every row"),
            ("click", "chooses the row; it does not go on"),
            (
                "keys",
                "Up and Down choose and stop at the ends; Enter chooses the first row, then presses the primary button",
            ),
            ("first focus", "the rows, as one stop"),
        ],
        &[
            TokenChip::new(
                "surface-raised",
                "card and row ground",
                theme.surface_raised().to_egui(),
            ),
            TokenChip::new(
                "border-control-raised",
                "row edge at rest",
                theme.border_control_raised().to_egui(),
            ),
            TokenChip::new(
                "surface-active",
                "chosen row",
                theme.surface_active().to_egui(),
            ),
            TokenChip::new("border-focus", "focus ring", theme.border_focus().to_egui()),
        ],
    );
}

pub fn draw_profile(ui: &mut egui::Ui, theme: &Theme) {
    let idle = || CheckState::Idle;
    let frames = vec![
        Frame::new(
            "profile-loading",
            "reading the profiles",
            profile_reading("en", Reading::Loading, None, idle()),
        ),
        Frame::new(
            "profile-unreadable",
            "the profiles cannot be read",
            profile_reading(
                "en",
                Reading::Unavailable("Permission denied (os error 13)".into()),
                None,
                idle(),
            ),
        ),
        Frame::new(
            "profile-empty",
            "no attach profiles",
            profile("en", Vec::new(), None, idle()),
        ),
        Frame::new(
            "profile-none",
            "nothing chosen, one inactive profile",
            profile("en", few(), None, idle()),
        ),
        Frame::new("profile-hover", "hover", profile("en", few(), None, idle())).preview(Preview {
            hovered_row: Some(1),
            ..Preview::default()
        }),
        Frame::new(
            "profile-many",
            "more rows than fit, only the list scrolls",
            profile("en", many(), Some("desk"), idle()),
        ),
        Frame::new(
            "profile-long",
            "long name, label and target",
            profile("en", with_long(), Some(LONG_NAME), idle()),
        ),
        Frame::new(
            "profile-short",
            "short window, the list gives up height",
            profile("en", many(), Some("desk"), idle()),
        )
        .height(SHORT_LIST),
        Frame::new(
            "profile-narrow",
            "narrow window, 240 wide",
            profile("en", with_long(), Some("desk"), idle()),
        )
        .width(NARROW),
    ];
    show(ui, theme, frames);
    languages(ui, theme, "profile", |lang| {
        profile(lang, few(), Some("desk"), CheckState::Idle)
    });
    spec::meta(
        ui,
        theme,
        &[
            ("list cap", "tutorial-profile-list-max-height (220)"),
            (
                "short window",
                "the list shrinks to two rows; below that it opens and the card's middle scrolls",
            ),
            ("label", "at most 40% of the line, and it shrinks first"),
        ],
        &[
            TokenChip::new(
                "text-muted-raised",
                "label and target",
                theme.text_muted_raised().to_egui(),
            ),
            TokenChip::new(
                "text-disabled",
                "inactive profile",
                theme.text_disabled().to_egui(),
            ),
            TokenChip::new(
                "border-strong",
                "inactive row edge",
                theme.border_strong().to_egui(),
            ),
        ],
    );
}

pub fn draw_connect(ui: &mut egui::Ui, theme: &Theme) {
    let master = CheckState::Succeeded {
        connected: vec!["desk".into()],
    };
    let unreachable = |reason: &str| CheckFailure::Unreachable(reason.into());
    let frames = vec![
        Frame::new(
            "check-running",
            "checking, the other rows are locked",
            checked("studio-master", CheckState::Running),
        ),
        Frame::new(
            "check-ok",
            "it is the master",
            checked("studio-master", master),
        ),
        Frame::new(
            "check-not-master",
            "answer: not a master",
            failed("desk", CheckFailure::NotMaster),
        ),
        Frame::new(
            "check-no-connected",
            "answer: no computer connected",
            failed("desk", CheckFailure::NoConnectedNode),
        ),
        Frame::new(
            "check-old-version",
            "answer: Tasty is too old there",
            failed("desk", CheckFailure::OldVersion),
        ),
        Frame::new(
            "check-unreachable",
            "error: no connection, short reason",
            failed(
                "desk",
                unreachable("ssh: connect to host desk port 22: Connection refused"),
            ),
        ),
        Frame::new(
            "check-timed-out",
            "error: no answer in time",
            failed("desk", CheckFailure::TimedOut { secs: 20 }),
        ),
        Frame::new(
            "check-long",
            "long name and long reason",
            profile(
                "en",
                vec![long()],
                Some(LONG_NAME),
                CheckState::Failed(unreachable(LONG_REASON)),
            ),
        ),
        Frame::new(
            "prepare",
            "practice workspace on the master",
            prepare("en", PrepareState::Idle),
        ),
        Frame::new(
            "creating",
            "creating it",
            prepare("en", PrepareState::Creating),
        ),
        Frame::new(
            "connecting",
            "connecting to it, 14 seconds in",
            prepare("en", PrepareState::Connecting).waited(14, &tr("en")),
        ),
        Frame::new("open", "connected", prepare("en", PrepareState::Open)),
        Frame::new(
            "open-failed",
            "error: not opened",
            prepare("en", PrepareState::Failed(SetupError::NoAnswer)),
        ),
        Frame::new(
            "target-changed",
            "error: the longest known cause, whole",
            prepare("en", PrepareState::Failed(SetupError::TargetChanged)),
        ),
        Frame::new(
            "target-changed-narrow",
            "narrow window, 240 wide",
            prepare("en", PrepareState::Failed(SetupError::TargetChanged)),
        )
        .width(NARROW),
    ];
    show(ui, theme, frames);
    languages(ui, theme, "check", |lang| {
        let answer = CheckState::Failed(CheckFailure::NoConnectedNode);
        profile(lang, few(), Some("desk"), answer)
    });
    languages(ui, theme, "creating", |lang| {
        prepare(lang, PrepareState::Creating)
    });
    languages(ui, theme, "a known cause", |lang| {
        prepare(lang, PrepareState::Failed(SetupError::TargetChanged))
    });
    spec::meta(
        ui,
        theme,
        &[
            ("place", "between the scrolling part and the buttons"),
            (
                "mark",
                "wait Spinner, done check, answer info, error alertTriangle",
            ),
            ("time waited", "from 10 seconds on"),
            ("reason", "mono, cut at three lines, whole in the tooltip"),
            (
                "while a request runs",
                "Cancel and the disabled primary button",
            ),
        ],
        &[
            TokenChip::new(
                "accent-success-raised",
                "done",
                theme.accent_success_raised().to_egui(),
            ),
            TokenChip::new(
                "accent-info-raised",
                "answer",
                theme.accent_info_raised().to_egui(),
            ),
            TokenChip::new("accent-danger", "error", theme.accent_danger().to_egui()),
        ],
    );
}

pub fn draw_command(ui: &mut egui::Ui, theme: &Theme) {
    let frames = vec![
        Frame::new(
            "command",
            "message for an agent, then the command",
            waiting(CommandStep::Hand),
        ),
        Frame::new(
            "command-short",
            "one command, copy button at rest",
            waiting(CommandStep::Configure),
        ),
        Frame::new(
            "command-hover",
            "hover on copy",
            waiting(CommandStep::Runner),
        )
        .preview(Preview {
            copy_hovered: true,
            ..Preview::default()
        }),
        Frame::new(
            "command-copied",
            "copied, for 2 seconds",
            waiting(CommandStep::Runner),
        )
        .preview(Preview {
            copied: true,
            ..Preview::default()
        }),
        Frame::new(
            "command-replace",
            "parts to replace",
            waiting(CommandStep::Register),
        ),
        Frame::new(
            "command-real",
            "a real setting, info notice above the command",
            waiting(CommandStep::Role),
        ),
        Frame::new(
            "command-narrow",
            "narrow window, 240 wide",
            waiting(CommandStep::Hand),
        )
        .width(NARROW),
    ];
    show(ui, theme, frames);
    languages(ui, theme, "command", |lang| {
        command(lang, CommandStep::Hand, CommandState::Waiting, 0)
    });
    languages(ui, theme, "command-replace", |lang| {
        command(lang, CommandStep::Register, CommandState::Waiting, 0)
    });
    spec::meta(
        ui,
        theme,
        &[
            ("long command", "wraps at spaces, never scrolls sideways"),
            (
                "what is copied",
                "the original single line; a message keeps its backticks",
            ),
        ],
        &[
            TokenChip::new(
                "ui-code-bg-on-raised",
                "block fill",
                theme.ui_code_bg_on_raised().to_egui(),
            ),
            TokenChip::new(
                "accent-agent",
                "agent glyph",
                theme.accent_agent().to_egui(),
            ),
            TokenChip::new(
                "accent-warning-raised",
                "part to replace",
                theme.accent_warning_raised().to_egui(),
            ),
        ],
    );
}

pub fn draw_practice(ui: &mut egui::Ui, theme: &Theme) {
    use CommandStep::{Configure, Hand, Runner, Where};
    let en = |step, state, waiting| command("en", step, state, waiting);
    let frames = vec![
        Frame::new(
            "practice",
            "waiting, 14 seconds in",
            en(Runner, CommandState::Waiting, 3).waited(14, &tr("en")),
        ),
        Frame::new(
            "practice-reading",
            "reading the state",
            en(Runner, CommandState::Reading, 0),
        ),
        Frame::new(
            "practice-one-task",
            "one waiting task will start too",
            en(Runner, CommandState::Waiting, 1),
        ),
        Frame::new(
            "practice-done",
            "done, Try it leaves the row",
            en(Runner, CommandState::Done, 0),
        ),
        Frame::new(
            "practice-none-connected",
            "set up, but nothing connected yet",
            en(Configure, CommandState::Waiting, 0).waited(72, &tr("en")),
        ),
        Frame::new(
            "practice-run",
            "waiting for the run",
            en(Where, CommandState::Waiting, 0),
        ),
        Frame::new(
            "practice-machine",
            "a computer ran it",
            en(Where, CommandState::RanOn("desk".into()), 0),
        ),
        Frame::new(
            "practice-master",
            "the master ran it",
            en(Where, CommandState::RanOnMaster, 0),
        ),
        Frame::new(
            "practice-long",
            "long computer name",
            en(Where, CommandState::RanOn(LONG_MACHINE.into()), 0),
        ),
        Frame::new(
            "practice-failed",
            "the run failed",
            en(Where, CommandState::RunFailed, 0),
        ),
        Frame::new(
            "practice-unreadable",
            "the run's state cannot be read",
            en(
                Where,
                CommandState::Unreadable("the connection to the host was lost".into()),
                0,
            ),
        ),
        Frame::new(
            "practice-runner-unreadable",
            "the runner's state cannot be read",
            en(
                Runner,
                CommandState::Unreadable("the connection to the host was lost".into()),
                0,
            ),
        ),
        Frame::new(
            "practice-short",
            "short window, the middle scrolls",
            en(Hand, CommandState::Waiting, 0),
        )
        .height(SHORT_MIDDLE),
    ];
    show(ui, theme, frames);
    languages(ui, theme, "practice", |lang| {
        command(lang, Runner, CommandState::Waiting, 3)
    });
    languages(ui, theme, "practice-result", |lang| {
        command(lang, Where, CommandState::RanOn("desk".into()), 0)
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "scrolls",
                "title, body, notice and blocks together; the number, status line and buttons stay",
            ),
            (
                "buttons",
                "Try it, Topics, Back, Next; they wrap when narrow",
            ),
        ],
        &[
            TokenChip::new(
                "tint-warning-bg",
                "waiting tasks notice",
                theme.tint_warning_bg().to_egui(),
            ),
            TokenChip::new(
                "tint-info-bg",
                "real setting notice",
                theme.tint_info_bg().to_egui(),
            ),
        ],
    );
}

pub fn draw_in_place(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| {
        let size = egui::vec2(PLACE_W.value().min(ui.available_width()), PLACE_H.value());
        let (window, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter_at(window);
        let mut terminal = window;
        terminal.min.x += PLACE_SIDEBAR.value();
        let mut sidebar = window;
        sidebar.max.x = terminal.left();
        painter.rect_filled(sidebar, 0.0, theme.bg_sidebar().to_egui());
        let ground = theme.surface("terminal").focused_bg.to_egui();
        painter.rect_filled(terminal, 0.0, ground);
        painter.text(
            terminal.min + egui::Vec2::splat(theme.spacing_lg.value()),
            egui::Align2::LEFT_TOP,
            "mina@studio ~ % tasty agent task-run\n--action start",
            egui::FontId::monospace(theme.font_size_body.value()),
            theme.text_primary().to_egui(),
        );
        painter.rect_filled(sidebar, 0.0, theme.scrim().to_egui());
        let marker = terminal.shrink(theme.spacing_xs.value());
        paint_marker(&painter, marker, theme, true);

        let card =
            command("en", CommandStep::Runner, CommandState::Waiting, 3).waited(14, &tr("en"));
        let bounds = CardBounds {
            width: window.width() - theme.spacing_lg.scaled(2.0).value(),
            height: window.height() - theme.spacing_lg.scaled(2.0).value(),
        };
        let layout = LessonLayout::new(ui, theme, &card, bounds);
        let gap = theme.spacing_md.value();
        let corner = egui::pos2(marker.right() - gap - layout.size.x, marker.top() + gap);
        let place = egui::Rect::from_min_size(corner, layout.size);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(place));
        let id = egui::Id::unique("gallery_network_in_place");
        draw_card(&mut ui, theme, &card, &layout, id, false);
    });
    spec::note(
        ui,
        theme,
        "Below, above, right, left of the target as the callout. When no side has room the card stands inside the \
         target's top end corner without a tail, because a shell writes from the top left.",
    );
}

pub fn draw_picture(ui: &mut egui::Ui, theme: &Theme) {
    let frames = vec![
        Frame::new("picture", "first scene", picture("en", Scene::Center)),
        Frame::new("picture-join", "second scene", picture("en", Scene::Join)),
        Frame::new("picture-hand", "third scene", picture("en", Scene::Hand)),
        Frame::new(
            "picture-result",
            "the last scene",
            picture("en", Scene::Result),
        ),
        Frame::new(
            "picture-scaled",
            "narrower window, the picture shrinks",
            picture("en", Scene::Join),
        )
        .width(PICTURE_SCALED),
        Frame::new(
            "picture-cut",
            "narrow window, the picture's right side is cut",
            picture("en", Scene::Result),
        )
        .width(PICTURE_CUT),
    ];
    show(ui, theme, frames);
    languages(ui, theme, "picture", |lang| picture(lang, Scene::Center));
    spec::meta(
        ui,
        theme,
        &[
            ("card width", "tutorial-picture-card-width (680)"),
            ("picture", "16:9 at the card's inner width"),
            ("smallest picture", "tutorial-picture-min-width (440)"),
            (
                "theme",
                "the dark or the light capture, by the theme's is_light",
            ),
        ],
        &[TokenChip::new(
            "border-frame",
            "picture frame",
            theme.border_frame().to_egui(),
        )],
    );
}
