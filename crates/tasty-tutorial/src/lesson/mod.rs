//! 고르기·확인·명령·그림이 있는 단계의 카드. 설명만 하는 단계는 [`crate::callout`]의 좁은 말풍선을 쓴다.
//!
//! 카드의 내용([`LessonCard`])은 상태로 만든 순수 값이고, 같은 값을 본체와 갤러리가 같은 함수로 그린다.
mod build;
mod draw;
mod layout;
mod of_runtime;
mod picture;
mod shell;
#[cfg(test)]
mod tests;
mod text;

pub use build::{CommandState, CommandStep, FindState, Handout, PrepareState, ProfileState};
pub use draw::{LessonEvent, LessonResponse, draw_card};
pub use layout::{CardBounds, LessonLayout};
pub use picture::Scene;
pub use shell::CommandShell;

use crate::AttachProfile;

/// 번역 키의 문구를 준다. 갤러리는 언어마다 다른 표를 넘긴다.
pub type Translate<'a> = &'a dyn Fn(&str) -> String;

/// 단계가 그리는 카드.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    /// 제목과 설명만 있는 좁은 말풍선.
    Callout,
    Situation,
    Find,
    Profile,
    Prepare,
    Command(CommandStep),
    Picture(Scene),
}

/// 카드 하나의 내용. 문구는 모두 번역을 마친 값이다.
#[derive(Clone, Debug, PartialEq)]
pub struct LessonCard {
    pub(crate) picture_width: bool,
    /// 갈래 안에서의 번호와 전체 수. 갈래를 고르는 카드에는 없다.
    pub(crate) step: Option<(usize, usize)>,
    pub(crate) title: String,
    pub(crate) picture: Option<(Scene, String)>,
    pub(crate) body: String,
    pub(crate) blocks: Vec<Block>,
    pub(crate) status: Option<Status>,
    pub(crate) buttons: Buttons,
    /// 고정 상태 표본. 본체는 기본값을 쓴다.
    pub preview: Preview,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Block {
    Choices(Vec<Choice>),
    Profiles(Profiles),
    Notice(Tone, String),
    /// 에이전트에게 줄 문장. 복사 값은 백틱까지 그대로다.
    Message(String, CopyLabels),
    /// 터미널에서 실행할 명령 한 줄.
    Command(String, CopyLabels),
    Line(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choice {
    pub(crate) title: String,
    pub(crate) desc: String,
    pub(crate) selected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Profiles {
    pub(crate) rows: Vec<AttachProfile>,
    pub(crate) selected: Option<String>,
    /// 확인하는 동안에는 고른 행 말고는 막힌다.
    pub(crate) locked: bool,
    pub(crate) inactive: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// 튜토리얼 뒤에도 남는 설정이다.
    Info,
    /// 다른 일이 함께 시작된다.
    Warning,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CopyLabels {
    pub(crate) copy: String,
    pub(crate) copied: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StatusKind {
    Wait,
    Done,
    /// 정상적인 답이지만 다른 것을 골라야 한다.
    Answer,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Status {
    pub(crate) kind: StatusKind,
    pub(crate) text: String,
    /// 문장 안의 컴퓨터 이름: (자리표시자, 이름).
    pub(crate) name: Option<(&'static str, String)>,
    pub(crate) detail: Option<String>,
    /// 번역하지 않은 까닭.
    pub(crate) reason: Option<String>,
    /// 기다린 시간의 글. 기다리는 상태에만 있다.
    pub(crate) elapsed: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Buttons {
    pub(crate) try_it: Option<String>,
    pub(crate) topics: Option<String>,
    pub(crate) back: Option<String>,
    pub(crate) cancel: Option<String>,
    pub(crate) primary: String,
    pub(crate) ready: bool,
}

/// 갤러리의 고정 상태 표본. 행 번호는 카드의 행 순서다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub hovered_row: Option<usize>,
    pub focused_row: Option<usize>,
    pub copied: bool,
    pub copy_hovered: bool,
}

impl LessonCard {
    pub(crate) fn is_picture(&self) -> bool {
        self.picture.is_some()
    }

    /// 기다리는 상태를 구별하는 값. 상태가 바뀌면 달라진다. 기다리지 않으면 `None`이다.
    pub(crate) fn waiting_on(&self) -> Option<&str> {
        self.status
            .as_ref()
            .filter(|status| status.kind == StatusKind::Wait)
            .map(|status| status.text.as_str())
    }

    /// 기다린 시간을 붙인다. 10초가 되기 전에는 붙이지 않는다.
    pub fn waited(mut self, seconds: u64, tr: Translate<'_>) -> Self {
        if let Some(status) = &mut self.status
            && status.kind == StatusKind::Wait
            && seconds >= SHOW_ELAPSED_FROM
        {
            status.elapsed = Some(tasty_i18n::elapsed_label(seconds, tr));
        }
        self
    }
}

/// 기다린 시간을 보이기 시작하는 초.
const SHOW_ELAPSED_FROM: u64 = 10;
