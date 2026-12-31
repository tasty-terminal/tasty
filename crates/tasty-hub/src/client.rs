//! hub API를 읽는 클라이언트. 로그인과 쿠키를 쓰지 않는다.

mod install;
mod plugins;
pub use install::{Finding, Proposal, ReviewedDownload, ScriptReview, Warning};
pub use plugins::{
    PluginDetail, PluginDownload, PluginFile, PluginPage, PluginSummary, current_target,
};
use std::time::Duration;

use base64::Engine;
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tasty_themes::ThemeFile;

use crate::{HubAddress, HubError};

/// 목록 한 쪽의 항목 수.
pub const PAGE_SIZE: u32 = 10;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 요청을 보낸 때부터 본문을 다 받을 때까지.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// 플러그인 아카이브처럼 수 MB인 파일에 쓰는, 같은 구간의 제한.
pub(crate) const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// hub가 받는 테마 파일의 상한과 같다.
const MAX_THEME_BYTES: usize = 256 * 1024;
/// 설명 2만 자와 변경 내용 1만 자가 든 상세 응답을 담을 수 있는 크기.
const MAX_JSON_BYTES: usize = 1024 * 1024;
/// 검색어의 최대 글자 수. 넘으면 hub가 거절하므로 자른다.
const MAX_QUERY_CHARS: usize = 100;

/// 목록의 테마 하나. 문자열은 화면에 그대로 그릴 수 있게 제어 문자를 뺐다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub owner: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemePage {
    pub themes: Vec<ThemeSummary>,
    /// 1부터 센다.
    pub page: u32,
    pub pages: u32,
}

/// 검사를 통과한 테마 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeDownload {
    pub(crate) item: String,
    pub(crate) version: String,
    pub(crate) file_name: String,
    pub(crate) sha256: String,
    pub(crate) bytes: Vec<u8>,
}

#[derive(Deserialize)]
struct ItemPageBody<T> {
    items: Vec<T>,
    page: u32,
    limit: u32,
    total: u64,
}

impl<T> ItemPageBody<T> {
    fn pages(&self) -> u32 {
        let pages = self.total.div_ceil(u64::from(self.limit.max(1))).max(1);
        u32::try_from(pages).unwrap_or(u32::MAX)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SummaryBody {
    id: String,
    name: String,
    summary: String,
    owner: OwnerBody,
    latest_version: Option<LatestBody>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnerBody {
    display_name: String,
}

#[derive(Deserialize)]
struct LatestBody {
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailBody {
    latest_version: Option<VersionBody>,
}

#[derive(Deserialize)]
struct VersionBody {
    version: String,
    file: Option<FileBody>,
}

#[derive(Deserialize)]
struct FileBody {
    name: String,
    sha256: String,
}

/// 한 hub에 묶인 클라이언트. 호출마다 응답을 기다리므로 UI 스레드에서 부르지 않는다.
#[derive(Debug, Clone)]
pub struct Client {
    address: HubAddress,
    agent: String,
}

struct Answer {
    bytes: Vec<u8>,
    digest: Option<String>,
    yanked: bool,
}

/// 본문을 읽다 멈춘 까닭. 한도를 넘은 것의 뜻은 부르는 쪽마다 다르다.
pub(crate) enum ReadError {
    TooLarge,
    Hub(HubError),
}

impl From<HubError> for ReadError {
    fn from(error: HubError) -> Self {
        Self::Hub(error)
    }
}

impl Client {
    /// `app_version`은 User-Agent에만 쓴다.
    pub fn new(address: HubAddress, app_version: &str) -> Self {
        Self {
            address,
            agent: format!("Tasty/{app_version}"),
        }
    }

    pub fn address(&self) -> &HubAddress {
        &self.address
    }

    /// 공개 테마 한 쪽. `query`가 비면 모두, 있으면 맞는 것만 인기 순서로 읽는다.
    pub fn themes(&self, query: &str, page: u32) -> Result<ThemePage, HubError> {
        let body: ItemPageBody<SummaryBody> = self.items("theme", query, page)?;
        Ok(ThemePage {
            page: body.page.max(1),
            pages: body.pages(),
            themes: body.items.into_iter().filter_map(summary).collect(),
        })
    }

    fn items<T: serde::de::DeserializeOwned>(
        &self,
        kind: &str,
        query: &str,
        page: u32,
    ) -> Result<ItemPageBody<T>, HubError> {
        let mut url = self.address.join(&["api", "v1", "items"]);
        url.query_pairs_mut()
            .append_pair("kind", kind)
            .append_pair("sort", "popular")
            .append_pair("page", &page.max(1).to_string())
            .append_pair("limit", &PAGE_SIZE.to_string());
        let query: String = query.trim().chars().take(MAX_QUERY_CHARS).collect();
        if !query.is_empty() {
            url.query_pairs_mut().append_pair("q", &query);
        }
        json(&self.get(url, MAX_JSON_BYTES)?.bytes)
    }

    /// 항목의 최신 버전을 받아 hub의 기록과 대조하고, 이 앱이 읽을 수 있는 테마인지 확인한다.
    pub fn download_theme(&self, item: &str) -> Result<ThemeDownload, HubError> {
        let detail = self.address.join(&["api", "v1", "items", "theme", item]);
        let detail: DetailBody = json(&self.get(detail, MAX_JSON_BYTES)?.bytes)?;
        let version = detail
            .latest_version
            .ok_or_else(|| HubError::Server("the theme has no published version".into()))?;
        let file = version
            .file
            .ok_or_else(|| HubError::Server("the version has no file".into()))?;
        let url = self.address.join(&[
            "api",
            "v1",
            "items",
            "theme",
            item,
            "versions",
            &version.version,
            "download",
        ]);
        let answer = self.get(url, MAX_THEME_BYTES)?;
        if answer.yanked {
            return Err(HubError::Server("the version was withdrawn".into()));
        }
        let digest = Sha256::digest(&answer.bytes);
        let header = format!(
            "sha-256=:{}:",
            base64::engine::general_purpose::STANDARD.encode(digest)
        );
        let sha256 = hex(&digest);
        if sha256 != file.sha256 || answer.digest.as_deref() != Some(header.as_str()) {
            return Err(HubError::Mismatch);
        }
        let text = std::str::from_utf8(&answer.bytes)
            .map_err(|error| HubError::Unreadable(error.to_string()))?;
        ThemeFile::parse(text).map_err(|error| HubError::Unreadable(error.to_string()))?;
        Ok(ThemeDownload {
            item: item.to_owned(),
            version: version.version,
            file_name: file.name,
            sha256,
            bytes: answer.bytes,
        })
    }

    fn get(&self, url: Url, limit: usize) -> Result<Answer, HubError> {
        self.get_within(url, limit, REQUEST_TIMEOUT)
            .map_err(|error| match error {
                ReadError::TooLarge => HubError::Server("the answer is too large".into()),
                ReadError::Hub(error) => error,
            })
    }

    fn get_within(&self, url: Url, limit: usize, timeout: Duration) -> Result<Answer, ReadError> {
        block_on(async {
            let response =
                get_async(url, &self.agent, timeout, reqwest::redirect::Policy::none()).await?;
            if response.status() != StatusCode::OK {
                return Err(HubError::Server(response.status().to_string()).into());
            }
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            };
            let digest = header("repr-digest");
            let yanked = response
                .headers()
                .get_all("tasty-yanked")
                .iter()
                .any(|v| v != "false");
            if response.headers().get_all("repr-digest").iter().count() > 1 {
                return Err(HubError::Server("ambiguous digest".into()).into());
            }
            let bytes = read_body(response, limit).await?;
            Ok(Answer {
                bytes,
                digest,
                yanked,
            })
        })
    }
}

pub(crate) fn block_on<T, E: From<HubError>>(
    work: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    // 호출 하나가 짧고 드물어 런타임과 연결을 남겨 두지 않는다.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| HubError::Unreachable(error.to_string()))?
        .block_on(work)
}

pub(crate) async fn get_async(
    url: Url,
    agent: &str,
    timeout: Duration,
    redirects: reqwest::redirect::Policy,
) -> Result<reqwest::Response, HubError> {
    let client = reqwest::Client::builder()
        .user_agent(agent)
        .redirect(redirects)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
        .tls_version_min(reqwest::tls::Version::TLS_1_2)
        .build()
        .map_err(unreachable)?;
    client.get(url).send().await.map_err(unreachable)
}

pub(crate) async fn read_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ReadError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        if bytes.len() + chunk.len() > limit {
            return Err(ReadError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn unreachable(error: reqwest::Error) -> HubError {
    let error = error.without_url();
    if error.is_timeout() {
        HubError::Timeout(error.to_string())
    } else {
        HubError::Unreachable(error.to_string())
    }
}

#[test]
fn a_stalled_tls_handshake_is_a_connection_timeout() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let result = block_on(async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        client.get(url).send().await.map_err(unreachable)
    });
    assert!(matches!(result, Err(HubError::Timeout(_))), "{result:?}");
}

fn json<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, HubError> {
    serde_json::from_slice(bytes).map_err(|error| HubError::Server(error.to_string()))
}

/// 공개 버전이 없거나 id가 주소 조각으로 쓸 수 없는 모양이면 뺀다.
fn summary(body: SummaryBody) -> Option<ThemeSummary> {
    if !is_item_id(&body.id) {
        return None;
    }
    Some(ThemeSummary {
        version: printable(&body.latest_version?.version),
        name: printable(&body.name),
        summary: printable(&body.summary),
        owner: printable(&body.owner.display_name),
        id: body.id,
    })
}

pub(crate) fn is_item_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// 제어 문자와 글의 방향을 바꾸는 문자를 뺀다.
fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect()
}

pub(crate) fn hex(digest: &[u8]) -> String {
    use std::fmt::Write;
    digest.iter().fold(String::new(), |mut out, byte| {
        write!(out, "{byte:02x}").expect("writing to a String");
        out
    })
}
