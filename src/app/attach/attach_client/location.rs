//! mirror workspace마다 원격 위치 표시 값(호스트 글자, 재연결 중)을 engine에 맞춘다.
//! 상태바·핸들러 picker·링크 툴팁은 App의 세션 목록 대신 engine의 이 값을 읽는다.

use crate::app::App;
use crate::remote::state::MirrorLocation;
use std::collections::HashMap;
use tasty_remote::client_session::{AttachClientSession, SessionState};

/// 세션 목록에서 mirror workspace(로컬 ID)별 위치 값을 만든다.
/// 연결 단계가 Connected여도 소켓이 끊긴 것이 확인됐으면 재연결 중으로 본다.
pub(super) fn locations_of(sessions: &[AttachClientSession]) -> HashMap<u32, MirrorLocation> {
    sessions
        .iter()
        .map(|s| {
            let live = s.state.phase == SessionState::Connected && !s.transport.end.is_ending();
            (
                s.state.local_workspace,
                MirrorLocation {
                    guess_paths: s.transport.path_syntax.is_guessed(),
                    host: s.state.host_text(),
                    stopped: s.state.phase == SessionState::Disconnected,
                    reconnecting: !live,
                },
            )
        })
        .collect()
}

fn disconnected_members(
    core: &crate::core::CoreState,
    locations: &HashMap<u32, MirrorLocation>,
) -> std::collections::HashSet<u32> {
    locations
        .iter()
        .filter(|(_, loc)| loc.reconnecting)
        .filter_map(|(id, _)| core.find_workspace_index_for_id(*id))
        .filter_map(|idx| core.workspace_at(idx))
        .filter(|ws| ws.mirror)
        .flat_map(|ws| ws.all_surface_ids())
        .collect()
}

impl App {
    /// 각 engine에 자기가 가진 mirror workspace의 위치 값만 넣는다.
    pub(crate) fn sync_mirror_locations(&mut self) {
        let all = locations_of(&self.remote.sessions);
        let server_ids: HashMap<u32, u32> = self
            .remote
            .sessions
            .iter()
            .map(|s| (s.state.local_workspace, s.state.remote_workspace))
            .collect();
        let mine = |core: &crate::core::CoreState| -> HashMap<u32, MirrorLocation> {
            all.iter()
                .filter(|(ws, _)| core.find_workspace_index_for_id(**ws).is_some())
                .map(|(ws, location)| (*ws, location.clone()))
                .collect()
        };
        use crate::view::ui::View as _;
        for (_, main, engine) in self.engines_mut().window_pairs() {
            let next = mine(engine.core);
            engine.live.disconnected_surfaces = disconnected_members(engine.core, &next);
            let ids = next.keys().map(|id| (*id, server_ids[id])).collect();
            if engine.remote.client.mirror_locations != next
                || engine.remote.client.mirror_workspace_ids != ids
            {
                engine.remote.client.mirror_workspace_ids = ids;
                engine.remote.client.mirror_locations = next;
                main.mark_dirty();
            }
        }
        for (_, engine) in self.engines_mut().parked_sessions() {
            let next = mine(engine.core);
            engine.live.disconnected_surfaces = disconnected_members(engine.core, &next);
            engine.remote.client.mirror_workspace_ids =
                next.keys().map(|id| (*id, server_ids[id])).collect();
            engine.remote.client.mirror_locations = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_mirror_shows_the_profile_name_and_a_lost_link_is_reconnecting() {
        let mut session =
            crate::app::attach::attach_client::tests::test_session(10, HashMap::new());
        session.state.profile = Some("work-laptop-attach".into());
        let live = locations_of(std::slice::from_ref(&session));
        assert_eq!(
            live[&10],
            MirrorLocation {
                guess_paths: false,
                host: "work-laptop-attach".into(),
                stopped: false,
                reconnecting: false
            }
        );
        session.state.phase = SessionState::Reconnecting;
        assert!(locations_of(std::slice::from_ref(&session))[&10].reconnecting);
        assert!(!locations_of(std::slice::from_ref(&session))[&10].stopped);
        session.state.phase = SessionState::Disconnected;
        assert!(locations_of(std::slice::from_ref(&session))[&10].stopped);
        session.state.phase = SessionState::Connected;
        session
            .transport
            .end
            .raise(tasty_remote::transport_end::EndReason::Lost);
        assert!(locations_of(std::slice::from_ref(&session))[&10].reconnecting);
    }

    /// 호스트 글자는 프로필 이름이다. 프로필 이름이 없는 attach 는 빈 값을 주어 각 표지가
    /// `attach.mirror_pill_label` 낱말을 그리게 하고, 연결의 loopback 엔드포인트(`127.0.0.1:<port>`)는
    /// 표시 경로에 들어가지 않는다.
    #[test]
    fn the_host_text_is_the_profile_name_and_empty_without_one() {
        let mut session =
            crate::app::attach::attach_client::tests::test_session(10, HashMap::new());
        session.state.remote_label = "127.0.0.1:47123".into();
        for (profile, host) in [
            (None, ""),
            (Some(""), ""),
            (Some("work-laptop-attach"), "work-laptop-attach"),
        ] {
            session.state.profile = profile.map(str::to_owned);
            assert_eq!(session.state.host_text(), host, "{profile:?}");
            let location = &locations_of(std::slice::from_ref(&session))[&10];
            assert_eq!(location.host, host, "{profile:?}");
            assert!(!location.host.contains("127.0.0.1"), "{profile:?}");
        }
    }
}

#[cfg(test)]
#[test]
fn only_the_current_transport_supplies_the_path_hint() {
    use tasty_remote::remote_path_syntax::RemoteSyntax;
    let mut session = crate::app::attach::attach_client::tests::test_session(10, HashMap::new());
    let previous = session.transport.path_syntax;
    session.transport.path_syntax = RemoteSyntax::Unknown;
    for phase in [
        SessionState::Connected,
        SessionState::Reconnecting,
        SessionState::Disconnected,
    ] {
        session.state.phase = phase;
        assert!(locations_of(std::slice::from_ref(&session))[&10].guess_paths);
    }
    session.transport.path_syntax = previous;
    assert!(!locations_of(&[session])[&10].guess_paths);
    assert!(locations_of(&[]).is_empty());
}
