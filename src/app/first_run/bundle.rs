//! Discover fresh installs only. The selection is bound to the inventory shown to the user.
use super::plugins_step::{BundleInstallPort, PluginsStep, StartOutcome};
use super::wizard::ExternalEffect;
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use tasty_host_plugin::{
    install_approval::{
        self, ApprovalReply, Operation, Origin, Request,
        record::{Approved, Review},
    },
    package_files::copy_dir_recursive,
};
use tasty_plugin_manifest::Manifest;
use tasty_utils::local_path::LocalPathExt as _;

pub(crate) struct Bundle {
    pub step: PluginsStep,
    review: Option<Review>,
    pub pages: Vec<(String, Manifest)>,
    home: PathBuf,
}

impl Bundle {
    pub fn scan(home: PathBuf, root: Option<PathBuf>) -> Result<Self> {
        let mut paths = Vec::new();
        let mut excluded = Vec::new();
        if let Some(root) = root {
            for entry in fs::read_dir(root)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if home.join_local("plugins").join_local(&name).try_exists()? {
                    continue;
                }
                let verify = || -> Result<()> {
                    let m = Manifest::load_for_host(&path)?;
                    ensure!(
                        m.id == name && tasty_host_plugin::is_builtin_plugin(&name),
                        "invalid bundled plugin identity"
                    );
                    crate::plugin_bridge::manifest_validate::validate_bin_extras(&m)
                };
                if let Err(error) = verify() {
                    excluded.push((name, error.to_string()));
                } else {
                    paths.push(path);
                }
            }
        }
        let (review, refused) = Review::prepare(Operation::Install, Origin::Host, paths)?;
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
        let items = review
            .as_ref()
            .map(|r| r.request().packages().clone())
            .unwrap_or_default();
        Ok(Self {
            step: PluginsStep::new(items, excluded),
            review,
            pages: Vec::new(),
            home,
        })
    }

    /// Called on the file worker. Only a matching OS reply may reach the commit.
    pub fn apply(
        &mut self,
        authorize: impl FnOnce(Request) -> ApprovalReply,
    ) -> Result<Option<ExternalEffect>> {
        let mut port = Port {
            request: None,
            review: None,
            home: &self.home,
        };
        if self.step.start(&mut port) != StartOutcome::Waiting {
            return Ok(None);
        }
        let request = port.request.take().context("selection missing")?;
        let selection = self
            .review
            .as_ref()
            .context("review missing")?
            .select(request.clone());
        let reply = match selection {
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
        assert_eq!(b.step.excluded().len(), 1);
        b.step.set_all(false);
        assert!(b.apply(|_| panic!("empty selection")).unwrap().is_none());
        b.step.set_all(true);
        assert!(
            b.apply(|r| r.finish(AuthResult::Cancelled))
                .unwrap()
                .is_none()
        );
        assert!(!home.path().join_local("plugins").exists());
        let effect = b
            .apply(|r| {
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
        assert!(b.apply(|_| panic!("already committed")).unwrap().is_none());
    }
    #[test]
    fn a_retry_after_a_failed_install_reviews_again_without_another_prompt() {
        use install_approval::window::WindowAuth;
        use std::cell::Cell;
        let (home, mut b) = fixture();
        let window = WindowAuth::default();
        let asked = Cell::new(0);
        let apply = |b: &mut Bundle| {
            b.apply(|request| {
                window.grant().authorize(request, |r| {
                    asked.set(asked.get() + 1);
                    r.finish(AuthResult::Approved)
                })
            })
            .unwrap()
        };
        let blocked = home.path().join_local("plugins/com.tasty.image");
        fs::create_dir_all(&blocked).unwrap();
        assert!(apply(&mut b).is_none());
        assert!(b.step.install_error().is_some());
        fs::remove_dir(&blocked).unwrap();

        // The window approval does not stand in for the review of the files.
        let viewer = home.path().join_local("bundle/com.tasty.html/viewer");
        fs::write(&viewer, "second").unwrap();
        assert!(apply(&mut b).is_none());
        assert!(!home.path().join_local("plugins/com.tasty.html").exists());
        fs::write(&viewer, "test").unwrap();

        let effect = apply(&mut b);
        assert!(matches!(effect, Some(ExternalEffect::PluginsInstalled(ids)) if ids.len() == 2));
        assert_eq!(asked.get(), 1);
    }
    #[test]
    fn changed_selection_or_failed_second_copy_never_adopts_the_previous_files() {
        let (home, mut b) = fixture();
        let changed = home.path().join_local("bundle/com.tasty.html/viewer");
        fs::write(&changed, "second").unwrap();
        assert!(b.apply(|_| panic!("stale review")).unwrap().is_none());
        fs::write(changed, "test").unwrap();
        let existing = home.path().join_local("plugins/com.tasty.image");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join_local("original"), "original").unwrap();
        assert!(
            b.apply(|r| r.finish(AuthResult::Approved))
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
