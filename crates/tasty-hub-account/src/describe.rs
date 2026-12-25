//! 로그에 남기는 오류의 문구. 종류, HTTP 상태, 아는 문제 코드만 낸다. 서버가 보낸 글은 넣지 않는다.

use tasty_account_hub::{ApiError, OAuthErrorCode, ProblemCode, SessionError, TokenError};

pub(crate) fn token(error: &TokenError) -> String {
    match error {
        TokenError::OAuth(e) if matches!(e.code, OAuthErrorCode::Other(_)) => {
            "the Hub refused the token request with an unknown code".to_owned()
        }
        // 아는 코드와 일시 실패의 문구에는 서버의 글이 없다.
        error => error.to_string(),
    }
}

pub(crate) fn session(error: &SessionError) -> String {
    match error {
        SessionError::Refresh { error, .. } => {
            format!("the token refresh failed: {}", token(error))
        }
        SessionError::Api(ApiError::Refused(problem))
            if matches!(problem.code, Some(ProblemCode::Other(_))) =>
        {
            format!(
                "the Hub refused the request (HTTP {}, unknown code)",
                problem.status
            )
        }
        SessionError::Unconfirmed { cause, .. } => {
            format!("the change could not be confirmed: {}", session(cause))
        }
        error => error.to_string(),
    }
}
