use super::*;

/// 대소문자를 무시하는 볼륨의 비교 분기는 Linux에서 실제 볼륨으로 잴 수 없어 판정 함수로 본다.
#[test]
fn names_that_differ_only_in_case_match_only_where_case_is_ignored() {
    let numeric = Path::new("/base/dir/Tasty.port");
    let record_target = Path::new("/base/dir/tasty.PORT");
    assert!(equal_by(numeric, record_target, true));
    assert!(!equal_by(numeric, record_target, false));
    // 더 짧은 경로와 이름이 같은 것으로 시작할 뿐인 경로는 어느 쪽에서도 같지 않다.
    assert!(!equal_by(
        Path::new("/base/dir"),
        Path::new("/base/dir/x"),
        true
    ));
    assert!(!equal_by(
        Path::new("/base/dir/x"),
        Path::new("/base/dir/x-sibling"),
        true
    ));
}

#[test]
fn a_relative_path_is_refused() {
    let error = real_location(Path::new("rel/x")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

/// 공개 함수가 이 플랫폼의 대소문자 규칙을 쓰는지 아직 없는 이름으로 본다. Windows와 macOS에서는 같고 그 밖의
/// OS에서는 다르다.
#[test]
fn names_that_do_not_exist_yet_compare_by_the_platform_case_rule() {
    let dir = tempfile::tempdir().unwrap();
    let base = crate::path_resolve::canonical(dir.path()).unwrap();
    let same = same_location(
        &base.join_local("Later.port"),
        &base.join_local("later.PORT"),
    )
    .unwrap();
    assert_eq!(same, cfg!(any(windows, target_os = "macos")));
    assert!(
        same_location(
            &base.join_local("later.port"),
            &base.join_local("later.port")
        )
        .unwrap()
    );
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Tree {
        _dir: tempfile::TempDir,
        base: PathBuf,
        home: PathBuf,
    }

    /// `base/home`, `base/out`, `base/out/into` → `base/home`.
    fn tree() -> Tree {
        let dir = tempfile::tempdir().unwrap();
        let base = crate::path_resolve::canonical(dir.path()).unwrap();
        let home = base.join_local("home");
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(base.join_local("out")).unwrap();
        symlink(&home, base.join_local("out").join_local("into")).unwrap();
        Tree {
            _dir: dir,
            base,
            home,
        }
    }

    /// 있는 이름의 링크는 따르고, 없는 이름은 그대로 붙이며, 없는 이름 뒤의 `..`는 그 이름만 지운다.
    #[test]
    fn links_are_followed_and_missing_names_are_kept() {
        let t = tree();
        let into = t.base.join_local("out").join_local("into");
        assert_eq!(
            real_location(&into.join_local("x.port")).unwrap(),
            t.home.join_local("x.port")
        );
        assert_eq!(
            real_location(&into.join_local("new").join_local("x.port")).unwrap(),
            t.home.join_local("new").join_local("x.port")
        );
        assert_eq!(
            real_location(
                &t.home
                    .join_local("gone")
                    .join_local("..")
                    .join_local("x.port")
            )
            .unwrap(),
            t.home.join_local("x.port")
        );
        // 상대 링크도 링크가 있는 폴더 기준으로 따른다.
        symlink("../home", t.base.join_local("out").join_local("relative")).unwrap();
        assert_eq!(
            real_location(
                &t.base
                    .join_local("out")
                    .join_local("relative")
                    .join_local("x")
            )
            .unwrap(),
            t.home.join_local("x")
        );
    }

    /// 없는 폴더 뒤 `..` 다음에 오는 링크도 그 자리에서 따른다.
    #[test]
    fn a_link_after_a_missing_folder_and_a_parent_step_is_followed() {
        let t = tree();
        let path = t
            .base
            .join_local("out")
            .join_local("missing")
            .join_local("..")
            .join_local("into")
            .join_local("x.port");
        assert_eq!(real_location(&path).unwrap(), t.home.join_local("x.port"));
    }

    #[test]
    fn a_link_and_its_target_are_the_same_location() {
        let t = tree();
        let file = t.home.join_local("tasty.port");
        std::fs::write(&file, "1").unwrap();
        let record = t.base.join_local("out").join_local("tasty.port.record-v2");
        symlink(&file, &record).unwrap();
        assert!(same_location(&record, &file).unwrap());
        assert!(
            same_location(
                &t.base
                    .join_local("out")
                    .join_local("into")
                    .join_local("tasty.port"),
                &file
            )
            .unwrap()
        );
        assert!(!same_location(&t.base.join_local("out").join_local("tasty.port"), &file).unwrap());
    }

    #[test]
    fn a_link_loop_is_an_error() {
        let t = tree();
        let a = t.base.join_local("a");
        let b = t.base.join_local("b");
        symlink(&b, &a).unwrap();
        symlink(&a, &b).unwrap();
        assert!(real_location(&a.join_local("x")).is_err());
    }
}
