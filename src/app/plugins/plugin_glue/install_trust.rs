//! 설치·등록 전 신뢰 판정과 사용자 선택. 선택은 저장하지 않으므로 설치할 때마다 다시 고른다.
//!
//! 판정은 debug·release 모두 [`tasty_host_plugin::trust_verdict::judge`] 를 쓴다. debug 부팅
//! 탐색만 서명을 건너뛴다(작업 공간의 번들 plugin 이 서명 없이 빌드되기 때문).

use std::path::Path;

use tasty_host_plugin::trust_verdict::{self, TrustVerdict, UnverifiedCause};

/// 설치·등록할 때 사용자가 고른 것.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum InstallChoice {
    /// 키로 확인된 플러그인만 설치한다. 미인증이면 경고를 담은 오류로 끝난다.
    #[default]
    VerifiedOnly,
    /// 미인증 경고를 보고 그래도 쓰기로 골랐다.
    AllowUnverified,
}

/// 미인증이라 설치하지 않았다. 오류 응답의 `data` 와 CLI 경고가 이 값을 쓴다.
#[derive(Debug)]
pub(crate) struct UnverifiedRefused {
    pub plugin_id: String,
    pub cause: UnverifiedCause,
}

impl std::fmt::Display for UnverifiedRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "plugin '{}' is unverified: {}. Tasty cannot confirm who made it or that its files \
             are unchanged, and a plugin runs with your account's access. Nothing was installed. \
             To install it anyway, \
             pass allow_unverified (tasty plugin install --allow-unverified) only if you trust \
             where it came from",
            self.plugin_id,
            self.cause.describe()
        )
    }
}

impl std::error::Error for UnverifiedRefused {}

/// `dir` 의 판정과 `choice` 로 설치·등록해도 되는지 정한다. 아무것도 기록하지 않는다.
pub(crate) fn authorize(dir: &Path, plugin_id: &str, choice: &InstallChoice) -> anyhow::Result<()> {
    match (trust_verdict::judge(dir), choice) {
        (TrustVerdict::Trusted, _) => Ok(()),
        (TrustVerdict::Mismatch(reason), _) => {
            anyhow::bail!("plugin '{plugin_id}' was not installed: signature mismatch ({reason})")
        }
        (TrustVerdict::Unverified(_), InstallChoice::AllowUnverified) => Ok(()),
        (TrustVerdict::Unverified(cause), InstallChoice::VerifiedOnly) => Err(UnverifiedRefused {
            plugin_id: plugin_id.to_string(),
            cause,
        }
        .into()),
    }
}

/// `plugin.install` 실패 응답. 미인증이라 거부했으면 `data` 에 원인을 실어, 호출자가 메시지를
/// 파싱하지 않고 경고와 선택 방법을 보일 수 있게 한다.
#[cfg(test)]
pub(crate) fn install_error_response(
    id: serde_json::Value,
    e: &anyhow::Error,
) -> crate::ipc::protocol::JsonRpcResponse {
    match e.downcast_ref::<UnverifiedRefused>() {
        Some(refused) => crate::ipc::protocol::JsonRpcResponse::error_with_data(
            id,
            -32000,
            e.to_string(),
            serde_json::json!({
                "unverified": refused.cause.token(),
                "plugin_id": refused.plugin_id,
            }),
        ),
        None => crate::ipc::protocol::JsonRpcResponse::error(id, -32000, e.to_string()),
    }
}

#[cfg(test)]
#[path = "tests/install_trust_tests.rs"]
mod tests;
