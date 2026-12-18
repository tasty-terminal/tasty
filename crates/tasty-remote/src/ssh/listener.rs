//! 터널 너머 원격 포트에 리스너가 없는지 판정한다. 판정은 tasty-net-ssh가 하고, 여기서는 `anyhow`
//! 오류를 받는 자리와 번역한 안내 문구([`RemoteListenerAbsent`])를 둔다.

/// 오류 사슬에 연결 끊김(EOF·재설정·중단·파이프 끊김)이 있는지.
pub fn is_dropped_connection(error: &anyhow::Error) -> bool {
    tasty_net_ssh::is_dropped_connection(error.as_ref())
}

/// 응답 없이 연결이 닫혔을 때 쓰는 오류. 사슬에서 [`is_dropped_connection`]이 알아본다.
pub fn connection_closed_error(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(tasty_net_ssh::connection_closed_error(message))
}

/// 채널 하나의 실패를 판정하는 핸들. 그 채널을 열기 직전에 [`crate::ssh::SshTunnel::listener_verdict`]로
/// 받는다. 터널이 연결 작업자 등 다른 곳으로 넘어간 뒤에도 쓸 수 있다.
#[derive(Clone, Debug)]
pub struct ListenerVerdict(tasty_net_ssh::ListenerVerdict);

impl ListenerVerdict {
    pub(crate) fn from_net(verdict: tasty_net_ssh::ListenerVerdict) -> Self {
        Self(verdict)
    }

    /// ssh stderr를 본 결과를 정해 둔 핸들. 터널 없이 판정을 쓰는 경로를 시험할 때 쓴다.
    pub fn with_observation(remote_port: u16, channel_connect_failed: bool) -> Self {
        Self(tasty_net_ssh::ListenerVerdict::with_observation(
            remote_port,
            channel_connect_failed,
        ))
    }

    /// 요청이 `failure`로 실패한 원인이 원격 포트의 리스너 없음인지. 연결이 응답 없이 끊겼고 판정을
    /// 받은 뒤 ssh가 채널 연결 실패를 보고했어야 한다. 그 줄을 잠깐(기본 0.5초) 기다린다.
    pub fn remote_listener_absent(&self, failure: &anyhow::Error) -> bool {
        self.0.remote_listener_absent(failure.as_ref())
    }

    /// 리스너 없음이면 `failure` 위에 [`RemoteListenerAbsent`]를 맥락으로 붙이고, 아니면 그대로 돌려준다.
    pub fn explain_failure(&self, failure: anyhow::Error) -> anyhow::Error {
        match self.0.explain_failure(failure.as_ref()) {
            Some(absent) => failure.context(RemoteListenerAbsent {
                remote_port: absent.remote_port,
            }),
            None => failure,
        }
    }
}

/// 원격 포트에 리스너가 없다는 판정. 표시 문구는 원인 추정(원격 tasty 미실행 또는 오래된 포트 파일)을
/// 담은 번역 문구다.
#[derive(Debug)]
pub struct RemoteListenerAbsent {
    pub remote_port: u16,
}

impl std::fmt::Display for RemoteListenerAbsent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            tasty_i18n::t_fmt("ssh.tunnel.listener_absent", &self.remote_port.to_string())
        )
    }
}

impl std::error::Error for RemoteListenerAbsent {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_connection_with_a_connect_failure_is_an_absent_listener() {
        let dropped = connection_closed_error("closed").context("attach handshake");
        assert!(is_dropped_connection(&dropped));
        let verdict = ListenerVerdict::with_observation(4321, true);
        let explained = verdict.explain_failure(dropped);
        let absent = explained
            .downcast_ref::<RemoteListenerAbsent>()
            .expect("absent listener context");
        assert_eq!(absent.remote_port, 4321);
        assert_eq!(
            explained.to_string(),
            tasty_i18n::t_fmt("ssh.tunnel.listener_absent", "4321")
        );
    }

    #[test]
    fn without_a_connect_failure_or_a_drop_the_failure_stays() {
        let quiet = ListenerVerdict::with_observation(4321, false);
        let failure = quiet.explain_failure(connection_closed_error("closed"));
        assert!(failure.downcast_ref::<RemoteListenerAbsent>().is_none());
        let refused = ListenerVerdict::with_observation(4321, true);
        assert!(!refused.remote_listener_absent(&anyhow::anyhow!("bad json")));
    }
}
