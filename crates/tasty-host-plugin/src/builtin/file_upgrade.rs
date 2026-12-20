//! Owned file half of runtime builtin upgrades. Live generations remain on the host loop.
pub(crate) mod min_version;
mod source;

use tasty_utils::local_path::LocalPathExt as _;

use super::*;
use crate::file_persistence::ConfigUpdate;
use crate::install_approval::{
    self, Operation, Origin,
    record::{Approved, Review},
};

pub struct Plan {
    pub config: PluginsConfig,
    pub entries: Vec<Entry>,
    pub restored: bool,
}
impl Entry {
    pub fn retained_bytes(&self) -> usize {
        match self {
            Self::Done(item) => serde_json::to_vec(item).map_or(usize::MAX, |value| value.len()),
            Self::Write(write) => write.retained_bytes(),
        }
    }
}
pub enum Entry {
    Done(BuiltinUpgradeItem),
    Write(Write),
}
pub struct Write {
    pub id: String,
    source: PathBuf,
    destination: PathBuf,
    kind: Kind,
    action: BuiltinUpgradeAction,
    prepared: Box<source::PreparedSource>,
    approval: Option<Box<Approved>>,
}
enum Kind {
    Install,
    Content,
    Overwrite,
}
impl Write {
    pub fn stops_running(&self) -> bool {
        matches!(self.kind, Kind::Overwrite)
    }
    pub fn retained_bytes(&self) -> usize {
        self.id
            .len()
            .saturating_add(self.source.as_os_str().len())
            .saturating_add(self.destination.as_os_str().len())
            .saturating_add(
                serde_json::to_vec(&self.action).map_or(usize::MAX, |value| value.len()),
            )
            .saturating_add(self.prepared.retained_bytes())
            .saturating_add(self.approval.as_ref().map_or(0, |a| a.retained_bytes()))
            .saturating_add(std::mem::size_of::<Self>())
    }
}
pub struct Written {
    pub item: BuiltinUpgradeItem,
    pub package: Option<crate::PluginPackage>,
    pub config: PluginsConfig,
    pub changed: bool,
    /// A directory helper failed after entering a potentially mutating operation.
    pub uncertain: bool,
}

/// Capture paths before entering the worker; no worker-thread home resolution is needed.
#[cfg(test)]
fn prepare(
    root: PathBuf,
    bundle: Option<PathBuf>,
    known: PathBuf,
    before: PluginsConfig,
    force: bool,
    restore: &[String],
    restore_all: bool,
) -> std::io::Result<Plan> {
    prepare_for(
        root,
        bundle,
        known,
        before,
        (force, restore, restore_all),
        Approval {
            origin: Origin::Host,
            required: false,
            report: |_: &[String]| true,
            authorize: install_approval::os::authorize,
        },
    )
}

/// How one batch is reviewed and approved. A caller without a window passes an authorizer that always asks the OS.
pub struct Approval<R, A> {
    pub origin: Origin,
    /// Approve in a development build too. A release build always approves, whatever this says.
    pub required: bool,
    /// Shows the reviewed batch and returns whether to go on.
    pub report: R,
    pub authorize: A,
}

pub fn prepare_for(
    root: PathBuf,
    bundle: Option<PathBuf>,
    known: PathBuf,
    before: PluginsConfig,
    selection: (bool, &[String], bool),
    approval: Approval<
        impl FnOnce(&[String]) -> bool,
        impl FnOnce(install_approval::Request) -> install_approval::ApprovalReply,
    >,
) -> std::io::Result<Plan> {
    let (force, restore, restore_all) = selection;
    let known_path = known;
    let known = crate::known_plugins::KnownPlugins::load_from(known_path.clone())?;
    let mut after = before.clone();
    if restore_all {
        after.clear_removed_builtins();
    } else {
        for id in restore {
            after.unmark_builtin_removed(id);
        }
    }
    let mut entries: Vec<_> = BUILTINS
        .iter()
        .map(|spec| {
            plan_entry(
                spec,
                &root,
                bundle.as_deref(),
                (&known_path, &known),
                &after,
                force,
            )
        })
        .collect();
    if approval.required || !cfg!(debug_assertions) {
        let home = root
            .parent()
            .ok_or_else(|| std::io::Error::other("plugin home unavailable"))?;
        approve_writes(
            &mut entries,
            (approval.origin, home),
            approval.report,
            approval.authorize,
        )
        .map_err(std::io::Error::other)?;
        // Keep removal flags on excluded or missing packages. No restore intent is committed
        // until all selected files have been reviewed and the matching OS request returned.
        let chosen: Vec<_> = entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Write(write) if before.is_builtin_removed(&write.id) => {
                    Some(write.id.clone())
                }
                _ => None,
            })
            .collect();
        if chosen.is_empty() {
            return Ok(Plan {
                config: before,
                entries,
                restored: false,
            });
        }
        after = before.clone();
        for id in &chosen {
            after.unmark_builtin_removed(id);
        }
        let (config, restored) = ConfigUpdate::between(&before, &after)?
            .with_restore_builtins_intent(&chosen, false)
            .execute_with_change()?;
        return Ok(Plan {
            config,
            entries,
            restored,
        });
    }
    let (config, restored) = ConfigUpdate::between(&before, &after)?
        .with_restore_builtins_intent(restore, restore_all)
        .execute_with_change()?;
    Ok(Plan {
        config,
        entries,
        restored,
    })
}

fn approve_writes(
    entries: &mut [Entry],
    (origin, home): (Origin, &Path),
    report: impl FnOnce(&[String]) -> bool,
    authorize: impl FnOnce(install_approval::Request) -> install_approval::ApprovalReply,
) -> anyhow::Result<()> {
    let paths = entries.iter().filter_map(|entry| match entry {
        Entry::Write(write) => Some(write.source.clone()),
        Entry::Done(_) => None,
    });
    let (review, refused) = Review::prepare(Operation::Update, origin, home, paths)?;
    for entry in entries.iter_mut() {
        let Entry::Write(write) = entry else {
            continue;
        };
        if let Some(item) = refused.iter().find(|item| item.dir == write.source) {
            *entry = Entry::Done(BuiltinUpgradeItem {
                id: write.id.clone(),
                action: BuiltinUpgradeAction::Failed {
                    reason: item.reason.clone(),
                },
            });
        }
    }
    let Some(review) = review else {
        return Ok(());
    };
    let mut lines = Vec::new();
    for entry in entries.iter() {
        if let Entry::Done(BuiltinUpgradeItem {
            id,
            action: BuiltinUpgradeAction::Failed { reason },
        }) = entry
        {
            lines.push(tasty_i18n::t_args(
                "cli.plugin.review_excluded",
                &[id, reason],
            ));
        }
    }
    let packages = review.request().packages();
    if origin == Origin::Host {
        let mut updates = Vec::new();
        let mut installs = Vec::new();
        for entry in entries.iter() {
            let Entry::Write(write) = entry else { continue };
            let id = &write.id;
            let Some(version) = packages.get(id) else {
                continue;
            };
            match (&write.kind, &write.action) {
                (Kind::Install, _) => installs.push(format!("{id}   {version}")),
                (_, BuiltinUpgradeAction::Upgraded { from, .. }) => {
                    updates.push(format!("{id}   {from} → {version}"));
                }
                _ => updates.push(format!("{id}   {version}")),
            }
        }
        for (key, group) in [
            ("plugin_auth.update_count", updates),
            ("plugin_auth.install_count", installs),
        ] {
            if !group.is_empty() {
                lines.push(tasty_i18n::t_fmt(key, &group.len().to_string()));
                lines.extend(group);
            }
        }
    } else {
        for (id, version) in packages {
            lines.push(tasty_i18n::t_args(
                "cli.plugin.review_update",
                &[id, version],
            ));
        }
    }
    anyhow::ensure!(report(&lines), "{}", tasty_i18n::t("plugin_auth.canceled"));
    let reply = authorize(review.request().clone());
    for approval in review.complete(reply)? {
        let write = entries
            .iter_mut()
            .find_map(|entry| match entry {
                Entry::Write(write)
                    if write.id == approval.id() && write.source == approval.staged() =>
                {
                    Some(write)
                }
                _ => None,
            })
            .ok_or_else(|| anyhow::anyhow!("approved plugin no longer in update plan"))?;
        write.approval = Some(Box::new(approval));
    }
    Ok(())
}

fn plan_entry(
    spec: &BuiltinSpec,
    root: &Path,
    bundle: Option<&Path>,
    observation: (&Path, &crate::known_plugins::KnownPlugins),
    config: &PluginsConfig,
    force: bool,
) -> Entry {
    let dest = root.join_local(spec.id);
    if config.is_builtin_removed(spec.id) {
        return Entry::Done(BuiltinUpgradeItem {
            id: spec.id.into(),
            action: BuiltinUpgradeAction::Skipped {
                installed_version: read_installed_version(&dest).map(|v| v.to_string()),
                bundle_version: None,
                reason: "user-removed".into(),
            },
        });
    }
    let Some(source) = bundle.map(|b| b.join_local(spec.id)).filter(|p| p.is_dir()) else {
        return Entry::Done(not_in_bundle_item(spec));
    };
    // 이 Tasty가 받아들이지 못할 번들은 서명 파일 읽기·id 대조보다 먼저 버전 사유로 거절한다.
    if let Some(item) = min_version::refused_item(spec.id, &source) {
        return Entry::Done(item);
    }
    let (known_path, known) = observation;
    let prepared = match source::PreparedSource::capture(&source, known_path, known, spec.id) {
        Ok(prepared) => prepared,
        Err(error) => {
            return Entry::Done(BuiltinUpgradeItem {
                id: spec.id.into(),
                action: BuiltinUpgradeAction::Failed {
                    reason: error.to_string(),
                },
            });
        }
    };
    if let Err(item) = verify_trust(spec, &source, &dest, known) {
        return Entry::Done(item);
    }
    let installed = read_installed_version(&dest);
    let version = read_bundle_version(&source);
    let new_version = version.as_ref().map(|v| v.to_string()).unwrap_or_default();
    let (kind, action) = if !dest.exists() {
        (
            Kind::Install,
            BuiltinUpgradeAction::Reinstalled {
                version: new_version,
                was_restarted: false,
                restart_error: None,
            },
        )
    } else {
        match decide_builtin_upgrade(installed.as_ref(), version.as_ref(), force) {
            BuiltinUpgradeDecision::Skip => {
                return Entry::Done(BuiltinUpgradeItem {
                    id: spec.id.into(),
                    action: BuiltinUpgradeAction::Skipped {
                        installed_version: installed.map(|v| v.to_string()),
                        bundle_version: version.map(|v| v.to_string()),
                        reason: "installed >= bundle".into(),
                    },
                });
            }
            BuiltinUpgradeDecision::ResyncSameVersion => {
                let action = BuiltinUpgradeAction::Skipped {
                    installed_version: installed.map(|v| v.to_string()),
                    bundle_version: version.map(|v| v.to_string()),
                    reason: if sync_probe::sync_would_touch(&source, &dest) {
                        "same-version (content resync: files rewritten)"
                    } else {
                        return Entry::Done(BuiltinUpgradeItem {
                            id: spec.id.into(),
                            action: BuiltinUpgradeAction::Skipped {
                                installed_version: read_installed_version(&dest)
                                    .map(|v| v.to_string()),
                                bundle_version: read_bundle_version(&source).map(|v| v.to_string()),
                                reason: "same-version (content resync: nothing to write)".into(),
                            },
                        });
                    }
                    .into(),
                };
                (Kind::Content, action)
            }
            BuiltinUpgradeDecision::UpgradeVersion { from, to } => (
                Kind::Overwrite,
                BuiltinUpgradeAction::Upgraded {
                    from: from.to_string(),
                    to: to.to_string(),
                    was_restarted: false,
                    restart_error: None,
                },
            ),
            BuiltinUpgradeDecision::ForceOverwrite => (
                Kind::Overwrite,
                BuiltinUpgradeAction::Reinstalled {
                    version: new_version,
                    was_restarted: false,
                    restart_error: None,
                },
            ),
        }
    };
    Entry::Write(Write {
        id: spec.id.into(),
        source,
        destination: dest,
        kind,
        action,
        prepared: Box::new(prepared),
        approval: None,
    })
}

/// Failed file/config work remains a per-plugin failure, retaining any known file mutation.
pub fn execute(write: Write, before: PluginsConfig) -> Written {
    execute_inner(write, before, || {})
}
fn execute_inner(mut write: Write, before: PluginsConfig, after_copy: impl FnOnce()) -> Written {
    let mut changed = false;
    let mut uncertain = false;
    let mut package = None;
    let mut config = before.clone();
    let result = (|| {
        validate_prepared(&write, &write.source)?;
        if let Some(approval) = &write.approval {
            approval.verify_staged().map_err(std::io::Error::other)?;
        } else if !cfg!(debug_assertions) {
            return Err(std::io::Error::other(
                "missing OS approval for builtin update",
            ));
        }
        let parent = write
            .destination
            .parent()
            .ok_or_else(|| std::io::Error::other("plugin directory unavailable"))?;
        std::fs::create_dir_all(parent)?;
        if let Ok(metadata) = std::fs::symlink_metadata(&write.destination)
            && (!metadata.is_dir() || metadata.file_type().is_symlink())
        {
            return Err(std::io::Error::other(
                "plugin destination changed path kind",
            ));
        }
        match write.kind {
            Kind::Install => {
                std::fs::create_dir(&write.destination)?;
                changed = true;
                copy_dir_recursive(&write.source, &write.destination)
                    .inspect_err(|_| uncertain = true)?;
            }
            Kind::Content => {
                changed = sync_dir_by_content(&write.source, &write.destination)
                    .inspect_err(|_| uncertain = true)?;
            }
            Kind::Overwrite => {
                overwrite_builtin_dir(&write.source, &write.destination)
                    .inspect_err(|_| uncertain = true)?;
                changed = true;
            }
        }
        after_copy();
        let manifest = validate_prepared(&write, &write.destination)?;
        if let Some(approval) = write.approval.take() {
            let home = parent
                .parent()
                .ok_or_else(|| std::io::Error::other("plugin home unavailable"))?;
            approval
                .persist(home, &write.destination)
                .map_err(std::io::Error::other)?;
        }
        // 복사하는 동안 다른 저장이 바꾼 플래그를 결과 설정에 담는다. 바뀐 필드가 없으면 파일을 쓰지 않는다.
        config = ConfigUpdate::between(&before, &before)?.execute()?;
        package = Some(crate::PluginPackage {
            dir: write.destination.clone(),
            manifest,
        });
        Ok::<(), std::io::Error>(())
    })();
    let action = match result {
        Ok(()) => write.action,
        Err(error) => BuiltinUpgradeAction::Failed {
            reason: if uncertain {
                format!("{error}; directory outcome unknown; automatic restart suppressed")
            } else {
                error.to_string()
            },
        },
    };
    Written {
        item: BuiltinUpgradeItem {
            id: write.id,
            action,
        },
        package,
        config,
        changed,
        uncertain,
    }
}

fn validate_prepared(write: &Write, copied: &Path) -> std::io::Result<Manifest> {
    let known = write.prepared.validate(&write.source, &write.id)?;
    write.prepared.validate_manifest(copied)?;
    let spec = BUILTINS
        .iter()
        .find(|spec| spec.id == write.id)
        .ok_or_else(|| std::io::Error::other("prepared builtin identity unavailable"))?;
    let manifest = Manifest::load(copied)
        .map_err(|_| std::io::Error::other("prepared builtin manifest unavailable"))?;
    if manifest.id != write.id {
        return Err(std::io::Error::other("prepared builtin identity changed"));
    }
    verify_trust(spec, copied, &write.destination, &known)
        .map_err(|_| std::io::Error::other("prepared builtin trust verification failed"))?;
    Ok(manifest)
}

pub(super) fn verify_trust(
    spec: &BuiltinSpec,
    src: &Path,
    _dest: &Path,
    known: &crate::known_plugins::KnownPlugins,
) -> Result<(), BuiltinUpgradeItem> {
    // 이 Tasty가 받아들이지 못할 번들로 파일을 바꾸거나 실행 중인 플러그인을 멈추지 않는다.
    // 버전 사유가 id 대조·서명 판정보다 먼저다.
    if let Some(item) = min_version::refused_item(spec.id, src) {
        return Err(item);
    }
    // 폴더 이름과 다른 id를 선언한 번들은 서명과 관계없이 복사하지 않는다(모든 빌드).
    if let Some(reason) = crate::official::bundle_identity_mismatch(spec.id, src) {
        return Err(BuiltinUpgradeItem {
            id: spec.id.into(),
            action: BuiltinUpgradeAction::Failed { reason },
        });
    }
    #[cfg(not(debug_assertions))]
    {
        use crate::bundle_sig::TrustDecision;
        match crate::bundle_sig::verify_bundle_signature_with(src, known) {
            Ok(TrustDecision::Trusted) => Ok(()),
            Ok(TrustDecision::Untrusted {
                plugin_id,
                fingerprint,
            }) => {
                // builtin 업데이트는 신뢰되지 않은 서명을 거절한다. 여기서 승인 UI를 열지 않는다.
                tracing::warn!(
                    "builtin '{plugin_id}' is untrusted (unknown key, fp: {fingerprint})"
                );
                Err(BuiltinUpgradeItem {
                    id: spec.id.into(),
                    action: BuiltinUpgradeAction::Failed {
                        reason: "untrusted: UnknownKey".into(),
                    },
                })
            }
            Err(e) => {
                tracing::warn!("builtin '{}' bundle signature check failed: {e}", spec.id);
                Err(BuiltinUpgradeItem {
                    id: spec.id.into(),
                    action: BuiltinUpgradeAction::Failed {
                        reason: format!("signature-invalid: {e}"),
                    },
                })
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        // debug 빌드는 서명 검증 결과를 로그로만 남기고 설치를 건너뛰지 않으므로
        // 설치 대상 경로를 읽을 일이 없다 — release 갈래에서만 쓰인다.
        match crate::bundle_sig::verify_bundle_signature_with(src, known) {
            Ok(_) => {}
            Err(e) => {
                tracing::debug!(
                    "dev bundle '{}' signature check: {e} (debug build = ignored)",
                    spec.id
                );
            }
        }
        Ok(())
    }
}

/// Boot/synchronous callers publish only the latest receipt-confirmed flags.
pub(super) fn persist_boot_config(
    mgr: &mut PluginManager,
    before: PluginsConfig,
) -> std::io::Result<()> {
    match crate::file_persistence::ConfigUpdate::between(&before, &mgr.config)
        .and_then(crate::file_persistence::ConfigUpdate::execute)
    {
        Ok(committed) => {
            mgr.config = committed;
            mgr.recompute_extensions();
            Ok(())
        }
        Err(error) => {
            mgr.config = before;
            mgr.recompute_extensions();
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(root: &Path) {
        let dir = root.join_local("com.tasty.html");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join_local("tasty-plugin.toml"),
            r#"
manifest_version=1
id="com.tasty.html"
name="test"
version="1.0.0"
api_version="1"
[entry]
type="process"
command="unused"
"#,
        )
        .unwrap();
        std::fs::write(dir.join_local("unused"), "owned fixture").unwrap();
    }
    fn retirement_gap_plan(home: &Path) -> (Write, PluginsConfig) {
        let bundle = home.join_local("bundle");
        fixture(&bundle);
        let plan = prepare(
            home.join_local("installed"),
            Some(bundle),
            home.join_local("known.toml"),
            PluginsConfig::load_from(home.join_local("plugins.toml")),
            false,
            &[],
            false,
        )
        .unwrap();
        let write = plan
            .entries
            .into_iter()
            .find_map(|entry| match entry {
                Entry::Write(write) if write.id == "com.tasty.html" => Some(write),
                _ => None,
            })
            .unwrap();
        (write, plan.config)
    }
    #[test]
    fn a_cancelled_update_and_a_changed_payload_never_reach_the_destination() {
        use install_approval::AuthResult;
        let home = tempfile::tempdir().unwrap();
        let (write, config) = retirement_gap_plan(home.path());
        let dest = write.destination.clone();
        let mut entries = [Entry::Write(write)];
        assert!(
            approve_writes(
                &mut entries,
                (Origin::Host, home.path()),
                |_| true,
                |r| r.finish(AuthResult::Cancelled)
            )
            .is_err()
        );
        assert!(!dest.exists());
        // An update carries no window approval, so each batch asks even after a success.
        let mut asked = 0;
        for _ in 0..2 {
            approve_writes(
                &mut entries,
                (Origin::Host, home.path()),
                |_| true,
                |r| {
                    asked += 1;
                    r.finish(AuthResult::Approved)
                },
            )
            .unwrap();
        }
        assert_eq!(asked, 2);
        let [Entry::Write(write)] = entries else {
            panic!("expected a write")
        };
        std::fs::write(write.source.join_local("unused"), "changed").unwrap();
        let result = execute(write, config);
        assert!(matches!(
            result.item.action,
            BuiltinUpgradeAction::Failed { .. }
        ));
        assert!(!dest.exists());
    }

    #[test]
    fn retirement_gap_source_manifest_change_cannot_publish_package() {
        let home = tempfile::tempdir().unwrap();
        let (write, config) = retirement_gap_plan(home.path());
        let path = home
            .path()
            .join_local("bundle/com.tasty.html/tasty-plugin.toml");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace(r#"name="test""#, r#"name="changed""#);
        std::fs::write(path, text).unwrap();
        let written = execute(write, config);
        assert!(matches!(
            written.item.action,
            BuiltinUpgradeAction::Failed { .. }
        ));
        assert!(written.package.is_none());
        assert!(!written.changed);
        assert!(!written.uncertain);
        assert!(!home.path().join_local("installed/com.tasty.html").exists());
    }
    #[test]
    fn retirement_gap_same_plugin_trust_change_cannot_publish_package() {
        let home = tempfile::tempdir().unwrap();
        let (write, config) = retirement_gap_plan(home.path());
        crate::file_persistence::update_known(&home.path().join_local("known.toml"), |known| {
            known.add(
                "com.tasty.html".into(),
                crate::known_plugins::KnownPluginEntry {
                    pubkey: crate::known_plugins::KnownPluginEntry::encode_pubkey(&[7; 32]),
                    trusted_at: "owned fixture".into(),
                    publisher_fingerprint: String::new(),
                },
            );
            Ok(())
        })
        .unwrap();
        let written = execute(write, config);
        assert!(matches!(
            written.item.action,
            BuiltinUpgradeAction::Failed { .. }
        ));
        assert!(written.package.is_none());
        assert!(!written.changed);
        assert!(!written.uncertain);
        assert!(!home.path().join_local("installed/com.tasty.html").exists());
    }
    #[test]
    fn retirement_gap_signature_change_cannot_publish_package() {
        let home = tempfile::tempdir().unwrap();
        let (write, config) = retirement_gap_plan(home.path());
        std::fs::write(
            home.path()
                .join_local("bundle/com.tasty.html/tasty-plugin.toml.sig"),
            [0; 64],
        )
        .unwrap();
        let written = execute(write, config);
        assert!(matches!(
            written.item.action,
            BuiltinUpgradeAction::Failed { .. }
        ));
        assert!(!written.changed);
        assert!(written.package.is_none());
    }
    #[test]
    fn retirement_gap_unrelated_trust_and_unsigned_binary_changes_keep_existing_policy() {
        let home = tempfile::tempdir().unwrap();
        let (write, config) = retirement_gap_plan(home.path());
        std::fs::write(
            home.path().join_local("known.toml"),
            "[foreign]\nrevision=2\n",
        )
        .unwrap();
        std::fs::write(
            home.path().join_local("bundle/com.tasty.html/unused"),
            "binary outside manifest signature scope",
        )
        .unwrap();
        let written = execute(write, config);
        assert!(written.package.is_some());
        assert!(!written.uncertain);
    }
    #[test]
    fn retirement_gap_post_copy_manifest_change_blocks_package() {
        let home = tempfile::tempdir().unwrap();
        let (write, config) = retirement_gap_plan(home.path());
        let path = home
            .path()
            .join_local("installed/com.tasty.html/tasty-plugin.toml");
        let written = execute_inner(write, config, move || {
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace(r#"name="test""#, r#"name="changed""#);
            std::fs::write(path, text).unwrap();
        });
        assert!(written.changed);
        assert!(matches!(
            written.item.action,
            BuiltinUpgradeAction::Failed { .. }
        ));
        assert!(written.package.is_none());
    }
    /// 복사하는 동안 다른 쪽이 저장한 플래그가 업그레이드 결과 설정에 담긴다.
    #[test]
    fn a_flag_saved_during_the_copy_reaches_the_returned_config() {
        let home = tempfile::tempdir().unwrap();
        let (write, config) = retirement_gap_plan(home.path());
        let path = home.path().join_local("plugins.toml");
        let written = execute_inner(write, config, move || {
            std::fs::write(path, "[disabled]\nids = [\"com.example.other\"]\n").unwrap();
        });
        assert!(written.package.is_some());
        assert!(written.config.is_disabled("com.example.other"));
    }
    #[test]
    fn stale_asset_unlink_is_observed_but_recursive_directory_cleanup_is_not() {
        let home = tempfile::tempdir().unwrap();
        let source = home.path().join_local("source");
        let destination = home.path().join_local("destination");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(destination.join_local("stale"), "owned fixture").unwrap();
        let metrics =
            std::sync::Arc::new(tasty_utils::file_replace::FileOperationMetrics::default());
        let _scope = tasty_utils::file_replace::observe_operations(metrics.clone());
        prune_dest_not_in_src(&source, &destination).unwrap();
        assert!(!destination.join_local("stale").exists());
        std::fs::remove_dir_all(&destination).unwrap();
        let counts = metrics.snapshot();
        assert_eq!(counts.delete.attempts, 1);
        assert_eq!(counts.delete.succeeded, 1);
        assert_eq!(counts.replace.attempts, 0);
    }
    #[test]
    fn protected_trust_failure_precedes_restore_and_latest_restore_is_observed() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join_local("plugins.toml");
        let known = home.path().join_local("known.toml");
        let config = PluginsConfig::load_from(path.clone());
        let external = "# external\n[removed_builtins]\nids=['com.tasty.html']\n";
        std::fs::write(&path, external).unwrap();
        std::fs::write(&known, "PRIVATE = [[[\n").unwrap();
        let request = || {
            prepare(
                home.path().join_local("plugins"),
                None,
                known.clone(),
                config.clone(),
                false,
                &[],
                true,
            )
        };
        let error = request().err().unwrap();
        assert!(!error.to_string().contains("PRIVATE"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
        std::fs::write(&known, "").unwrap();
        let plan = request().unwrap();
        assert!(plan.restored);
        assert!(plan.config.removed_builtins.ids.is_empty());
        assert!(!request().unwrap().restored);
    }
    #[test]
    fn directory_helper_failure_is_unknown_without_inventing_known_mutations() {
        let home = tempfile::tempdir().unwrap();
        let destination = home.path().join_local("installed");
        std::fs::create_dir(&destination).unwrap();
        let bundle = home.path().join_local("bundle");
        fixture(&bundle);
        std::fs::create_dir(destination.join_local("unused")).unwrap();
        let known_path = home.path().join_local("known.toml");
        let prepared = source::PreparedSource::capture(
            &bundle.join_local("com.tasty.html"),
            &known_path,
            &crate::known_plugins::KnownPlugins::default(),
            "com.tasty.html",
        )
        .unwrap();
        let write = Write {
            id: "com.tasty.html".into(),
            source: bundle.join_local("com.tasty.html"),
            destination,
            kind: Kind::Content,
            action: BuiltinUpgradeAction::Reinstalled {
                version: "1".into(),
                was_restarted: false,
                restart_error: None,
            },
            prepared: Box::new(prepared),
            approval: None,
        };
        let written = execute(
            write,
            PluginsConfig::load_from(home.path().join_local("plugins.toml")),
        );
        assert!(matches!(
            written.item.action,
            BuiltinUpgradeAction::Failed { .. }
        ));
        assert!(written.uncertain);
        assert!(!written.changed);
        assert!(written.package.is_none());
    }
    #[test]
    fn runtime_file_upgrade_has_no_live_manager_and_noop_plan_has_no_write() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join_local("installed");
        let bundle = home.path().join_local("bundle");
        fixture(&bundle);
        let path = home.path().join_local("plugins.toml");
        let known = home.path().join_local("known-plugins.toml");
        let before = PluginsConfig::load_from(path.clone());
        let plan = prepare(
            root.clone(),
            Some(bundle.clone()),
            known.clone(),
            before,
            false,
            &[],
            false,
        )
        .unwrap();
        assert!(!root.exists());
        assert!(!path.exists());
        let write = plan
            .entries
            .into_iter()
            .find_map(|entry| match entry {
                Entry::Write(write) if write.id == "com.tasty.html" => Some(write),
                _ => None,
            })
            .unwrap();
        let written = execute(write, plan.config);
        assert!(matches!(
            written.item.action,
            BuiltinUpgradeAction::Reinstalled { .. }
        ));
        assert!(written.changed);
        assert!(written.package.is_some());
        // 설치는 plugins.toml 을 쓰지 않는다.
        assert!(!path.exists());
        let plan = prepare(root, Some(bundle), known, written.config, false, &[], false).unwrap();
        assert!(
            plan.entries
                .iter()
                .all(|entry| matches!(entry, Entry::Done(_)))
        );
        assert!(!path.exists());
    }
    #[test]
    fn boot_barrier_keeps_failed_flags_out_of_live_config_and_imports_latest_flags() {
        let home = crate::test_support::HomeEnvGuard::tasty_home();
        let mut mgr = PluginManager::new(std::sync::Arc::new(
            tasty_terminal::waker_factory::NoopWakerFactory,
        ));
        let before = mgr.config.clone();
        mgr.config.mark_builtin_removed("p");
        std::fs::write(home.path().join_local("plugins.toml"), "PRIVATE = [[[\n").unwrap();
        assert!(persist_boot_config(&mut mgr, before).is_err());
        assert!(!mgr.config.is_builtin_removed("p"));
        std::fs::write(
            home.path().join_local("plugins.toml"),
            "[disabled]\nids=['external']\n",
        )
        .unwrap();
        let before = mgr.config.clone();
        mgr.config.mark_builtin_removed("p");
        persist_boot_config(&mut mgr, before).unwrap();
        assert!(mgr.config.is_disabled("external"));
        assert!(mgr.config.is_builtin_removed("p"));
    }

    #[cfg(unix)]
    #[test]
    fn runtime_file_upgrade_refuses_a_changed_destination_link() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join_local("installed");
        let bundle = home.path().join_local("bundle");
        fixture(&bundle);
        let plan = prepare(
            root.clone(),
            Some(bundle),
            home.path().join_local("known.toml"),
            PluginsConfig::load_from(home.path().join_local("plugins.toml")),
            false,
            &[],
            false,
        )
        .unwrap();
        let write = plan
            .entries
            .into_iter()
            .find_map(|entry| match entry {
                Entry::Write(write) => Some(write),
                _ => None,
            })
            .unwrap();
        let foreign = home.path().join_local("foreign");
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(foreign.join_local("keep"), "private").unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&foreign, root.join_local("com.tasty.html")).unwrap();
        let written = execute(write, plan.config);
        assert!(matches!(
            written.item.action,
            BuiltinUpgradeAction::Failed { .. }
        ));
        assert!(!written.changed);
        assert_eq!(
            std::fs::read_to_string(foreign.join_local("keep")).unwrap(),
            "private"
        );
    }
}
