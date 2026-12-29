//! 업데이트의 준비와 파일 교체. 앱 없이 [`Update`]만 부른다.

use super::super::hub_fetch::{
    PluginHub as _,
    tests::{FakeHub, wait_until_gone},
};
use super::*;

const ID: &str = "org.example.updated";

fn job(home: &std::path::Path, version: &str) -> HubInstall {
    let hub = FakeHub::new(home, &[(ID, version)]);
    let package = hub.fetch(&format!("item-{ID}"), ID).unwrap();
    HubInstall {
        any_tasty: package.any_tasty(false),
        package: Arc::new(package),
        progress: HubProgress::new(Arc::new(|| {})),
    }
}

/// `home`에 `version`을 설치하고 그 폴더를 준다.
fn installed(home: &std::path::Path, version: &str) -> PathBuf {
    let old = job(home, version);
    let dir = home.join_local("plugins").join_local(ID);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["tasty-plugin.toml", "unused"] {
        std::fs::copy(old.package.dir().join_local(name), dir.join_local(name)).unwrap();
    }
    dir
}

/// `home`에 1.0.0을 설치하고 2.0.0의 업데이트를 승인까지 마친다. 설치된 실행 파일의 경로를 함께 준다.
fn approved_update(home: &std::path::Path) -> (Update, PathBuf, PathBuf) {
    let dir = installed(home, "1.0.0");
    let new = job(home, "2.0.0");
    let unpacked = new.package.dir();
    let update = Update::prepare(home.to_owned(), &new, |request| {
        request.finish(AuthResult::Approved)
    })
    .unwrap();
    assert_eq!(new.progress.answer(), Some(&AuthResult::Approved));
    (update, dir.join_local("unused"), unpacked)
}

#[test]
fn an_update_swaps_the_folder_and_drops_the_unpacked_one() {
    let home = tempfile::tempdir().unwrap();
    let (update, file, unpacked) = approved_update(home.path());
    assert_eq!(std::fs::read(&file).unwrap(), b"payload 1.0.0");
    let package = update.replace_files().unwrap();
    assert_eq!(package.manifest.version, "2.0.0");
    assert_eq!(std::fs::read(&file).unwrap(), b"payload 2.0.0");
    wait_until_gone(&unpacked);
}

/// 승인한 파일이 바뀌었으면 옛 폴더를 그대로 둔다.
#[test]
fn a_failed_update_keeps_the_old_folder() {
    let home = tempfile::tempdir().unwrap();
    let (update, file, unpacked) = approved_update(home.path());
    std::fs::write(unpacked.join_local("unused"), "changed").unwrap();
    assert!(update.replace_files().is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"payload 1.0.0");
    wait_until_gone(&unpacked);
}

/// 받는 동안 설치본이 같거나 더 높은 버전으로 바뀌었으면 OS에 묻지 않고 설치본을 그대로 둔다.
#[test]
fn an_update_that_is_not_newer_than_the_folder_never_asks() {
    for version in ["3.0.0", "2.0.0"] {
        let home = tempfile::tempdir().unwrap();
        let dir = installed(home.path(), version);
        let before = PackageFiles::capture(&dir).unwrap();
        let new = job(home.path(), "2.0.0");
        let result = Update::prepare(home.path().to_owned(), &new, |_| {
            panic!("asked to replace {version}")
        });
        assert!(result.is_err(), "{version}");
        assert_eq!(new.progress.answer(), None);
        assert!(PackageFiles::capture(&dir).unwrap() == before);
    }
}

/// 푼 뒤에 폴더가 바뀌었으면 새 설치도 업데이트도 OS에 묻지 않고 설치 폴더를 그대로 둔다.
#[test]
fn a_folder_changed_after_the_download_is_neither_installed_nor_used_to_update() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join_local("plugins");
    let new = job(home.path(), "1.0.0");
    std::fs::write(new.package.dir().join_local("unused"), "changed").unwrap();
    let error = file_install::install_hub_at(root.clone(), new.clone()).unwrap_err();
    assert!(error.message.contains("changed after download"));
    assert_eq!(new.progress.answer(), None);
    assert!(!root.exists());
    // 바뀌지 않은 것은 같은 길로 설치된다.
    file_install::install_hub_at(root, job(home.path(), "1.0.0")).unwrap();

    let dir = installed(home.path(), "1.0.0");
    let before = PackageFiles::capture(&dir).unwrap();
    let new = job(home.path(), "2.0.0");
    std::fs::write(new.package.dir().join_local("unused"), "changed").unwrap();
    let result = Update::prepare(home.path().to_owned(), &new, |_| {
        panic!("asked about changed files")
    });
    let error = result.err().expect("the update is refused");
    assert!(error.to_string().contains("changed after download"));
    assert_eq!(new.progress.answer(), None);
    assert!(PackageFiles::capture(&dir).unwrap() == before);
}
