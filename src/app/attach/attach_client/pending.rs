//! Application values identify the sole target; Remote retains pending connection resources.

use super::projection::mirror_id_needs;
use super::wire::mirror_event_from_control;
use crate::app::App;
use crate::runtime::engine::engine_session::EngineId;
use crate::view::ui::View as _;
use std::sync::Arc;
use tasty_remote::pending_connection::{ConnectionTarget, ConnectionTicket};

#[derive(Clone)]
pub(crate) struct PendingMirrorInstall {
    pub engine: EngineId,
    pub window: Option<winit::window::WindowId>,
    pub view: Option<std::sync::Weak<()>>,
    pub selection: Option<std::sync::Weak<()>>,
    pub activate: bool,
    /// 연결할 저장된 원격 행. 행 없는 수동 요청과 새 행을 만드는 팝업 연결은 None이다.
    pub row: Option<u32>,
    /// 행의 연결 대상. 처리 중에 행의 대상이 바뀌거나 행이 닫히면 이 시도를 버린다.
    pub binding: Option<tasty_model::RemoteBinding>,
    /// 행의 연결 토큰. 행을 닫거나 사용자가 끊으면 바뀌어 진행 중인 시도가 낡은 것이 된다.
    pub row_token: Option<std::sync::Weak<()>>,
    pub reconnect: Option<(u32, tasty_remote::connection::ConnectionEpoch)>,
    pub resync: bool,
    /// 최종 결과를 받을 요청의 run. 결과 없이 모든 사본이 사라지면 `cancelled`로 끝난다.
    pub run: Option<crate::request_runs::RunGuard>,
    /// 사용자가 원격 연결 팝업에서 시작했다. 실패하면 시작한 창에 토스트를 띄운다.
    pub user: bool,
    /// 저장된 행의 연결 버튼을 직접 누른 경우. IPC도 explicit일 수 있다.
    pub user_connect: bool,
    /// 저장 행의 연결 경로(`connect_saved_row`)에 사용자가 직접 요청한 연결로 들어와 시작했거나 그런
    /// 연결이 이 시도에 합류했다. 연결 버튼·행 메뉴의 연결(`SavedRowAction::Connect`), `remote.connect`,
    /// 원격 팝업이 형상이 남은 행을 그 행의 재연결로 넘길 때 true다. 원격 팝업이 연 연결을 직접 설치하는
    /// 시도는 이 값이 false이고 `user`가 true다. 행을 다시 열기·재활성화·부팅 복원·포커스로 시작한 시도는
    /// 바로 시도해도 false다. 같은 대상의 강제 끊김 표지가 시도 중에 저장돼도 이 값이나 `user`가 true인
    /// 시도는 사용자 시도로 보아 막지 않는다(`App::auto_attempt_blocked`).
    pub explicit: bool,
    /// 행 없는 수동 요청(`remote.attach`·`attach.into_gui`)의 대상. 같은 대상의 새 요청은
    /// 진행 중인 이전 요청을 대체한다.
    pub manual: Option<String>,
    /// 연결할 때 고른 attach 프로필 이름. 설치할 때 세션에 옮겨 원격 호스트 표시의 글자가 된다.
    pub profile: Option<String>,
    /// 붙을 원격 workspace id. 연결을 큐에 넣을 때 정해진다.
    pub remote_workspace: Option<u32>,
    /// 끝점을 해석한 시도의 번호(`remote.attach` 응답의 `attempt`). 연결을 큐에 넣을 때 큐가 새 시도
    /// 번호를 따로 발급하므로, 거절 기록은 요청이 받은 이 번호로 남긴다. 해석 없이 바로 큐에 넣은
    /// 연결은 None이고, 그때는 큐의 시도 번호를 쓴다.
    pub resolve_attempt: Option<u64>,
    /// 연결을 큐에 넣을 때의 끝점 포트([`tasty_remote::transport::AttachEndpoint::port`]). 직접 포트면 건
    /// 포트, SSH 경로면 [`tasty_remote::transport::SSH_ENDPOINT_PORT`]다. handshake 자기 거절 기록의
    /// `port`·`via_ssh`를 실제로 간 경로로 남긴다. 큐에 넣기 전에는 None이다.
    pub endpoint_port: Option<u16>,
    /// 연결을 큐에 넣을 때 서버에 보내기로 정한 직전 연결. 큐에 넣은 뒤에는 바뀌지 않는다. 큐에 넣기 전이거나
    /// 이을 연결이 없으면 None이다.
    pub sent_resume: Option<tasty_ipc::remote_link::ResumeClaim>,
    /// A new mirror for a graph retry must contain this terminal before installation.
    pub graph_surface: Option<u32>,
    /// 튜토리얼의 연습 공간이면 그 준비 표. 설치의 성공이나 실패를 그 튜토리얼이 받는다. 튜토리얼이 준비를
    /// 그만두면 이 시도를 버린다.
    pub tutorial: Option<std::sync::Weak<()>>,
}

impl PendingMirrorInstall {
    /// 이미 있는 mirror에 다시 붙는 시도면 그 로컬 workspace. 새 mirror를 만드는 시도는 None이다.
    fn mirror_workspace(&self) -> Option<u32> {
        self.row
            .or_else(|| self.reconnect.as_ref().map(|(workspace, _)| *workspace))
    }

    /// 이 시도를 기다리는 요청에 최종 결과를 남긴다. 처음 기록한 결과만 남는다.
    pub(crate) fn finish_run(
        &self,
        state: crate::request_runs::RunState,
        result: impl Into<String>,
        extra: serde_json::Value,
    ) {
        if let Some(run) = &self.run {
            crate::request_runs::finish(run.id(), state, result, extra);
        }
    }

    pub(crate) fn fail_run(&self, reason: impl Into<String>) {
        self.finish_run(
            crate::request_runs::RunState::Failed,
            reason,
            serde_json::Value::Null,
        );
    }

    /// 저장된 행의 명시적 연결로 시작한 시도로 표시한다.
    pub(crate) fn explicit_connect(mut self, explicit: bool) -> Self {
        self.explicit = explicit;
        self
    }

    pub(crate) fn cancel_run(&self, reason: &str) {
        self.finish_run(
            crate::request_runs::RunState::Cancelled,
            reason,
            serde_json::Value::Null,
        );
    }

    /// 요청의 run을 붙인다. 정해진 결과 없이 사라지면 그 이유가 남는다.
    pub(crate) fn with_run(mut self, run: Option<u64>) -> Self {
        self.run = run.map(|run| {
            crate::request_runs::RunGuard::new(run, "the attach attempt ended without a result")
        });
        self
    }
}

/// 시작한 창이나 engine이 사라져 시도를 버릴 때의 결과.
pub(crate) const TARGET_DISCARDED: &str = "the window or engine that started the attach is gone";
impl App {
    pub(crate) fn mirror_install_target(
        &self,
        explicit: Option<EngineId>,
        row: Option<u32>,
        reconnect: Option<usize>,
        activate: bool,
    ) -> anyhow::Result<PendingMirrorInstall> {
        let row = row.or_else(|| {
            reconnect
                .and_then(|index| self.remote.sessions.get(index))
                .and_then(|session| session.state.saved_row)
        });
        let resync = reconnect
            .and_then(|index| self.remote.sessions.get(index))
            .is_some_and(|session| session.state.resync_pending.is_some());
        let old = reconnect
            .and_then(|index| self.remote.sessions.get(index))
            .map(|session| {
                (
                    session.state.local_workspace,
                    session.transport.frame_tx.epoch(),
                )
            });
        let explicit = explicit.filter(|id| {
            row.is_some()
                || old.is_some()
                || self.engines.get(*id).is_none_or(|e| {
                    crate::app::display::guards::display_allows_new_workspace(e.persistence)
                })
        });
        let engine = explicit
            .or_else(|| {
                old.as_ref().and_then(|(workspace, _)| {
                    self.engines
                        .all_sessions()
                        .find(|engine| engine.core_state.has_workspace(*workspace))
                        .map(|engine| engine.id)
                })
            })
            .or_else(|| {
                row.and_then(|workspace| {
                    self.engines
                        .all_sessions()
                        .find(|engine| engine.core_state.has_workspace(workspace))
                        .map(|engine| engine.id)
                })
            })
            .or_else(|| {
                use crate::view::main::role::{RoleScope, first_in};
                let roles = self.window_roles();
                self.view
                    .focused_view_id
                    .filter(|wid| {
                        roles
                            .iter()
                            .any(|(w, r)| w == wid && RoleScope::MainOnly.admits(*r))
                    })
                    .or_else(|| first_in(RoleScope::MainOnly, roles))
                    .and_then(|id| self.engines.of_window(id))
            })
            .ok_or_else(|| anyhow::anyhow!("no engine is available to receive a mirror"))?;
        let window = self.engines.window_of(engine);
        let main = window
            .and_then(|window| self.view.views.get(&window))
            .and_then(|view| view.as_main());
        if old.is_none() && main.is_none() {
            anyhow::bail!("mirror creation has no originating View");
        }
        let owner = self
            .engines
            .get(engine)
            .ok_or_else(|| anyhow::anyhow!("mirror target engine missing"))?;
        let binding = row.and_then(|id| {
            owner
                .find_workspace_index_for_id(id)
                .and_then(|index| owner.workspace_at(index))
                .and_then(|workspace| workspace.remote_row.clone())
        });
        let row_token = row
            .and_then(|id| owner.remote.client.row_tokens.get(&id))
            .map(Arc::downgrade);
        // 재연결은 처음 연결한 프로필을 그대로 쓴다. 저장된 행은 행의 프로필이다.
        // 수동 요청은 호출자가 자기 프로필로 바꾼다.
        let profile = match reconnect.and_then(|index| self.remote.sessions.get(index)) {
            Some(session) => session.state.profile.clone(),
            None => binding.as_ref().map(|binding| binding.profile.clone()),
        };
        Ok(PendingMirrorInstall {
            profile,
            remote_workspace: None,
            resync,
            binding,
            row_token,
            engine,
            window,
            view: main.map(|main| main.base.state.identity()),
            selection: main.map(|main| main.state.navigation.generation()),
            activate,
            row,
            reconnect: old,
            run: None,
            user: false,
            user_connect: false,
            explicit: false,
            manual: None,
            resolve_attempt: None,
            graph_surface: None,
            endpoint_port: None,
            sent_resume: None,
            tutorial: None,
        })
    }
    pub(crate) fn mirror_install_target_is_current(&self, target: &PendingMirrorInstall) -> bool {
        let Some(engine) = self.engines.get(target.engine) else {
            return false;
        };
        if target.row.is_none()
            && target.reconnect.is_none()
            && !crate::app::display::guards::display_allows_new_workspace(engine.persistence)
        {
            return false;
        }
        if let Some(row) = target.row {
            let current = engine
                .find_workspace_index_for_id(row)
                .and_then(|index| engine.workspace_at(index));
            if current.is_none_or(|workspace| workspace.remote_row != target.binding)
                || target.row_token.as_ref().is_none_or(|token| {
                    engine
                        .remote
                        .client
                        .row_tokens
                        .get(&row)
                        .is_none_or(|current| !token.ptr_eq(&Arc::downgrade(current)))
                })
            {
                return false;
            }
        }
        if let Some((workspace, epoch)) = &target.reconnect {
            return engine.has_workspace(*workspace)
                && self.remote.sessions.iter().any(|session| {
                    session.state.local_workspace == *workspace
                        && session.transport.frame_tx.epoch().same(epoch)
                });
        }
        target.window.is_some_and(|window| {
            self.engines.of_window(window) == Some(target.engine)
                && self
                    .view
                    .views
                    .get(&window)
                    .and_then(|view| view.as_main())
                    .is_some_and(|main| {
                        target
                            .view
                            .as_ref()
                            .is_some_and(|identity| main.base.state.matches_identity(identity))
                            && target.tutorial.as_ref().is_none_or(|ticket| {
                                main.state.tutorial.matches_preparation(ticket)
                            })
                    })
        })
    }
    /// 시작한 창이 사라져 버린 설치 대기가 그 행의 진행 중 표지를 가졌으면 지운다. 행 토큰이
    /// 그대로일 때만 이 시도의 표지다. 행을 닫거나 끊거나 팝업이 넘겨받으면 토큰이 바뀌고, 표지는
    /// 그쪽이 정리하거나 새 시도가 가진다. 첫 연결은 다시 보이거나 다시 고를 때 연결하도록 남긴다.
    /// 그 행을 기다리던 요청과 합류한 run 은 다음 `advance_row_waits` 가 행 사실(창 없음이면
    /// window_parked)로 끝낸다.
    fn end_discarded_row_attempt(&mut self, target: &PendingMirrorInstall) {
        let Some(row) = target.row else {
            return;
        };
        let owned = target.row_token.as_ref().is_some_and(|token| {
            self.engines.get(target.engine).is_some_and(|engine| {
                engine
                    .remote
                    .client
                    .row_tokens
                    .get(&row)
                    .is_some_and(|current| token.ptr_eq(&Arc::downgrade(current)))
            })
        });
        if !owned || !self.remote.active.remove(&row) {
            return;
        }
        if target.reconnect.is_none() {
            self.remote.pending_reactivation.insert(row);
        }
    }

    /// 설치 단계에서 버린 재동기화 시도의 옛 세션에 그 사실을 남긴다. 처리 단계가 같은 회차의 이벤트를 적용한
    /// 뒤 끝낸다. 여기서 바로 끝내면 옛 전송을 놓아 같은 묶음의 닫기 회신을 잃는다.
    pub(in crate::app::attach) fn note_discarded_resync(&mut self, target: &PendingMirrorInstall) {
        let Some((workspace, epoch)) = &target.reconnect else {
            return;
        };
        if let Some(end) = self
            .remote
            .sessions
            .iter_mut()
            .find(|session| {
                session.state.local_workspace == *workspace
                    && session.transport.frame_tx.epoch().same(epoch)
            })
            .and_then(|session| session.state.observed_end.as_mut())
        {
            end.resync_discarded = true;
        }
    }

    /// 그 행에 살아 있는 유효한 시도가 있는지. endpoint 해석은 시도 토큰이 살아 있고, 연결 대기는 실패하거나
    /// 거둬지지 않았으며(`connection_error`가 없음), 둘 다 설치 대상이 지금도 유효해야 한다.
    pub(crate) fn row_has_live_attempt(&self, row: u32) -> bool {
        let attempts = &self.state.mirror_attempts;
        attempts.endpoint_snapshot().iter().any(|(token, target)| {
            token.is_active()
                && target.row == Some(row)
                && self.mirror_install_target_is_current(target)
        }) || attempts
            .connection_snapshot()
            .iter()
            .any(|(ticket, target)| {
                target.row == Some(row)
                    && self.remote.connection_error(*ticket).is_none()
                    && self.mirror_install_target_is_current(target)
            })
    }

    /// `endpoint`가 없으면 `port`는 직접 포트이고, 연결할 때 알려진 홈에서 그 포트의 레코드를 찾는다.
    pub(crate) fn queue_mirror_connection(
        &mut self,
        target: PendingMirrorInstall,
        port: u16,
        workspace: u32,
        endpoint: Option<tasty_remote::transport::AttachEndpoint>,
    ) -> anyhow::Result<()> {
        self.queue_mirror_connection_with(target, port, workspace, endpoint, None)
    }

    /// 터널 없이 직접 건 포트. `record`가 없으면 연결할 때 알려진 홈에서 그 포트의 레코드를 찾는다.
    pub(crate) fn queue_direct_mirror_connection(
        &mut self,
        target: PendingMirrorInstall,
        port: u16,
        workspace: u32,
        record: Option<std::path::PathBuf>,
    ) -> anyhow::Result<()> {
        self.queue_mirror_connection_with(target, port, workspace, None, record)
    }

    fn queue_mirror_connection_with(
        &mut self,
        mut target: PendingMirrorInstall,
        port: u16,
        workspace: u32,
        endpoint: Option<tasty_remote::transport::AttachEndpoint>,
        record: Option<std::path::PathBuf>,
    ) -> anyhow::Result<()> {
        if !self.mirror_install_target_is_current(&target) {
            self.remote.retire_endpoint(endpoint);
            target.cancel_run(TARGET_DISCARDED);
            anyhow::bail!("mirror origin was retired before connection");
        }
        let options = self.attach_options(&target);
        target.sent_resume = options.resume;
        queue_on(
            &mut self.state.mirror_attempts,
            &mut self.remote,
            target,
            ConnectionTarget {
                port,
                workspace,
                row: None,
                binding: None,
                record,
                options,
            },
            endpoint,
            self.attach_client_wake.waker(),
            self.services.attach_heartbeat.get(),
        )
    }
    /// 서버에 밝힐 양보 의사와 직전 연결. 양보 의사는 연결할 때의 설정값이 그 연결에 남는다. 직전 연결은 이
    /// mirror가 앞서 붙은 적이 있을 때만 싣는다. 저장된 원격 행은 앱을 다시 시작하기 전의 연결도 잇고, 자기 것이
    /// 없는 자동 연결은 같은 대상의 직전 연결을 싣는다(`last_link_of_target`). 같은 대상의 다른 행이 더 새 연결을
    /// 설치했으면 이 행의 자기 기록은 지워져 있어(`note_installed_link`) 그 최신 연결을 싣는다.
    pub(in crate::app::attach) fn attach_options(
        &self,
        target: &PendingMirrorInstall,
    ) -> tasty_ipc::remote_link::AttachOptions {
        let resume = target
            .mirror_workspace()
            .and_then(|workspace| self.remote.last_links.get(&workspace).copied())
            .or_else(|| self.last_link_of_target(target))
            .map(|link| tasty_ipc::remote_link::ResumeClaim {
                explicit: link.explicit || target.explicit || target.user,
                ..link
            });
        tasty_ipc::remote_link::AttachOptions {
            yields: self
                .services
                .attach_yield_first
                .load(std::sync::atomic::Ordering::Relaxed),
            resume,
            // 끝점이 아는 값이라 handshake가 채운다(`attach_handshake`).
            expect_instance: None,
        }
    }
    /// 회차의 설치 단계. 관측 단계가 찍은 시도 목록만 돈다. 결과를 거두는 일과 만료는 관측 단계가 했다.
    pub(crate) fn poll_pending_mirror_installs(
        &mut self,
        intake: &super::round_intake::RoundIntake,
    ) {
        for (ticket, target) in intake.tickets.iter().cloned() {
            // 앞서 설치한 다른 행의 연결이 이 시도를 버렸으면 run과 행 상태는 이미 정리됐다.
            if intake.ended_before_install.contains(&ticket)
                || !self.state.mirror_attempts.has_connection(ticket)
            {
                continue;
            }
            if !self.mirror_install_target_is_current(&target) {
                target.cancel_run(TARGET_DISCARDED);
                self.state
                    .mirror_attempts
                    .cancel_connection(ticket, &mut self.remote);
                if target.resync {
                    self.note_discarded_resync(&target);
                }
                // 재동기화 시도를 버려도 그 행에 살아 있는 다른 시도가 있으면 진행 표지는 그 시도의 것이다.
                if !(target.resync && target.row.is_some_and(|row| self.row_has_live_attempt(row)))
                {
                    self.end_discarded_row_attempt(&target);
                }
                continue;
            }
            if self.drop_attempt_for_force_detached_target(
                &target,
                super::saved_row::DropSite::InstallStage,
            ) {
                self.state
                    .mirror_attempts
                    .cancel_connection(ticket, &mut self.remote);
                continue;
            }
            if let Some(error) = self.remote.connection_error(ticket) {
                self.fail_pending_mirror(ticket, &target, error);
                continue;
            }
            if target.reconnect.is_some() && self.engines.window_of(target.engine).is_none() {
                continue;
            }
            let Some(prepared) = self.remote.prepared_connection(ticket) else {
                continue;
            };
            let Some(engine) = self.engines.get(target.engine) else {
                continue;
            };
            let admission = mirror_id_needs(
                &prepared.tree,
                prepared.surfaces.len(),
                // 저장된 행에 처음 붙을 때는 그 행의 ID를 쓴다.
                target.reconnect.is_none() && target.row.is_none(),
            )
            .and_then(|needed| {
                engine
                    .runtime
                    .ids
                    .ensure(&needed)
                    .map_err(anyhow::Error::new)
            });
            if let Err(error) = admission {
                if matches!(
                    error.downcast_ref::<crate::runtime::journaling::id_reservations::ReservationError>(),
                    Some(crate::runtime::journaling::id_reservations::ReservationError::Pending)
                ) {
                    (engine.runtime.waker)();
                    continue;
                }
                self.fail_pending_mirror(ticket, &target, error.to_string());
                continue;
            }
            let Some(prepared) = self.remote.take_connection(ticket) else {
                continue;
            };
            self.state.mirror_attempts.finish_connection(ticket);
            if let Some(expected) = target.graph_surface
                && !prepared.surfaces.iter().any(|s| {
                    s["role"] == "terminal" && s["remote_id"].as_u64() == Some(u64::from(expected))
                })
            {
                prepared.transport.close_locally();
                target.finish_run(
                    crate::request_runs::RunState::Failed,
                    "graph base unavailable",
                    serde_json::json!({"graph_surface_gone": true}),
                );
                continue;
            }
            let link = prepared.resume_claim();
            let installed = if let Some((workspace, epoch)) = &target.reconnect {
                let index = self.remote.sessions.iter().position(|session| {
                    session.state.local_workspace == *workspace
                        && session.transport.frame_tx.epoch().same(epoch)
                });
                match index {
                    Some(index) => self
                        .install_reconnected_mirror(index, &target, prepared)
                        .map(|_| *workspace),
                    None => {
                        // 꺼낸 연결을 바로 반납한다. 소켓을 회수 스레드에 맡기지 않는다.
                        prepared.transport.close_locally();
                        Err(anyhow::anyhow!("reconnect target retired"))
                    }
                }
            } else {
                self.install_new_mirror(&target, prepared)
            };
            match installed {
                Ok(workspace) => {
                    self.note_installed_link(workspace, link, target.explicit || target.user);
                    target.finish_run(
                        crate::request_runs::RunState::Succeeded,
                        format!("attached as workspace {workspace}"),
                        serde_json::json!({ "workspace_id": workspace }),
                    );
                    if target.activate
                        && let Some(window) = target.window
                        && let Some((main, engine)) = self.engines().window_pair(window)
                        && target
                            .view
                            .as_ref()
                            .is_some_and(|view| main.base.state.matches_identity(view))
                        && target.selection.as_ref().is_some_and(|selection| {
                            main.state.navigation.matches_generation(selection)
                        })
                        && engine.has_workspace(workspace)
                    {
                        self.focus_mirror_workspace(workspace);
                    }
                    self.finish_tutorial_practice(&target, workspace);
                    if let Some(row) = target.row {
                        crate::app::attach::auto_attach::forget_row_backoff(&mut self.remote, row);
                        self.remote.refusals.clear_notice(row);
                    }
                }
                Err(error) => self.fail_pending_mirror(ticket, &target, error.to_string()),
            }
        }
        self.forget_superseded_links();
    }
    pub(crate) fn fail_pending_mirror(
        &mut self,
        ticket: ConnectionTicket,
        target: &PendingMirrorInstall,
        error: String,
    ) {
        let attempt = target
            .resolve_attempt
            .or_else(|| self.remote.connection_attempt(ticket));
        // 문구로 평탄화하기 전의 분류. 연결 대기를 지우기 전에 읽는다.
        let origin = self.remote.connection_failure_origin(ticket);
        if let (Some(workspace), Some(link)) = (
            target.mirror_workspace(),
            self.remote.connection_unanswered_link(ticket),
        ) {
            self.remember_uninstalled_link(workspace, link, false);
        }
        self.state
            .mirror_attempts
            .cancel_connection(ticket, &mut self.remote);
        // SSH 너머나 다른 로컬 포트로 닿은 자기 자신은 handshake가 판정한다. 거절을 IPC(`remote.refusals`)로
        // 조회할 수 있게, 큐에 넣은 끝점의 포트·경로로 남긴다.
        let itself = crate::app::attach::auto_attach::failure_notice(
            &anyhow::anyhow!(error.clone()),
            origin,
        ) == Some(tasty_remote::refusal::RowNoticeKind::SelfInstance);
        if itself
            && let (Some(attempt), Some(remote_workspace), Some(port)) =
                (attempt, target.remote_workspace, target.endpoint_port)
        {
            self.remote
                .refusals
                .record(tasty_remote::refusal::AttachRefusal {
                    attempt,
                    row_workspace: target.row,
                    remote_workspace,
                    port,
                    via_ssh: port == tasty_remote::transport::SSH_ENDPOINT_PORT,
                    reconnect: target.reconnect.is_some(),
                });
        }
        tracing::warn!(engine=?target.engine,"mirror connection could not be installed: {error}");
        // 상태 전이는 서버 거절 머리가 남은 원 오류로 분류한다. 번역한 문장은 run 결과와 토스트에만 쓴다.
        let shown = describe_attach_error(
            &error,
            origin,
            target.remote_workspace,
            target.profile.as_deref(),
        );
        if target.graph_surface.is_some() {
            let held = crate::app::attach::auto_attach::failure_notice(
                &anyhow::anyhow!(error.clone()),
                origin,
            ) == Some(tasty_remote::refusal::RowNoticeKind::Occupied);
            target.finish_run(
                crate::request_runs::RunState::Failed,
                shown.clone(),
                serde_json::json!({"graph_held":held}),
            );
        } else {
            target.fail_run(format!("the mirror could not be installed: {shown}"));
        }
        let shown_in_tutorial = target.tutorial.as_ref().is_some_and(|ticket| {
            use tasty_remote::transport::{REJECTED_TARGET_CHANGED, attach_rejection_reason};
            use tasty_tutorial::SetupError;
            let failure = match attach_rejection_reason(&error) {
                Some(REJECTED_TARGET_CHANGED) => SetupError::TargetChanged,
                _ => SetupError::Other(Some(shown.clone())),
            };
            let missing = crate::app::attach::auto_attach::failure_notice(
                &anyhow::anyhow!(error.clone()),
                origin,
            ) == Some(tasty_remote::refusal::RowNoticeKind::RemoteWorkspaceMissing);
            self.fail_tutorial_connection(ticket, missing, failure)
        });
        if target.user && !shown_in_tutorial {
            self.toast_attach_failure(target, &shown);
        }
        if target.resync
            && let Some((workspace, epoch)) = &target.reconnect
            && let Some(index) = self.remote.sessions.iter().position(|session| {
                session.state.local_workspace == *workspace
                    && session.transport.frame_tx.epoch().same(epoch)
            })
        {
            self.remote.sessions[index].state.resync_pending = None;
            if target.row.is_some() {
                self.enter_reconnecting(index);
            } else {
                let session = self.remote.sessions.remove(index);
                self.cleanup_mirror_workspace(&session, true);
            }
        }
        if let Some(row) = target.row {
            self.remote.active.remove(&row);
            if target.reconnect.is_some() {
                self.on_reconnect_failure(row, &anyhow::anyhow!(error), origin);
            } else if let Some(binding) = &target.binding {
                self.on_first_connect_failed(row, binding, &anyhow::anyhow!(error), origin);
            }
        }
    }
}

/// 사람이 고칠 수 없는 실패는 그 이유 문장으로 바꾼다. 판이 맞지 않는 상대는 행 안내와 같은 비호환
/// 문장(내부 사유 코드 `incompatible`을 보이지 않는다), 서버의 mirror 체인 거절은 체인 문장, 조회한 상대와
/// 다른 인스턴스에 닿은 연결은 대상 변경 문장, 점유 거절은 다른 클라이언트가 붙어 있다는 문장이다.
/// 라이브러리 실패의 문구에는 상대가 보낸 설명이 들어갈 수 있어 서버 거절 사유로 읽지 않는다
/// ([`crate::app::attach::auto_attach::FailureOrigin`]). 나머지는 그대로 둔다.
pub(crate) fn describe_attach_error(
    error: &str,
    origin: crate::app::attach::auto_attach::FailureOrigin,
    remote_workspace: Option<u32>,
    profile: Option<&str>,
) -> String {
    use crate::app::attach::auto_attach::FailureOrigin;
    use tasty_remote::refusal::RowNoticeKind;
    let reason = match origin {
        FailureOrigin::Occupied { .. } => {
            return crate::i18n::t_fmt(
                "remote.row.reason.occupied",
                &remote_workspace.map_or_else(|| "?".to_string(), |id| id.to_string()),
            );
        }
        FailureOrigin::Library { notice, .. } => (notice == Some(RowNoticeKind::Incompatible))
            .then_some(tasty_remote::transport::REJECTED_INCOMPATIBLE),
        FailureOrigin::Message => tasty_remote::transport::attach_rejection_reason(error),
    };
    match reason {
        Some(tasty_remote::transport::REJECTED_MIRROR_WORKSPACE) => crate::i18n::t_fmt(
            "remote.row.reason.chain",
            &remote_workspace.map_or_else(|| "?".to_string(), |id| id.to_string()),
        ),
        Some(tasty_remote::transport::REJECTED_INCOMPATIBLE) => {
            incompatible_text(profile.unwrap_or("?"))
        }
        Some(tasty_remote::transport::REJECTED_TARGET_CHANGED) => {
            crate::i18n::t_fmt("remote.row.reason.target_changed", profile.unwrap_or("?"))
        }
        _ => error.to_string(),
    }
}

/// 판이 맞지 않는 상대의 사용자 안내(행 안내와 같은 문장). 라이브러리 오류 전문과 내부 사유 코드는
/// 보이지 않는다.
pub(crate) fn incompatible_text(profile: &str) -> String {
    crate::i18n::t_fmt("remote.row.reason.incompatible", profile)
}

impl App {
    /// 팝업에서 시작한 시도가 실패하면 그 창에만 알린다. 창이 바뀌었으면 띄우지 않는다.
    pub(crate) fn toast_attach_failure(&mut self, target: &PendingMirrorInstall, error: &str) {
        let Some(window) = target.window else {
            return;
        };
        let Some((main, _)) = self.engines_mut().window_pair(window) else {
            return;
        };
        if !target
            .view
            .as_ref()
            .is_some_and(|view| main.base.state.matches_identity(view))
        {
            return;
        }
        let base = crate::i18n::t("attach.toast.mirror_connect_failed");
        let message = crate::i18n::fit_fragment(error, |fragment| format!("{base} ({fragment})"));
        main.state.toasts.push(
            message,
            crate::adapters::ui::ToastKind::Error,
            crate::adapters::ui::ToastScope::Window,
        );
        main.mark_dirty();
    }
}

/// 같은 대상의 이전 시도를 대체하고 연결을 큐에 넣는다. 큐가 거절하면 target이 이 함수 안에서
/// 사라지므로, 결과 없이 사라졌다는 `cancelled`보다 먼저 구체적인 실패를 run에 남긴다.
pub(super) fn queue_on(
    attempts: &mut super::attempts::MirrorAttempts,
    remote: &mut tasty_remote::outbound::Remote,
    mut target: PendingMirrorInstall,
    connection: ConnectionTarget,
    endpoint: Option<tasty_remote::transport::AttachEndpoint>,
    wake: Arc<dyn Fn() + Send + Sync>,
    heartbeat_timeout: std::time::Duration,
) -> anyhow::Result<()> {
    target.remote_workspace = Some(connection.workspace);
    target.endpoint_port = Some(connection.port);
    attempts.supersede_connections(&target, remote);
    attempts.supersede_manual(&target, remote);
    let ticket = remote
        .queue_connection(
            ConnectionTarget {
                row: target.row,
                binding: target.binding.clone(),
                ..connection
            },
            endpoint,
            wake,
            mirror_event_from_control,
            heartbeat_timeout,
        )
        .map_err(|error| {
            target.fail_run(format!(
                "the mirror connection could not be queued: {error}"
            ));
            anyhow::Error::msg(error)
        })?;
    attempts.register_connection(ticket, target);
    Ok(())
}

/// 설치 단계가 지금 전송의 재동기화 시도를 낡음으로 버렸다고 기록했는지.
pub(super) fn resync_discard_recorded(
    sess: &tasty_remote::client_session::AttachClientSession,
) -> bool {
    let current = sess.transport.frame_tx.epoch();
    sess.state
        .observed_end
        .as_ref()
        .is_some_and(|end| end.resync_discarded && end.epoch.same(&current))
}

impl super::output::DisconnectDisposition {
    /// 처리 단계가 정한 끝이 없을 때(`None`) 낡음으로 버린 재동기화를 지금 끝낼지 본다. 서버 닫기 회신과 지금
    /// 전송의 멈춤은 그보다 앞서 정해진다. `phase`는 이벤트 적용 전의 값이다. 닫기 회신이 있을 수 있는 이벤트가
    /// 남았으면 다음 회차로 넘기고, 다른 시도의 실패가 이미 재동기화를 끝냈으면(`resync_pending` 없음) 끝내지
    /// 않는다. 저장 행은 재연결(`App::reconnect_ended_session`), 에이전트 mirror는 정리로 간다.
    pub(super) fn after_discard(
        self,
        sess: &tasty_remote::client_session::AttachClientSession,
        phase: tasty_remote::client_session::SessionState,
        events_deferred: bool,
    ) -> Self {
        let due = self == Self::None
            && phase == tasty_remote::client_session::SessionState::Connected
            && !events_deferred
            && sess.state.resync_pending.is_some()
            && resync_discard_recorded(sess);
        match (due, sess.state.saved_row) {
            (false, _) => self,
            (true, Some(_)) => Self::Reconnect,
            (true, None) => Self::Cleanup,
        }
    }
}

// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다(preset_shutdown_tests 와 같다).
#[cfg(all(test, target_os = "linux"))]
#[path = "tests/pending_failure_tests.rs"]
mod failure_tests;
