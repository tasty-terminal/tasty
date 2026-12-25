//! 성립한 로그인으로 보낸 요청의 실패. 화면이 까닭을 고르고 다음 일을 정하는 데 필요한 것만 담는다. 서버가 보낸 글은
//! 담지 않으므로 로그에 찍어도 된다.

use std::fmt;
use std::time::Duration;

use tasty_account_hub::{
    ApiError, InvalidInput, NextStep, OAuthErrorCode, ProblemCode, SessionError, TokenError,
    Transient, TransientKind, UnconfirmedKind,
};

use crate::describe;

/// 요청 하나의 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestError {
    pub failure: RequestFailure,
    /// API의 규칙이 정한 다음 일. Hub가 기다리라고 한 시간도 여기 있다.
    pub next_step: NextStep,
    /// 서버의 글을 뺀 문구.
    text: String,
}

/// 실패의 갈래. 라이브러리의 `SessionError`와 하나씩 맞는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestFailure {
    /// 로그인이 만료됐다. 이 컴퓨터의 토큰은 지워졌다.
    LoginRequired,
    /// 바꾼 토큰을 이 컴퓨터에 두지 못했다. 다음 요청 때 다시 한다.
    Store,
    /// 토큰을 갱신하지 못했다.
    Refresh {
        failure: RefreshFailure,
        /// 있으면 Hub가 토큰을 이미 바꿨을 수 있다. 앞 토큰이 통할 것으로 보는 남은 시간이다.
        within: Option<Duration>,
    },
    /// 보낼 수 없는 값이라 보내지 않았다.
    Input(InvalidInput),
    /// Hub가 거절했다. 바뀐 것이 없다.
    Refused {
        status: u16,
        /// 이 라이브러리가 아는 코드일 때만 있다.
        code: Option<ProblemCode>,
    },
    /// 너무 많은 요청, Hub의 실패, 연결 실패, 읽을 수 없는 응답.
    Transient(Transient),
    /// 쓰기가 적용됐는지 알 수 없다.
    Unconfirmed {
        kind: UnconfirmedKind,
        /// 결과를 확인하지 못한 까닭.
        cause: Box<RequestError>,
    },
    /// 이 크레이트가 모르는 갈래.
    Unknown,
}

/// 화면에 보일 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// 요청이 너무 많아 Hub가 기다리라고 했다(429).
    Busy,
    /// Hub에 연결하지 못했다.
    Unreachable,
    /// 암호를 처리할 메모리가 모자란다.
    Memory,
    /// 그 밖의 모든 것.
    Server,
}

/// 쓰기의 실패를 바뀐 것이 있는지로 나눈 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failed {
    /// 로그인이 만료됐다. 바뀐 것이 없다.
    LoginEnded,
    /// 바뀐 것이 없다.
    Nothing(Reason),
    /// 적용됐는지 알 수 없다.
    Unconfirmed {
        kind: UnconfirmedKind,
        reason: Reason,
        login_ended: bool,
    },
}

impl Failed {
    pub(crate) fn reason(&self) -> Reason {
        match self {
            Self::LoginEnded => Reason::Server,
            Self::Nothing(reason) | Self::Unconfirmed { reason, .. } => *reason,
        }
    }
}

/// 토큰을 갱신하지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshFailure {
    /// Hub가 거절했다. 다시 해도 같다. 이 라이브러리가 아는 코드일 때만 코드가 있다.
    Refused(Option<OAuthErrorCode>),
    Transient(Transient),
    /// 다른 Hub의 로그인이다. 보내지 않았다.
    WrongHub,
    /// 이 크레이트가 모르는 갈래.
    Unknown,
}

impl RequestError {
    /// 화면에 보일 이유.
    pub fn reason(&self) -> Reason {
        let transient = match &self.failure {
            RequestFailure::Transient(transient)
            | RequestFailure::Refresh {
                failure: RefreshFailure::Transient(transient),
                ..
            } => transient,
            RequestFailure::Unconfirmed { cause, .. } => return cause.reason(),
            _ => return Reason::Server,
        };
        match transient.kind {
            TransientKind::RateLimited => Reason::Busy,
            TransientKind::NotConnected => Reason::Unreachable,
            _ => Reason::Server,
        }
    }

    /// 로그인이 만료됐다.
    pub fn login_ended(&self) -> bool {
        match &self.failure {
            RequestFailure::LoginRequired => true,
            RequestFailure::Unconfirmed { cause, .. } => cause.login_ended(),
            _ => false,
        }
    }

    /// 쓰기가 아무것도 바꾸지 않았고, 부른 쪽이 본 상태가 달라졌다는 뜻도 아니다. 409와 412는 그 상태가 옛것일 수 있다.
    pub(crate) fn leaves_all_unchanged(&self) -> bool {
        let refused_for_state = matches!(
            self.failure,
            RequestFailure::Refused {
                status: 409 | 412,
                ..
            }
        );
        !refused_for_state && !matches!(self.sort(), Failed::Unconfirmed { .. })
    }

    /// 쓰기의 실패를 나눈다. 라이브러리는 적용됐을 수 있는 쓰기를 빠짐없이 `Unconfirmed`로 주므로 HTTP 상태로 다시
    /// 판단하지 않는다.
    pub(crate) fn sort(&self) -> Failed {
        let unconfirmed = |kind| Failed::Unconfirmed {
            kind,
            reason: self.reason(),
            login_ended: self.login_ended(),
        };
        match &self.failure {
            RequestFailure::LoginRequired => Failed::LoginEnded,
            RequestFailure::Unconfirmed { kind, .. } => unconfirmed(*kind),
            // 모르는 갈래를 바뀐 것이 없다고 할 수 없다.
            RequestFailure::Unknown => unconfirmed(UnconfirmedKind::NoResponse),
            _ => Failed::Nothing(self.reason()),
        }
    }
}

impl From<&SessionError> for RequestError {
    fn from(error: &SessionError) -> Self {
        let failure = match error {
            SessionError::LoginRequired => RequestFailure::LoginRequired,
            SessionError::Store(_) => RequestFailure::Store,
            SessionError::Refresh { error, within } => RequestFailure::Refresh {
                failure: refresh_failure(error),
                within: *within,
            },
            SessionError::Api(ApiError::Input(input)) => RequestFailure::Input(*input),
            SessionError::Api(ApiError::Refused(problem)) => RequestFailure::Refused {
                status: problem.status,
                code: match &problem.code {
                    Some(ProblemCode::Other(_)) | None => None,
                    code => code.clone(),
                },
            },
            SessionError::Api(ApiError::Transient(transient)) => {
                RequestFailure::Transient(transient.clone())
            }
            SessionError::Unconfirmed { kind, cause } => RequestFailure::Unconfirmed {
                kind: *kind,
                cause: Box::new(Self::from(&**cause)),
            },
            _ => RequestFailure::Unknown,
        };
        Self {
            failure,
            next_step: error.next_step(),
            text: describe::session(error),
        }
    }
}

fn refresh_failure(error: &TokenError) -> RefreshFailure {
    match error {
        TokenError::OAuth(refused) => RefreshFailure::Refused(match &refused.code {
            OAuthErrorCode::Other(_) => None,
            code => Some(code.clone()),
        }),
        TokenError::Transient(transient) => RefreshFailure::Transient(transient.clone()),
        TokenError::WrongHub => RefreshFailure::WrongHub,
        _ => RefreshFailure::Unknown,
    }
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for RequestError {}

#[cfg(test)]
mod tests {
    use tasty_account_hub::{ApiProblem, OAuthError, StoreError, TransientKind};

    use super::*;

    const TEXT: &str = "text of the server";

    fn refused(status: u16, code: &str) -> SessionError {
        SessionError::Api(ApiError::Refused(ApiProblem {
            status,
            code: Some(ProblemCode::from(code.to_owned())),
            title: Some(TEXT.to_owned()),
            detail: Some(TEXT.to_owned()),
        }))
    }

    fn oauth(code: &str) -> TokenError {
        TokenError::OAuth(OAuthError {
            code: OAuthErrorCode::from(code.to_owned()),
            description: Some(TEXT.to_owned()),
        })
    }

    fn transient(kind: TransientKind) -> Transient {
        Transient {
            kind,
            status: Some(503),
            retry_after: Some(Duration::from_secs(7)),
            earlier_outcome_unknown: false,
        }
    }

    /// 라이브러리가 나누는 것은 모두 나뉘고, 다음 일과 기다릴 시간도 같고, 서버의 글은 없다.
    #[test]
    fn every_failure_of_the_library_stays_apart_without_the_text_of_the_server() {
        let refresh = |error, within: Option<u64>| SessionError::Refresh {
            error,
            within: within.map(Duration::from_secs),
        };
        let unconfirmed = |kind, cause| SessionError::Unconfirmed {
            kind,
            cause: Box::new(cause),
        };
        let kinds = [
            TransientKind::NotConnected,
            TransientKind::ResponseLost,
            TransientKind::RateLimited,
            TransientKind::Server,
            TransientKind::Unreadable,
        ];
        let mut errors = vec![
            SessionError::LoginRequired,
            SessionError::Store(StoreError("disk".to_owned())),
            refresh(TokenError::WrongHub, None),
            refresh(oauth("invalid_client"), None),
            refresh(oauth("invalid_request"), None),
            refresh(oauth(TEXT), None),
            refresh(TokenError::Transient(transient(kinds[0])), None),
            refresh(TokenError::Transient(transient(kinds[0])), Some(40)),
            SessionError::Api(ApiError::Input(InvalidInput::OtherAccount)),
            refused(409, "request_id_reused"),
            refused(409, "account_revision_mismatch"),
            refused(412, "slot_generation_mismatch"),
            refused(403, "forbidden"),
            refused(403, TEXT),
            unconfirmed(
                UnconfirmedKind::AccountConflict,
                SessionError::LoginRequired,
            ),
            unconfirmed(UnconfirmedKind::NoResponse, SessionError::LoginRequired),
            unconfirmed(UnconfirmedKind::SlotConflict, refused(403, TEXT)),
            unconfirmed(
                UnconfirmedKind::NotRead,
                ApiError::Transient(transient(kinds[2])).into(),
            ),
        ];
        errors.extend(kinds.map(|kind| ApiError::Transient(transient(kind)).into()));

        let sorted: Vec<_> = errors.iter().map(RequestError::from).collect();
        for (at, (error, ours)) in errors.iter().zip(&sorted).enumerate() {
            assert_eq!(ours.next_step, error.next_step(), "{error:?}");
            assert_ne!(ours.failure, RequestFailure::Unknown, "{error:?}");
            assert!(
                sorted[..at]
                    .iter()
                    .all(|other| other.failure != ours.failure),
                "{error:?}"
            );
            let shown = format!("{ours:?} {ours}");
            assert!(!shown.contains(TEXT), "{shown}");
        }
        let all = format!("{sorted:?}");
        assert!(
            all.contains("RequestIdReused") && all.contains("7s"),
            "{all}"
        );
        assert!(format!("{errors:?}").contains(TEXT));
    }
}
