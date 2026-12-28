//! 서버가 번호를 준 링크에서 첫 답을 받는 단계. 실패에 그 링크의 정체를 싣는다.
use super::*;

/// 서버가 번호를 준 링크에서 첫 답을 받는다. 답을 읽기 전에 시도가 취소된 실패에도 그 링크의 정체를 싣는다.
pub(super) fn receive_open_link(
    conn: StreamConnection,
    client_id: u32,
    log_prefix: &str,
    cancel: &super::super::outbound::AttemptToken,
) -> anyhow::Result<AttachHandshake> {
    let server = server_instance(&conn);
    // 라이브러리는 handshake가 끝나면 취소 등록을 푼다. 이 시도가 끝날 때까지 취소가 링크를 닫게 한다.
    cancel
        .register_closer(conn.closer())
        .map_err(anyhow::Error::from)
        .and_then(|()| receive_descriptor(conn, client_id, log_prefix, None))
        .map_err(|error| describe_open_link_failure(error, client_id, server))
}

/// 링크를 연 뒤의 실패에 그 링크의 정체를 싣는다. 점유 거절에는 거절한 서버를, 서버의 답을 받지 못한
/// 실패에는 서버가 아직 점유자로 볼 수 있는 이 링크를 남긴다.
fn describe_open_link_failure(
    error: anyhow::Error,
    client: u32,
    server: Option<u128>,
) -> anyhow::Error {
    let error = match error.downcast::<OccupiedRefusal>() {
        Ok(refusal) => return OccupiedRefusal { server, ..refusal }.into(),
        Err(error) => error,
    };
    match server {
        Some(instance) if !error.to_string().starts_with(ATTACH_REJECTED) => UnansweredLink {
            link: remote_link::ResumeClaim {
                client,
                instance,
                explicit: false,
            },
            source: error,
        }
        .into(),
        _ => error,
    }
}

/// 링크는 열렸지만 서버의 첫 답을 받지 못하고 끝난 실패. 문구는 원래 오류 그대로다. 서버는 이 링크를
/// 점유자로 받아들였을 수 있어, 다음 시도가 만난 점유가 자기 것인지 가릴 때 쓴다.
#[derive(Debug)]
pub struct UnansweredLink {
    pub link: remote_link::ResumeClaim,
    source: anyhow::Error,
}

impl UnansweredLink {
    /// 시험용: `link`가 답을 받지 못하고 끊긴 실패.
    #[cfg(any(test, feature = "test-support"))]
    pub fn dropped(link: remote_link::ResumeClaim) -> anyhow::Error {
        Self {
            link,
            source: anyhow::anyhow!("the link dropped before its answer"),
        }
        .into()
    }
}

impl std::fmt::Display for UnansweredLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.source.fmt(f)
    }
}

impl std::error::Error for UnansweredLink {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}
