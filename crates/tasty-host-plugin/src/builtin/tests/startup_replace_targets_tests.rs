//! 시작할 때 기동을 미룰 대상이 검토가 바꿀 설치본과 같은지 확인한다.
use super::*;

const ID: &str = "com.tasty.html";

fn write(root: &Path, version: &str, payload: &str) {
    let dir = root.join_local(ID);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join_local("tasty-plugin.toml"),
        format!(
            "manifest_version=1\nid=\"{ID}\"\nname=\"test\"\nversion=\"{version}\"\napi_version=\"1\"\n\
             [entry]\ntype=\"process\"\ncommand=\"unused\"\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join_local("unused"), payload).unwrap();
}

/// 번들은 언제나 1.1.0 이고 내용은 `new` 다.
fn targets(installed: Option<(&str, &str)>, removed: bool) -> Vec<String> {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join_local("plugins");
    let bundle = home.path().join_local("bundle");
    write(&bundle, "1.1.0", "new");
    if let Some((version, payload)) = installed {
        write(&root, version, payload);
    }
    let mut config = PluginsConfig::load_from(home.path().join_local("plugins.toml"));
    if removed {
        config.mark_builtin_removed(ID);
    }
    startup_replace_targets(&root, Some(&bundle), &config)
}

#[test]
fn startup_replace_targets_are_the_installs_the_review_would_change() {
    assert_eq!(targets(Some(("1.0.0", "old")), false), [ID], "버전 올림");
    assert_eq!(
        targets(Some(("1.1.0", "old")), false),
        [ID],
        "같은 버전, 다른 내용"
    );
}

#[test]
fn startup_replace_targets_leave_out_installs_the_review_keeps() {
    for (installed, removed, why) in [
        (None, false, "미설치"),
        (Some(("1.1.0", "new")), false, "같은 내용"),
        (Some(("1.0.0", "old")), true, "사용자가 제거"),
        (Some(("1.2.0", "old")), false, "번들보다 높은 버전"),
    ] {
        assert!(targets(installed, removed).is_empty(), "{why}");
    }
}

#[test]
fn startup_replace_targets_are_empty_without_a_bundle() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), "1.0.0", "old");
    let config = PluginsConfig::load_from(home.path().join_local("plugins.toml"));
    assert!(startup_replace_targets(home.path(), None, &config).is_empty());
}
