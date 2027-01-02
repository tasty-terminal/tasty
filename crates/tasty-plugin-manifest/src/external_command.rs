//! 호스트가 설치 후 설정을 검토할 때 읽을 외부 명령과 공식 설치 안내 주소.
//! 선언을 검증할 때는 명령을 찾거나 실행하지 않고, 주소에도 접속하지 않는다.

use anyhow::{Result, ensure};
use serde::Deserialize;
use url::Url;

use crate::Contributes;

/// 플러그인이 사용하는 외부 프로그램 하나를 `[contributes.external_command]`에 선언한다.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ExternalCommandDecl {
    /// 경로와 인자를 뺀 실행 파일 이름.
    #[serde(default)]
    pub command: String,
    /// 플러그인 제작자가 지정한 공식 설치 문서의 HTTPS 주소 원문.
    #[serde(default)]
    pub install_url: String,
}

pub(crate) fn validate(contributes: &Contributes) -> Result<()> {
    let Some(decl) = &contributes.external_command else {
        return Ok(());
    };
    ensure!(
        is_command_base_name(&decl.command),
        "contributes.external_command: command {:?} must be a 1-64 character executable name \
         starting with an ASCII letter or digit and containing only ASCII letters, digits or ._-+",
        decl.command
    );
    check_install_url(&decl.install_url)
        .map_err(|err| anyhow::anyhow!("invalid contributes.external_command install_url: {err}"))
}

fn is_command_base_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
}

fn check_install_url(raw: &str) -> Result<()> {
    // URL 파서가 공백·제어문자나 역슬래시를 정규화하기 전에 원문을 검사한다.
    ensure!(
        raw.chars().count() <= 2048,
        "must not exceed 2048 characters"
    );
    ensure!(
        !raw.bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\'),
        "ASCII spaces, control characters and backslashes are not allowed"
    );
    let rest = raw
        .strip_prefix("https://")
        .ok_or_else(|| anyhow::anyhow!("must start with https://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    ensure!(!authority.is_empty(), "missing host");
    ensure!(!authority.contains('@'), "user information is not allowed");

    let url = Url::parse(raw).map_err(|err| anyhow::anyhow!("{raw:?}: {err}"))?;
    ensure!(
        url.scheme() == "https" && url.host_str().is_some_and(|host| !host.is_empty()),
        "expected an HTTPS URL with a host, got {raw:?}"
    );
    Ok(())
}
