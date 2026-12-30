//! 마법사의 모두 설치는 공식 저장소의 Latest를 한 번만 읽고 그 태그에서 목록과 파일을 받는다.

use std::collections::BTreeSet;
use std::time::Duration;

use reqwest::{StatusCode, Url, header::LOCATION, redirect::Policy};

use crate::client::{DOWNLOAD_TIMEOUT, REQUEST_TIMEOUT, ReadError, block_on, get_async, read_body};
use crate::{HubAddress, HubError, current_target};

const REPOSITORY: &str = "tasty-terminal/tasty-official-plugins";
const TSV_HEADER: &str = "id\tversion\tplatform\tfile\tsha256";
const MAX_LIST_BYTES: usize = 1024 * 1024;
const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;

/// 실행 중인 플랫폼의 릴리스 파일 이름에 쓰는 값.
pub fn current_platform() -> Option<&'static str> {
    match current_target()? {
        "x86_64-unknown-linux-gnu" => Some("linux-x64"),
        "aarch64-unknown-linux-gnu" => Some("linux-arm64"),
        "aarch64-apple-darwin" => Some("macos-arm64"),
        "x86_64-pc-windows-msvc" => Some("windows-x64"),
        "aarch64-pc-windows-msvc" => Some("windows-arm64"),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReleasePlugin {
    pub id: String,
    pub version: String,
    pub file: String,
}

fn invalid() -> HubError {
    HubError::Server("invalid official plugin release".into())
}

fn is_tag(tag: &str) -> bool {
    let Some(version) = tag.strip_prefix('v') else {
        return false;
    };
    let mut parts = version.split('.');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    }) && parts.next().is_none()
}

fn is_segment(value: &str) -> bool {
    !matches!(value, "" | "." | "..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
}

fn parse_plugins(bytes: &[u8], platform: &str) -> Result<Vec<ReleasePlugin>, HubError> {
    let mut lines = std::str::from_utf8(bytes).map_err(|_| invalid())?.lines();
    if lines.next() != Some(TSV_HEADER) {
        return Err(invalid());
    }
    let mut seen = BTreeSet::new();
    let mut plugins = Vec::new();
    for line in lines {
        let fields: Vec<_> = line.split('\t').collect();
        let [id, version, target, file, _sha256] = fields.as_slice() else {
            return Err(invalid());
        };
        if *target != platform
            || !is_segment(id)
            || !is_segment(version)
            || !is_segment(file)
            || !file.ends_with(".tar.gz")
            || !seen.insert(*id)
        {
            return Err(invalid());
        }
        plugins.push(ReleasePlugin {
            id: (*id).into(),
            version: (*version).into(),
            file: (*file).into(),
        });
    }
    Ok(plugins)
}

/// GitHub의 공식 플러그인 릴리스. 작업 스레드에서만 부른다.
pub struct OfficialRelease {
    base: Url,
    agent: String,
}

impl OfficialRelease {
    pub fn github(app_version: &str) -> Self {
        let address = HubAddress::parse("https://github.com").expect("GitHub origin");
        Self::new(address, app_version)
    }

    pub fn new(address: HubAddress, app_version: &str) -> Self {
        let base = address
            .join(&[])
            .join(&format!("/{REPOSITORY}/releases/"))
            .expect("repository path");
        Self {
            base,
            agent: format!("Tasty/{app_version}"),
        }
    }

    pub fn latest_tag(&self) -> Result<String, HubError> {
        let url = self.base.join("latest").expect("latest path");
        block_on(async {
            let response = get_async(url, &self.agent, REQUEST_TIMEOUT, Policy::none()).await?;
            if !response.status().is_redirection() {
                return Err(invalid());
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(invalid)?;
            let url = self.base.join(location).map_err(|_| invalid())?;
            let tag = url
                .as_str()
                .strip_prefix(self.base.as_str())
                .and_then(|path| path.strip_prefix("tag/"))
                .filter(|tag| is_tag(tag))
                .ok_or_else(invalid)?;
            Ok(tag.to_owned())
        })
    }

    pub fn plugins(&self, tag: &str, platform: &str) -> Result<Vec<ReleasePlugin>, HubError> {
        let file = format!("plugins-{platform}.tsv");
        let bytes = self.asset(tag, &file, MAX_LIST_BYTES, REQUEST_TIMEOUT)?;
        parse_plugins(&bytes, platform)
    }

    /// 릴리스 파일은 내려받을 때 해시를 대조하지 않는다.
    pub fn download(&self, tag: &str, file: &str) -> Result<Vec<u8>, HubError> {
        self.asset(tag, file, MAX_ARCHIVE_BYTES, DOWNLOAD_TIMEOUT)
    }

    fn asset(
        &self,
        tag: &str,
        file: &str,
        limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, HubError> {
        if !is_tag(tag) || !is_segment(file) {
            return Err(invalid());
        }
        let url = self
            .base
            .join(&format!("download/{tag}/{file}"))
            .map_err(|_| invalid())?;
        let secure = url.scheme() == "https";
        let redirects = Policy::custom(move |attempt| {
            if attempt.previous().len() > 5 || (secure && attempt.url().scheme() != "https") {
                attempt.stop()
            } else {
                attempt.follow()
            }
        });
        block_on(async {
            let response = get_async(url, &self.agent, timeout, redirects).await?;
            if response.status() != StatusCode::OK {
                return Err(HubError::Server(response.status().to_string()));
            }
            read_body(response, limit)
                .await
                .map_err(|error| match error {
                    ReadError::TooLarge => HubError::Server("release asset too large".into()),
                    ReadError::Hub(error) => error,
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_that_never_answers_times_out_as_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address =
            HubAddress::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let release = OfficialRelease::new(address, "1");
        let result = release.asset(
            "v1.2.3",
            "plugins-linux-x64.tsv",
            MAX_LIST_BYTES,
            Duration::from_millis(50),
        );
        assert!(matches!(result, Err(HubError::Unreachable(_))));
    }

    #[test]
    fn reads_only_well_formed_rows_for_this_platform() {
        let row = "a\t1.2.3\tlinux-x64\ta.tar.gz\tunused";
        let valid = format!("{TSV_HEADER}\n{row}\n");
        assert_eq!(
            parse_plugins(valid.as_bytes(), "linux-x64").unwrap(),
            [ReleasePlugin {
                id: "a".into(),
                version: "1.2.3".into(),
                file: "a.tar.gz".into(),
            }]
        );
        for bad in [
            valid.replace("sha256", "digest"),
            valid.replace("\tunused", ""),
            valid.replace("linux-x64", "linux-arm64"),
            valid.replace("a.tar.gz", "../a.tar.gz"),
            valid.replace("a.tar.gz", "a\\b.tar.gz"),
            format!("{valid}{row}"),
        ] {
            assert!(matches!(
                parse_plugins(bad.as_bytes(), "linux-x64"),
                Err(HubError::Server(_))
            ));
        }
        assert!(parse_plugins(&[0xff], "linux-x64").is_err());
    }
}
