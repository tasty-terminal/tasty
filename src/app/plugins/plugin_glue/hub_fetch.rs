//! Tasty Hub의 플러그인 하나를 받아 설치할 수 있는 폴더로 푼다. 설치와 OS 인증은 하지 않는다.
//! 플러그인 창과 첫 실행 마법사가 작업 스레드에서 부른다.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use tasty_host_plugin::archive::{Limits, UnpackError, UnpackedPlugin, unpack};
use tasty_host_plugin::builtin::file_upgrade::tasty_version_fit;
use tasty_host_plugin::official::OFFICIAL_PLUGIN_IDS;
use tasty_host_plugin::package_files::PackageFiles;
use tasty_hub::{
    Client, HubAddress, HubError, PluginDownload, PluginPage, PluginSummary, current_target,
};
use tasty_plugin_manifest::TastyVersionFit;

use crate::i18n::t;
use crate::plugin::Manifest;

/// 설치하지 못한 이유. 화면의 사유 문장 하나에 대응한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FetchError {
    Unreachable,
    Timeout,
    Server,
    /// 받은 파일의 해시가 hub의 기록과 다르다.
    Mismatch,
    /// 받은 파일을 이 컴퓨터에 두지 못했다.
    Write,
}

impl FetchError {
    pub(crate) fn reason(self) -> &'static str {
        t(match self {
            Self::Unreachable | Self::Timeout => "hub.plugins.reason_unreachable",
            Self::Server => "hub.plugins.reason_server",
            Self::Mismatch => "hub.plugins.reason_mismatch",
            Self::Write => "hub.plugins.reason_write",
        })
    }

    pub(crate) fn release_reason(self) -> &'static str {
        t(match self {
            Self::Unreachable => "setup.plugins_release_unreachable",
            Self::Timeout => "setup.plugins_release_timeout",
            Self::Server | Self::Mismatch => "setup.plugins_release_server",
            Self::Write => "hub.plugins.reason_write",
        })
    }
}

impl From<&HubError> for FetchError {
    fn from(error: &HubError) -> Self {
        match error {
            HubError::Unreachable(_) => Self::Unreachable,
            HubError::Timeout(_) => Self::Timeout,
            HubError::Server(_) | HubError::Unreadable(_) => Self::Server,
            HubError::Mismatch => Self::Mismatch,
            HubError::Storage(_) => Self::Write,
        }
    }
}

/// 받아서 푼 플러그인. 버리면 임시 폴더도 지워지므로 설치가 끝날 때까지 들고 있는다.
#[derive(Debug)]
pub(crate) struct HubPackage {
    id: String,
    version: String,
    name: String,
    summary: String,
    fit: TastyVersionFit,
    dir: PathBuf,
    /// 푼 직후의 파일. 설치할 때 폴더가 이것과 다르면 거절한다.
    files: PackageFiles,
    /// 버릴 때 삭제 스레드로 옮긴다. 그 전에는 언제나 있다.
    unpacked: Option<UnpackedPlugin>,
}

/// 화면은 메인 루프에서 패키지를 버리므로 폴더는 다른 스레드에서 지운다.
impl Drop for HubPackage {
    fn drop(&mut self) {
        let unpacked = self.unpacked.take();
        // 스레드를 만들지 못하면 넘기려던 것이 함께 버려져 이 자리에서 지워진다.
        let started = std::thread::Builder::new()
            .name("hub-plugin-discard".into())
            .spawn(move || drop(unpacked));
        if let Err(error) = started {
            tracing::warn!(
                "the unpacked plugin {} was removed in place: {error}",
                self.id
            );
        }
    }
}

impl HubPackage {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    pub(crate) fn summary(&self) -> &str {
        &self.summary
    }
    /// 푼 매니페스트의 버전.
    pub(crate) fn version(&self) -> &str {
        &self.version
    }
    /// 매니페스트가 바로 든 폴더.
    pub(crate) fn dir(&self) -> PathBuf {
        self.dir.clone()
    }
    /// 푼 직후의 파일 목록.
    pub(crate) fn files(&self) -> &PackageFiles {
        &self.files
    }
    /// 이 플러그인이 대상으로 하는 Tasty와 실행 중인 Tasty의 `major.minor`. 같으면 `None`이다.
    pub(crate) fn other_tasty(&self) -> Option<(String, String)> {
        match &self.fit {
            TastyVersionFit::Matches => None,
            TastyVersionFit::Differs { target, current } => {
                Some((major_minor(target), major_minor(current)))
            }
        }
    }

    /// 최소 Tasty 버전으로 거절하지 않고 설치하는지. `major.minor`가 같으면 패치가 모자라도 맞는 것이고, 다르면
    /// 사용자가 경고를 보고 계속했을 때(`accepted`)만 그렇다.
    pub(crate) fn any_tasty(&self, accepted: bool) -> bool {
        accepted || self.fit == TastyVersionFit::Matches
    }

    /// `archive`를 `home` 아래에 푼다. 폴더나 매니페스트의 id가 `id`와 다르면 받지 않는다.
    pub(crate) fn unpack(archive: &[u8], home: &Path, id: &str) -> Result<Self, FetchError> {
        let unpacked = unpack(archive, home, id, &Limits::default()).map_err(|error| {
            tracing::warn!("cannot unpack the plugin {id}: {error}");
            match error {
                // 아카이브에 든 것이 이 플러그인의 폴더가 아니다.
                UnpackError::Layout(_) => FetchError::Server,
                _ => FetchError::Write,
            }
        })?;
        // 매니페스트를 읽기 전에 떠서, 설치할 때 이것과 같으면 버전 판정의 근거도 같다.
        let files = PackageFiles::capture(&unpacked.dir()).map_err(|error| {
            tracing::warn!("cannot read the unpacked plugin {id}: {error}");
            FetchError::Write
        })?;
        let checked = tasty_version_fit(&unpacked.dir()).and_then(|fit| {
            let manifest = Manifest::load(&unpacked.dir())?;
            anyhow::ensure!(manifest.id == id, "the manifest names {}", manifest.id);
            Ok((fit, manifest))
        });
        match checked {
            Ok((fit, manifest)) => Ok(Self {
                id: id.to_owned(),
                version: manifest.version,
                name: manifest.name,
                summary: manifest.description,
                fit,
                dir: unpacked.dir(),
                files,
                unpacked: Some(unpacked),
            }),
            Err(error) => {
                tracing::warn!("the plugin {id} is not usable: {error:#}");
                Err(FetchError::Server)
            }
        }
    }
}

fn major_minor(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// `candidate`가 `installed`보다 높은지. 둘 다 semver이면 그 순서를 따른다. 프리릴리스는 같은 번호의 정식판보다 낮고
/// 빌드 메타데이터는 보지 않는다. 아니면 점으로 나눈 숫자를 앞에서부터 비교하고, 숫자가 아닌 것은 비교하지 않는다.
pub(crate) fn newer(candidate: &str, installed: &str) -> bool {
    if let (Ok(candidate), Ok(installed)) = (
        semver::Version::parse(candidate),
        semver::Version::parse(installed),
    ) {
        return candidate.cmp_precedence(&installed) == Ordering::Greater;
    }
    let numbers = |version: &str| -> Option<Vec<u64>> {
        version.split('.').map(|part| part.parse().ok()).collect()
    };
    let (Some(mut left), Some(mut right)) = (numbers(candidate), numbers(installed)) else {
        return false;
    };
    let len = left.len().max(right.len());
    left.resize(len, 0);
    right.resize(len, 0);
    left > right
}

/// hub에서 읽는 자리. 시험은 네트워크 없는 대역을 쓴다.
pub(crate) trait PluginHub: Send + Sync {
    /// hub가 준 한 쪽 그대로다. 화면은 인증된 공식 플러그인만 남기는 [`list_page`]나 [`list_all`]로 읽는다.
    fn list(&self, query: &str, page: u32) -> Result<PluginPage, HubError>;
    /// 항목의 최신 버전을 받아 푼다. 사용자가 누른 `plugin_id`의 것이 아니면 돌려주지 않는다.
    fn fetch(&self, item: &str, plugin_id: &str) -> Result<HubPackage, FetchError>;
}

/// 공식 Tasty Hub.
pub(crate) struct OfficialHub(Client);

impl OfficialHub {
    pub(crate) fn new() -> Self {
        Self(Client::new(
            HubAddress::official(),
            env!("CARGO_PKG_VERSION"),
        ))
    }

    fn download(&self, item: &str) -> Result<PluginDownload, FetchError> {
        // 공식 플러그인의 파일이 올라가지 않는 플랫폼이다. hub에 받을 파일이 없는 것과 같다.
        let target = current_target().ok_or(FetchError::Server)?;
        self.0.download_plugin(item, target).map_err(|error| {
            tracing::warn!("cannot download the plugin {item} from the hub: {error}");
            FetchError::from(&error)
        })
    }

    fn fetch_into(
        &self,
        home: &Path,
        item: &str,
        plugin_id: &str,
    ) -> Result<HubPackage, FetchError> {
        if !OFFICIAL_PLUGIN_IDS.contains(&plugin_id) {
            tracing::warn!("{plugin_id} is not an official plugin and is not downloaded");
            return Err(FetchError::Server);
        }
        let download = self.download(item)?;
        if download.plugin_id() != plugin_id {
            let found = download.plugin_id();
            tracing::warn!("the hub answered with {found} instead of the plugin {plugin_id}");
            return Err(FetchError::Server);
        }
        std::fs::create_dir_all(home).map_err(|error| {
            tracing::warn!("cannot create the Tasty home: {error}");
            FetchError::Write
        })?;
        HubPackage::unpack(download.bytes(), home, plugin_id)
    }
}

impl PluginHub for OfficialHub {
    fn list(&self, query: &str, page: u32) -> Result<PluginPage, HubError> {
        self.0.plugins(query, page)
    }

    fn fetch(&self, item: &str, plugin_id: &str) -> Result<HubPackage, FetchError> {
        let home = tasty_utils::path::tasty_home().ok_or(FetchError::Write)?;
        self.fetch_into(&home, item, plugin_id)
    }
}

/// hub의 한 쪽에서 인증된 공식 플러그인만 남긴다. 화면에 보일 목록은 모두 여기를 거친다.
fn read_official(hub: &dyn PluginHub, query: &str, page: u32) -> Result<PluginPage, HubError> {
    let mut read = hub.list(query, page)?;
    read.plugins.retain(|plugin| {
        plugin.certified && OFFICIAL_PLUGIN_IDS.contains(&plugin.plugin_id.as_str())
    });
    Ok(read)
}

/// 인증된 공식 플러그인이 있는 쪽을 읽는다. `page`에 없으면 마지막 쪽까지 이어 읽고, 그래도 없으면 앞쪽을 본다.
/// `back`이면 앞쪽을 먼저 본다. 어디에도 없으면 빈 쪽이다.
pub(crate) fn list_page(
    hub: &dyn PluginHub,
    query: &str,
    page: u32,
    back: bool,
) -> Result<PluginPage, HubError> {
    let first = read_official(hub, query, page)?;
    if !first.plugins.is_empty() {
        return Ok(first);
    }
    let after = page.saturating_add(1)..=first.pages;
    let before = (1..page).rev();
    let rest: Box<dyn Iterator<Item = u32>> = if back {
        Box::new(before.chain(after))
    } else {
        Box::new(after.chain(before))
    };
    for page in rest {
        let read = read_official(hub, query, page)?;
        if !read.plugins.is_empty() {
            return Ok(read);
        }
    }
    Ok(first)
}

/// 인증된 공식 플러그인을 모든 쪽에서 이어 읽는다. 읽는 사이에 쪽 수가 바뀌면 마지막으로 읽은 쪽의 것을 따른다.
pub(crate) fn list_all(hub: &dyn PluginHub) -> Result<Vec<PluginSummary>, HubError> {
    let mut found: Vec<PluginSummary> = Vec::new();
    let mut page = 1;
    loop {
        let read = read_official(hub, "", page)?;
        let last = page >= read.pages;
        for plugin in read.plugins {
            // 읽는 사이에 순서가 바뀌면 같은 항목이 두 쪽에 올 수 있다.
            if found.iter().all(|it| it.plugin_id != plugin.plugin_id) {
                found.push(plugin);
            }
        }
        if last {
            return Ok(found);
        }
        page += 1;
    }
}

#[cfg(test)]
#[path = "tests/hub_fetch_tests.rs"]
pub(crate) mod tests;
