//! 저장된 원격 행의 직전 연결 기록. 다음 요청이 이을 연결을 정하고, 같은 대상의 다른 행이 새 연결을 설치하면 낡은
//! 기록과 그 기록을 실은 자동 연결을 정리한다. docs/dev-guide/attach-behavior.md 의 양보와 인수 참조.

use crate::app::App;
use tasty_model::RemoteBinding;

impl App {
    /// 서버가 점유자로 알 수 있는 이 workspace의 연결을 기억한다. 사라진 mirror의 기록은 함께 버린다. 저장된
    /// 원격 행이면 다시 시작한 뒤에도 잇도록 연결 대상으로 저장한다. 이 앱의 연결이었다는 사실(`own_links`)은
    /// 기록이 지워지거나 덮인 뒤에도 남긴다.
    pub(crate) fn remember_link(
        &mut self,
        workspace: u32,
        link: tasty_ipc::remote_link::ResumeClaim,
    ) {
        let engines = &self.engines;
        self.remote.last_links.retain(|id, _| {
            engines
                .all_sessions()
                .any(|session| session.core_state.has_workspace(*id))
        });
        self.remote.last_links.insert(workspace, link);
        self.remote.own_links.insert((link.client, link.instance));
        self.remote.superseded_rows.remove(&workspace);
        let Some(binding) = self.saved_row_binding(workspace) else {
            return;
        };
        let link = tasty_ipc::remote_link::ResumeClaim {
            explicit: false,
            ..link
        };
        let list = &self.services.registries.remote_last_links;
        if list.read(|links| links.get(&binding)) != Some(link) {
            list.update(|links| links.set(binding, link));
        }
    }

    /// 설치하지 못하고 끝난 연결을 직전 연결로 남긴다. 서버가 점유자로 받아들였다가 양보로 넘겼을 수 있어, 다음 자동
    /// 연결이 이 번호를 이어야 서버가 알아본다. 같은 대상의 다른 행이 더 새 연결을 설치했으면(`superseded`,
    /// `superseded_rows`) 이 앱의 연결이었다는 사실만 남기고 직전 연결은 덮지 않는다.
    pub(in crate::app::attach) fn remember_uninstalled_link(
        &mut self,
        workspace: u32,
        link: tasty_ipc::remote_link::ResumeClaim,
        superseded: bool,
    ) {
        self.remote.own_links.insert((link.client, link.instance));
        if !superseded && !self.remote.superseded_rows.contains(&workspace) {
            self.remember_link(workspace, link);
        }
    }

    /// 재연결 시간이 지나 버린 시도의 링크를 직전 연결로 남긴다(`remember_uninstalled_link`). 버린 시도의 결과는 순서가
    /// 뒤바뀌어 도착할 수 있으므로, 저장된 직전 연결이 같은 서버의 더 큰 번호면 그것이 최신이다. 번호는 서버 실행마다
    /// 차례로 발급한다.
    pub(super) fn remember_abandoned_link(
        &mut self,
        row: u32,
        link: tasty_ipc::remote_link::ResumeClaim,
        superseded: bool,
    ) {
        let newer_saved = self.saved_row_binding(row).is_some_and(|binding| {
            self.services
                .registries
                .remote_last_links
                .read(|links| links.get(&binding))
                .is_some_and(|saved| saved.instance == link.instance && saved.client > link.client)
        });
        self.remember_uninstalled_link(row, link, superseded || newer_saved);
    }

    /// 재연결 시간이 지나 곧 버릴 시도가 서버에서 받은 번호를 직전 연결로 남긴다. 답을 받지 못하고 끝난 링크와, 준비된
    /// 연결(전송이 이미 끝났어도)이다.
    pub(super) fn remember_expired_link(
        &mut self,
        row: u32,
        ticket: tasty_remote::pending_connection::ConnectionTicket,
    ) {
        let link = self.remote.connection_unanswered_link(ticket).or_else(|| {
            self.remote
                .prepared_connection(ticket)
                .and_then(|prepared| prepared.resume_claim())
        });
        if let Some(link) = link {
            self.remember_abandoned_link(row, link, false);
        }
    }

    /// 버린 시도가 뒤늦게 돌려준 링크 가운데 행의 연결 대상이 그대로인 것. 이 앱의 연결이었다는 사실을 먼저 남겨, 함께
    /// 온 거절이 그 링크를 점유자로 들어도 남의 점유로 읽지 않게 한다.
    pub(super) fn take_current_late_links(
        &mut self,
    ) -> Vec<tasty_remote::pending_connection::LateLink> {
        let mut links = self.remote.take_late_links();
        links.retain(|late| self.saved_row_binding(late.row).as_ref() == Some(&late.target));
        for late in &links {
            self.remote
                .own_links
                .insert((late.link.client, late.link.instance));
        }
        links
    }

    /// 설치한 연결을 이 workspace의 직전 연결로 삼는다. 서버 인스턴스를 모르면(`None`) 다음 요청이 이을 수
    /// 없으므로 앞의 기록을 지운다. 새 연결이 받아들여졌으니 기동 때 읽은 값은 쓰지 않는다.
    ///
    /// 재연결 시간이 지나 버린 시도의 늦은 결과는 이 행이 버렸든 같은 대상의 다른 행이 버렸든 같은 규칙을 따른다
    /// (`forget_late_refusals_of_target`). 늦은 링크는 이 앱의 연결로만 기억하고 이 연결을 덮지
    /// 않는다(`remember_abandoned_link`). 늦은 거절은 `explicit`(사용자가 요청한 연결)이면 쓰지 않는다. 자동 연결이면
    /// 강제 끊김만 쓰지 않고, 남의 점유 거절은 뒤늦게 와도 대상을 막는다. 그때 이 연결은 유지되지만 끊긴 뒤 자동으로
    /// 다시 붙지 않는다. 다만 `explicit`이거나 연결 대상이 없는 행이면 이 행이 버린 시도의 늦은 결과를 링크까지 모두
    /// 버린다.
    ///
    /// 같은 대상의 다른 행이 기억하던 더 오래된 연결도 지워, 그 행의 자동 연결이 대상의 최신 연결을 잇게 한다(`last_link_of_target`).
    /// 다만 그 행의 시도가 받은 실패를 설치 단계가 아직 처리하지 않았으면, 자기 연결의 정리 지연인지 가릴 수 있게
    /// 처리한 뒤에 지운다(`forget_superseded_links`). 지운 연결을 점유자로 든 거절도 남의 점유로 읽지
    /// 않는다(`own_holder`). 다른 행이 이미 큐에 넣은 자동 연결도 결과가 없고 최신 연결을 싣지 않았으면
    /// 버린다(`discard_outdated_resumes`). 그렇게 버린 시도의 늦은 점유 거절은 이 설치도, 같은 대상의 다른 행이 그
    /// 뒤에 하는 설치도 지우지 않는다.
    pub(crate) fn note_installed_link(
        &mut self,
        workspace: u32,
        link: Option<tasty_ipc::remote_link::ResumeClaim>,
        explicit: bool,
    ) {
        let binding = self.saved_row_binding(workspace);
        if explicit || binding.is_none() {
            self.remote.forget_late_refusals(workspace);
        }
        if let Some(binding) = &binding {
            self.remote
                .forget_late_refusals_of_target(binding, explicit);
            self.remote.restored_links.remove(binding);
            let failed = self.rows_with_a_failed_connection();
            let older: Vec<u32> = self
                .remote
                .last_links
                .keys()
                .chain(&failed)
                .copied()
                .filter(|&row| {
                    row != workspace && self.saved_row_binding(row).as_ref() == Some(binding)
                })
                .collect();
            for row in older {
                if failed.contains(&row) {
                    self.remote.superseded_rows.insert(row);
                } else {
                    self.remote.last_links.remove(&row);
                }
            }
        }
        if let Some(link) = link {
            self.remember_link(workspace, link);
            if let Some(binding) = &binding {
                self.discard_outdated_resumes(workspace, binding, link);
            }
            return;
        }
        self.remote.last_links.remove(&workspace);
        self.remote.superseded_rows.remove(&workspace);
        if let Some(binding) = &binding {
            self.forget_saved_link(binding);
        }
    }

    /// 실패가 도착했지만 설치 단계가 아직 처리하지 않은 연결을 가진 행.
    fn rows_with_a_failed_connection(&self) -> std::collections::HashSet<u32> {
        self.state
            .mirror_attempts
            .connection_snapshot()
            .into_iter()
            .filter(|(ticket, _)| self.remote.connection_error(*ticket).is_some())
            .filter_map(|(_, target)| target.row)
            .collect()
    }

    /// 다른 행이 더 새 연결을 설치한 행 가운데, 받은 실패를 설치 단계가 모두 처리한 행의 옛 연결을 지운다. 설치
    /// 단계의 끝에 부른다.
    pub(in crate::app::attach) fn forget_superseded_links(&mut self) {
        if self.remote.superseded_rows.is_empty() {
            return;
        }
        let failed = self.rows_with_a_failed_connection();
        let remote = &mut self.remote;
        remote.superseded_rows.retain(|row| {
            let waits = failed.contains(row);
            if !waits {
                remote.last_links.remove(row);
            }
            waits
        });
    }

    pub(super) fn forget_saved_link(&self, binding: &RemoteBinding) {
        let list = &self.services.registries.remote_last_links;
        if list.read(|links| links.contains(binding)) {
            list.update(|links| links.remove(binding));
        }
    }

    /// 이 실행에서 아직 붙은 적 없는 행에, 기동 때 읽은 그 대상의 직전 연결을 채운다. 행의 연결을 시작하기 전에
    /// 부른다.
    pub(super) fn restore_link(&mut self, row: u32) {
        if self.remote.last_links.contains_key(&row) {
            return;
        }
        if let Some(link) = self
            .saved_row_binding(row)
            .and_then(|binding| self.remote.restored_links.get(&binding).copied())
        {
            self.remote.last_links.insert(row, link);
        }
    }

    /// 자기 직전 연결이 없는 저장 행의 자동 연결이 대신 이을, 같은 대상의 직전 연결. 붙은 적이 없거나, 붙었지만
    /// 그 뒤 같은 대상의 다른 행이 더 새 연결을 설치한 행이다. 다른 행이 자리를 양보하고
    /// 통지를 받지 못했으면 서버가 이 값으로 알아보고 거절한다. 그 행의 `last_links`에는 넣지 않는다. 넣으면
    /// `own_holder`가 다른 행의 살아 있는 점유를 이 행의 정리 지연으로 읽는다. 사용자가 요청한 연결에는 없다.
    pub(in crate::app::attach) fn last_link_of_target(
        &self,
        target: &crate::app::attach::attach_client::pending::PendingMirrorInstall,
    ) -> Option<tasty_ipc::remote_link::ResumeClaim> {
        if target.explicit || target.user {
            return None;
        }
        let binding = target.binding.as_ref()?;
        self.services
            .registries
            .remote_last_links
            .read(|links| links.get(binding))
    }

    /// 서버가 이미 받아들여 설치만 남은 연결인지. 받아들인 뒤 끝나는 중인 연결은 아니다.
    pub(super) fn connection_was_accepted(
        &self,
        ticket: tasty_remote::pending_connection::ConnectionTicket,
    ) -> bool {
        self.remote
            .prepared_connection(ticket)
            .is_some_and(|prepared| !prepared.transport.end.is_ending())
    }

    /// `workspace` 행이 대상의 새 연결을 설치한 뒤, 같은 대상의 다른 행이 큐에 넣은 자동 연결 가운데 그 최신 연결을
    /// 싣지 않은 것을 버린다. 그대로 두면 새 연결이 양보로 끊기고 통지를 놓쳤을 때 서버가 알아보지 못해 자리를
    /// 되찾는다. 사용자가 요청한 연결, 아직 끝점을 해석하는 시도, 서버가 이미 받아들인 연결은 남긴다. 이미 실패한
    /// 연결도 남겨 설치 단계가 평소대로 분류하게 한다. 아직 거두지 않은 결과가 점유 거절일 수 있으므로 버리기 전에
    /// 기억해, 뒤늦게 오면 `collect_connection_results`가 대상을 막고 그 행의 새 시도를 거두게 한다. 늦은 강제 끊김
    /// 거절은 대체된 연결을 이은 결과일 수 있어 받지 않는다.
    ///
    /// 버린 시도의 결과를 기다리던 run은 그 행의 다음 연결을 기다린다. 재연결 중인 행은 지금 구간의 다음 예약
    /// 시도로, 세션 없는 행은 새 첫 연결로 이어진다. 재동기화 연결은 같은 회차의 처리 단계가 옛 전송의 이벤트를
    /// 적용한 뒤 재연결 중으로 바꾼다.
    fn discard_outdated_resumes(
        &mut self,
        workspace: u32,
        binding: &RemoteBinding,
        newest: tasty_ipc::remote_link::ResumeClaim,
    ) {
        let newest = tasty_ipc::remote_link::ResumeClaim {
            explicit: false,
            ..newest
        };
        for (ticket, target) in self.state.mirror_attempts.connection_snapshot() {
            let Some(row) = target.row.filter(|&row| row != workspace) else {
                continue;
            };
            if target.binding.as_ref() != Some(binding)
                || target.explicit
                || target.user
                || target.sent_resume == Some(newest)
                || self.connection_was_accepted(ticket)
                || self.remote.connection_error(ticket).is_some()
            {
                continue;
            }
            self.row_waits
                .join_run(row, target.run.as_ref().map(|run| run.take()));
            self.remote
                .expect_late_occupied_refusal(ticket, row, binding.clone());
            self.state
                .mirror_attempts
                .cancel_connection(ticket, &mut self.remote);
            let alone = self
                .state
                .mirror_attempts
                .row_attempts(row)
                .next()
                .is_none();
            if alone {
                self.abandon_row_attempts(row, "another row attached to the same target");
            }
            if target.resync {
                self.note_discarded_resync(&target);
            } else if alone && self.row_session_phase(row).is_none() && !self.row_blocked(row) {
                self.connect_saved_row(row, false);
            }
        }
    }
}
