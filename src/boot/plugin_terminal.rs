//! Headless changes are reviewed, authorized and committed in the invoking terminal.
//! The server receives only IDs. It discovers approved packages independently.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Component, Path},
};
use tasty_cli::{PluginCommands, run::rescan_headless_plugins};
use tasty_host_plugin::{
    PluginManager, PluginsConfig,
    file_persistence::ConfigUpdate,
    install_approval::{self, Operation, Origin, Request, record::Review},
    package_files::{PackageFiles, copy_dir_recursive},
};
use tasty_plugin_manifest::Manifest;
use tasty_utils::local_path::LocalPathExt as _;

pub(super) fn handles(command: &PluginCommands) -> bool {
    matches!(
        command,
        PluginCommands::Install { .. }
            | PluginCommands::Remove { .. }
            | PluginCommands::UpgradeBuiltins { .. }
    )
}

pub(super) fn run(command: &PluginCommands, port: Option<&str>) -> Result<()> {
    ensure!(
        port.is_none(),
        "headless plugin changes use the current TASTY_HOME port file"
    );
    let root = tasty_host_plugin::plugin_root().context("plugin directory unavailable")?;
    let home = root.parent().context("plugin home unavailable")?;
    // Require a compatible headless instance before changing its profile.
    rescan_headless_plugins(&[], false)?;
    let writer = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join_local("plugin-terminal.lock"))?;
    writer
        .try_lock()
        .context("another plugin operation is in progress")?;
    if let PluginCommands::UpgradeBuiltins {
        force,
        restore_removed,
        restore_all,
        restart_running,
    } = command
    {
        return upgrade(
            home,
            *force,
            restore_removed,
            *restore_all,
            *restart_running,
        );
    }
    let (id, result) = match command {
        PluginCommands::Install {
            path,
            allow_unverified,
        } => {
            let id = install(
                home,
                Path::new(path),
                *allow_unverified,
                install_approval::os::authorize,
            )?;
            let value = json!({"installed":id});
            (id, value)
        }
        PluginCommands::Remove { id } => {
            remove(home, id, install_approval::os::authorize)?;
            (id.clone(), json!({"removed":id}))
        }
        _ => anyhow::bail!("unsupported terminal plugin operation"),
    };
    let starts = rescan_headless_plugins(&[id], false)
        .context("plugin files committed, server rescan failed")?;
    ensure!(
        starts.values().all(|connected| *connected),
        "plugin files committed, but the installed plugin did not connect"
    );
    tasty_cli::out::line(format_args!("{result}"))?;
    Ok(())
}

fn upgrade(home: &Path, force: bool, restore: &[String], all: bool, restart: bool) -> Result<()> {
    use tasty_host_plugin::builtin::{
        BuiltinUpgradeAction, BuiltinUpgradeReport,
        file_upgrade::{self, Entry},
    };
    let plan = file_upgrade::prepare_for(
        home.join_local("plugins"),
        tasty_host_plugin::bundle_root(),
        home.join_local("known-plugins.toml"),
        PluginsConfig::load(),
        (force, restore, all),
        file_upgrade::Approval {
            origin: Origin::CliTerminal,
            required: false,
            report: |lines: &[String]| {
                for line in lines {
                    tasty_cli::out::err_line(format_args!("{line}"));
                }
                true
            },
            authorize: install_approval::os::authorize,
        },
    )?;
    let mut config = plan.config;
    let mut ids = Vec::new();
    let mut items = Vec::new();
    let mut failed = false;
    {
        let _guard = install_approval::file_lock(home, true)?;
        #[cfg(windows)]
        {
            let targets: Vec<_> = plan
                .entries
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Write(write) => Some(write.id.clone()),
                    Entry::Done(_) => None,
                })
                .collect();
            tasty_cli::run::release_plugin_files(&targets)?;
        }
        for entry in plan.entries {
            let item = match entry {
                Entry::Done(item) => item,
                Entry::Write(write) => {
                    let done = file_upgrade::execute(write, config);
                    config = done.config;
                    if cfg!(windows) || done.changed || done.uncertain {
                        ids.push(done.item.id.clone());
                    }
                    done.item
                }
            };
            failed |= matches!(item.action, BuiltinUpgradeAction::Failed { .. });
            items.push(item);
        }
    }
    if !ids.is_empty() {
        let outcomes = rescan_headless_plugins(&ids, restart)
            .context("updated files, server rescan failed")?;
        for item in &mut items {
            if let Some(&connected) = outcomes.get(&item.id)
                && let BuiltinUpgradeAction::Upgraded {
                    was_restarted,
                    restart_error,
                    ..
                }
                | BuiltinUpgradeAction::Reinstalled {
                    was_restarted,
                    restart_error,
                    ..
                } = &mut item.action
            {
                *was_restarted = connected;
                if !connected {
                    *restart_error = Some("replacement connection was not confirmed".into());
                    failed = true;
                }
            }
        }
    }
    tasty_cli::out::line(format_args!(
        "{}",
        serde_json::to_string(&BuiltinUpgradeReport { items })?
    ))?;
    ensure!(!failed, "{}", tasty_i18n::t("cli.plugin.review_partial"));
    Ok(())
}

fn valid_id(id: &str) -> bool {
    let mut components = Path::new(id).components();
    matches!(components.next(),Some(Component::Normal(name)) if name == id)
        && components.next().is_none()
}

fn install(
    home: &Path,
    source: &Path,
    allow_unverified: bool,
    authorize: impl FnOnce(Request) -> install_approval::ApprovalReply,
) -> Result<String> {
    let files = PackageFiles::capture(source)?;
    ensure!(
        !tasty_utils::path_resolve::canonical_native(home)?
            .starts_with(tasty_utils::path_resolve::canonical_native(source)?),
        "plugin source contains the home directory"
    );
    let stage = tempfile::Builder::new()
        .prefix("plugin-stage-")
        .tempdir_in(home)?;
    copy_dir_recursive(source, stage.path())?;
    ensure!(
        files == PackageFiles::capture(stage.path())?,
        "plugin changed during staging"
    );
    let manifest = Manifest::load_for_host(stage.path())?;
    crate::plugin_bridge::manifest_validate::validate_bin_extras(&manifest)?;
    let id = manifest.id;
    ensure!(valid_id(&id), "invalid plugin ID");
    let dest = home.join_local("plugins").join_local(&id);
    let reapprove = dest.try_exists()?
        && tasty_utils::path_resolve::canonical_native(&dest)?
            == tasty_utils::path_resolve::canonical_native(source)?;
    ensure!(reapprove || !dest.try_exists()?, "plugin already installed");
    let (review, refused) = Review::prepare(
        Operation::Install,
        Origin::CliTerminal,
        [stage.path().to_owned()],
    )?;
    if let Some(item) = refused.first() {
        anyhow::bail!("{}", item.reason);
    }
    let review = review.context("no package to approve")?;
    ensure!(
        review.request().packages().get(&id) == Some(&manifest.version),
        "plugin identity changed"
    );
    tasty_cli::out::err_line(format_args!(
        "{}",
        tasty_i18n::t_args("cli.plugin.review_install", &[&id, &manifest.version])
    ));
    ensure!(
        allow_unverified,
        "{}",
        tasty_i18n::t_args(
            "cli.plugin.unverified_refused",
            &[
                &id,
                tasty_i18n::t("plugins.artifact_uncertified"),
                &source.display().to_string()
            ]
        )
    );
    let reply = authorize(review.request().clone());
    let approved = review.complete(reply)?.pop().context("nothing approved")?;
    let _guard = install_approval::file_lock(home, true)?;
    if reapprove {
        approved.persist(home, &dest)?;
    } else {
        fs::create_dir_all(home.join_local("plugins"))?;
        fs::create_dir(&dest)?;
        if let Err(error) = copy_dir_recursive(stage.path(), &dest)
            .map_err(anyhow::Error::from)
            .and_then(|()| approved.persist(home, &dest))
        {
            fs::remove_dir_all(&dest)
                .with_context(|| format!("{error}; install cleanup failed"))?;
            return Err(error);
        }
    }
    Ok(id)
}

fn remove(
    home: &Path,
    id: &str,
    authorize: impl FnOnce(Request) -> install_approval::ApprovalReply,
) -> Result<()> {
    ensure!(valid_id(id), "invalid plugin ID");
    let dir = home.join_local("plugins").join_local(id);
    let files = PackageFiles::capture(&dir)?;
    let manifest = Manifest::load(&dir)?;
    ensure!(manifest.id == id, "plugin identity changed");
    tasty_cli::out::err_line(format_args!(
        "{}",
        tasty_i18n::t_args("cli.plugin.review_remove", &[id, &manifest.version])
    ));
    let request = Request::new(
        Operation::Remove,
        Origin::CliTerminal,
        [(manifest.id, manifest.version)].into(),
    );
    request.require_approved(authorize(request.clone()))?;
    let _guard = install_approval::file_lock(home, true)?;
    ensure!(
        PackageFiles::capture(&dir)? == files,
        "plugin changed during removal"
    );
    #[cfg(windows)]
    tasty_cli::run::release_plugin_files(&[id.to_owned()])?;
    let before = PluginsConfig::load();
    let mut after = before.clone();
    after.enable(id);
    let builtin = tasty_host_plugin::is_builtin_plugin(id);
    if builtin {
        after.mark_builtin_removed(id);
    }
    let mut config = ConfigUpdate::between(&before, &after)?.with_enabled_intent(id, true);
    if builtin {
        config = config.with_builtin_removed_intent(id, true);
    }
    fs::remove_dir_all(&dir)?;
    install_approval::record::forget(home, id)?;
    tasty_host_plugin::trust_verdict::forget_unverified_choice_in(
        &home.join_local("known-plugins.toml"),
        id,
    )?;
    config.execute()?;
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Rescan {
    ids: Vec<String>,
    #[serde(default)]
    restart_running: bool,
    #[cfg(windows)]
    #[serde(default)]
    retire_for_write: bool,
}

pub(super) fn rescan(
    manager: Option<&mut PluginManager>,
    params: &Value,
) -> Result<std::collections::BTreeMap<String, u64>> {
    ensure!(
        !cfg!(debug_assertions),
        "rescan requires an approval-enabled host"
    );
    let Rescan {
        ids,
        restart_running,
        #[cfg(windows)]
        retire_for_write,
    } = serde_json::from_value(params.clone())?;
    ensure!(
        ids.len() <= 256 && ids.iter().all(|id| valid_id(id)),
        "invalid rescan list"
    );
    let manager = manager.context("plugin manager unavailable")?;
    let mut restarting = std::collections::BTreeMap::new();
    if ids.is_empty() {
        return Ok(restarting);
    }
    let root = tasty_host_plugin::plugin_root().context("plugin directory unavailable")?;
    let home = root.parent().context("missing home")?;
    #[cfg(windows)]
    if retire_for_write {
        ensure!(!restart_running, "cannot restart before file commit");
        let file = fs::OpenOptions::new()
            .read(true)
            .open(home.join_local("plugin-files.lock"))?;
        ensure!(
            matches!(
                file.try_lock_shared(),
                Err(std::fs::TryLockError::WouldBlock)
            ),
            "no plugin write in progress"
        );
        for id in ids {
            if !manager.prepare_terminal_write(&id) {
                restarting.insert(id, 0);
            }
        }
        return Ok(restarting);
    }
    let _guard = install_approval::file_lock(home, false)?;
    // Start only newly accepted packages. Rescanning an already trusted,
    // idle plugin must not turn into an implicit start request.
    let known: std::collections::HashSet<_> = manager
        .packages()
        .iter()
        .map(|p| p.manifest.id.clone())
        .collect();
    manager.config = PluginsConfig::load();
    manager.refresh_packages();
    for id in &ids {
        #[cfg(windows)]
        if let Some(previous) = manager.finish_terminal_write(id, restart_running) {
            restarting.insert(id.clone(), previous);
            continue;
        }
        if manager.running_installation_changed(home, id) {
            let previous = manager.start_status(id).map_or(0, |s| s.generation);
            if manager.retire_replaced_installation(id, restart_running) {
                restarting.insert(id.clone(), previous);
            }
        } else if !known.contains(id)
            && manager.packages().iter().any(|p| p.manifest.id == *id)
            && !manager.config.is_disabled(id)
            && !manager.is_auto_disabled(id)
        {
            let previous = manager.start_status(id).map_or(0, |s| s.generation);
            if manager.start_one_enabled(id) {
                restarting.insert(id.clone(), previous);
            } else {
                anyhow::bail!("installed plugin {id} could not start");
            }
        }
    }
    Ok(restarting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use install_approval::AuthResult;
    fn package(home: &Path) -> std::path::PathBuf {
        let dir = home.join_local("src");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join_local("tasty-plugin.toml"),
            r#"manifest_version = 1
id = "org.example.cli"
name = "Example"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "example"
"#,
        )
        .unwrap();
        fs::write(dir.join_local("example"), "first").unwrap();
        dir
    }
    #[test]
    fn terminal_commit_rechecks_the_inventory_and_requires_a_new_review() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let source = package(home);
        let id = "org.example.cli";
        let dest = home.join_local("plugins").join_local(id);
        assert!(install(home, &source, false, |_| panic!()).is_err());
        assert!(install(home, &source, true, |r| r.finish(AuthResult::Cancelled)).is_err());
        assert!(!dest.exists());
        assert!(!home.join_local("plugin-approvals").exists());
        let approve = |r: Request| {
            assert_eq!(r.origin(), Origin::CliTerminal);
            r.finish(AuthResult::Approved)
        };
        let launch = install_approval::file_lock(home, false).unwrap();
        assert!(install(home, &source, true, approve).is_err());
        assert!(!dest.exists());
        drop(launch);
        assert_eq!(install(home, &source, true, approve).unwrap(), id);
        use install_approval::record::{Status, check};
        assert!(matches!(check(home, &dest, id), Status::Approved));
        assert!(remove(home, id, |r| r.finish(AuthResult::Cancelled)).is_err());
        assert!(
            remove(home, id, |r| {
                fs::write(dest.join_local("example"), "second").unwrap();
                approve(r)
            })
            .is_err()
        );
        assert_eq!(check(home, &dest, id), Status::Changed);
        assert_eq!(install(home, &dest, true, approve).unwrap(), id);
        assert!(matches!(check(home, &dest, id), Status::Approved));
        assert!(fs::read_dir(home).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("plugin-stage-")
        }));
    }
    #[test]
    fn rescan_rejects_approval_claims_and_paths() {
        for id in ["", "..", "/foo", "a/../foo", "id/"] {
            assert!(!valid_id(id));
        }
        assert!(serde_json::from_value::<Rescan>(json!({"ids":["test"],"approved":true})).is_err());
    }
}
