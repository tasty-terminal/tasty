//! 튜토리얼의 원격 확인과 연습 공간. 원격 조회 세션(worker, 취소, 제한 시간)을 그대로 쓰고 결과를 튜토리얼이
//! 준 표로 돌려준다. 표가 맞는 튜토리얼이 없으면 그만둔 요청이므로 결과를 버린다.
use std::sync::Weak;

use tasty_remote::browser::{BROWSE_DEADLINE, BrowserUpdate, CheckedPeer, FailureCause};
use tasty_tutorial::{CheckFailure, RemoteAnswer, SetupError, TutorialRuntime};
use winit::window::WindowId;

use super::super::App;
use super::remote_browser::{BrowserTarget, next_id};
use crate::adapters::ui::tutorial::network;
use crate::app::attach::attach_client::pending::PendingMirrorInstall;
use crate::state::MainViewState;

#[derive(Clone, Debug)]
pub(crate) enum TutorialRequest {
    /// `profile`의 상대가 구성된 마스터인지 묻는다. 표는 `TutorialRuntime::begin_check`가 준다.
    Check { ticket: Weak<()>, profile: String },
    /// 확인한 마스터에 workspace를 만들고 붙는다. 표는 `TutorialRuntime::begin_preparation`이 준다.
    Prepare { ticket: Weak<()> },
}

/// 튜토리얼이 연 조회가 지금 하는 일.
pub(crate) enum TutorialStage {
    Checking(Weak<()>),
    /// 확인을 마쳤다. 확인한 상대에 연습 공간을 만들 수 있다.
    Checked,
    /// 만들기 요청을 보냈으면 준비를 그만둬도 결과를 받을 때까지 이 단계에 남는다.
    Creating(Weak<()>),
    Connecting {
        ticket: Weak<()>,
        /// 이번에 만든 것이 아니라 전에 만들어 둔 workspace에 연결한다.
        reused: bool,
    },
}

/// 상대의 답을 이 컴퓨터의 그래프와 같은 규칙으로 읽는다. 모르는 역할은 마스터가 아니다.
fn answer(peer: CheckedPeer) -> Result<RemoteAnswer, CheckFailure> {
    let shown = peer
        .graph
        .map(network::read_graph)
        .transpose()
        .map_err(CheckFailure::Unreachable)?
        .unwrap_or_default();
    Ok(RemoteAnswer {
        role: peer.role.map(|name| {
            network::role(tasty_settings::NetworkRole::parse(&name).unwrap_or_default())
        }),
        device: shown.master,
        connected: shown.connected,
    })
}

impl App {
    /// 튜토리얼이 `holds`를 만족하는 창 상태와 그 창. 보관된 상태면 창이 없다.
    fn tutorial_view(
        &mut self,
        holds: impl Fn(&TutorialRuntime) -> bool,
    ) -> Option<(&mut MainViewState, Option<WindowId>)> {
        self.view
            .views
            .iter_mut()
            .filter_map(|(id, w)| Some((&mut w.as_main_mut()?.state, Some(*id))))
            .chain(self.engines.parked_popup_views_mut().map(|s| (s, None)))
            .find(|(state, _)| holds(&state.tutorial))
    }

    pub(super) fn tutorial_remote_request(&mut self, request: TutorialRequest) {
        match request {
            TutorialRequest::Check { ticket, profile } => self.start_check(ticket, profile),
            TutorialRequest::Prepare { ticket } => {
                if let Err(error) = self.start_practice(&ticket) {
                    self.fail_tutorial_practice(&ticket, error);
                }
            }
        }
    }

    fn start_check(&mut self, ticket: Weak<()>, profile: String) {
        let view = self
            .tutorial_view(|tutorial| tutorial.matches_check(&ticket))
            .map(|(state, _)| state.webview_identity.clone());
        let Some((view, engine)) =
            view.and_then(|view| self.view_state_engine(&view).map(|engine| (view, engine)))
        else {
            return;
        };
        let id = next_id();
        self.state.remote_browsers.insert(
            id,
            BrowserTarget {
                engine,
                view,
                profile: profile.clone(),
                tutorial: Some(TutorialStage::Checking(ticket.clone())),
            },
        );
        let wake = self.browser_wake();
        if let Err(message) = self.remote.begin_check(id, profile, wake) {
            self.end_check(id, &ticket, Err(CheckFailure::Unreachable(message)));
        }
    }

    /// 확인의 결과를 튜토리얼에 준다. 구성된 마스터가 아니면 조회도 끝낸다.
    fn end_check(
        &mut self,
        id: u64,
        ticket: &Weak<()>,
        result: Result<RemoteAnswer, CheckFailure>,
    ) {
        let mut confirmed = false;
        let instance = self.remote.browser_instance(id).map(str::to_owned);
        if let Some((state, window)) = self.tutorial_view(|tutorial| tutorial.matches_check(ticket))
        {
            state.tutorial.finish_check(ticket, result);
            confirmed = state.tutorial.remote_master().is_some();
            if confirmed {
                state.tutorial.keep_created_on(instance.as_deref());
            }
            self.mark_view_dirty(window);
        }
        if confirmed {
            self.set_stage(id, TutorialStage::Checked);
        } else {
            self.remote.cancel_browser(id);
            self.state.remote_browsers.remove(&id);
        }
    }

    fn set_stage(&mut self, id: u64, stage: TutorialStage) {
        if let Some(target) = self.state.remote_browsers.get_mut(&id) {
            target.tutorial = Some(stage);
        }
    }

    /// 확인한 마스터에 연습 공간을 준비한다. 보낸 만들기가 아직 진행 중이면 그 결과를 기다리고, 전에 만들어 둔
    /// workspace가 있으면 그것에 연결한다. 둘 다 없을 때만 새로 만든다.
    fn start_practice(&mut self, ticket: &Weak<()>) -> Result<(), SetupError> {
        let Some((state, _)) = self.tutorial_view(|tutorial| tutorial.matches_preparation(ticket))
        else {
            return Ok(());
        };
        let view = state.webview_identity.clone();
        // 다시 확인하면 앞 조회는 다음 폴링에서 정리되므로 그 전에는 둘일 수 있다. 번호가 큰 것이 지금 것이다.
        let id = self
            .state
            .remote_browsers
            .iter()
            .filter(|(_, target)| target.tutorial.is_some() && target.view.ptr_eq(&view))
            .map(|(id, _)| *id)
            .max()
            .ok_or(SetupError::CheckEnded)?;
        let (profile, instance) = self.checked_host(id).ok_or(SetupError::CheckEnded)?;
        if let Some(running) = self.running_creation(&view, &profile, &instance) {
            self.set_stage(running, TutorialStage::Creating(ticket.clone()));
            return Ok(());
        }
        let made = self
            .view_state_mut(&view)
            .and_then(|(state, _)| state.tutorial.created_practice(&profile, &instance));
        if let Some(workspace) = made {
            return self.connect_practice(id, workspace, ticket, true);
        }
        let inherit_cwd = self.browser_inherit_cwd(id);
        let wake = self.browser_wake();
        self.remote
            .create_in_browser(id, wake, inherit_cwd)
            .map_err(|reason| SetupError::Other(Some(reason)))?;
        self.set_stage(id, TutorialStage::Creating(ticket.clone()));
        Ok(())
    }

    /// 조회 `id`가 확인한 상대의 프로필과 인스턴스.
    fn checked_host(&self, id: u64) -> Option<(String, String)> {
        let profile = self.state.remote_browsers.get(&id)?.profile.clone();
        Some((profile, self.remote.browser_instance(id)?.to_owned()))
    }

    /// 창 상태 `view`가 같은 호스트에 보낸, 아직 끝나지 않은 만들기의 조회. 다시 확인했으면 앞 확인의 조회일 수 있다.
    fn running_creation(&self, view: &Weak<()>, profile: &str, instance: &str) -> Option<u64> {
        self.state
            .remote_browsers
            .iter()
            .find(|(id, target)| {
                matches!(target.tutorial, Some(TutorialStage::Creating(_)))
                    && target.view.ptr_eq(view)
                    && target.profile == profile
                    && self.remote.browser_instance(**id) == Some(instance)
            })
            .map(|(id, _)| *id)
    }

    /// 만든 workspace에 붙는다.
    fn connect_practice(
        &mut self,
        id: u64,
        workspace: u32,
        ticket: &Weak<()>,
        reused: bool,
    ) -> Result<(), SetupError> {
        let open = self.browser_workspace_is_open(id, workspace);
        if let Some((state, window)) =
            self.tutorial_view(|tutorial| tutorial.matches_preparation(ticket))
        {
            state.tutorial.preparation_connecting(ticket);
            if open {
                state.tutorial.forget_created();
            }
            self.mark_view_dirty(window);
        }
        if open {
            return Err(SetupError::AlreadyOpen);
        }
        let engine = self
            .state
            .remote_browsers
            .get(&id)
            .map(|target| target.engine)
            .ok_or(SetupError::CheckEnded)?;
        self.connect_browser(id, engine, workspace, Some(ticket.clone()))
            .map_err(|reason| SetupError::Other(Some(reason)))?;
        let ticket = ticket.clone();
        self.set_stage(id, TutorialStage::Connecting { ticket, reused });
        Ok(())
    }

    /// 튜토리얼이 연 조회의 결과를 받는다.
    pub(super) fn apply_tutorial_update(&mut self, id: u64, update: BrowserUpdate) {
        let Some(target) = self.state.remote_browsers.get_mut(&id) else {
            return;
        };
        let view = target.view.clone();
        match (target.tutorial.take(), update) {
            (Some(TutorialStage::Checking(ticket)), BrowserUpdate::Checked(peer)) => {
                self.end_check(id, &ticket, answer(peer));
            }
            (
                Some(TutorialStage::Checking(ticket)),
                BrowserUpdate::Failed { cause, message, .. },
            ) => {
                let failure = if cause == FailureCause::TimedOut {
                    CheckFailure::TimedOut {
                        secs: BROWSE_DEADLINE.as_secs(),
                    }
                } else {
                    CheckFailure::Unreachable(message)
                };
                self.end_check(id, &ticket, Err(failure));
            }
            (Some(TutorialStage::Creating(ticket)), BrowserUpdate::Created(workspace)) => {
                self.set_stage(id, TutorialStage::Checked);
                // 그만둔 뒤에 온 결과도 기억한다. 다시 누르면 이 workspace에 연결한다.
                if let Some((profile, instance)) = self.checked_host(id)
                    && let Some((state, _)) = self.view_state_mut(&view)
                {
                    state
                        .tutorial
                        .remember_created(&profile, &instance, workspace);
                }
                let waited = self
                    .tutorial_view(|tutorial| tutorial.matches_preparation(&ticket))
                    .is_some();
                if waited && let Err(error) = self.connect_practice(id, workspace, &ticket, false) {
                    self.fail_tutorial_practice(&ticket, error);
                }
            }
            (
                Some(TutorialStage::Creating(ticket)),
                BrowserUpdate::Failed { cause, message, .. },
            ) => {
                self.set_stage(id, TutorialStage::Checked);
                let error = match cause {
                    FailureCause::TimedOut => SetupError::NoAnswer,
                    FailureCause::TargetChanged => SetupError::TargetChanged,
                    FailureCause::Other => SetupError::Other(Some(message)),
                };
                self.fail_tutorial_practice(&ticket, error);
            }
            (stage, _) => {
                tracing::warn!("a tutorial lookup got a result it did not ask for");
                self.set_stage(id, stage.unwrap_or(TutorialStage::Checked));
            }
        }
    }

    /// 튜토리얼이 그만둔 조회를 끝내고, 결과 없이 사라진 연결을 실패로 알린다.
    pub(super) fn settle_tutorial_browsers(&mut self) {
        self.withdraw_abandoned_creations();
        let connecting: Vec<_> = self
            .state
            .remote_browsers
            .iter()
            .filter_map(|(id, target)| match &target.tutorial {
                Some(TutorialStage::Connecting { ticket, .. }) => Some((*id, ticket.clone())),
                _ => None,
            })
            .collect();
        if !connecting.is_empty() {
            let pending = self.state.mirror_attempts.connection_snapshot();
            for (id, ticket) in connecting {
                let waits = pending.iter().any(|(_, target)| {
                    target
                        .tutorial
                        .as_ref()
                        .is_some_and(|held| held.ptr_eq(&ticket))
                });
                if !waits {
                    self.set_stage(id, TutorialStage::Checked);
                    self.fail_tutorial_practice(&ticket, SetupError::Other(None));
                }
            }
        }
        let opened: Vec<_> = self
            .state
            .remote_browsers
            .iter()
            .filter(|(_, target)| target.tutorial.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in opened {
            if !self.tutorial_wants(id) {
                self.remote.cancel_browser(id);
                self.state.remote_browsers.remove(&id);
            }
        }
    }

    /// 그만둔 준비의 만들기를 아직 보내지 않았으면 보내지 않게 한다.
    fn withdraw_abandoned_creations(&mut self) {
        let creating: Vec<_> = self
            .state
            .remote_browsers
            .iter()
            .filter_map(|(id, target)| match &target.tutorial {
                Some(TutorialStage::Creating(ticket)) => Some((*id, ticket.clone())),
                _ => None,
            })
            .collect();
        for (id, ticket) in creating {
            let waited = self
                .tutorial_view(|tutorial| tutorial.matches_preparation(&ticket))
                .is_some();
            if !waited && self.remote.withdraw_creation(id) {
                self.set_stage(id, TutorialStage::Checked);
            }
        }
    }

    /// 조회를 연 튜토리얼이 아직 그 결과를 쓰는지. 확인 중이면 그 확인을, 그 뒤에는 확인된 마스터를 본다. 보낸 만들기는
    /// 튜토리얼을 떠났어도 만든 workspace를 알 때까지 기다린다.
    fn tutorial_wants(&mut self, id: u64) -> bool {
        let Some(target) = self.state.remote_browsers.get(&id) else {
            return false;
        };
        let (view, profile) = (target.view.clone(), target.profile.clone());
        let checking = match &target.tutorial {
            Some(TutorialStage::Creating(_)) => return true,
            Some(TutorialStage::Checking(ticket)) => Some(ticket.clone()),
            // 같은 창이 다시 확인했으면 앞 조회는 쓰지 않는다.
            Some(TutorialStage::Checked)
                if self.state.remote_browsers.iter().any(|(other, newer)| {
                    *other > id && newer.tutorial.is_some() && newer.view.ptr_eq(&view)
                }) =>
            {
                return false;
            }
            _ => None,
        };
        self.view_state_mut(&view)
            .is_some_and(|(state, _)| match checking {
                Some(ticket) => state.tutorial.matches_check(&ticket),
                None => state.tutorial.remote_master() == Some(profile.as_str()),
            })
    }

    /// 설치한 원격 workspace를 튜토리얼의 연습 공간으로 준다.
    pub(crate) fn finish_tutorial_practice(
        &mut self,
        target: &PendingMirrorInstall,
        workspace: u32,
    ) {
        let Some(ticket) = &target.tutorial else {
            return;
        };
        let context = target.window.and_then(|window| {
            let (main, engine) = self.engines().window_pair(window)?;
            let found = engine
                .workspaces()
                .into_iter()
                .find(|found| found.id == workspace)?;
            let pane = main.state.navigation.pane_id(found)?;
            let tab = main
                .state
                .navigation
                .tab_id(found.pane_layout().find_pane(pane)?)?;
            Some(tasty_tutorial::PracticeContext {
                workspace,
                pane,
                tab,
            })
        });
        let Some(context) = context else {
            self.fail_tutorial_practice(ticket, SetupError::Other(None));
            return;
        };
        if let Some((state, window)) =
            self.tutorial_view(|tutorial| tutorial.matches_preparation(ticket))
        {
            state.tutorial.prepared(context);
            state.tutorial.forget_created();
            self.mark_view_dirty(window);
        }
    }

    /// 만든 workspace로의 연결이 실패했다. `missing`은 마스터가 그런 workspace가 없다고 답했는지다. 전에 만들어 둔
    /// 것이 사라졌으면 새로 만들고, 그 밖에는 실패를 튜토리얼에 준다. 그 준비를 기다리는 튜토리얼이 없으면 거짓이다.
    pub(crate) fn fail_tutorial_connection(
        &mut self,
        ticket: &Weak<()>,
        missing: bool,
        error: SetupError,
    ) -> bool {
        let Some((state, window)) =
            self.tutorial_view(|tutorial| tutorial.matches_preparation(ticket))
        else {
            return false;
        };
        if !missing {
            return self.fail_tutorial_practice(ticket, error);
        }
        state.tutorial.forget_created();
        state.tutorial.preparation_creating(ticket);
        let lookup =
            self.state
                .remote_browsers
                .iter()
                .find_map(|(id, target)| match &target.tutorial {
                    Some(TutorialStage::Connecting {
                        ticket: held,
                        reused: true,
                    }) if held.ptr_eq(ticket) => Some(*id),
                    _ => None,
                });
        // 방금 만든 것이 없다고 하면 다시 만들어도 같으므로 실패로 알린다.
        let Some(id) = lookup else {
            return self.fail_tutorial_practice(ticket, error);
        };
        self.set_stage(id, TutorialStage::Checked);
        self.mark_view_dirty(window);
        match self.start_practice(ticket) {
            Ok(()) => true,
            Err(error) => self.fail_tutorial_practice(ticket, error),
        }
    }

    /// 연습 공간의 준비 실패를 튜토리얼에 준다. 그 준비를 기다리는 튜토리얼이 없으면 거짓이다.
    pub(crate) fn fail_tutorial_practice(&mut self, ticket: &Weak<()>, error: SetupError) -> bool {
        let Some((state, window)) =
            self.tutorial_view(|tutorial| tutorial.matches_preparation(ticket))
        else {
            return false;
        };
        state.tutorial.preparation_failed(error);
        self.mark_view_dirty(window);
        true
    }
}

// X11 이벤트 루프로 App을 만드는 시험이라 Linux에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "tests/tutorial_remote_tests.rs"]
mod tests;
