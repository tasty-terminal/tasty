//! Discover fresh installs only, and install them together with what the user chose from Tasty
//! Hub. The batch is bound to the inventory reviewed before the prompt.
use super::plugins_step::{BundleInstallPort, PluginsStep, StartOutcome};
use super::wizard::ExternalEffect;
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use tasty_host_plugin::{
    install_approval::{
        self, ApprovalReply, Operation, Origin, Request,
        record::{Approved, Package, Review},
    },
    package_files::copy_dir_recursive,
};
use tasty_plugin_manifest::Manifest;
use tasty_utils::local_path::LocalPathExt as _;

use crate::app::plugins::plugin_glue::hub_fetch::HubPackage;

/// The name and the one-line description of a bundled plugin.
#[derive(Debug, Clone)]
pub(crate) struct Label {
    pub name: String,
    pub summary: String,
}

/// An unpacked plugin from Tasty Hub to install with the bundled ones.
#[derive(Debug, Clone)]
pub(crate) struct Received {
    pub package: Arc<HubPackage>,
    /// The user saw that it is made for another Tasty version and goes on.
    pub accepted: bool,
}

pub(crate) struct Bundle {
    pub step: PluginsStep,
    review: Option<Review>,
    pub pages: Vec<(String, Manifest)>,
    /// The plugins that were installed before the setup, with the version of each. It is `None`
    /// when the manifest cannot be read.
    pub before: BTreeMap<String, Option<String>>,
    /// The bundled candidates by id.
    pub labels: BTreeMap<String, Label>,
    /// The plugins from Tasty Hub that the last [`Self::apply`] left out before the prompt.
    pub refused: Vec<String>,
    home: PathBuf,
}

impl Bundle {
    pub fn scan(home: PathBuf, root: Option<PathBuf>) -> Result<Self> {
        let mut paths = Vec::new();
        let mut excluded = Vec::new();
        let mut labels = BTreeMap::new();
        let before = installed_before(&home)?;
        if let Some(root) = root {
            for entry in fs::read_dir(root)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if before.contains_key(&name) {
                    continue;
                }
                let verify = || -> Result<Manifest> {
                    let m = Manifest::load_for_host(&path)?;
                    ensure!(
                        m.id == name && tasty_host_plugin::is_builtin_plugin(&name),
                        "invalid bundled plugin identity"
                    );
                    crate::plugin_bridge::manifest_validate::validate_bin_extras(&m)?;
                    Ok(m)
                };
                match verify() {
                    Err(error) => excluded.push((name, error.to_string())),
                    Ok(manifest) => {
                        let label = Label {
                            name: manifest.name,
                            summary: manifest.description,
                        };
                        labels.insert(name, label);
                        paths.push(path);
                    }
                }
            }
        }
        let (review, refused) = Review::prepare(Operation::Install, Origin::Host, &home, paths)?;
        for refusal in refused {
            excluded.push((
                refusal
                    .dir
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                refusal.reason,
            ));
        }
        excluded.sort();
        for (name, reason) in &excluded {
            tracing::warn!("the bundled plugin {name} is left out of the setup: {reason}");
        }
        let items = review
            .as_ref()
            .map(|r| r.request().packages().clone())
            .unwrap_or_default();
        Ok(Self {
            step: PluginsStep::new(items),
            review,
            pages: Vec::new(),
            before,
            labels,
            refused: Vec::new(),
            home,
        })
    }

    /// Review what came from Tasty Hub. What cannot be installed goes to `refused`.
    fn review_received(&mut self, received: &[Received]) -> Result<Option<Review>> {
        self.refused.clear();
        let mut packages = Vec::new();
        let mut refuse = |id: &str, reason: &str| {
            tracing::warn!("the plugin {id} from the hub cannot be installed: {reason}");
            self.refused.push(id.to_owned());
        };
        for item in received {
            let dir = item.package.dir();
            let valid = Manifest::load(&dir)
                .and_then(|m| crate::plugin_bridge::manifest_validate::validate_bin_extras(&m));
            match valid {
                Ok(()) => packages.push(Package {
                    dir,
                    any_tasty: item.package.any_tasty(item.accepted),
                    expected: Some(item.package.files().clone()),
                }),
                Err(error) => refuse(item.package.id(), &format!("{error:#}")),
            }
        }
        if packages.is_empty() {
            return Ok(None);
        }
        let (review, refused) =
            Review::prepare(Operation::Install, Origin::Host, &self.home, packages)?;
        for refusal in refused {
            if let Some(item) = received.iter().find(|it| it.package.dir() == refusal.dir) {
                refuse(item.package.id(), &refusal.reason);
            }
        }
        Ok(review)
    }

    /// The review of `request`: bundled plugins, ones from the hub, or both in one.
    fn review_batch(&self, request: &Request, received: Option<Review>) -> Result<Review> {
        let from_hub = |id: &String| {
            received
                .as_ref()
                .is_some_and(|review| review.request().packages().contains_key(id))
        };
        let bundled: BTreeMap<_, _> = request
            .packages()
            .iter()
            .filter(|(id, _)| !from_hub(id))
            .map(|(id, version)| (id.clone(), version.clone()))
            .collect();
        let bundled = if bundled.is_empty() {
            None
        } else {
            let review = self.review.as_ref().context("review missing")?;
            let part = Request::new(request.operation(), request.origin(), bundled);
            Some(review.select(part)?)
        };
        let all = match (bundled, received) {
            (Some(bundled), Some(received)) => bundled.join(received)?,
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => anyhow::bail!("review missing"),
        };
        all.select(request.clone())
    }

    /// Install every bundled candidate that is not installed yet, and `received`. Called on the
    /// file worker. Only a matching OS reply may reach the commit.
    pub fn apply(
        &mut self,
        received: &[Received],
        authorize: impl FnOnce(Request) -> ApprovalReply,
    ) -> Result<Option<ExternalEffect>> {
        let received = self.review_received(received)?;
        let versions = received
            .as_ref()
            .map(|review| review.request().packages().clone())
            .unwrap_or_default();
        let mut port = Port {
            request: None,
            review: None,
            home: &self.home,
        };
        if self.step.start(&versions, &mut port) != StartOutcome::Waiting {
            return Ok(None);
        }
        let request = port.request.take().context("selection missing")?;
        let reply = match self.review_batch(&request, received) {
            Ok(review) => {
                port.review = Some(review);
                authorize(request)
            }
            Err(error) => request.finish(install_approval::AuthResult::Failed(error.to_string())),
        };
        let effect = self.step.on_auth_result(reply, &mut port);
        if let Some(ExternalEffect::PluginsInstalled(ids)) = &effect {
            for id in ids {
                let dir = self.home.join_local("plugins").join_local(id);
                let manifest = Manifest::load(&dir)?;
                if !manifest.contributes.settings_pages.is_empty() {
                    tasty_i18n::register_namespace(id, &dir.join_local(&manifest.lang_dir));
                    self.pages.push((id.clone(), manifest));
                }
            }
        }
        Ok(effect)
    }
}

/// The names of the folders in the plugin directory of `home`, and the versions in their manifests.
fn installed_before(home: &Path) -> Result<BTreeMap<String, Option<String>>> {
    let entries = match fs::read_dir(home.join_local("plugins")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.into()),
    };
    entries
        .map(|entry| {
            let entry = entry?;
            let version = Manifest::load(&entry.path())
                .ok()
                .map(|manifest| manifest.version);
            Ok((entry.file_name().to_string_lossy().into_owned(), version))
        })
        .collect()
}

struct Port<'a> {
    request: Option<Request>,
    review: Option<Review>,
    home: &'a Path,
}
impl BundleInstallPort for Port<'_> {
    fn request_authorization(&mut self, request: Request) {
        self.request = Some(request);
    }
    fn install(
        &mut self,
        reply: ApprovalReply,
        _packages: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, String> {
        let items = self
            .review
            .take()
            .ok_or("review missing")?
            .complete(reply)
            .map_err(|e| e.to_string())?;
        commit(self.home, items).map_err(|e| e.to_string())
    }
}

fn commit(home: &Path, items: Vec<Approved>) -> Result<Vec<String>> {
    let _lock = install_approval::file_lock(home, true)?;
    let root = home.join_local("plugins");
    fs::create_dir_all(&root)?;
    let mut installed = Vec::new();
    let result = (|| -> Result<()> {
        for item in &items {
            let id = item.id().to_owned();
            let dest = root.join_local(&id);
            item.verify_staged()?;
            fs::create_dir(&dest)?;
            installed.push(id);
            copy_dir_recursive(item.staged(), &dest)?;
        }
        install_approval::record::persist_bundle(home, items)
    })();
    if let Err(mut error) = result {
        for id in &installed {
            if let Err(e) = fs::remove_dir_all(root.join_local(id)) {
                error = anyhow::anyhow!("{error}; rollback failed for {id}: {e}");
            }
        }
        return Err(error);
    }
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use install_approval::{
        AuthResult,
        record::{Status, check},
    };

    fn fixture() -> (tempfile::TempDir, Bundle) {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join_local("bundle");
        for id in ["com.tasty.html", "com.tasty.image", "com.tasty.unknown"] {
            let dir = root.join_local(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join_local("tasty-plugin.toml"),
                format!(
                    r#"manifest_version = 1
id = "{id}"
name = "Review"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "viewer"
"#
                ),
            )
            .unwrap();
            fs::write(dir.join_local("viewer"), "test").unwrap();
        }
        let bundle = Bundle::scan(home.path().to_owned(), Some(root)).unwrap();
        (home, bundle)
    }

    #[test]
    fn the_two_valid_items_share_one_prompt_and_exclusions_are_not_installed() {
        let (home, mut b) = fixture();
        assert_eq!(b.step.candidates().len(), 2);
        assert!(!b.step.candidates().contains_key("com.tasty.unknown"));
        assert!(
            b.apply(&[], |r| r.finish(AuthResult::Cancelled))
                .unwrap()
                .is_none()
        );
        assert!(!home.path().join_local("plugins").exists());
        let effect = b
            .apply(&[], |r| {
                assert_eq!(r.packages().len(), 2);
                assert!(!r.packages().contains_key("com.tasty.unknown"));
                r.finish(AuthResult::Approved)
            })
            .unwrap();
        assert!(matches!(effect,Some(ExternalEffect::PluginsInstalled(ids)) if ids.len()==2));
        for id in b.step.installed() {
            let dir = home.path().join_local("plugins").join_local(id);
            assert!(matches!(check(home.path(), &dir, id), Status::Approved));
        }
        assert!(
            b.apply(&[], |_| panic!("already committed"))
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn a_retry_after_a_failed_install_reviews_again_and_asks_again() {
        use std::cell::Cell;
        let (home, mut b) = fixture();
        let asked = Cell::new(0);
        let apply = |b: &mut Bundle| {
            b.apply(&[], |request| {
                asked.set(asked.get() + 1);
                request.finish(AuthResult::Approved)
            })
            .unwrap()
        };
        let blocked = home.path().join_local("plugins/com.tasty.image");
        fs::create_dir_all(&blocked).unwrap();
        assert!(apply(&mut b).is_none());
        assert!(b.step.install_error().is_some());
        fs::remove_dir(&blocked).unwrap();

        // An earlier approval does not stand in for the review of the files.
        let viewer = home.path().join_local("bundle/com.tasty.html/viewer");
        fs::write(&viewer, "second").unwrap();
        assert!(apply(&mut b).is_none());
        assert!(!home.path().join_local("plugins/com.tasty.html").exists());
        fs::write(&viewer, "test").unwrap();

        let effect = apply(&mut b);
        assert!(matches!(effect, Some(ExternalEffect::PluginsInstalled(ids)) if ids.len() == 2));
        // The failed attempt and the successful one each had their own prompt.
        assert_eq!(asked.get(), 2);
    }
    #[test]
    fn changed_selection_or_failed_second_copy_never_adopts_the_previous_files() {
        let (home, mut b) = fixture();
        let changed = home.path().join_local("bundle/com.tasty.html/viewer");
        fs::write(&changed, "second").unwrap();
        assert!(b.apply(&[], |_| panic!("stale review")).unwrap().is_none());
        fs::write(changed, "test").unwrap();
        let existing = home.path().join_local("plugins/com.tasty.image");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join_local("original"), "original").unwrap();
        assert!(
            b.apply(&[], |r| r.finish(AuthResult::Approved))
                .unwrap()
                .is_none()
        );
        assert!(b.step.install_error().is_some());
        assert!(!home.path().join_local("plugins/com.tasty.html").exists());
        assert_eq!(
            fs::read(existing.join_local("original")).unwrap(),
            b"original"
        );
    }
}
