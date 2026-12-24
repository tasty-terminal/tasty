//! 상태에서 카드의 내용을 만든다.
use super::{
    Block, Buttons, Choice, CopyLabels, LessonCard, Preview, Profiles, Scene, Status, StatusKind,
    Tone, Translate,
};
use crate::{
    AttachProfile, Branch, CheckFailure, CheckState, CommandShell, MasterState, Reading, SetupError,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandStep {
    /// 다른 컴퓨터에 접속할 프로필을 만든다. 도구 창에서 하므로 명령이 없다.
    Connection,
    Register,
    Role,
    Configure,
    Runner,
    Hand,
    /// 어디서 돌았는지 본다. 할 일이 없으므로 명령도 직접 해보기도 없다.
    Where,
}

/// 명령과 요청문을 내줄지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handout {
    /// 명령을 내주기 전에 알아야 할 것을 아직 읽지 못했다. 직접 해보기도 없다.
    Withheld,
    /// `waiting_tasks`는 러너를 켜면 함께 시작될 task 수다.
    Offered { waiting_tasks: usize },
}

pub type FindState = Reading<MasterState>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrepareState {
    Idle,
    Creating,
    Connecting,
    Open,
    Failed(SetupError),
}

pub struct ProfileState<'a> {
    pub profiles: &'a Reading<Vec<AttachProfile>>,
    pub selected: Option<&'a str>,
    pub check: &'a CheckState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandState {
    Reading,
    Waiting,
    Done,
    /// 다른 컴퓨터가 task를 맡아 끝냈다.
    RanOn(String),
    RanOnMaster,
    RunFailed,
    Unreadable(String),
}

impl CommandState {
    fn finished(&self) -> bool {
        matches!(self, Self::Done | Self::RanOn(_) | Self::RanOnMaster)
    }
}

impl Status {
    fn new(kind: StatusKind, text: String) -> Self {
        Self {
            kind,
            text,
            name: None,
            detail: None,
            reason: None,
            elapsed: None,
        }
    }

    fn named(mut self, slot: &'static str, name: &str) -> Self {
        self.name = Some((slot, name.to_owned()));
        self
    }

    fn detail(mut self, detail: String) -> Self {
        self.detail = Some(detail);
        self
    }

    fn reason(mut self, reason: Option<&str>) -> Self {
        self.reason = reason.map(str::to_owned);
        self
    }
}

impl CopyLabels {
    fn new(tr: Translate<'_>) -> Self {
        Self {
            copy: tr("tutorial.net_copy"),
            copied: tr("tutorial.net_copied"),
        }
    }
}

impl CommandStep {
    pub(crate) fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Connection => ("tutorial.net_profile_title", "tutorial.net_profile_body"),
            Self::Register => ("tutorial.net_register_title", "tutorial.net_register_body"),
            Self::Role => ("tutorial.net_role_title", "tutorial.net_role_body"),
            Self::Configure => (
                "tutorial.net_configure_title",
                "tutorial.net_configure_body",
            ),
            Self::Runner => ("tutorial.net_runner_title", "tutorial.net_runner_body"),
            Self::Hand => ("tutorial.net_hand_title", "tutorial.net_hand_body"),
            Self::Where => ("tutorial.net_where_title", "tutorial.net_where_body"),
        }
    }

    fn waiting_key(self) -> &'static str {
        match self {
            Self::Connection => "tutorial.net_wait_profile",
            Self::Register => "tutorial.net_wait_register",
            Self::Role => "tutorial.net_wait_role",
            Self::Configure => "tutorial.net_none_connected",
            Self::Runner => "tutorial.net_wait_runner",
            Self::Hand => "tutorial.net_wait_submit",
            Self::Where => "tutorial.net_wait_run",
        }
    }

    fn unreadable_key(self) -> &'static str {
        match self {
            Self::Connection => "tutorial.net_profiles_unreadable",
            Self::Register => "tutorial.net_machines_unreadable",
            Self::Role | Self::Configure => "tutorial.net_network_unreadable",
            Self::Runner => "tutorial.net_runner_unreadable",
            Self::Hand | Self::Where => "tutorial.net_run_unreadable",
        }
    }

    fn command(self, tr: Translate<'_>, shell: CommandShell) -> Option<String> {
        Some(match self {
            Self::Connection | Self::Where => return None,
            Self::Register => format!(
                "tasty tool machine add {} --profile {}",
                tr("tutorial.net_ph_name"),
                tr("tutorial.net_ph_profile")
            ),
            Self::Role => "tasty tool network role master".to_owned(),
            Self::Configure => "tasty tool network configure".to_owned(),
            Self::Runner => "tasty agent task-run --action start".to_owned(),
            Self::Hand => shell.hand_command(),
        })
    }

    fn status(self, tr: Translate<'_>, state: &CommandState) -> Status {
        match state {
            CommandState::Reading => Status::new(StatusKind::Wait, tr("tutorial.net_reading")),
            CommandState::Waiting => Status::new(StatusKind::Wait, tr(self.waiting_key())),
            CommandState::Done => Status::new(StatusKind::Done, tr(DONE)),
            CommandState::RanOn(machine) => {
                Status::new(StatusKind::Done, tr("tutorial.net_ran_on"))
                    .named("machine", machine)
                    .detail(tr(DONE))
            }
            CommandState::RanOnMaster => {
                Status::new(StatusKind::Done, tr("tutorial.net_ran_master")).detail(tr(DONE))
            }
            CommandState::RunFailed => {
                Status::new(StatusKind::Error, tr("tutorial.net_run_failed"))
            }
            CommandState::Unreadable(reason) => {
                Status::new(StatusKind::Error, tr(self.unreadable_key())).reason(Some(reason))
            }
        }
    }
}

/// 진행 중이면 취소와 꺼진 primary만 남는다.
fn busy(tr: Translate<'_>, primary: &str) -> Buttons {
    Buttons {
        try_it: None,
        topics: None,
        back: None,
        cancel: Some(tr("remote_attach.cancel")),
        primary: tr(primary),
        ready: false,
    }
}

fn buttons(tr: Translate<'_>, primary: &str, ready: bool) -> Buttons {
    Buttons {
        try_it: None,
        topics: Some(tr("tutorial.btn_skip")),
        back: Some(tr("tutorial.btn_back")),
        cancel: None,
        primary: tr(primary),
        ready,
    }
}

const NEXT: &str = "tutorial.btn_next";
const RETRY: &str = "remote_attach.retry";
const DONE: &str = "tutorial.action_done";

impl LessonCard {
    fn new(
        tr: Translate<'_>,
        step: Option<(usize, usize)>,
        (title, body): (&str, &str),
        buttons: Buttons,
    ) -> Self {
        Self {
            picture_width: false,
            step,
            title: tr(title),
            picture: None,
            body: tr(body),
            blocks: Vec::new(),
            status: None,
            buttons,
            preview: Preview::default(),
        }
    }

    /// 상황을 고른다. 갈래를 아직 모르므로 단계 번호가 없다.
    pub fn situation(tr: Translate<'_>, branches: &[Branch], selected: Option<usize>) -> Self {
        let keys = ("tutorial.net_choose_title", "tutorial.net_choose_body");
        let mut card = Self::new(tr, None, keys, buttons(tr, NEXT, selected.is_some()));
        card.buttons.back = None;
        let choices = branches.iter().enumerate().map(|(at, branch)| Choice {
            title: tr(branch.title_key),
            desc: tr(branch.desc_key),
            selected: selected == Some(at),
        });
        card.blocks.push(Block::Choices(choices.collect()));
        card
    }

    /// 이 컴퓨터가 마스터인지 본 결과.
    pub fn find(tr: Translate<'_>, step: (usize, usize), state: &FindState) -> Self {
        let (kind, text, ready) = match state {
            Reading::Loading => (StatusKind::Wait, tr("tutorial.net_reading"), false),
            Reading::Unavailable(_) => (
                StatusKind::Error,
                tr("tutorial.net_network_unreadable"),
                false,
            ),
            Reading::Ready(MasterState::Configured) => {
                (StatusKind::Done, tr("tutorial.net_here_master"), true)
            }
            Reading::Ready(MasterState::NotMaster) => {
                (StatusKind::Answer, tr("tutorial.net_here_not_master"), true)
            }
            Reading::Ready(MasterState::NoConnectedNode) => (
                StatusKind::Answer,
                tr("tutorial.net_here_no_connected"),
                false,
            ),
        };
        let keys = ("tutorial.net_find_title", "tutorial.net_find_body");
        let mut card = Self::new(tr, Some(step), keys, buttons(tr, NEXT, ready));
        let reason = match state {
            Reading::Unavailable(reason) => Some(reason.as_str()),
            Reading::Loading | Reading::Ready(_) => None,
        };
        card.status = Some(Status::new(kind, text).reason(reason));
        card
    }

    /// 마스터로 접속하는 프로필을 고르고 상대에게 묻는다.
    pub fn profile(tr: Translate<'_>, step: (usize, usize), state: &ProfileState<'_>) -> Self {
        let keys = ("tutorial.net_confirm_title", "tutorial.net_confirm_body");
        let chosen = state.selected.is_some();
        let confirm = "tutorial.net_confirm_btn";
        let row = match state.check {
            CheckState::Idle => buttons(tr, confirm, chosen),
            CheckState::Running => busy(tr, confirm),
            CheckState::Succeeded { .. } => buttons(tr, NEXT, chosen),
            CheckState::Failed(CheckFailure::Unreachable(_) | CheckFailure::TimedOut { .. }) => {
                buttons(tr, RETRY, chosen)
            }
            CheckState::Failed(_) => buttons(tr, confirm, chosen),
        };
        let mut card = Self::new(tr, Some(step), keys, row);
        let rows = match state.profiles {
            Reading::Loading => {
                let text = tr("tutorial.net_profiles_loading");
                card.status = Some(Status::new(StatusKind::Wait, text));
                card.buttons.ready = false;
                return card;
            }
            Reading::Unavailable(reason) => {
                let text = tr("tutorial.net_profiles_unreadable");
                card.status = Some(Status::new(StatusKind::Error, text).reason(Some(reason)));
                card.buttons.ready = false;
                return card;
            }
            Reading::Ready(rows) if rows.is_empty() => {
                let text = tr("tutorial.net_profiles_empty");
                card.status = Some(Status::new(StatusKind::Answer, text));
                card.buttons.ready = false;
                return card;
            }
            Reading::Ready(rows) => rows,
        };
        card.blocks.push(Block::Profiles(Profiles {
            rows: rows.clone(),
            selected: state.selected.map(str::to_owned),
            locked: *state.check == CheckState::Running,
            inactive: tr("remote_attach.inactive"),
        }));
        let status = |kind, key: &str| {
            Some(Status::new(kind, tr(key)).named("name", state.selected.unwrap_or_default()))
        };
        card.status = match state.check {
            CheckState::Idle => None,
            CheckState::Running => status(StatusKind::Wait, "tutorial.net_checking"),
            CheckState::Succeeded { .. } => status(StatusKind::Done, "tutorial.net_is_master")
                .map(|status| status.detail(tr(DONE))),
            CheckState::Failed(failure) => match failure {
                CheckFailure::NotMaster => status(StatusKind::Answer, "tutorial.net_not_master"),
                CheckFailure::NoConnectedNode => {
                    status(StatusKind::Answer, "tutorial.net_no_connected")
                }
                CheckFailure::OldVersion => status(StatusKind::Answer, "tutorial.net_old_version"),
                CheckFailure::Unreachable(reason) => {
                    status(StatusKind::Error, "tutorial.net_unreachable")
                        .map(|status| status.reason(Some(reason)))
                }
                CheckFailure::TimedOut { secs } => {
                    status(StatusKind::Error, "tutorial.net_timed_out").map(|mut status| {
                        status.text = status.text.replace("{secs}", &secs.to_string());
                        status
                    })
                }
            },
        };
        card
    }

    /// 연습 공간을 만든다. `master`는 원격 마스터의 프로필 이름이고, 없으면 이 컴퓨터에 만든다.
    pub fn prepare(
        tr: Translate<'_>,
        step: (usize, usize),
        master: Option<&str>,
        state: &PrepareState,
    ) -> Self {
        let prepare = "tutorial.btn_prepare";
        let row = match state {
            PrepareState::Idle => buttons(tr, prepare, true),
            PrepareState::Creating | PrepareState::Connecting => busy(tr, prepare),
            PrepareState::Open => buttons(tr, NEXT, true),
            PrepareState::Failed(_) => buttons(tr, RETRY, true),
        };
        let body = match master {
            Some(_) => "tutorial.net_prepare_body",
            None => "tutorial.step_prepare_body",
        };
        let mut card = Self::new(tr, Some(step), ("tutorial.step_prepare_title", body), row);
        if let Some(master) = master {
            card.body = card.body.replace("{name}", master);
        }
        card.status = match state {
            PrepareState::Idle => None,
            PrepareState::Creating => Some(match master {
                Some(master) => {
                    Status::new(StatusKind::Wait, tr("tutorial.net_creating")).named("name", master)
                }
                None => Status::new(StatusKind::Wait, tr("tutorial.net_creating_here")),
            }),
            PrepareState::Connecting => {
                Some(Status::new(StatusKind::Wait, tr("tutorial.net_connecting")))
            }
            PrepareState::Open => Some(Status::new(StatusKind::Done, tr(DONE))),
            PrepareState::Failed(error) => {
                let status = Status::new(StatusKind::Error, tr("tutorial.net_open_failed"));
                Some(match error {
                    SetupError::CheckEnded => status.detail(tr("tutorial.net_why_check_ended")),
                    SetupError::TargetChanged => {
                        status.detail(tr("tutorial.net_why_target_changed"))
                    }
                    SetupError::AlreadyOpen => status.detail(tr("tutorial.net_why_already_open")),
                    SetupError::NoAnswer => status.detail(tr("tutorial.net_why_no_answer")),
                    SetupError::Other(reason) => status.reason(reason.as_deref()),
                })
            }
        };
        card
    }

    /// 명령을 건네고 결과를 기다린다.
    pub fn command(
        tr: Translate<'_>,
        step: (usize, usize),
        command: CommandStep,
        shell: CommandShell,
        state: &CommandState,
        handout: Handout,
    ) -> Self {
        let done = state.finished();
        let mut card = Self::new(tr, Some(step), command.keys(), buttons(tr, NEXT, done));
        card.status = Some(command.status(tr, state));
        let Handout::Offered { waiting_tasks } = handout else {
            return card;
        };
        if !done && command != CommandStep::Where {
            card.buttons.try_it = Some(tr("tutorial.btn_try"));
        }
        let copy = CopyLabels::new(tr);
        match command {
            CommandStep::Role => {
                let text = tr("tutorial.net_real_setting");
                card.blocks.push(Block::Notice(Tone::Info, text));
            }
            CommandStep::Runner if waiting_tasks > 0 && !done => {
                let text = match waiting_tasks {
                    1 => tr("tutorial.net_waiting_tasks_one"),
                    n => tr("tutorial.net_waiting_tasks_other").replace("{n}", &n.to_string()),
                };
                card.blocks.push(Block::Notice(Tone::Warning, text));
            }
            CommandStep::Hand => {
                let message = tr("tutorial.net_hand_message");
                card.blocks.push(Block::Message(message, copy.clone()));
                card.blocks
                    .push(Block::Line(tr("tutorial.net_hand_no_agent")));
            }
            _ => {}
        }
        if let Some(text) = command.command(tr, shell) {
            card.blocks.push(Block::Command(text, copy));
        }
        if command == CommandStep::Register {
            let hint = tr("tutorial.net_replace_hint")
                .replace("{name}", &tr("tutorial.net_ph_name"))
                .replace("{profile}", &tr("tutorial.net_ph_profile"));
            card.blocks.push(Block::Line(hint));
        }
        card
    }

    pub fn picture(tr: Translate<'_>, step: (usize, usize), scene: Scene) -> Self {
        let [title, body, alt] = scene.keys();
        let last = step.0 == step.1;
        let primary = if last { "tutorial.btn_done" } else { NEXT };
        let mut card = Self::new(tr, Some(step), (title, body), buttons(tr, primary, true));
        card.picture_width = true;
        card.picture = Some((scene, tr(alt).replace('`', "")));
        card
    }

    /// 대상이 보이지 않아 진행할 수 없다. 돌아가는 방법만 보인다.
    pub(crate) fn target_missing(mut self, tr: Translate<'_>) -> Self {
        self.body = tr("tutorial.target_missing");
        self.blocks.clear();
        self.status = None;
        self.buttons.try_it = None;
        self.buttons.ready = false;
        self
    }

    pub(crate) fn save_failed(mut self, tr: Translate<'_>) -> Self {
        self.blocks.push(Block::Line(tr("tutorial.save_error")));
        self
    }
}
