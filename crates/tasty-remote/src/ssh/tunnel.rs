//! SSH `-L` 터널. 기동·준비 대기·회수는 tasty-net-ssh가 하고, 여기서는 tasty 쪽 [`crate::ssh::launcher`]
//! (spawn 훅·host key 정책)를 넣고 포트 값을 필드로 보인다.

use std::path::Path;

use anyhow::Result;

use crate::ssh::{ListenerVerdict, SshTarget};

/// ssh `-L` 자식의 수명. Drop에서 터널 자식을 종료·회수한다(회수 시간은
/// [`crate::ssh::tunnel_drop_totals`]에 쌓인다). 원격 Tasty 프로세스는 터널과 별도로 실행된다.
pub struct SshTunnel {
    inner: tasty_net_ssh::SshTunnel,
    /// 로컬 끝점 포트 — client 가 `127.0.0.1:local_port` 로 붙는다.
    pub local_port: u16,
    /// 포워드 대상 원격 포트.
    pub remote_port: u16,
    /// 터널 너머 인스턴스의 연결 토큰(발견한 레코드의 것). handshake 메시지 1에만 싣는다.
    token: tasty_net_identity::ConnectionToken,
}

impl SshTunnel {
    /// 발견한 레코드의 포트로 `ssh -N -L 127.0.0.1:<local>:127.0.0.1:<port> <dest>`를 띄우고, ssh가
    /// 포워드를 연다고 알린 뒤 로컬 끝점이 연결을 받을 때까지 기다린다. 레코드의 토큰을 든다.
    pub fn establish(
        ssh: &Path,
        target: &SshTarget,
        record: &tasty_net_identity::ConnectionRecord,
        verify: bool,
    ) -> Result<Self> {
        let inner = tasty_net_ssh::SshTunnel::establish(
            &crate::ssh::launcher(ssh, verify),
            target,
            record.port,
        )?;
        Ok(Self {
            local_port: inner.local_port(),
            remote_port: inner.remote_port(),
            token: record.token.clone(),
            inner,
        })
    }

    /// 터널 너머 인스턴스의 연결 토큰.
    pub fn token(&self) -> &tasty_net_identity::ConnectionToken {
        &self.token
    }

    /// 이 터널을 지금 끝내고 자식을 회수한다. 호스트는 회수 작업자에서 부른다. Drop도 같은 일을 동기로 한다.
    pub fn terminate_and_reap(&mut self) -> std::io::Result<()> {
        self.inner.terminate_and_reap()
    }

    /// 다음 채널의 리스너 없음 판정. 그 채널을 열기 **직전**에 받는다. 받은 뒤의 채널 연결 실패 줄만
    /// 세므로 앞선 준비 확인·다른 채널의 거절은 섞이지 않는다. 같은 때에 연 다른 채널의 거절은 ssh
    /// stderr가 연결을 가리지 않아 섞일 수 있다. 터널을 넘기거나 버린 뒤에도 쓸 수 있다.
    pub fn listener_verdict(&self) -> ListenerVerdict {
        ListenerVerdict::from_net(self.inner.listener_verdict())
    }

    /// 터널 자식 ssh 가 살아있는지(끊김 감지 — 프로세스 레벨).
    pub fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
}
