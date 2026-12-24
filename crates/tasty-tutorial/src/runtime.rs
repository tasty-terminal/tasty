//! View-local tour transitions. Geometry, input routing and persistence are adapters.
mod branch;
mod check;
mod created;
#[cfg(test)]
mod network_tests;
mod observe;

use super::catalog::{BranchResume, Requirement, Topic, all_topics, segment};
use super::lesson::CommandShell;
use super::network::NetworkObservation;
use super::request::{CheckState, SetupError, Ticket};

pub use branch::{ChoiceMove, StepPosition};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveTutorial {
    pub topic: usize,
    pub step: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PracticeContext {
    pub workspace: u32,
    pub pane: u32,
    pub tab: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PracticeEvent {
    SplitSurface {
        workspace: u32,
        pane: u32,
        tab: u32,
    },
    NewTab {
        workspace: u32,
        pane: u32,
        tab: u32,
    },
    SwitchTab {
        workspace: u32,
        pane: u32,
        from: u32,
        to: u32,
    },
    SplitPane {
        workspace: u32,
        original: u32,
        new_pane: u32,
    },
    OpenPalette,
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub completed: bool,
    pub started: bool,
    pub resume: usize,
    pub row_version: i64,
    pub dirty: bool,
}

pub struct TutorialRuntime {
    pub(crate) topics: &'static [Topic],
    pub active: Option<ActiveTutorial>,
    pub pending_start: Option<usize>,
    pub popup_selected: usize,
    pub track: crate::catalog::Track,
    pub(crate) plugin_guides: Vec<(crate::PluginGuide, bool)>,
    pub progress: Vec<Progress>,
    pub practice: Option<PracticeContext>,
    /// 연습 터미널에서 마지막으로 본 셸.
    pub(crate) practice_shell: CommandShell,
    pub preparing: bool,
    /// 원격에 연습 공간을 만들었고 그곳에 연결하는 중이다.
    pub(crate) connecting: bool,
    preparation: Ticket,
    /// 원격에 만들었지만 아직 연습 공간으로 열지 못한 workspace. 앱을 끄면 잊는다.
    created: Option<created::CreatedPractice>,
    pub keyboard_focus: bool,
    pub(crate) focused_step: Option<ActiveTutorial>,
    /// 카드가 기다리는 것: 단계, 상태 글, 시작한 때(egui 시각).
    pub(crate) waiting: Option<(ActiveTutorial, String, f64)>,
    pub callout_rect: Option<egui::Rect>,
    /// 직전 패스에 말풍선을 실제로 그렸는지(메인 창 패스 시작 `InputPassState::begin_key_pass` 가 거짓으로 비우고
    /// `draw_tutorial_overlay` 가 그린 뒤 참으로 적는다. 중단도 비운다). 경로의 Window 붙은
    /// 노드 생산자(`key_nodes::attached_popups`)가 이 값만 읽는다.
    pub callout_drawn: bool,
    pub save_error: bool,
    pub setup_error: Option<SetupError>,
    pub catalog_loaded: bool,
    fulfilled: Vec<bool>,
    /// 고른 갈래(`Entry::branches`의 번호)와 프로필 이름.
    branch: Option<usize>,
    profile: Option<String>,
    check: CheckState,
    master_device: Option<String>,
    check_ticket: Ticket,
    network: NetworkObservation,
    /// 새 실행을 기다리기 시작할 때 이미 있던 실행의 id.
    known_runs: Option<Vec<String>>,
}

impl Default for TutorialRuntime {
    fn default() -> Self {
        Self::with_topics(all_topics())
    }
}

impl TutorialRuntime {
    /// 내장 목록 대신 `topics`를 쓴다.
    pub fn with_topics(topics: &'static [Topic]) -> Self {
        Self {
            topics,
            active: None,
            pending_start: None,
            popup_selected: 0,
            track: Default::default(),
            plugin_guides: Vec::new(),
            progress: vec![Progress::default(); topics.len()],
            practice: None,
            practice_shell: CommandShell::default(),
            preparing: false,
            connecting: false,
            preparation: Ticket::default(),
            created: None,
            keyboard_focus: false,
            focused_step: None,
            waiting: None,
            callout_rect: None,
            callout_drawn: false,
            save_error: false,
            setup_error: None,
            catalog_loaded: false,
            fulfilled: Vec::new(),
            branch: None,
            profile: None,
            check: CheckState::Idle,
            master_device: None,
            check_ticket: Ticket::default(),
            network: NetworkObservation::default(),
            known_runs: None,
        }
    }

    pub fn begin_preparation(&mut self) -> std::sync::Weak<()> {
        self.preparing = true;
        self.connecting = false;
        self.setup_error = None;
        self.preparation.issue()
    }
    pub fn matches_preparation(&self, ticket: &std::sync::Weak<()>) -> bool {
        self.preparing && self.preparation.matches(ticket)
    }
    pub fn preparation_failed(&mut self, error: SetupError) {
        self.cancel_preparation();
        self.setup_error = Some(error);
    }
    /// 진행 중인 준비 요청을 버린다. 그 요청의 늦은 결과는 표가 맞지 않는다.
    pub fn cancel_preparation(&mut self) {
        self.preparation.cancel();
        self.preparing = false;
        self.connecting = false;
    }
    /// 연습 공간을 만들었고 이제 연결한다. 그만둔 준비의 표면 무시한다.
    pub fn preparation_connecting(&mut self, ticket: &std::sync::Weak<()>) {
        if self.matches_preparation(ticket) {
            self.connecting = true;
        }
    }
    /// 연결하려던 workspace가 없어 새로 만든다. 그만둔 준비의 표면 무시한다.
    pub fn preparation_creating(&mut self, ticket: &std::sync::Weak<()>) {
        if self.matches_preparation(ticket) {
            self.connecting = false;
        }
    }

    pub fn request_start(&mut self, topic: usize) {
        if topic < self.progress.len() && self.entry(topic).visible {
            self.pending_start = Some(topic);
        }
    }

    pub fn start_pending(&mut self) {
        let Some(topic) = self.pending_start.take() else {
            return;
        };
        let def = self.entry(topic);
        let (steps, branches) = (def.steps, def.branches);
        // Runtime object IDs cannot be resumed after returning to the catalog.
        let mut step = if def.plugin.is_none() && matches!(def.id, "layout-practice" | "layout") {
            0
        } else {
            self.progress[topic].resume.min(steps.len() - 1)
        };
        let start = segment(steps, branches, step).start;
        let branch = branches.iter().position(|branch| branch.start == start);
        if branch.is_some_and(|branch| branches[branch].resume == BranchResume::FirstStep) {
            step = start;
        }
        self.focused_step = None;
        self.active = Some(ActiveTutorial { topic, step });
        self.progress[topic].started = true;
        self.fulfilled = vec![false; steps.len()];
        self.cancel_preparation();
        self.setup_error = None;
        self.forget_master();
        self.branch = branch;
        self.profile = None;
        self.keyboard_focus = true;
    }

    pub fn ready(&self) -> bool {
        let Some(active) = self.active else {
            return false;
        };
        match self.entry(active.topic).steps[active.step].requirement {
            Requirement::Read => true,
            Requirement::ChooseBranch => self.branch.is_some(),
            Requirement::ConfirmMaster => matches!(self.check, CheckState::Succeeded { .. }),
            _ => match self.judgement() {
                Some(judgement) => judgement == crate::Judgement::Met,
                None => self.fulfilled[active.step],
            },
        }
    }

    /// True only when the final step completes. A disabled Next never advances.
    pub fn advance(&mut self) -> bool {
        let Some(active) = self.active else {
            return false;
        };
        if !self.ready() {
            return false;
        }
        let Some(next) = self.next_step(active) else {
            self.progress[active.topic].completed = true;
            self.interrupt();
            self.progress[active.topic].resume = 0;
            return true;
        };
        self.move_to(active.topic, next);
        false
    }

    pub fn back(&mut self) {
        if let Some(active) = self.active {
            let step = self.previous_step(active).unwrap_or(active.step);
            self.move_to(active.topic, step);
        }
    }

    pub fn interrupt(&mut self) {
        if let Some(a) = self.active.take() {
            self.popup_selected = a.topic;
            self.progress[a.topic].resume = a.step;
            self.progress[a.topic].dirty = true;
        }
        self.cancel_preparation();
        self.forget_master();
        self.keyboard_focus = false;
        self.callout_rect = None;
        self.callout_drawn = false;
    }

    pub fn prepared(&mut self, context: PracticeContext) {
        if !self.preparing {
            return;
        }
        self.cancel_preparation();
        self.practice = Some(context);
        self.practice_shell = CommandShell::default();
        if let Some(a) = self.active {
            self.fulfilled[a.step] = true;
        }
    }

    /// 연습 터미널에 셸이 보일 때 부른다. 다른 프로그램이 도는 동안에는 부르지 않아 앞의 셸을 유지한다.
    pub fn observe_practice_shell(&mut self, shell: CommandShell) {
        self.practice_shell = shell;
    }

    pub fn observe(&mut self, event: PracticeEvent) {
        let Some(a) = self.active else {
            return;
        };
        let req = self.entry(a.topic).steps[a.step].requirement;
        let matched = match (req, self.practice, event) {
            (Requirement::OpenPalette, _, PracticeEvent::OpenPalette) => true,
            (
                Requirement::SplitSurface,
                Some(c),
                PracticeEvent::SplitSurface {
                    workspace,
                    pane,
                    tab,
                },
            ) => (c.workspace, c.pane, c.tab) == (workspace, pane, tab),
            (
                Requirement::NewTab,
                Some(c),
                PracticeEvent::NewTab {
                    workspace,
                    pane,
                    tab,
                },
            ) => c.workspace == workspace && c.pane == pane && c.tab != tab,
            (
                Requirement::SwitchTab,
                Some(c),
                PracticeEvent::SwitchTab {
                    workspace,
                    pane,
                    from,
                    to,
                },
            ) => c.workspace == workspace && c.pane == pane && from != to && to == c.tab,
            (
                Requirement::SplitPane,
                Some(c),
                PracticeEvent::SplitPane {
                    workspace,
                    original,
                    ..
                },
            ) => c.workspace == workspace && c.pane == original,
            _ => false,
        };
        if matched {
            self.fulfilled[a.step] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_preparation_cannot_complete_a_new_attempt() {
        let mut runtime = TutorialRuntime::default();
        let old = runtime.begin_preparation();
        assert!(runtime.matches_preparation(&old));
        runtime.interrupt();
        let current = runtime.begin_preparation();
        assert!(!runtime.matches_preparation(&old));
        assert!(runtime.matches_preparation(&current));
        runtime.preparation_failed(SetupError::Other(Some("disk full".into())));
        assert!(!runtime.matches_preparation(&current));
        assert_eq!(
            runtime.setup_error,
            Some(SetupError::Other(Some("disk full".into())))
        );
    }

    #[test]
    fn completion_survives_replay_and_interruption() {
        let mut r = TutorialRuntime::default();
        r.request_start(0);
        r.start_pending();
        for _ in 0..all_topics()[0].steps.len() - 1 {
            assert!(!r.advance());
        }
        assert!(r.advance());
        assert!(r.progress[0].completed);
        assert!(r.active.is_none());
        r.request_start(0);
        r.start_pending();
        r.advance();
        r.interrupt();
        assert!(r.progress[0].completed);
        assert_eq!(r.progress[0].resume, 1);
    }
    #[test]
    fn practice_needs_the_right_object_and_does_not_auto_advance() {
        let mut r = TutorialRuntime::default();
        r.request_start(2);
        r.start_pending();
        assert!(!r.advance());
        assert_eq!(r.active.unwrap().step, 0);
        r.preparing = true;
        r.prepared(PracticeContext {
            workspace: 1,
            pane: 2,
            tab: 3,
        });
        r.advance();
        r.observe(PracticeEvent::SplitSurface {
            workspace: 9,
            pane: 2,
            tab: 3,
        });
        assert!(!r.ready());
        r.observe(PracticeEvent::SplitSurface {
            workspace: 1,
            pane: 2,
            tab: 3,
        });
        assert!(r.ready());
        assert_eq!(r.active.unwrap().step, 1);
        r.advance();
        assert!(!r.ready());
        r.back();
        assert!(r.ready());
    }
    #[test]
    fn interrupted_setup_cannot_reenter() {
        let mut r = TutorialRuntime::default();
        r.request_start(2);
        r.start_pending();
        r.preparing = true;
        r.interrupt();
        r.prepared(PracticeContext {
            workspace: 1,
            pane: 2,
            tab: 3,
        });
        assert!(r.active.is_none());
        assert!(r.practice.is_none());
    }
}
