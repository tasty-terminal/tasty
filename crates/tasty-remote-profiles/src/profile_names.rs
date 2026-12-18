use crate::{RemoteProfiles, registry::Registry};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// Reserve even later explicit names before assigning suffixes in file order.
pub(super) fn assign(profiles: &mut RemoteProfiles) -> bool {
    let mut used: HashSet<_> = profiles.profiles.iter().map(|p| p.name.clone()).collect();
    let mut seen = HashSet::new();
    let mut next = HashMap::new();
    let mut changed = false;
    for profile in &mut profiles.profiles {
        if !profile.name.is_empty() && seen.insert(profile.name.clone()) {
            continue;
        }
        let base = if profile.name.is_empty() {
            "unnamed"
        } else {
            &profile.name
        };
        let n = next.entry(base.to_owned()).or_insert(0usize);
        loop {
            *n += 1;
            let name = format!("{base}({n})");
            if used.insert(name.clone()) {
                profile.name = name;
                changed = true;
                break;
            }
        }
    }
    changed
}

/// Do not overwrite concurrent edits or discard plugin-owned TOML fields.
pub(super) fn persist(
    path: &Path,
    original: &str,
    profiles: &RemoteProfiles,
) -> anyhow::Result<()> {
    let mut file = Registry::try_open(path.to_owned())?;
    anyhow::ensure!(
        std::fs::read_to_string(path)? == original,
        "profiles changed while loading"
    );
    let entries = file.entries("profile")?;
    anyhow::ensure!(
        entries.len() == profiles.profiles.len(),
        "profile count changed"
    );
    for (entry, profile) in entries.iter_mut().zip(&profiles.profiles) {
        if entry.get("name").and_then(|n| n.as_str()) != Some(&profile.name) {
            entry["name"] = toml_edit::value(profile.name.as_str());
        }
    }
    file.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn names_are_exact_shared_and_stable_and_preserve_unknown_fields() {
        let raw = r#"# retained
[[profile]]
kind = "ssh"
name = "mac"
future = 9
[[profile]]
kind = "tasty-attach"
name = "mac"
[[profile]]
kind = "ssh"
name = "mac(1)"
[[profile]]
kind = "ssh"
[[profile]]
kind = "ssh"
name = ""
[[profile]]
kind = "ssh"
name = "unnamed(1)"
[[profile]]
kind = "ssh"
name = " Mac"
"#;
        let mut profiles: RemoteProfiles = toml::from_str(raw).unwrap();
        assert!(assign(&mut profiles));
        assert_eq!(
            profiles
                .profiles
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            [
                "mac",
                "mac(2)",
                "mac(1)",
                "unnamed(2)",
                "unnamed(3)",
                "unnamed(1)",
                " Mac"
            ]
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("remote-profiles.toml");
        std::fs::write(&path, raw).unwrap();
        {
            let _busy = tasty_utils::file_replace::lock(&path).unwrap();
            assert!(persist(&path, raw, &profiles).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
        persist(&path, raw, &profiles).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("future = 9") && saved.contains("# retained"));
        let mut reloaded: RemoteProfiles = toml::from_str(&saved).unwrap();
        assert!(!assign(&mut reloaded));
        assert_eq!(reloaded.profiles, profiles.profiles);
        assert!(persist(&path, raw, &profiles).is_err());
    }
}
