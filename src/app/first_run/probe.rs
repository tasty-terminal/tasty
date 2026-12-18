//! 부팅 때 설정 파일이 있는지 한 번 판정한다. 마법사는 설정 파일이 없는 부팅에서만 자동으로 뜬다.
//! 판정은 첫 설정 읽기 전에 하고 그 값을 다시 조회하지 않는다. 설정 읽기는 파일을 만들지 않지만
//! 판정과 읽기 사이에 다른 프로세스가 파일을 만들 수 있어 한 값으로 고정한다.

use std::path::Path;

/// 부팅 때 설정 파일 상태. 판정할 수 없으면 마법사를 띄우지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FirstRunProbe {
    /// 설정 파일이 없다.
    Missing,
    /// 설정 파일 자리에 무언가 있다. 읽을 수 있는지는 설정 읽기가 따로 판정한다.
    Present,
    /// 경로를 정할 수 없거나 상태를 읽지 못했다.
    Unknown(ProbeUnknown),
}

/// [`FirstRunProbe::Unknown`]의 원인.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProbeUnknown {
    /// 설정 홈을 정할 수 없다.
    NoConfigPath,
    /// 파일 상태를 읽지 못했다(권한 등). 설정 읽기도 이 경우 저장을 막는다.
    Unreadable(String),
}

/// 부팅이 처음 보일 화면.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BootEntry {
    /// 첫 실행 마법사. 셸 단계를 포함하므로 셸 복구 화면을 따로 띄우지 않는다.
    Wizard,
    /// 기존 설정의 셸을 쓸 수 없어 셸 복구 화면을 띄운다.
    ShellRepair,
    /// 일반 부팅.
    Normal,
}

impl FirstRunProbe {
    /// 지금 프로세스의 설정 파일 경로를 판정한다.
    pub(crate) fn detect() -> Self {
        match crate::settings::Settings::config_path() {
            Some(path) => Self::of_path(&path),
            None => Self::Unknown(ProbeUnknown::NoConfigPath),
        }
    }

    /// 주어진 경로를 판정한다. 대상 없는 링크는 설정 읽기와 같게 파일 없음으로 본다.
    pub(crate) fn of_path(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(_) => Self::Present,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::Missing,
            Err(e) => Self::Unknown(ProbeUnknown::Unreadable(e.to_string())),
        }
    }

    /// 판정 값과 셸 사용 가능 여부로 첫 화면을 정한다. 마법사는 [`FirstRunProbe::Missing`]에서만 뜬다.
    pub(crate) fn boot_entry(&self, shell_usable: bool) -> BootEntry {
        match self {
            Self::Missing => BootEntry::Wizard,
            Self::Present | Self::Unknown(_) if !shell_usable => BootEntry::ShellRepair,
            Self::Present | Self::Unknown(_) => BootEntry::Normal,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn a_missing_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let probe = FirstRunProbe::of_path(&dir.path().join_local("config.toml"));
        assert_eq!(probe, FirstRunProbe::Missing);
    }

    #[test]
    fn an_existing_file_is_present_even_when_it_does_not_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("config.toml");
        std::fs::write(&path, "not = [toml").unwrap();
        assert_eq!(FirstRunProbe::of_path(&path), FirstRunProbe::Present);
    }

    /// 디렉터리는 설정 읽기가 실패해 저장을 막는 자리다. 마법사를 띄우면 안 된다.
    #[test]
    fn a_directory_in_place_of_the_file_is_present() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("config.toml");
        std::fs::create_dir(&path).unwrap();
        assert_eq!(FirstRunProbe::of_path(&path), FirstRunProbe::Present);
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_link_is_missing_like_the_settings_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("config.toml");
        std::os::unix::fs::symlink(dir.path().join_local("gone.toml"), &path).unwrap();
        assert_eq!(FirstRunProbe::of_path(&path), FirstRunProbe::Missing);
    }

    /// 판정은 읽기만 한다. 판정 뒤에도 파일이 생기지 않아야 다음 부팅도 같은 값을 본다.
    #[test]
    fn probing_does_not_create_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("config.toml");
        FirstRunProbe::of_path(&path);
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_parent_is_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join_local("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let probe = FirstRunProbe::of_path(&locked.join_local("config.toml"));
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        // root는 권한 비트를 무시하므로 이 경우는 Missing으로 읽힌다.
        // SAFETY: geteuid takes no arguments and only reads the process credentials.
        if unsafe { libc::geteuid() } != 0 {
            assert!(
                matches!(probe, FirstRunProbe::Unknown(ProbeUnknown::Unreadable(_))),
                "{probe:?}"
            );
        }
    }

    /// 실제 설정 경로 판정도 읽기만 한다.
    #[test]
    fn detecting_the_real_path_only_reads() {
        let path = crate::settings::Settings::config_path();
        let probe = FirstRunProbe::detect();
        match path {
            None => assert_eq!(probe, FirstRunProbe::Unknown(ProbeUnknown::NoConfigPath)),
            Some(path) if probe == FirstRunProbe::Missing => assert!(!path.exists()),
            Some(_) => {}
        }
    }

    #[test]
    fn only_a_missing_file_opens_the_wizard() {
        assert_eq!(FirstRunProbe::Missing.boot_entry(true), BootEntry::Wizard);
        assert_eq!(FirstRunProbe::Missing.boot_entry(false), BootEntry::Wizard);
        assert_eq!(FirstRunProbe::Present.boot_entry(true), BootEntry::Normal);
        assert_eq!(
            FirstRunProbe::Present.boot_entry(false),
            BootEntry::ShellRepair
        );
        let unknown = FirstRunProbe::Unknown(ProbeUnknown::NoConfigPath);
        assert_eq!(unknown.boot_entry(true), BootEntry::Normal);
        assert_eq!(unknown.boot_entry(false), BootEntry::ShellRepair);
    }
}
