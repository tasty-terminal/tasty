//! 플러그인의 목록·상세를 읽고, 한 플랫폼의 아카이브를 받아 hub의 기록과 대조한다.
use super::{
    Client, DOWNLOAD_TIMEOUT, ItemPageBody, LatestBody, MAX_JSON_BYTES, OwnerBody, ReadError, hex,
    is_item_id, json, printable,
};
use crate::{HubError, link};
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// 받는 아카이브의 상한. 기록의 크기가 이보다 크면 받지 않는다.
const MAX_PLUGIN_BYTES: u64 = 64 * 1024 * 1024;

/// 목록의 플러그인 하나. 문자열은 화면에 그대로 그릴 수 있게 제어 문자를 뺐다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSummary {
    /// hub 항목의 id. 상세와 파일은 이 값으로 읽는다.
    pub id: String,
    /// 매니페스트의 id. 예: `com.tasty.claude`.
    pub plugin_id: String,
    pub name: String,
    pub summary: String,
    pub owner: String,
    pub version: String,
    pub certified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginPage {
    pub plugins: Vec<PluginSummary>,
    /// 1부터 센다.
    pub page: u32,
    pub pages: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDetail {
    pub summary: PluginSummary,
    /// 여러 줄일 수 있다.
    pub description: String,
    /// 실행 중인 플랫폼의 파일. 최신 버전에 없으면 `None`이다.
    pub file: Option<PluginFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginFile {
    pub file_name: String,
    pub size: u64,
}

/// hub의 기록과 크기·해시가 같은 것을 확인한 아카이브. 아직 풀지 않았다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDownload {
    item: String,
    plugin_id: String,
    version: String,
    target: String,
    file_name: String,
    sha256: String,
    bytes: Vec<u8>,
}

impl PluginDownload {
    pub fn item(&self) -> &str {
        &self.item
    }
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    /// 화면에 보이는 이름이다. 경로로 쓰지 않는다.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// 실행 중인 플랫폼의 Rust triple. hub에 공식 플러그인 파일이 올라가는 플랫폼이 아니면 `None`이다.
pub fn current_target() -> Option<&'static str> {
    if cfg!(all(windows, target_env = "msvc", target_arch = "x86_64")) {
        Some("x86_64-pc-windows-msvc")
    } else if cfg!(all(windows, target_env = "msvc", target_arch = "aarch64")) {
        Some("aarch64-pc-windows-msvc")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("aarch64-apple-darwin")
    } else if cfg!(all(
        target_os = "linux",
        target_env = "gnu",
        target_arch = "x86_64"
    )) {
        Some("x86_64-unknown-linux-gnu")
    } else if cfg!(all(
        target_os = "linux",
        target_env = "gnu",
        target_arch = "aarch64"
    )) {
        Some("aarch64-unknown-linux-gnu")
    } else {
        None
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemBody<V> {
    kind: String,
    id: String,
    // 다른 종류의 항목이나 외부 링크만 있는 항목에는 없을 수 있다.
    plugin_id: Option<String>,
    name: String,
    summary: String,
    owner: OwnerBody,
    latest_version: Option<V>,
    #[serde(default)]
    certified: bool,
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionBody {
    version: String,
    yanked: bool,
    // 외부 링크만 있는 버전에는 파일이 없다.
    platform_files: Option<Vec<PlatformFile>>,
}

#[derive(Deserialize)]
struct PlatformFile {
    target: String,
    name: String,
    size: u64,
    sha256: String,
}

fn unusable(reason: &str) -> HubError {
    HubError::Server(reason.into())
}

fn is_plugin_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// 플러그인이 아니거나 id를 쓸 수 없으면 `None`이다.
fn summary<V>(body: &ItemBody<V>, version: &str) -> Option<PluginSummary> {
    let plugin_id = body.plugin_id.as_deref().filter(|id| is_plugin_id(id))?;
    if body.kind != "plugin" || !is_item_id(&body.id) {
        return None;
    }
    Some(PluginSummary {
        id: body.id.clone(),
        plugin_id: plugin_id.to_owned(),
        name: printable(&body.name),
        summary: printable(&body.summary),
        owner: printable(&body.owner.display_name),
        version: printable(version),
        certified: body.certified,
    })
}

/// `target`의 파일 기록. 같은 target이 둘이면 어느 것이 맞는지 알 수 없어 오류다.
fn file_for<'a>(
    version: &'a VersionBody,
    target: &str,
) -> Result<Option<&'a PlatformFile>, HubError> {
    let mut matching = version
        .platform_files
        .iter()
        .flatten()
        .filter(|file| file.target == target);
    let first = matching.next();
    if matching.next().is_some() {
        return Err(unusable("the version has two files for this platform"));
    }
    Ok(first)
}

impl Client {
    /// 공개 플러그인 한 쪽. `query`가 비면 모두, 있으면 맞는 것만 인기 순서로 읽는다.
    /// 공개 버전이 없거나 id가 쓸 수 없는 모양인 항목은 뺀다.
    pub fn plugins(&self, query: &str, page: u32) -> Result<PluginPage, HubError> {
        let body: ItemPageBody<ItemBody<LatestBody>> = self.items("plugin", query, page)?;
        Ok(PluginPage {
            page: body.page.max(1),
            pages: body.pages(),
            plugins: body
                .items
                .iter()
                .filter_map(|item| summary(item, &item.latest_version.as_ref()?.version))
                .collect(),
        })
    }

    /// 항목 하나의 최신 버전. `item`은 [`PluginSummary::id`]다.
    pub fn plugin(&self, item: &str) -> Result<PluginDetail, HubError> {
        let (summary, version, description) = self.latest(item)?;
        let file = match current_target() {
            Some(target) => file_for(&version, target)?,
            None => None,
        };
        Ok(PluginDetail {
            summary,
            description: description
                .lines()
                .map(printable)
                .collect::<Vec<_>>()
                .join("\n"),
            file: file.map(|file| PluginFile {
                file_name: printable(&file.name),
                size: file.size,
            }),
        })
    }

    /// 최신 버전의 `target` 아카이브를 받아 hub가 준 크기·SHA-256과 대조한다. 다르면 받은 내용을
    /// 버린다. 디스크에는 쓰지 않는다. 실행 중인 플랫폼은 [`current_target`]이다. hub가 인증하지 않은
    /// 플러그인은 파일을 요청하지 않고 거절한다.
    pub fn download_plugin(&self, item: &str, target: &str) -> Result<PluginDownload, HubError> {
        let (summary, version, _) = self.latest(item)?;
        if !summary.certified {
            return Err(unusable("the plugin is not certified"));
        }
        if version.yanked {
            return Err(unusable("the version was withdrawn"));
        }
        if !link::semver(&version.version) {
            return Err(unusable("the version number is not usable"));
        }
        let file = file_for(&version, target)?
            .ok_or_else(|| unusable("the version has no file for this platform"))?;
        let recorded = file.sha256.len() == 64
            && file
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !recorded || !(1..=MAX_PLUGIN_BYTES).contains(&file.size) {
            return Err(unusable("the file record is not usable"));
        }
        let limit =
            usize::try_from(file.size).map_err(|_| unusable("the file record is not usable"))?;
        let url = self.address.join(&[
            "api",
            "v1",
            "items",
            "plugin",
            item,
            "versions",
            &version.version,
            "download",
            target,
        ]);
        // 기록보다 긴 본문은 다 받지 않고 끊고, 기록과 다른 파일로 본다.
        let answer =
            self.get_within(url, limit, DOWNLOAD_TIMEOUT)
                .map_err(|error| match error {
                    ReadError::TooLarge => HubError::Mismatch,
                    ReadError::Hub(error) => error,
                })?;
        if answer.yanked {
            return Err(unusable("the version was withdrawn"));
        }
        let digest = Sha256::digest(&answer.bytes);
        let header = format!(
            "sha-256=:{}:",
            base64::engine::general_purpose::STANDARD.encode(digest)
        );
        if answer.bytes.len() != limit
            || hex(&digest) != file.sha256
            || answer.digest.as_deref() != Some(header.as_str())
        {
            return Err(HubError::Mismatch);
        }
        Ok(PluginDownload {
            item: summary.id,
            plugin_id: summary.plugin_id,
            target: target.to_owned(),
            file_name: printable(&file.name),
            sha256: file.sha256.clone(),
            version: version.version,
            bytes: answer.bytes,
        })
    }

    fn latest(&self, item: &str) -> Result<(PluginSummary, VersionBody, String), HubError> {
        if !is_item_id(item) {
            return Err(unusable("the item id is not usable"));
        }
        let url = self.address.join(&["api", "v1", "items", "plugin", item]);
        let mut body: ItemBody<VersionBody> = json(&self.get(url, MAX_JSON_BYTES)?.bytes)?;
        let version = body
            .latest_version
            .take()
            .ok_or_else(|| unusable("the plugin has no published version"))?;
        let summary = summary(&body, &version.version)
            .filter(|summary| summary.id == item)
            .ok_or_else(|| unusable("the answer is not about this plugin"))?;
        Ok((summary, version, body.description.unwrap_or_default()))
    }
}
