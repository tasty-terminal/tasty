//! 마법사가 GitHub에서 직접 받는 공식 플러그인. 설치와 승인은 동봉 플러그인과 함께 한다.

use tasty_host_plugin::official::OFFICIAL_PLUGIN_IDS;
use tasty_hub::{HubError, ReleasePlugin};

use super::hub_fetch::{FetchError, HubPackage};

pub(crate) trait OfficialPlugins: Send + Sync {
    /// 목록 요청끼리 겹쳐도 먼저 시작한 요청이 나중 요청의 태그를 바꾸지 않도록 함께 돌려준다.
    fn list(&self) -> Result<(String, Vec<ReleasePlugin>), HubError>;
    fn fetch(&self, tag: &str, file: &str, id: &str) -> Result<HubPackage, FetchError>;
}

impl OfficialPlugins for tasty_hub::OfficialRelease {
    fn list(&self) -> Result<(String, Vec<ReleasePlugin>), HubError> {
        let platform = tasty_hub::current_platform()
            .ok_or_else(|| HubError::Server("unsupported plugin platform".into()))?;
        let tag = self.latest_tag()?;
        let plugins = self.plugins(&tag, platform)?;
        Ok((tag, plugins))
    }

    fn fetch(&self, tag: &str, file: &str, id: &str) -> Result<HubPackage, FetchError> {
        if !OFFICIAL_PLUGIN_IDS.contains(&id) {
            return Err(FetchError::Server);
        }
        let home = tasty_utils::path::tasty_home().ok_or(FetchError::Write)?;
        std::fs::create_dir_all(&home).map_err(|error| {
            tracing::warn!("cannot create the Tasty home: {error}");
            FetchError::Write
        })?;
        let bytes = self.download(tag, file).map_err(|error| {
            tracing::warn!("cannot download {id} from GitHub release {tag}: {error}");
            FetchError::from(&error)
        })?;
        HubPackage::unpack(&bytes, &home, id)
    }
}

pub(crate) fn wanted(
    listed: Vec<ReleasePlugin>,
    skip: impl Fn(&str) -> bool,
) -> Vec<ReleasePlugin> {
    listed
        .into_iter()
        .filter(|p| OFFICIAL_PLUGIN_IDS.contains(&p.id.as_str()) && !skip(&p.id))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::hub_fetch::{PluginHub, tests::FakeHub};
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    pub(crate) struct FakeRelease {
        pub(crate) hub: FakeHub,
        pub(crate) list_error: Option<fn() -> HubError>,
        pub(crate) fetched: Mutex<Vec<String>>,
    }

    impl OfficialPlugins for FakeRelease {
        fn list(&self) -> Result<(String, Vec<ReleasePlugin>), HubError> {
            if let Some(error) = self.list_error {
                return Err(error());
            }
            let items = self
                .hub
                .list("", 1)?
                .plugins
                .into_iter()
                .map(|item| ReleasePlugin {
                    id: item.plugin_id,
                    version: item.version,
                    file: format!("{}.tar.gz", item.id),
                })
                .collect();
            Ok(("v1.0.0".into(), items))
        }

        fn fetch(&self, tag: &str, file: &str, id: &str) -> Result<HubPackage, FetchError> {
            assert_eq!(tag, "v1.0.0");
            self.fetched.lock().unwrap().push(id.into());
            self.hub.fetch(file.strip_suffix(".tar.gz").unwrap(), id)
        }
    }

    #[test]
    fn excludes_unknown_bundled_and_installed_plugins() {
        let [bundled, installed, missing, ..] = *OFFICIAL_PLUGIN_IDS else {
            panic!()
        };
        let listed =
            ["com.tasty.unknown", "other", bundled, installed, missing].map(|id| ReleasePlugin {
                id: id.into(),
                version: "1".into(),
                file: "package.tar.gz".into(),
            });
        let result = wanted(listed.into(), |id| [bundled, installed].contains(&id));
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, missing);
    }
}
