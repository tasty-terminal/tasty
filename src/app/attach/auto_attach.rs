//! 저장된 원격 행의 연결과 재연결을 처리한다.
//! SSH 연결 준비는 워커가 맡고 메인 루프가 결과를 mirror 세션에 적용한다.
//! 아직 붙지 않은 행은 그 행이 보이면(포커스된 창의 활성 workspace) 연결하고, 연결이 끊긴 행은
//! 재연결 시간 동안 예약 시각마다 다시 시도한 뒤 형상을 남긴 끊긴 행이 된다.
//! docs/dev-guide/attach-behavior.md#gui-자동-재연결-스코프 참조.

// handshake v2 로 attach 를 받는 가짜 원격 Tasty(시험 전용).
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod attach_peer;
mod blocked_target;
// 확인과 만들기까지 받는 가짜 마스터(시험 전용).
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod master_peer;
// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다(preset_shutdown_tests 와 같다).
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/browsed_row_tests.rs"]
mod browsed_row_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/explicit_after_stop_tests.rs"]
mod explicit_after_stop_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/explicit_join_tests.rs"]
mod explicit_join_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/force_detach_event_tests.rs"]
mod force_detach_event_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/force_detach_refusal_tests.rs"]
mod force_detach_refusal_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/force_detach_result_tests.rs"]
mod force_detach_result_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/force_detach_round_tests.rs"]
mod force_detach_round_tests;
mod last_link;
mod notice;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/occupied_block_tests.rs"]
mod occupied_block_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/resync_discard_tests.rs"]
mod resync_discard_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/self_refusal_tests.rs"]
mod self_refusal_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/unknown_close_notice_tests.rs"]
mod unknown_close_notice_tests;
// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다(preset_shutdown_tests 와 같다).
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/reconnect_window_tests.rs"]
mod reconnect_window_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/resume_restart_tests.rs"]
mod resume_restart_tests;
pub(crate) mod row_use;
// X11 이벤트 루프로 App 을 만드는 시험이라 Linux 에서만 컴파일한다(preset_shutdown_tests 와 같다).
#[cfg(all(test, target_os = "linux"))]
#[path = "auto_attach/tests/test_rig.rs"]
pub(crate) mod test_rig;

use std::time::Instant;

use tasty_remote::ssh;
use tasty_remote_profiles::{Passkeys, RemoteProfiles};

use crate::app::App;
use crate::view::ui::View as _;
use tasty_model::RemoteBinding;
use tasty_remote::client_session::SessionState;
use tasty_remote::outbound::{AutoAttachOutcome, ReconnectSlot};
use tasty_remote::transport::{AttachEndpoint, AttachWay};

pub(crate) use notice::{connect_failure_kind, failure_notice};
pub(crate) use tasty_remote::pending_connection::FailureOrigin;

#[cfg(test)]
use tasty_remote::reconnect::reconnect_wakeup_at;
use tasty_remote::reconnect::{reconnect_due, reconnect_window_elapsed};

/// 아직 붙지 않은 저장된 원격 행이 보일 때 첫 연결을 시작할지. 보이게 되면 바로 연결한다. 재시작 뒤
/// 복원된 활성 행, 창 포커스 전환, 이웃 행 선택도 같다. 한 번 실패한 행(`failed`)은 사용자가 그 행으로
/// 다시 옮긴 프레임(`edge_now`)에만 다시 시도하고, 원격 workspace 가 없다고 확인된 행은 시도하지 않는다.
fn first_connect_due(failed: bool, edge_now: bool, closed_elsewhere: bool) -> bool {
    (!failed || edge_now) && !closed_elsewhere
}

/// 점유 거절의 점유자가 이 앱의 어떤 연결인지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnHolder {
    /// 거절된 그 행의 직전 연결. 서버의 정리가 늦은 것이다.
    PreviousLink,
    /// 이 앱의 그 밖의 연결. 같은 대상을 쓰는 다른 행의 연결이거나, 이 실행에서 붙었다가 더 새 연결로 바뀐 연결이다.
    OtherRow,
    None,
}

impl App {
    /// 활성 workspace의 전환을 한 번 계산해 연결과 재연결이 같은 전환을 보게 한다.
    pub(crate) fn poll_auto_attach(&mut self) {
        let prev_active = self.remote.last_active_ws;
        let current_ws_id = self
            .focused_pair()
            .and_then(|(main, engine)| {
                engine
                    .core
                    .workspace_at(main.state.active_workspace_index(engine.core))
            })
            .map(|ws| ws.id);
        self.remote.last_active_ws = current_ws_id;

        self.maybe_connect_visible_row(current_ws_id, prev_active);
        self.maybe_trigger_reconnect(current_ws_id, prev_active);
        self.drain_auto_attach_results();
        self.sync_row_notices();
        self.publish_row_states();
    }

    /// 타이머만 등록·해제한다. 중단 상태를 담은 재연결 슬롯은 보존한다.
    pub(crate) fn sync_reconnect_timers(&mut self, now: Instant) {
        let mut wakeups = self.reconnect_wakeups();
        // 연결을 기다리는 요청의 상한에도 깨워 시간 초과로 답한다.
        for (row, deadline) in self.row_waits.deadlines() {
            match wakeups.iter_mut().find(|(r, _)| *r == row) {
                Some((_, at)) => *at = (*at).min(deadline),
                None => wakeups.push((row, deadline)),
            }
        }
        crate::app::ticks::timers::sync_reconnect_timers(&mut self.timers, &wakeups, now);
    }

    /// 재연결 중인 행마다 깨울 시각. 재연결 시간이 끝나는 시각에는 시도가 진행 중이어도 깨워
    /// 끊긴 행으로 바꾼다. 워커가 떠 있는 행의 다음 시도는 결과 이벤트(`AutoAttachReady`)가 깨운다.
    fn reconnect_wakeups(&self) -> Vec<(u32, Instant)> {
        let window = self.reconnect_window();
        self.remote
            .sessions
            .iter()
            .filter(|s| s.state() == SessionState::Reconnecting)
            .filter_map(|s| s.saved_row())
            .filter_map(|row| {
                let slot = self.remote.reconnect.get(&row);
                tasty_remote::reconnect::next_deadline(
                    slot,
                    window,
                    self.remote.active.contains(&row),
                )
                .map(|at| (row, at))
            })
            .collect()
    }

    /// 기동 때 저장된 강제 끊김·점유 거절 표지의 연결 대상마다 보류를 건다. 행이 언제 등록되든(레이아웃 복원,
    /// 나중의 편입, 지연 공개) 등록된 순간부터 그 행은 막힌다. 저장된 직전 연결도 함께 읽어 두고, 행의 연결을
    /// 시작할 때 채운다(`restore_link`).
    pub(crate) fn hold_marked_targets(&mut self) {
        self.remote.restored_links = self
            .services
            .registries
            .remote_last_links
            .read(|links| links.iter().collect());
        let marked = self
            .services
            .registries
            .remote_force_detached
            .read(|marks| (marks.items.clone(), marks.occupied.clone()));
        let (forced, occupied) = marked;
        self.remote
            .occupied_targets
            .extend(occupied.iter().cloned());
        for binding in forced.into_iter().chain(occupied) {
            self.remote.held.insert(binding, Default::default());
        }
    }

    /// 행이 막혔는지. 사용자가 끊은 행, 저장 표지가 있는 대상의 행, 보류된 대상의 행 가운데 명시적
    /// 연결로 풀리지 않은 행이다. 보류는 행이 아니라 연결 대상에 걸려 같은 대상의 다른 행도 막는다.
    /// 저장 표지도 직접 읽어, 기동 직후 첫 회차의 IPC도 같은 답을 낸다.
    pub(crate) fn row_blocked(&self, row: u32) -> bool {
        self.remote.user_disconnected.contains(&row)
            || self.saved_row_binding(row).is_some_and(|binding| {
                self.services
                    .registries
                    .remote_force_detached
                    .read(|marks| marks.contains(&binding))
                    || self
                        .remote
                        .held
                        .get(&binding)
                        .is_some_and(|released| !released.contains(&row))
            })
    }

    /// 자동으로 시작한 시도를 막는지. 사용자가 직접 요청한 시도(명시적 연결·원격 팝업)는 막지 않는다.
    /// 결과 소비·설치 검사·재연결 스케줄러가 모두 이 판정 하나를 쓴다.
    pub(crate) fn auto_attempt_blocked(
        &self,
        target: &crate::app::attach::attach_client::pending::PendingMirrorInstall,
    ) -> bool {
        !(target.explicit || target.user) && target.row.is_some_and(|row| self.row_blocked(row))
    }

    /// 서버가 강제로 끊은 행의 연결 대상을 저장해 재시작 뒤에도 자동으로 붙지 않게 하고, 이 실행의
    /// 보류를 건다. 표지가 새로 섰으므로 앞서 명시적 연결로 풀린 행도 다시 막힌다. 같은 대상의 진행 중 시도는 여기서
    /// 거두지 않는다. 관측 단계가 쓴 표지는 같은 회차의 설치 검사가 모든 시도에 적용하고, 그 밖에서 쓰는
    /// `keep_refusal`은 표지를 쓴 뒤 스스로 거둔다.
    pub(crate) fn mark_force_detached_row(&mut self, row: u32) {
        if let Some(binding) = self.saved_row_binding(row) {
            self.remote.held.insert(binding.clone(), Default::default());
            self.remote.occupied_targets.remove(&binding);
            self.services
                .registries
                .remote_force_detached
                .update(|marks| marks.insert(binding));
        }
    }

    /// 다른 연결이 점유하고 있어 거절된 행의 연결 대상을 강제 끊김처럼 막는다. 재시작 뒤에도, 상대가 자리를
    /// 비운 뒤에도 자동으로 붙지 않는다. 명시적 연결이 거절됐으면 그 연결이 푼 막힘을 다시 건다. 같은 대상의 다른
    /// 행이 진행하던 자동 시도와 재연결 예약도 그 자리에서 거둔다(`stop_other_rows_of_target`). `row` 자신의 시도는
    /// 부른 쪽이 정리한다.
    fn hold_occupied_row(&mut self, row: u32) {
        if let Some(binding) = self.saved_row_binding(row) {
            self.remote.held.insert(binding.clone(), Default::default());
            self.remote.occupied_targets.insert(binding.clone());
            self.services
                .registries
                .remote_force_detached
                .update(|marks| marks.insert_occupied(binding.clone()));
            tracing::info!(
                "saved remote row {row} is held by another client; it stays disconnected until an explicit connect"
            );
            self.stop_other_rows_of_target(&binding, row);
        }
    }

    /// 점유 거절이 말하는 점유자가 이 앱의 연결 가운데 무엇인지. 번호는 서버 인스턴스마다 다시 세므로 둘 다
    /// 같을 때만 자기 연결이다. 어느 하나라도 모르면 남의 점유로 본다. `last_links`에서 지워졌거나 덮인 연결도 이
    /// 실행에서 기억한 적이 있으면(`own_links`) 자기 연결이다.
    fn own_holder(&self, row: u32, origin: FailureOrigin) -> OwnHolder {
        let FailureOrigin::Occupied {
            holder: Some(holder),
            server: Some(server),
        } = origin
        else {
            return OwnHolder::None;
        };
        let same = |link: &tasty_ipc::remote_link::ResumeClaim| {
            link.client == holder && link.instance == server
        };
        if self.remote.last_links.get(&row).is_some_and(same) {
            OwnHolder::PreviousLink
        } else if self.remote.last_links.values().any(same)
            || self.remote.own_links.contains(&(holder, server))
        {
            OwnHolder::OtherRow
        } else {
            OwnHolder::None
        }
    }

    /// 명시적 연결(원격 팝업이 행을 넘겨받는 연결 포함)이 강제로 끊긴 표지를 지운다. 이후 끊김은 평소 자동 재연결 규칙을 따른다.
    /// 그 행의 보류도 풀린다. 같은 대상의 다른 행은 이 실행 동안 계속 막힌다. 다른 행이 앞서 버린 시도의 거절이
    /// 뒤늦게 와도 이 연결보다 먼저 온 것으로 다뤄 이 행은 풀린 채로 둔다(`keep_overtaken_refusal`).
    ///
    /// 직전 연결에도 명시적 출처를 남겨 이 연결의 재시도까지 명시적으로 나가게 한다. 연결이 살아 있어 아무 시도도
    /// 시작하지 않는 연결은 부른 쪽이 그 출처를 다시 내린다(`connect_saved_row_with_run`).
    pub(crate) fn forget_force_detached_row(&mut self, row: u32) {
        self.remote.force_detached.remove(&row);
        // 앞서 버린 시도의 거절이 뒤늦게 와서 이 연결이 푸는 막힘을 다시 걸지 않게 한다.
        self.remote.forget_late_refusals(row);
        self.restore_link(row);
        // 직전 연결이 양보로 끊겼어도 이 연결과 그 뒤의 재시도는 사용자가 고른 것이다.
        if let Some(link) = self.remote.last_links.get_mut(&row) {
            link.explicit = true;
        }
        let Some(binding) = self.saved_row_binding(row) else {
            return;
        };
        self.remote.note_explicit_connect(row, &binding);
        if let Some(released) = self.remote.held.get_mut(&binding) {
            released.insert(row);
        }
        let list = &self.services.registries.remote_force_detached;
        if list.read(|marks| marks.contains(&binding)) {
            list.update(|marks| marks.remove(&binding));
        }
    }

    /// 이쪽에서 없앤 저장 행의 강제 끊김 표지와 저장된 직전 연결을 지운다. 행을 없앤 뒤에 부르며, 같은 연결 대상의 다른
    /// 저장 행이 남아 있으면 그 행의 것이므로 남긴다.
    pub(crate) fn forget_removed_row_mark(&mut self, binding: &RemoteBinding) {
        if self.saved_row_for_binding(binding).is_some() {
            return;
        }
        self.remote.held.remove(binding);
        self.remote.restored_links.remove(binding);
        self.forget_saved_link(binding);
        let list = &self.services.registries.remote_force_detached;
        if list.read(|marks| marks.contains(binding)) {
            list.update(|marks| marks.remove(binding));
        }
    }

    /// 저장된 원격 행의 연결 대상. 창과 parked engine을 모두 본다.
    pub(crate) fn saved_row_binding(&self, row: u32) -> Option<RemoteBinding> {
        self.engines.all_sessions().find_map(|session| {
            let core = &session.core_state;
            core.find_workspace_index_for_id(row)
                .and_then(|index| core.workspace_at(index))
                .and_then(|ws| ws.remote_row.clone())
        })
    }

    /// 같은 연결 대상의 저장된 원격 행. 창과 parked engine을 모두 본다.
    pub(crate) fn saved_row_for_binding(&self, binding: &RemoteBinding) -> Option<u32> {
        self.engines.all_sessions().find_map(|session| {
            session
                .core_state
                .mirror_workspaces()
                .iter()
                .find(|ws| ws.remote_row.as_ref() == Some(binding))
                .map(|ws| ws.id)
        })
    }

    fn row_session_phase(&self, row: u32) -> Option<SessionState> {
        self.remote
            .sessions
            .iter()
            .find(|session| session.state.saved_row == Some(row))
            .map(|session| session.state.phase)
    }

    /// 포커스된 창의 활성 workspace가 붙지 않은 저장된 원격 행이면 연결을 시작한다.
    /// 재연결 시간을 넘겨 끊긴 행은 사용자가 그 행으로 다시 옮겼을 때만 다시 붙는다.
    fn maybe_connect_visible_row(&mut self, current_ws_id: Option<u32>, prev_active: Option<u32>) {
        if let Some((row, explicit)) = self.visible_row_connect(current_ws_id, prev_active) {
            self.connect_saved_row(row, explicit);
        }
    }

    /// 보이는 행에 시작할 연결과 그 출처(`explicit`). 행이 보이거나 그 행으로 옮겨 시작한 연결은
    /// 자동 연결이라 출처는 늘 false다. 바로 시도할지는 단계가 정한다: 끊긴 행은 새 재연결 구간을
    /// 바로 시작하고, 세션 없는 행은 첫 연결을 바로 한다. `explicit`은 사용자가 직접 요청했다는
    /// 출처만 뜻한다(`connect_saved_row`).
    fn visible_row_connect(
        &self,
        current_ws_id: Option<u32>,
        prev_active: Option<u32>,
    ) -> Option<(u32, bool)> {
        let row = current_ws_id?;
        if self.saved_row_binding(row).is_none() || self.remote.active.contains(&row) {
            return None;
        }
        let edge_now = is_reactivation_edge(current_ws_id, prev_active);
        // 사용자가 끊은 행은 다시 열어도 붙지 않는다. 연결 버튼·메뉴 같은 명시적
        // 연결이 표지를 지운다.
        if self.row_blocked(row) {
            return None;
        }
        let due = match self.row_session_phase(row) {
            Some(SessionState::Connected | SessionState::Reconnecting) => false,
            // 다른 곳에서 닫힌 행은 다시 붙을 곳이 없어 옮겨 와도 시도하지 않는다.
            Some(SessionState::Disconnected) => edge_now && !self.row_closed_elsewhere(row),
            None => first_connect_due(
                self.remote.pending_reactivation.contains(&row),
                edge_now,
                self.row_closed_elsewhere(row),
            ),
        };
        due.then_some((row, false))
    }

    /// 저장된 원격 행의 연결을 시작한다. 연결된 행이나 시도 중인 행은 그대로 둔다. 연결된 행에 온 명시적 연결은
    /// 그 연결의 명시적 출처를 남기지 않아, 나중에 끊긴 뒤의 재연결은 자동 요청으로 나간다.
    /// 형상이 남은 끊긴 행은 새 재연결 구간을 시작하고, 아직 붙지 않은 행은 첫 연결을 한다.
    /// `explicit` 은 사용자가 직접 요청한 연결(연결 버튼·행 메뉴의 연결, `SavedRowAction::Connect`,
    /// 에이전트의 `remote.connect`, 원격 팝업)이라는 출처다. 그때는 사용자가 끊은 표지를 먼저
    /// 지우고, 재연결 중인 행은 새 재연결 구간을 시작하며, 시도에 명시적 출처를 싣는다. 진행 중인
    /// 시도가 있으면 새 구간을 열지 않고 그 시도에 합류해 명시적 출처로 올린다. 그 시도는 지금 구간이
    /// 끝나면(`end_expired_reconnect_windows`) 다른 시도처럼 거둬진다. 다만 그 시도가 직전 연결을 자동 요청으로
    /// 잇는 연결을 이미 큐에 넣었으면 출처를 올려도 서버에 닿지 않으므로, 버리고 명시적 시도를 새로 시작한다
    /// (`discard_automatic_resume`). 처리 단계가 그 행에 정한 멈춤을
    /// 미루는 중이면 그 멈춤에 연결 의사를 남겨, 멈춤을 적용한 뒤에도 이 연결이 이어진다. 행을 다시
    /// 열기·행 재활성화·부팅 복원·포커스로 보이게 된 행(`maybe_connect_visible_row`)은 바로
    /// 시도하더라도 자동 연결이라 false다.
    pub(crate) fn connect_saved_row(&mut self, row: u32, explicit: bool) {
        self.connect_saved_row_with_run(row, explicit, None);
        if explicit {
            self.mark_row_user_connect(row);
        }
    }

    /// 원격 팝업에서 고른, 세션이 남은 저장 행을 명시적으로 연결한다. `instance`는 그 목록을 준 원격 인스턴스
    /// ID다. 이 선택이 시작하는 시도의 끝점에 달아, 프로필이 그사이 다른 Tasty를 가리키면 그 서버가 점유를 바꾸기
    /// 전에 거절하게 한다. 진행 중인 시도에 합류하면 새 요청이 없으므로 쓰지 않고, 이 시도가 끝난 뒤의 재시도와 다른
    /// 연결에는 남기지 않는다. ID를 모르면(옛 판 상대) 대조하지 않는다.
    pub(crate) fn connect_browsed_row(&mut self, row: u32, instance: Option<String>) {
        self.start_saved_row_connect(row, true, None, instance);
        self.mark_row_user_connect(row);
    }

    fn mark_row_user_connect(&mut self, row: u32) {
        self.state.mirror_attempts.mark_user_connect(row);
        if let Some(sess) =
            self.remote.sessions.iter_mut().find(|s| {
                s.state.saved_row == Some(row) && s.state.phase == SessionState::Reconnecting
            })
        {
            sess.state.resize_origin = tasty_model::banner_kind::BannerOrigin::User;
        }
    }

    /// `run`이 있으면 이 연결의 결과를 그 run에 남긴다(`remote.attach`가 기존 행에 합류할 때).
    pub(crate) fn connect_saved_row_with_run(
        &mut self,
        row: u32,
        explicit: bool,
        run: Option<u64>,
    ) {
        self.start_saved_row_connect(row, explicit, run, None);
    }

    /// `expect`는 이 연결이 시작하는 시도가 만나야 할 원격 인스턴스 ID다(`connect_browsed_row`).
    fn start_saved_row_connect(
        &mut self,
        row: u32,
        explicit: bool,
        run: Option<u64>,
        expect: Option<String>,
    ) {
        self.restore_link(row);
        if explicit {
            // 명시적으로 다시 연결하면 앞서 끊은 뜻은 끝난다. 다음 단절은 자동 재연결과 시간 만료를 따른다.
            self.remote.user_disconnected.remove(&row);
            self.forget_force_detached_row(row);
            // 그 행에 미룬 멈춤이 있으면 멈춤 뒤에 이 연결을 잇는다(`stop_saved_row`).
            self.note_connect_after_stop(row, expect.as_deref());
            self.discard_automatic_resume(row);
        }
        if self.remote.active.contains(&row) {
            if explicit {
                // 사용자가 고른 연결이 진행 중인 자동 시도에 합류하면 그 시도를 명시적 출처로 올린다.
                // 시도 중에 같은 대상의 다른 행이 강제로 끊겨도 그 결과를 버리지 않는다.
                self.state.mirror_attempts.mark_row_explicit(row);
            }
            run.into_iter().for_each(crate::request_runs::forget);
            return;
        }
        let Some(binding) = self.saved_row_binding(row) else {
            run.into_iter().for_each(crate::request_runs::forget);
            return;
        };
        self.ensure_row_token(row);
        self.remote.pending_reactivation.remove(&row);
        match self.row_session_phase(row) {
            // 재동기화(Resync) 중이거나 멈춤을 미룬 채 링크가 끝난 행이다. run 을 그 결과에 합류시킨다.
            // 멈춤을 미룬 행이면 위의 연결 의사로 멈춤 뒤 새 재연결이 시작되고 run 은 그 결과에 남는다.
            Some(SessionState::Connected) if !self.row_link_live(row) => {
                if explicit {
                    self.state.mirror_attempts.mark_row_explicit(row);
                }
                self.row_waits.join_run(row, run);
            }
            Some(SessionState::Connected) => {
                // 시작하거나 합류한 시도가 없다. 출처를 남기면 이 연결이 양보로 끊긴 뒤의 자동 재연결이 명시적
                // 요청으로 나가 자리를 되찾는다.
                if let Some(link) = self.remote.last_links.get_mut(&row) {
                    link.explicit = false;
                }
                run.into_iter().for_each(crate::request_runs::forget);
            }
            // 명시적 연결만 새 재연결 구간을 시작한다. 요청은 지금 구간의 예약 시도에 합류해
            // 시간 창과 백오프를 그대로 둔다.
            Some(SessionState::Reconnecting) if explicit => {
                self.remote.reconnect.insert(row, ReconnectSlot::new());
                self.trigger_reconnect_row(row, None, None, run, true, expect);
            }
            Some(SessionState::Reconnecting) => {
                self.row_waits.join_run(row, run);
            }
            Some(SessionState::Disconnected) => {
                self.restart_disconnected_row(row, run, explicit, expect)
            }
            None => self.start_first_connect(row, binding, run, explicit, expect),
        }
    }

    /// 명시적 연결이 합류해도 서버에 자동 요청으로 남는 시도를 버린다. 서버가 그 요청을 양보로 끊긴 연결의
    /// 되찾기로 보고 거절하면 사용자가 방금 푼 막힘이 다시 걸린다. 서버가 이미 받아들여 설치만 남은 연결은
    /// 그 거절을 받지 않으므로 남긴다. 버린 시도의 결과를 기다리던 run은 이어지는 연결의 결과를 받는다.
    fn discard_automatic_resume(&mut self, row: u32) {
        let refusable = self
            .state
            .mirror_attempts
            .automatic_resumes(row)
            .any(|ticket| !self.connection_was_accepted(ticket));
        if !refusable {
            return;
        }
        for run in self.state.mirror_attempts.take_row_runs(row) {
            self.row_waits.join_run(row, Some(run));
        }
        self.abandon_row_attempts(row, "an explicit connect replaces the automatic attempt");
        self.remote.forget_late_refusals(row);
        // 재동기화 연결을 버렸으면 옛 전송은 이미 끝났다. 실패한 재동기화처럼 재연결 중으로 둔다.
        if self.row_session_phase(row) == Some(SessionState::Connected) {
            self.reconnect_after_discarded_resync(row);
        }
    }

    /// 끊긴 행을 새 재연결 구간으로 바로 다시 붙인다. 표지는 건드리지 않는다.
    pub(crate) fn restart_disconnected_row(
        &mut self,
        row: u32,
        run: Option<u64>,
        explicit: bool,
        expect: Option<String>,
    ) {
        if let Some(session) = self
            .remote
            .sessions
            .iter_mut()
            .find(|session| session.state.saved_row == Some(row))
        {
            session.state.phase = SessionState::Reconnecting;
        }
        self.remote.reconnect.insert(row, ReconnectSlot::new());
        self.trigger_reconnect_row(row, None, None, run, explicit, expect);
    }

    /// 행의 연결 토큰이 없으면 만든다. 토큰이 없으면 시작한 시도가 바로 낡은 것으로 버려진다.
    pub(crate) fn ensure_row_token(&mut self, row: u32) {
        for session in self.engines.all_sessions_mut() {
            if session.core_state.has_workspace(row) {
                session
                    .remote
                    .client
                    .row_tokens
                    .entry(row)
                    .or_insert_with(|| std::sync::Arc::new(()));
            }
        }
    }

    fn start_first_connect(
        &mut self,
        row: u32,
        binding: RemoteBinding,
        run: Option<u64>,
        explicit: bool,
        expect: Option<String>,
    ) {
        let attempt = match self.remote.begin_attempt(Some(row), Some(binding.clone())) {
            Ok(attempt) => attempt,
            Err(error) => {
                run.into_iter().for_each(crate::request_runs::forget);
                tracing::warn!("{error}");
                return;
            }
        };
        let endpoint_target = match self.mirror_install_target(None, Some(row), None, false) {
            Ok(target) => target.with_run(run).explicit_connect(explicit),
            Err(error) => {
                run.into_iter().for_each(crate::request_runs::forget);
                self.remote.finish_attempt(&attempt);
                tracing::warn!("remote target unavailable: {error}");
                return;
            }
        };
        self.state
            .mirror_attempts
            .register_endpoint(attempt.clone(), endpoint_target);
        self.remote.active.insert(row);
        let spawned = self.spawn_endpoint_attempt(
            attempt,
            row,
            binding.remote_workspace,
            binding.profile,
            false,
            expect,
        );
        if let Err(error) = spawned {
            self.reject_endpoint_start(row, error, false);
        }
    }

    /// 재연결 중인 행을 예약 시각이나 사용자가 그 행으로 돌아왔을 때 다시 붙인다.
    /// 재연결 시간을 넘기면 끊긴 행으로 바꾼다.
    fn maybe_trigger_reconnect(&mut self, current_ws_id: Option<u32>, prev_active: Option<u32>) {
        self.end_expired_reconnect_windows();
        let rows: Vec<u32> = self
            .remote
            .sessions
            .iter()
            .filter(|s| s.state() == SessionState::Reconnecting)
            .filter_map(|s| s.saved_row())
            .collect();
        for row in rows {
            // 같은 연결 대상의 다른 행이 강제로 끊겼으면 저장된 표지가 이 행도 가리킨다. 재연결 구간에
            // 있던 행도 서버 점유를 다시 잡지 않도록 시도를 거두고 끊긴 행으로 멈춘다.
            if self.row_blocked(row) {
                self.stop_blocked_row(row);
                continue;
            }
            if self.remote.active.contains(&row) {
                continue;
            }
            self.trigger_reconnect_row(row, current_ws_id, prev_active, None, false, None);
        }
    }

    /// 막힌 행의 자동 시도와 재연결 예약을 거둔다. 재연결 중인 행은 끊긴 행이 되고, 세션 없는 행은 첫 연결이
    /// 실패한 것처럼 둔다. 사용자가 직접 요청한 시도가 진행 중이면 거두지 않는다. 그 결과는 결과 소비·설치 검사도
    /// 남긴다(`drop_attempt_for_force_detached_target`). 재연결 예약을 돌 때와 대상이 막히는 자리
    /// (`stop_other_rows_of_target`)에서 부른다.
    fn stop_blocked_row(&mut self, row: u32) {
        let phase = self.row_session_phase(row);
        if !matches!(phase, None | Some(SessionState::Reconnecting))
            || self
                .state
                .mirror_attempts
                .row_attempts(row)
                .any(|target| !self.auto_attempt_blocked(target))
        {
            return;
        }
        self.abandon_row_attempts(row, "the row's target is blocked");
        if phase.is_some() {
            self.enter_disconnected(row);
        } else {
            self.remote.pending_reactivation.insert(row);
        }
    }

    /// 재연결 시간이 지난 재연결 중인 행을 끊긴 행으로 바꾼다. 진행 중인 시도와 park한 창에서 설치를
    /// 기다리는 연결도 시간 창과 함께 끝낸다. 결과를 받거나 설치하기 전에도 불러, 시간이 지난 뒤
    /// 준비된 연결이 이번 루프의 만료 검사보다 먼저 설치되지 않게 한다. 이미 도착한 점유 거절과 강제
    /// 끊김은 시도와 함께 버리지 않고 행에 남긴다(`keep_refusals_of_expired_row`). 그 시도가 서버에서 받은 번호도 직전
    /// 연결로 남긴다. 버린 뒤에 도착한 것은 `collect_connection_results`가 같은 규칙으로 남긴다.
    pub(crate) fn end_expired_reconnect_windows(&mut self) {
        let window = self.reconnect_window();
        let now = Instant::now();
        let expired: Vec<u32> = self
            .remote
            .sessions
            .iter()
            .filter(|s| s.state() == SessionState::Reconnecting)
            .filter_map(|s| s.saved_row())
            .filter(|row| {
                self.remote
                    .reconnect
                    .get(row)
                    .is_some_and(|slot| reconnect_window_elapsed(slot, now, window))
            })
            .collect();
        if expired.is_empty() {
            return;
        }
        // 결과 채널에만 있는 거절은 아직 연결 중으로 보인다. 시도를 버리기 전에 거둔다.
        self.collect_connection_results();
        for row in expired {
            self.keep_refusals_of_expired_row(row);
            self.abandon_row_attempts(row, "the reconnect window ran out");
            self.enter_disconnected(row);
            self.notify_reconnect_giveup(row);
        }
    }

    /// 도착한 연결 결과를 거두고, 버린 시도가 뒤늦게 돌려준 거절을 그 행에 남긴다. 재연결 시간이 지나 버린 시도의
    /// 거절과, 같은 대상의 다른 행이 더 새 연결을 설치해 버린 시도의 점유 거절(`discard_outdated_resumes`)이다. 거절로
    /// 행이 막히면 버린 뒤 새로 시작한 자동 시도와 재연결 예약도 바로 거둔다. 같은 대상의 다른 행도 같다. 점유자가 이 앱의 연결이고 그 행이 이미
    /// 다시 붙는 중이면 그 시도에 맡기고 안내도 남기지 않는다. 그사이 행이 없어졌거나 연결
    /// 대상이 바뀌었으면 버린다. 버린 뒤 그 행이나 같은 대상의 다른 행이 사용자가 요청한 연결을
    /// 설치했으면 재연결 시간이 지나 버린 시도의 거절은 오지 않는다. 자동 연결을 설치했으면 그 시도의 강제 끊김만 오지
    /// 않고 점유 거절은 온다. 더 새 연결에 밀려 버린 시도의 점유 거절은 그 행이 사용자가 요청한 연결을 설치했을 때만
    /// 오지 않는다(`note_installed_link`). 거절된 행이 그사이 붙어 있으면 연결을 끊지 않고 안내도 남기지 않은 채 대상만
    /// 막는다. 점유자가 이 앱의 연결이면 아무것도 바꾸지 않는다. 버린 뒤 같은 대상의 다른 행이 명시적 연결을 했으면 그
    /// 거절이 먼저 온 것으로 다룬다(`keep_overtaken_refusal`).
    ///
    /// 재연결 시간이 지나 버린 시도가 서버에서 받은 번호도 거절을 처리한 뒤 직전 연결로 남긴다. 버린 뒤 같은 대상에
    /// 연결이 설치됐으면 직전 연결은 덮지 않고 이 앱의 연결로만 기억한다(`remember_abandoned_link`). 더 새 연결에
    /// 밀려 버린 시도의 번호는 남기지 않는다.
    pub(in crate::app::attach) fn collect_connection_results(&mut self) {
        self.remote.collect_connections();
        let links = self.take_current_late_links();
        for late in self.remote.take_late_refusals() {
            if self.saved_row_binding(late.row).as_ref() != Some(&late.target) {
                continue;
            }
            let row = late.row;
            if !late.force_detached
                && self.own_holder(row, late.origin) != OwnHolder::None
                && (self.remote.active.contains(&row)
                    || matches!(
                        self.row_session_phase(row),
                        Some(SessionState::Connected | SessionState::Reconnecting)
                    ))
            {
                continue;
            }
            if late.explicit_since.is_empty() {
                self.keep_refusal(row, late.force_detached, late.origin);
            } else {
                self.keep_overtaken_refusal(late);
            }
            if self.row_blocked(row) {
                self.stop_blocked_attempts(row);
            }
        }
        for late in links {
            self.remember_abandoned_link(late.row, late.link, late.superseded);
        }
    }

    /// 늦은 거절을, 그 뒤에 온 명시적 연결(`explicit_since`)보다 먼저 도착한 것처럼 남긴다. 대상의 보류를 새로 걸되
    /// 그 연결들이 푼 행은 풀린 채로 두고, 그 연결들이 지웠을 저장 표지는 쓰지 않는다. 그사이 명시적 연결 자체가
    /// 거절돼 다시 선 표지와 보류는 풀지 않는다.
    fn keep_overtaken_refusal(&mut self, late: tasty_remote::pending_connection::LateRefusal) {
        let occupied = matches!(late.origin, FailureOrigin::Occupied { .. })
            && self.own_holder(late.row, late.origin) == OwnHolder::None;
        if late.force_detached {
            self.remote.user_disconnected.insert(late.row);
            self.remote.force_detached.insert(late.row);
        } else if occupied {
            let kind = tasty_remote::refusal::RowNoticeKind::Occupied;
            self.note_refusal(late.row, kind, &late.target);
        } else {
            // 대상을 막지 않는 거절이라 순서가 결과를 바꾸지 않는다.
            self.keep_refusal(late.row, false, late.origin);
            return;
        }
        let marked = self
            .services
            .registries
            .remote_force_detached
            .read(|marks| marks.contains(&late.target));
        if !marked {
            if late.force_detached {
                self.remote.occupied_targets.remove(&late.target);
            } else {
                self.remote.occupied_targets.insert(late.target.clone());
            }
        }
        let explicit_since = late.explicit_since;
        let target = late.target;
        self.remote
            .held
            .entry(target.clone())
            .and_modify(|released| released.retain(|row| explicit_since.contains(row)))
            .or_insert(explicit_since);
        self.stop_other_rows_of_target(&target, late.row);
    }

    /// 재연결 시간이 지난 행의 시도를 버리기 전에, 이미 거둔 결과 가운데 자동 연결을 막는 것을 행에 남긴다.
    /// 강제 끊김은 관측 단계와 같은 조건으로 고른다. 재연결 시간이 지나 버린 시도가 서버에서 받은 번호도 직전 연결로
    /// 남긴다(`remember_expired_link`). 서버가 그 연결을 양보로 넘겼는데 통지가 닿지 않았으면, 다음 자동 연결이 그 번호를
    /// 이어야 거절되기 때문이다. 아직 결과가 없는 시도는 늦은 거절과 번호를 받도록 기억하고, 그 밖의 결과는 만료로 끝난다.
    fn keep_refusals_of_expired_row(&mut self, row: u32) {
        for (ticket, target) in self.state.mirror_attempts.connection_snapshot() {
            if target.row != Some(row) || !self.mirror_install_target_is_current(&target) {
                continue;
            }
            let forced = target.binding.is_some() && self.connection_was_force_detached(ticket);
            self.keep_refusal(row, forced, self.remote.connection_failure_origin(ticket));
            self.remember_expired_link(row, ticket);
            if let Some(binding) = target.binding {
                self.remote.expect_late_refusal(ticket, row, binding);
            }
        }
    }

    /// 재연결 시간이 지난 행의 시도가 받은 거절을 행에 남긴다. 강제 끊김은 표지를 남기고, 점유 거절은 재연결
    /// 실패와 같이 분류한다. 대상이 막히면 같은 대상의 다른 행의 자동 시도도 거둔다.
    fn keep_refusal(&mut self, row: u32, force_detached: bool, origin: FailureOrigin) {
        if force_detached {
            self.mark_force_detached_target(row);
            if let Some(binding) = self.saved_row_binding(row) {
                self.stop_other_rows_of_target(&binding, row);
            }
            return;
        }
        if matches!(origin, FailureOrigin::Occupied { .. })
            && let Some(kind) = self.settle_occupied_refusal(row, origin)
            && let Some(binding) = self.saved_row_binding(row)
        {
            self.note_refusal(row, kind, &binding);
        }
    }

    /// 버린 시도의 거절을 행 안내로 남긴다. 그사이 붙은 행에는 연결된 상태와 어긋나므로 남기지 않는다.
    fn note_refusal(
        &mut self,
        row: u32,
        kind: tasty_remote::refusal::RowNoticeKind,
        target: &RemoteBinding,
    ) {
        if self.row_session_phase(row) != Some(SessionState::Connected) {
            self.remote.refusals.note(row, kind, target);
        }
    }

    /// 재연결의 점유 거절을 점유자에 따라 처리하고, 재연결을 멈출 거절이면 행 안내를 돌려준다. 남의 점유면
    /// 대상을 막는다.
    fn settle_occupied_refusal(
        &mut self,
        row: u32,
        origin: FailureOrigin,
    ) -> Option<tasty_remote::refusal::RowNoticeKind> {
        match self.own_holder(row, origin) {
            // 서버가 이 행의 직전 연결을 아직 정리하지 않았다.
            OwnHolder::PreviousLink => None,
            OwnHolder::OtherRow => Some(tasty_remote::refusal::RowNoticeKind::Occupied),
            OwnHolder::None => {
                self.hold_occupied_row(row);
                Some(tasty_remote::refusal::RowNoticeKind::Occupied)
            }
        }
    }

    /// `current_ws_id`가 None이면 예약 시각과 관계없이 지금 시도한다(명시적 연결). `expect`는 이 시도에만 쓴다.
    fn trigger_reconnect_row(
        &mut self,
        row: u32,
        current_ws_id: Option<u32>,
        prev_active: Option<u32>,
        run: Option<u64>,
        explicit: bool,
        expect: Option<String>,
    ) {
        // 아래에서 시도를 시작하지 않고 끝나면 run을 결과 없이 둔다.
        let forget = |run: Option<u64>| run.into_iter().for_each(crate::request_runs::forget);
        if self.remote.active.contains(&row) {
            forget(run);
            return;
        }
        let edge_now = current_ws_id.is_none()
            || (current_ws_id == Some(row) && is_reactivation_edge(current_ws_id, prev_active));
        let due = reconnect_due(self.remote.reconnect.get(&row), Instant::now());
        if !edge_now && !due {
            forget(run);
            return;
        }
        // 대기 중 행이 닫혔을 수 있으므로 다시 읽는다.
        let Some(binding) = self.saved_row_binding(row) else {
            forget(run);
            forget_row(&mut self.remote, row);
            return;
        };
        let attempt = match self.remote.begin_attempt(Some(row), Some(binding.clone())) {
            Ok(attempt) => attempt,
            Err(error) => {
                forget(run);
                tracing::warn!("{error}");
                return;
            }
        };
        let index = self
            .remote
            .sessions
            .iter()
            .position(|session| session.state.saved_row == Some(row));
        let endpoint_target = match self.mirror_install_target(None, Some(row), index, false) {
            Ok(target) => target.with_run(run).explicit_connect(explicit),
            Err(error) => {
                forget(run);
                self.remote.finish_attempt(&attempt);
                tracing::warn!("remote reconnect target unavailable: {error}");
                return;
            }
        };
        self.state
            .mirror_attempts
            .register_endpoint(attempt.clone(), endpoint_target);
        self.remote.active.insert(row);
        let spawned = self.spawn_endpoint_attempt(
            attempt,
            row,
            binding.remote_workspace,
            binding.profile,
            true,
            expect,
        );
        if let Err(error) = spawned {
            self.reject_endpoint_start(row, error, true);
        }
    }

    fn reject_endpoint_start(&mut self, row: u32, error: String, reconnect: bool) {
        self.state.mirror_attempts.discard_inactive_endpoints();
        self.remote.active.remove(&row);
        let stage = if reconnect { "reconnect" } else { "endpoint" };
        tracing::warn!("remote {stage} start rejected: {error}");
    }

    // Both entry paths have already fixed the original target and registered the attempt.
    // `expect`는 끝점에 달려 handshake 옵션으로 나간다. 이 시도의 결과와 함께 사라진다.
    fn spawn_endpoint_attempt(
        &mut self,
        attempt: tasty_remote::outbound::AttemptToken,
        row: u32,
        remote_ws: u32,
        profile: String,
        is_reconnect: bool,
        expect: Option<String>,
    ) -> Result<(), String> {
        let tx = self.remote.tx.clone();
        let proxy = self.view.proxy.clone();
        self.remote.spawn_attempt(attempt.clone(), move || {
            let result = resolve_endpoint_bound(&profile, &attempt)
                .map(|endpoint| endpoint.expecting_instance(expect));
            let outcome = AutoAttachOutcome {
                attempt,
                row: Some(row),
                remote_ws,
                result,
                is_reconnect,
            };
            #[expect(
                clippy::let_underscore_must_use,
                reason = "The receiving session or event loop may have already ended."
            )]
            let _ = tx.send(outcome); // 수신자가 종료되면 결과를 전달할 수 없다.
            #[expect(
                clippy::let_underscore_must_use,
                reason = "The receiving session or event loop may have already ended."
            )]
            let _ = proxy.send_event(crate::app::event::AppEvent::AutoAttachReady); // 이벤트 루프 종료 시 깨움 실패를 무시한다.
        })
    }

    pub(crate) fn drain_auto_attach_results(&mut self) {
        self.remote.reap_attempts();
        self.end_expired_reconnect_windows();
        // Results stay in the channel until the destination View can receive them.
        let endpoints = self.state.mirror_attempts.endpoint_snapshot();
        if endpoints
            .iter()
            .any(|(_, target)| self.journal.moving_row(target.row))
        {
            return;
        }
        let stale: Vec<_> = endpoints
            .into_iter()
            .filter(|(_, target)| !self.mirror_install_target_is_current(target))
            .map(|(token, target)| (token, target.row))
            .collect();
        for (token, row) in stale {
            self.state
                .mirror_attempts
                .cancel_endpoint(&token, &mut self.remote);
            if let Some(row) = row {
                self.remote.active.remove(&row);
            }
        }
        self.state.mirror_attempts.discard_inactive_endpoints();
        while let Ok(outcome) = self.remote.rx.try_recv() {
            self.apply_auto_attach_outcome(outcome);
        }
    }

    fn take_current_endpoint_target(
        &mut self,
        outcome: &AutoAttachOutcome,
    ) -> Option<crate::app::attach::attach_client::pending::PendingMirrorInstall> {
        let Some(target) = self.state.mirror_attempts.take_endpoint(&outcome.attempt) else {
            self.remote.finish_attempt(&outcome.attempt);
            return None;
        };
        if !self.mirror_install_target_is_current(&target) {
            target.cancel_run(crate::app::attach::attach_client::pending::TARGET_DISCARDED);
            if let Some(retired) = self.remote.finish_attempt(&outcome.attempt)
                && let Some(row) = retired.row
            {
                self.remote.active.remove(&row);
            }
            return None;
        }
        Some(target)
    }

    fn accept_auto_attach_outcome(
        &mut self,
        outcome: &AutoAttachOutcome,
    ) -> Option<(
        crate::app::attach::attach_client::pending::PendingMirrorInstall,
        tasty_remote::outbound::AttemptRecord,
    )> {
        let target = self.take_current_endpoint_target(outcome)?;
        let Some(accepted) = self.remote.finish_attempt(&outcome.attempt) else {
            tracing::debug!("discarding result from retired remote connection attempt");
            target.cancel_run("the attempt was replaced or cancelled");
            return None;
        };
        self.accepted_row_is_current(outcome, &accepted, &target)
            .then_some((target, accepted))
    }

    /// 결과가 시도한 행의 것이고 그 행의 연결 대상이 그대로인지. 아니면 run을 끝낸다.
    fn accepted_row_is_current(
        &mut self,
        outcome: &AutoAttachOutcome,
        accepted: &tasty_remote::outbound::AttemptRecord,
        target: &crate::app::attach::attach_client::pending::PendingMirrorInstall,
    ) -> bool {
        if accepted.row != outcome.row {
            tracing::error!("remote outcome belongs to another row");
            target.fail_run("the attach result belongs to another workspace");
            return false;
        }
        if let Some(row) = accepted.row
            && self.saved_row_binding(row) != accepted.binding
        {
            self.remote.active.remove(&row);
            tracing::debug!("discarding SSH result after the saved row changed");
            target.cancel_run("the saved remote row changed");
            return false;
        }
        true
    }

    fn apply_auto_attach_outcome(&mut self, outcome: AutoAttachOutcome) {
        // Keep the accepted attempt owner through result dispatch, as before extraction.
        let Some((target, accepted)) = self.accept_auto_attach_outcome(&outcome) else {
            self.remote.discard_endpoint_outcome(outcome);
            return;
        };
        if self.drop_attempt_for_force_detached_target(
            &target,
            crate::app::attach::attach_client::saved_row::DropSite::OutsideRound,
        ) {
            if let Ok(endpoint) = outcome.result {
                self.remote.retire_endpoint(Some(endpoint));
            }
            return;
        }
        let AutoAttachOutcome {
            attempt: _,
            row,
            remote_ws,
            result,
            is_reconnect,
        } = outcome;
        match result {
            Ok(endpoint) => {
                self.handle_auto_attach_connected(
                    target,
                    &accepted,
                    remote_ws,
                    is_reconnect,
                    endpoint,
                );
            }
            Err(e) => {
                // SSH 너머의 자기 자신은 여기로 오지 않는다. 연결의 handshake가 판정해 연결 실패
                // (`self_attach` 거절 사유)로 온다(`connect_failure_kind`).
                target.fail_run(format!(
                    "the attach endpoint could not be resolved: {}",
                    resolve_failure_text(&e, target.profile.as_deref())
                ));
                tracing::warn!(
                    "attach 엔드포인트 해석 실패 (row {row:?}, remote ws {remote_ws}, reconnect={is_reconnect}): {e}"
                );
                if let (Some(row), Some(binding)) = (row, accepted.binding.as_ref()) {
                    self.remote.active.remove(&row);
                    let kind = notice::resolve_failure_kind(&e);
                    if is_reconnect {
                        if notice::reconnect_keeps_resolve_notice(&kind) {
                            self.remote.refusals.note(row, kind, binding);
                        }
                        self.on_reconnect_attempt_failed(row, &e);
                    } else {
                        self.on_first_connect_failed(row, binding, &e, FailureOrigin::of(&e));
                    }
                }
            }
        }
    }

    fn handle_auto_attach_connected(
        &mut self,
        target: crate::app::attach::attach_client::pending::PendingMirrorInstall,
        accepted: &tasty_remote::outbound::AttemptRecord,
        remote_ws: u32,
        is_reconnect: bool,
        endpoint: AttachEndpoint,
    ) {
        let row = accepted.row;
        // 연결 큐는 새 시도 번호를 발급한다. handshake의 거절을
        // 요청이 받은 해석 시도 번호로 남기도록 그 번호를 대상에 싣는다.
        let target = crate::app::attach::attach_client::pending::PendingMirrorInstall {
            resolve_attempt: Some(accepted.token.id()),
            ..target
        };
        let run = target.clone();
        let attach_result = self.queue_endpoint_mirror(target, remote_ws, endpoint);
        match attach_result {
            // 접수는 성공 설치가 아니다. 실패 이력은 pending 설치 성공 때만 해제한다.
            Ok(()) => {}
            Err(e) => {
                run.fail_run(format!("the mirror connection could not start: {e}"));
                tracing::warn!(
                    "attach mirror 실패 (row {row:?}, remote ws {remote_ws}, reconnect={is_reconnect}): {e}"
                );
                if let (Some(row), Some(binding)) = (row, accepted.binding.as_ref()) {
                    self.remote.active.remove(&row);
                    if is_reconnect {
                        self.on_reconnect_attempt_failed(row, &e);
                    } else {
                        self.on_first_connect_failed(row, binding, &e, FailureOrigin::of(&e));
                    }
                }
            }
        }
    }

    /// 첫 연결이 실패하면 이유를 행 안내로 남기고, 사용자가 그 행으로 다시 옮기거나 연결 버튼을 누를
    /// 때까지 다시 시도하지 않는다. 다시 시도해도 같은 실패가 될 수 있어 SSH 접속을 반복하지 않는다.
    pub(crate) fn on_first_connect_failed(
        &mut self,
        row: u32,
        binding: &RemoteBinding,
        err: &anyhow::Error,
        origin: FailureOrigin,
    ) {
        let kind = notice::failure_notice(err, origin)
            .unwrap_or_else(|| notice::resolve_failure_kind(err));
        if matches!(origin, FailureOrigin::Occupied { .. })
            && self.own_holder(row, origin) == OwnHolder::None
        {
            self.hold_occupied_row(row);
        }
        self.remote.refusals.note(row, kind, binding);
        self.remote.active.remove(&row);
        self.remote.pending_reactivation.insert(row);
    }

    /// 재연결 실패는 지수 백오프로 다시 시도한다. 이 행의 직전 연결을 서버가 아직 정리하지 않은 점유 거절도
    /// 같다. 다른 연결이 점유한 거절은 그 대상을 막는다(`hold_occupied_row`). 다른 곳에서 사용 중이거나 원격 workspace가 없거나
    /// mirror 체인이거나 상대가 이 인스턴스 자신이거나 상대 Tasty와 호환되지 않거나, SSH 포트 발견과
    /// 터널이 다른 대상에 닿으면(대상 불일치) 다시 시도해도 같은 거절이므로 바로 끊긴 행으로 두고 이유를
    /// 남긴다.
    pub(in super::super) fn on_reconnect_attempt_failed(&mut self, row: u32, err: &anyhow::Error) {
        self.on_reconnect_failure(row, err, FailureOrigin::of(err));
    }

    /// [`Self::on_reconnect_attempt_failed`]와 같되, 실패의 분류를 부르는 쪽이 준다. 연결 대기의
    /// 실패는 문구로 평탄화돼 오류 사슬에 라이브러리 분류가 없으므로 평탄화 전에 분류한 값을 넘긴다.
    /// 라이브러리 실패는 그 분류만 보고 문구의 거절 사유는 읽지 않는다([`FailureOrigin`]).
    pub(in super::super) fn on_reconnect_failure(
        &mut self,
        row: u32,
        err: &anyhow::Error,
        origin: FailureOrigin,
    ) {
        let permanent = match origin {
            FailureOrigin::Library { permanent, notice } => {
                permanent.then(|| notice.unwrap_or_else(|| notice::resolve_failure_kind(err)))
            }
            FailureOrigin::Occupied { .. } => self.settle_occupied_refusal(row, origin),
            FailureOrigin::Message => connect_failure_kind(&err.to_string()),
        };
        if let Some(kind) = permanent {
            if let Some(binding) = self.saved_row_binding(row) {
                self.remote.refusals.note(row, kind, &binding);
            }
            self.enter_disconnected(row);
            return;
        }
        let slot = self.remote.reconnect.entry(row).or_default();
        slot.attempts += 1;
        let base = slot.backoff.current();
        slot.backoff.advance();
        use rand::Rng;
        let jitter = 0.8 + rand::rng().random::<f64>() * 0.4;
        slot.next_attempt = Instant::now() + base.mul_f64(jitter);
    }

    /// 재연결 시간이 지나 재연결을 멈췄다. toast 는 없고 행 표지와 연결 팝업이 알린다.
    /// 그 행을 다시 열면 다시 시도한다.
    fn notify_reconnect_giveup(&mut self, row: u32) {
        for (_, main, engine) in self.engines_mut().window_pairs() {
            if engine.find_workspace_index_for_id(row).is_some() {
                main.mark_dirty();
            }
        }
        tracing::warn!("attach 재연결 중단 (row {row}) — 재연결 시간이 지나 끊긴 행으로 전환");
    }
}

/// 워커 스레드에서 프로필의 attach 끝점을 연다. loopback 프로필은 그 포트, 그 밖은 SSH 전송이 연
/// 연결(레코드 발견·포트 발견과 터널의 대상 일치 확인·터널·첫 채널)이다. 상대가 이 인스턴스 자신인지는
/// 연결의 handshake가 판정한다. 시도가 취소되면 SSH 작업이 멈추고, 연 끝점은 이 스레드에서 놓는다.
fn resolve_endpoint_bound(
    profile: &str,
    attempt: &tasty_remote::outbound::AttemptToken,
) -> anyhow::Result<AttachEndpoint> {
    if !attempt.is_active() {
        anyhow::bail!("remote endpoint attempt cancelled");
    }
    let endpoint = resolve_attach_way(profile)?.open(attempt.link_cancel())?;
    if !attempt.is_active() {
        anyhow::bail!("remote endpoint attempt cancelled");
    }
    Ok(endpoint)
}

/// 프로필의 attach 경로. 프로필이 없으면 [`notice::ProfileNotFound`]다.
fn resolve_attach_way(profile: &str) -> anyhow::Result<AttachWay> {
    let profiles = RemoteProfiles::load();
    let passkeys = Passkeys::load();
    let p = profiles
        .get(profile)
        .ok_or_else(|| notice::ProfileNotFound(profile.to_owned()))?;
    let (ssh_target, remote_tasty, port_mode, port_file) =
        ssh::resolve_attach_target(p, &profiles, &passkeys)?;
    AttachWay::resolve(ssh_target, &remote_tasty, &port_mode, port_file)
}

/// 행의 연결 시도·재연결·실패 기록을 모두 지운다. 행이 닫히거나 정리될 때 쓴다.
pub(crate) fn forget_row(remote: &mut tasty_remote::outbound::Remote, row: u32) {
    remote.active.remove(&row);
    remote.reconnect.remove(&row);
    remote.pending_reactivation.remove(&row);
    remote.user_disconnected.remove(&row);
    remote.force_detached.remove(&row);
    remote.last_links.remove(&row);
    remote.superseded_rows.remove(&row);
    remote.forget_late_refusals(row);
    for released in remote.held.values_mut() {
        released.remove(&row);
    }
    remote.refusals.clear_notice(row);
}

/// 해석 실패를 run 결과에 남길 문구. 판이 맞지 않는 상대는 사용자 안내 문장만 남기고(라이브러리 오류
/// 전문은 경고 로그에 있다), 그 밖은 원인 사슬 전체다.
pub(crate) fn resolve_failure_text(error: &anyhow::Error, profile: Option<&str>) -> String {
    if tasty_ipc::remote_link::is_incompatible(error) {
        crate::app::attach::attach_client::pending::incompatible_text(profile.unwrap_or("?"))
    } else {
        format!("{error:#}")
    }
}

/// 연결에 성공한 행의 재연결 기록을 지운다.
pub(crate) fn forget_row_backoff(remote: &mut tasty_remote::outbound::Remote, row: u32) {
    remote.reconnect.remove(&row);
    remote.pending_reactivation.remove(&row);
}

fn is_reactivation_edge(current: Option<u32>, previous: Option<u32>) -> bool {
    current.is_some() && current != previous
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_up_slot_schedules_no_wakeup_but_survives() {
        let mut slot = ReconnectSlot::new();
        slot.next_attempt = Instant::now() + std::time::Duration::from_secs(5);
        slot.given_up = true;
        assert_eq!(reconnect_wakeup_at(Some(&slot)), None);
        assert!(!reconnect_due(Some(&slot), Instant::now()));
    }

    #[test]
    fn active_backoff_schedules_its_next_attempt() {
        let at = Instant::now() + std::time::Duration::from_secs(5);
        let mut slot = ReconnectSlot::new();
        slot.next_attempt = at;
        assert_eq!(reconnect_wakeup_at(Some(&slot)), Some(at));
    }

    #[test]
    fn absent_slot_schedules_no_wakeup_because_it_is_already_due() {
        assert_eq!(reconnect_wakeup_at::<()>(None), None);
        assert!(reconnect_due::<()>(None, Instant::now()));
    }

    #[test]
    fn reactivation_edge_only_on_transition() {
        assert!(is_reactivation_edge(Some(1), None));
        assert!(!is_reactivation_edge(Some(1), Some(1)));
        assert!(is_reactivation_edge(Some(2), Some(1)));
        assert!(!is_reactivation_edge(None, Some(1)));
    }

    #[test]
    fn the_reconnect_window_counts_from_the_start_of_the_disconnect() {
        let mut slot = ReconnectSlot::new();
        let start = slot.started;
        let window = std::time::Duration::from_secs(300);
        assert!(!reconnect_window_elapsed(&slot, start, window));
        assert!(!reconnect_window_elapsed(
            &slot,
            start + std::time::Duration::from_secs(299),
            window
        ));
        assert!(reconnect_window_elapsed(
            &slot,
            start + std::time::Duration::from_secs(300),
            window
        ));
        // 백오프로 다음 시도가 밀려도 시작 시각은 그대로다.
        slot.next_attempt = start + std::time::Duration::from_secs(900);
        assert!(reconnect_window_elapsed(
            &slot,
            start + std::time::Duration::from_secs(301),
            window
        ));
        assert!(reconnect_window_elapsed(
            &slot,
            start,
            std::time::Duration::ZERO
        ));
    }

    /// Given 아직 붙지 않은 저장 행, When 화면에 보이면, Then 옮겨 온 프레임이 아니어도 연결한다(L4).
    /// 한 번 실패한 행은 사용자가 그 행으로 옮긴 프레임에만, 다른 곳에서 닫힌 행은 시도하지 않는다.
    #[test]
    fn a_visible_row_connects_and_a_failed_row_waits_for_the_user() {
        assert!(first_connect_due(false, false, false));
        assert!(first_connect_due(false, true, false));
        assert!(!first_connect_due(true, false, false));
        assert!(first_connect_due(true, true, false));
        assert!(!first_connect_due(false, true, true));
    }

    #[test]
    fn loopback_ports_parsed() {
        use tasty_remote::browse::parse_loopback_port;
        assert_eq!(parse_loopback_port("127.0.0.1:45123"), Some(45123));
        assert_eq!(parse_loopback_port("localhost:8080"), Some(8080));
        assert_eq!(parse_loopback_port("[::1]:9000"), Some(9000));
    }

    #[test]
    fn non_loopback_is_none() {
        use tasty_remote::browse::parse_loopback_port;
        assert_eq!(parse_loopback_port("host"), None);
        assert_eq!(parse_loopback_port("user@host"), None);
        assert_eq!(parse_loopback_port("10.0.0.10:45123"), None);
        assert_eq!(parse_loopback_port("example.com:22"), None);
    }

    #[test]
    fn reconnect_due_when_no_slot_yet() {
        assert!(reconnect_due::<()>(None, Instant::now()));
    }

    #[test]
    fn reconnect_due_respects_backoff_next_attempt() {
        let mut slot = ReconnectSlot::new();
        slot.next_attempt = Instant::now() + std::time::Duration::from_secs(10);
        assert!(!reconnect_due(Some(&slot), Instant::now()));
        slot.next_attempt = tasty_utils::test_wait::ago(std::time::Duration::from_secs(1));
        assert!(reconnect_due(Some(&slot), Instant::now()));
    }

    #[test]
    fn reconnect_due_is_false_when_given_up_even_past_next_attempt() {
        let mut slot = ReconnectSlot::new();
        slot.given_up = true;
        slot.next_attempt = tasty_utils::test_wait::ago(std::time::Duration::from_secs(1));
        assert!(!reconnect_due(Some(&slot), Instant::now()));
    }

    /// 프로필 파일 해석이 실제로 돌려주는 오류가 거절 안내의 `ProfileMissing` 으로 분류되는지 본다.
    /// 오류를 감싸는 단계가 생기면 안내가 `Unresolved` 로 바뀌어 행 표지와 팝업의 이유가 달라진다.
    #[test]
    fn a_missing_profile_resolves_to_the_profile_missing_notice() {
        let name = format!(
            "no-such-profile-{}-{}",
            std::process::id(),
            tasty_utils::time::since_epoch(tasty_utils::time::now_system())
                .map_or(0, |d| d.as_nanos())
        );
        let mut remote = tasty_remote::outbound::Remote::new();
        let attempt = remote.begin_attempt(None, None).expect("attempt");
        let Err(error) = resolve_endpoint_bound(&name, &attempt) else {
            panic!("a profile that does not exist cannot resolve");
        };
        assert_eq!(
            notice::resolve_failure_kind(&error),
            tasty_remote::refusal::RowNoticeKind::ProfileMissing,
            "{error}"
        );
        assert!(error.to_string().contains(&name), "{error}");
    }
}
