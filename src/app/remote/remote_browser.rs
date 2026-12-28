//! App binds Remote browse tickets to the requesting engine and View incarnation.
use super::super::App;
use super::tutorial_remote::{TutorialRequest, TutorialStage};
use crate::adapters::ui::popup::kinds::remote_attach::receive_update;
use tasty_remote::browser::{BrowserUpdate, FailureCause};
#[derive(Clone, Debug)]
pub(crate) enum BrowserRequest {
    Browse {
        id: u64,
        profile: String,
        view: std::sync::Weak<()>,
    },
    Create {
        id: u64,
    },
    Offer {
        terminal: Option<u32>,
        id: u64,
        workspace: u32,
    },
    Connect {
        id: u64,
        workspace: u32,
    },
    Cancel {
        id: u64,
    },
    Tutorial(TutorialRequest),
}
/// 조회 번호. 앱 전체에서 하나뿐이다.
pub(crate) fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
pub(crate) struct BrowserTarget {
    pub(super) engine: crate::runtime::engine::engine_session::EngineId,
    /// 요청한 창 상태의 표지. 창은 필요할 때 이 표지로 찾는다(보관 중이면 없다).
    pub(super) view: std::sync::Weak<()>,
    /// 이 창에서 고른 attach 프로필 이름. 연결한 mirror의 호스트 글자가 된다.
    pub(super) profile: String,
    /// 튜토리얼이 연 조회면 지금 하는 일. 결과는 팝업 대신 튜토리얼이 받는다.
    pub(super) tutorial: Option<TutorialStage>,
}

impl App {
    pub(crate) fn remote_browser_request(
        &mut self,
        engine: crate::runtime::engine::engine_session::EngineId,
        request: BrowserRequest,
    ) -> Result<(), String> {
        let id = match &request {
            BrowserRequest::Tutorial(request) => {
                self.tutorial_remote_request(request.clone());
                return Ok(());
            }
            BrowserRequest::Browse { id, .. }
            | BrowserRequest::Offer { id, .. }
            | BrowserRequest::Create { id }
            | BrowserRequest::Connect { id, .. }
            | BrowserRequest::Cancel { id } => *id,
        };
        if matches!(request, BrowserRequest::Cancel { .. }) {
            self.remote.cancel_browser(id);
            self.state.remote_browsers.remove(&id);
            return Ok(());
        }
        let wake = self.browser_wake();
        match request {
            BrowserRequest::Browse { id, profile, view } => {
                if self.view_state_engine(&view) != Some(engine) {
                    self.fail_unowned_browse(id);
                    return Err("remote browser View disappeared".into());
                }
                let target = BrowserTarget {
                    engine,
                    view,
                    profile: profile.clone(),
                    tutorial: None,
                };
                self.state.remote_browsers.insert(id, target);
                if let Err(message) = self.remote.begin_browser(id, profile, wake) {
                    self.display_browser_update(
                        id,
                        BrowserUpdate::Failed {
                            creating: false,
                            cause: FailureCause::Other,
                            message,
                        },
                    );
                }
            }
            BrowserRequest::Create { id } => {
                if !self.browser_target_is_current(id, engine) {
                    return Err("remote browser target retired".into());
                }
                let inherit_cwd = self.browser_inherit_cwd(id);
                if let Err(message) = self.remote.create_in_browser(id, wake, inherit_cwd) {
                    self.display_browser_update(
                        id,
                        BrowserUpdate::Failed {
                            creating: true,
                            cause: FailureCause::Other,
                            message,
                        },
                    );
                }
            }
            BrowserRequest::Offer {
                id,
                workspace,
                terminal,
            } => {
                if !self.browser_target_is_current(id, engine) {
                    self.remote.cancel_browser(id);
                    self.state.remote_browsers.remove(&id);
                    return Err("remote browser target retired".into());
                }
                let route = self.remote.take_browser_connection(id)?;
                self.state.remote_browsers.remove(&id);
                self.start_workspace_offer(
                    terminal.map_or(
                        tasty_ipc::remote_link::AttachTarget::Workspace(workspace),
                        tasty_ipc::remote_link::AttachTarget::Surface,
                    ),
                    route,
                    None,
                    None,
                    self.reconnect_window(),
                )?;
            }
            BrowserRequest::Connect { id, workspace } => {
                if !self.browser_target_is_current(id, engine) {
                    self.remote.cancel_browser(id);
                    self.state.remote_browsers.remove(&id);
                    return Ok(());
                }
                self.connect_browser(id, engine, workspace, None)?;
            }
            BrowserRequest::Cancel { .. } | BrowserRequest::Tutorial(_) => {}
        }
        Ok(())
    }
    /// 조회 결과가 오면 메인 루프를 깨운다.
    pub(super) fn browser_wake(&self) -> std::sync::Arc<dyn Fn() + Send + Sync> {
        let proxy = self.view.proxy.clone();
        std::sync::Arc::new(move || {
            if proxy.send_event(crate::AppEvent::AutoAttachReady).is_err() {
                tracing::debug!("remote browser wake receiver closed");
            }
        })
    }
    fn saved_row_of(&self, profile: &str, workspace: u32) -> Option<u32> {
        self.saved_row_for_binding(&tasty_model::RemoteBinding {
            profile: profile.to_owned(),
            remote_workspace: workspace,
        })
    }
    fn row_is_connected(&self, row: u32) -> bool {
        self.remote
            .sessions
            .iter()
            .any(|session| session.state.saved_row == Some(row))
    }
    /// 조회 `id`의 상대에 있는 `workspace`가 이미 이 창들에 연결돼 있는지.
    pub(super) fn browser_workspace_is_open(&self, id: u64, workspace: u32) -> bool {
        self.state
            .remote_browsers
            .get(&id)
            .and_then(|browser| self.saved_row_of(&browser.profile, workspace))
            .is_some_and(|row| self.row_is_connected(row))
    }
    /// 조회한 상대의 `workspace`에 붙는다. `tutorial`은 그 결과를 기다리는 튜토리얼의 준비 표다.
    pub(super) fn connect_browser(
        &mut self,
        id: u64,
        engine: crate::runtime::engine::engine_session::EngineId,
        workspace: u32,
        tutorial: Option<std::sync::Weak<()>>,
    ) -> Result<(), String> {
        let profile = self
            .state
            .remote_browsers
            .get(&id)
            .map(|browser| browser.profile.clone());
        // 같은 대상의 저장된 원격 행이 있으면 새 행을 만들지 않고 그 행으로 연결한다.
        let existing = profile
            .as_ref()
            .and_then(|profile| self.saved_row_of(profile, workspace));
        if let Some(row) = existing
            && self.row_is_connected(row)
        {
            // 형상이 남은 행은 그 행의 재연결 경로로 붙인다. 팝업이 연 연결은 쓰지 않고, 목록을 준 상대만 넘긴다.
            let instance = self.remote.browser_instance(id).map(str::to_owned);
            self.remote.cancel_browser(id);
            self.state.remote_browsers.remove(&id);
            self.remote.user_disconnected.remove(&row);
            self.connect_browsed_row(row, instance);
            self.focus_mirror_workspace(row);
            return Ok(());
        }
        if let Some(row) = existing {
            self.take_over_saved_row(row);
        }
        let queued = self.queue_popup_mirror(id, engine, existing, profile, workspace, tutorial);
        if let (Err(error), Some(row)) = (&queued, existing) {
            self.end_taken_over_row(row, error);
        }
        queued
    }
    /// 팝업 연결을 그 창(저장 행이면 그 행)의 mirror 로 설치하도록 넘긴다.
    fn queue_popup_mirror(
        &mut self,
        id: u64,
        engine: crate::runtime::engine::engine_session::EngineId,
        existing: Option<u32>,
        profile: Option<String>,
        workspace: u32,
        tutorial: Option<std::sync::Weak<()>>,
    ) -> Result<(), String> {
        let mut target = self
            .mirror_install_target(existing.is_none().then_some(engine), existing, None, true)
            .map_err(|error| error.to_string())?;
        target.user = true;
        target.profile = profile.clone();
        // 튜토리얼은 연결이 실패하면 같은 상대에 다시 만들 수 있게 조회를 남긴다.
        let endpoint = if tutorial.is_some() {
            self.remote.browser_connection(id)?
        } else {
            let endpoint = self.remote.take_browser_connection(id)?;
            self.state.remote_browsers.remove(&id);
            endpoint
        };
        target.tutorial = tutorial;
        self.queue_browser_mirror(target, endpoint.port(), workspace, Some(endpoint))
            .map_err(|error| error.to_string())
    }

    /// 형상 없는 저장 행을 팝업 연결로 붙이기 전에 그 행의 자동 시도를 취소하고 표지를 지운다.
    /// 두 시도가 같은 원격 workspace 를 두고 겨루면 늦은 쪽이 occupied 로 끝나 연결된 행에 안내가 남는다.
    /// 넘겨받은 팝업 연결은 그 행의 진행 중 시도다. 연결이 끝날 때까지 행은 연결 중이고, 보류한 요청과
    /// 합류한 run 은 그 연결의 결과로 끝난다(실패는 `fail_pending_mirror`, 성공은 설치된 세션).
    pub(crate) fn take_over_saved_row(&mut self, row: u32) {
        self.abandon_row_attempts(row, "replaced by a connection from the remote popup");
        self.ensure_row_token(row);
        self.remote.user_disconnected.remove(&row);
        self.forget_force_detached_row(row);
        self.remote.pending_reactivation.remove(&row);
        self.remote.active.insert(row);
    }

    /// 넘겨받은 팝업 연결이 설치 대기열에 들기 전에 실패하면 그 행의 첫 연결 실패로 끝낸다.
    fn end_taken_over_row(&mut self, row: u32, error: &str) {
        self.remote.active.remove(&row);
        if let Some(binding) = self.saved_row_binding(row) {
            self.on_first_connect_failed(
                row,
                &binding,
                &anyhow::anyhow!(error.to_owned()),
                crate::app::attach::auto_attach::FailureOrigin::Message,
            );
        }
    }

    /// 원격 "+ 새 워크스페이스"가 싣는 cwd 상속 원본. 팝업을 연 창의 포커스가 같은 원격(같은 attach 프로필)의
    /// mirror 터미널이면 그 원격 ID 를 싣는다. client `inherit_cwd`가 꺼져 있으면 "상속 안 함"이다. 같은
    /// 서버인지 판정할 수 없으면(포커스가 로컬 surface, 프로필 없이 붙은 mirror, 다른 프로필) 싣지 않아
    /// 원격 Tasty가 자기 포커스와 자기 설정으로 정한다.
    pub(super) fn browser_inherit_cwd(&mut self, id: u64) -> Option<tasty_ipc::stream::InheritCwd> {
        let (engine, view, profile) = self
            .state
            .remote_browsers
            .get(&id)
            .map(|target| (target.engine, target.view.clone(), target.profile.clone()))?;
        let window = self.view_state_mut(&view).and_then(|(_, window)| window)?;
        let (main, session) = self.engines().window_pair(window)?;
        if self.engines.of_window(window) != Some(engine) {
            return None;
        }
        let inherit = session.runtime.settings.general.inherit_cwd;
        let focused = main
            .state
            .focused_surface_id(session.core)
            .filter(|surface| {
                session
                    .core
                    .find_surface_by_id(*surface)
                    .is_some_and(|found| found.kind() == "terminal")
            });
        let remote = focused.and_then(|local| {
            remote_surface_of_profile(
                self.remote
                    .sessions
                    .iter()
                    .map(|s| (s.state.profile.as_deref(), &s.state.remote_to_local)),
                &profile,
                local,
            )
        });
        tasty_ipc::stream::InheritCwd::of_client(inherit, remote)
    }

    fn browser_target_is_current(
        &self,
        id: u64,
        engine: crate::runtime::engine::engine_session::EngineId,
    ) -> bool {
        self.state.remote_browsers.get(&id).is_some_and(|target| {
            target.engine == engine && self.view_state_engine(&target.view) == Some(engine)
        })
    }
    fn display_browser_update(&mut self, id: u64, update: BrowserUpdate) {
        let Some(target) = self.state.remote_browsers.get(&id) else {
            return;
        };
        if !self.browser_target_is_current(id, target.engine) {
            return;
        }
        if target.tutorial.is_some() {
            self.apply_tutorial_update(id, update);
            return;
        }
        let view = target.view.clone();
        // 최초 조회가 실패하면 세션도 끝났다(`Remote::poll_browsers`).
        if let BrowserUpdate::Failed {
            creating: false, ..
        } = &update
        {
            self.state.remote_browsers.remove(&id);
        }
        if let Some((state, window)) = self.view_state_mut(&view) {
            receive_update(state, id, update);
            self.mark_view_dirty(window);
        }
    }
    /// 주인을 찾지 못한 조회 `id`를 기다리는 팝업이 있으면 실패를 넣는다. 조회 번호는 앱 전체에서 하나뿐이다.
    fn fail_unowned_browse(&mut self, id: u64) {
        let windows = self.view.views.values_mut();
        let open = windows.filter_map(|w| Some(&mut w.as_main_mut()?.state));
        for state in open.chain(self.engines.parked_popup_views_mut()) {
            let update = BrowserUpdate::Failed {
                creating: false,
                cause: FailureCause::Other,
                message: crate::i18n::t("remote_attach.owner_not_found").into(),
            };
            receive_update(state, id, update);
        }
        for view in self.view.views.values_mut() {
            view.mark_dirty();
        }
    }
    /// 다시 연 창 `to`가 없앤 창 `from`의 조회를 이어받는다. 아직 처리하지 않은 조회 요청도 함께 옮긴다.
    pub(in super::super) fn move_remote_browsers(
        &mut self,
        from: &std::sync::Weak<()>,
        to: &std::sync::Weak<()>,
    ) {
        for target in self.state.remote_browsers.values_mut() {
            if target.view.ptr_eq(from) {
                target.view = to.clone();
            }
        }
        let Some((state, _)) = self.view_state_mut(to) else {
            return;
        };
        for intent in &mut state.pending_intents {
            if let crate::intent::Intent::RemoteBrowser(BrowserRequest::Browse { view, .. }) =
                &mut intent.body
                && view.ptr_eq(from)
            {
                *view = to.clone();
            }
        }
    }
    pub(crate) fn poll_remote_browsers(&mut self) {
        self.settle_tutorial_browsers();
        let retired: Vec<_> = self
            .state
            .remote_browsers
            .iter()
            .filter(|(id, target)| !self.browser_target_is_current(**id, target.engine))
            .map(|(id, _)| *id)
            .collect();
        for id in retired {
            self.remote.cancel_browser(id);
            self.state.remote_browsers.remove(&id);
        }
        for (id, update) in self.remote.poll_browsers() {
            self.display_browser_update(id, update);
        }
    }
}

/// 로컬 mirror surface 의 원격 ID. 그 surface 를 가진 mirror 세션이 같은 attach 프로필로 연결됐을 때만 준다.
/// 세션에는 서버 `instance_id` 가 없으므로 같은 서버인지는 연결 때 고른 프로필로 판정한다.
fn remote_surface_of_profile<'a>(
    sessions: impl IntoIterator<Item = (Option<&'a str>, &'a std::collections::HashMap<u32, u32>)>,
    profile: &str,
    local: u32,
) -> Option<u32> {
    sessions
        .into_iter()
        .filter(|(session_profile, _)| *session_profile == Some(profile))
        .find_map(|(_, remote_to_local)| {
            remote_to_local
                .iter()
                .find(|(_, mapped)| **mapped == local)
                .map(|(remote, _)| *remote)
        })
}

/// `App`과 창을 만드는 데 X11 디스플레이가 필요해 Linux에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
impl App {
    /// 시험용: `window`의 창 상태가 조회 `id`를 냈다고 적는다.
    pub(crate) fn own_browser_for_test(&mut self, id: u64, window: winit::window::WindowId) {
        let engine = self.engines.of_window(window).expect("a window engine");
        let main = self.view.views.get(&window).and_then(|w| w.as_main());
        let target = BrowserTarget {
            engine,
            view: main.expect("a main window").base.state.identity(),
            profile: "host".into(),
            tutorial: None,
        };
        self.state.remote_browsers.insert(id, target);
    }

    /// 시험용: 프로필 `profile`의 목록을 `instance`에서 받은 조회 `id`에서 `workspace`를 고른다.
    pub(crate) fn pick_browsed_workspace_for_test(
        &mut self,
        id: u64,
        engine: crate::runtime::engine::engine_session::EngineId,
        profile: &str,
        instance: Option<&str>,
        workspace: u32,
    ) -> Result<(), String> {
        self.remote.list_browser_for_test(id, profile, instance);
        let target = BrowserTarget {
            engine,
            view: std::sync::Weak::new(),
            profile: profile.into(),
            tutorial: None,
        };
        self.state.remote_browsers.insert(id, target);
        self.connect_browser(id, engine, workspace, None)
    }

    /// 시험용: 조회 `id`가 `message`로 끝난 것처럼 결과를 넘긴다.
    pub(crate) fn fail_browser_for_test(&mut self, id: u64, message: &str) {
        self.display_browser_update(
            id,
            BrowserUpdate::Failed {
                creating: false,
                cause: FailureCause::Other,
                message: message.into(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::remote_surface_of_profile;
    use std::collections::HashMap;

    /// 같은 프로필의 세션만 원격 ID 를 준다. 프로필 없는 mirror 와 다른 프로필은 같은 서버로 보지 않는다.
    #[test]
    fn only_a_mirror_of_the_same_profile_names_its_remote_surface() {
        let same: HashMap<u32, u32> = [(40, 3)].into_iter().collect();
        let other: HashMap<u32, u32> = [(50, 4)].into_iter().collect();
        let unnamed: HashMap<u32, u32> = [(60, 5)].into_iter().collect();
        let sessions = || {
            [
                (Some("other"), &other),
                (None, &unnamed),
                (Some("host"), &same),
            ]
        };
        assert_eq!(remote_surface_of_profile(sessions(), "host", 3), Some(40));
        assert_eq!(remote_surface_of_profile(sessions(), "host", 4), None);
        assert_eq!(remote_surface_of_profile(sessions(), "host", 5), None);
        assert_eq!(remote_surface_of_profile(sessions(), "host", 9), None);
    }
}
