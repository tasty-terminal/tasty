use super::*;

#[test]
fn ordinary_removal_does_not_create_a_parking_directory() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let id = "com.tasty.html";
    let dir = home.join_local("plugins").join_local(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join_local("helper.exe"), "unused").unwrap();
    let config = PluginsConfig::load_from(home.join_local("plugins.toml"));
    let after = remove_files(&dir, home, id, config, None).unwrap();
    assert!(after.is_builtin_removed(id));
    assert!(!dir.exists());
    assert!(!displaced::parking(home).exists());
}
