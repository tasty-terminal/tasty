//! 외부 셸에서 `tasty`를 부를 수 있는지의 상태와 등록. 판정은 호스트 프로세스가 받은 PATH(감지 PATH)로
//! 한다. Tasty 터미널의 셸이 받는 PATH는 실행 파일 폴더를 앞에 붙이므로 외부 셸 등록 판정에 쓰지 않는다.
//! macOS·Linux는 `~/.local/bin/tasty` 링크와 동의 뒤 셸 rc 끝 한 줄, Windows ZIP은 동의 뒤 사용자 Path
//! 끝 덧붙임이다. 어느 쪽도 기존 파일·값을 덮어쓰지 않는다.

#[cfg(unix)]
pub(crate) mod unix_link;
// 제품 빌드에서는 Windows만 쓴다. 판단이 문자열뿐이라 시험은 모든 OS에서 돈다.
#[cfg(any(windows, test))]
pub(crate) mod user_path;

use tasty_utils::local_path::LocalPathExt as _;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// CLI PATH 상태. 관측하지 못한 효과는 관측하지 못한 상태로 남긴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CliPathStatus {
    /// 링크가 없고 감지 PATH에서 `tasty`를 찾지 못했다.
    Unregistered,
    /// 감지 PATH에서 먼저 잡히는 `tasty`가 기준 진입점이다.
    AlreadyOnPath,
    /// 감지 PATH에서 다른 `tasty`가 먼저 잡힌다.
    OtherFirst(PathBuf),
    /// 링크는 기준 진입점을 가리키는데 그 폴더가 감지 PATH에 없고 Tasty가 더한 rc 줄도 없다.
    #[cfg(unix)]
    LinkedNotOnPath,
    /// Tasty가 더한 rc 줄이 있으나 감지 PATH에서 효과를 관측하지 못했다(새 셸에서만 보일 수 있다).
    #[cfg(unix)]
    RcLineUnobserved(PathBuf),
    /// Tasty가 사용자 Path에 더한 폴더를 감지 PATH에서 관측하지 못했다.
    #[cfg(any(windows, test))]
    UserPathUnobserved,
    /// `~/.local/bin/tasty`가 대상 없는 링크다.
    #[cfg(unix)]
    BrokenLink,
    /// `~/.local/bin/tasty`가 링크가 아닌 파일이거나 다른 대상을 가리키는 링크다.
    #[cfg(unix)]
    Conflict(PathBuf),
    Failed(String),
}

/// rc 줄이나 사용자 Path를 바꿔도 되는지. 사용자가 동의했을 때만 [`PathConsent::Granted`]를 넘긴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathConsent {
    Granted,
    NotGranted,
}

/// 사용자가 셸에서 부를 실행 진입점. Linux tar는 `tasty.bin` 옆 런처 `tasty`, AppImage는 AppImage
/// 파일, 그 밖(패키지 설치·macOS 앱 묶음 안 실행 파일·Windows `tasty.exe`)은 실행 파일 자신이다.
/// `appimage`(`APPIMAGE` 값)는 지금 프로세스가 그 AppImage 안에서 돌 때만 쓴다. 두 값은 다른 앱에서
/// 물려받을 수 있어서, 확인 없이 쓰면 tar 같은 다른 배포의 진입점이 다른 앱의 파일로 바뀐다.
pub(crate) fn entry_point_of(
    exe: &Path,
    appimage: Option<&OsStr>,
    appdir: Option<&OsStr>,
) -> PathBuf {
    if cfg!(target_os = "linux")
        && let Some(image) = appimage.map(Path::new)
        && runs_inside_appdir(exe, appdir)
        && image.is_absolute()
        && is_executable_file(image)
    {
        return image.to_path_buf();
    }
    if exe.file_name() == Some(OsStr::new("tasty.bin"))
        && let Some(launcher) = exe.parent().map(|dir| dir.join_local("tasty"))
        && launcher.is_file()
    {
        return launcher;
    }
    exe.to_path_buf()
}

/// 경로 접두만 보면 물려받은 `APPDIR=/` 같은 상위 경로가 어느 설치든 AppImage 안으로 보이게 한다.
/// 그래서 AppImage 런타임이 실제로 마운트한 AppDir만 받는다: 루트가 아니고, AppDir 규약대로 바로
/// 아래에 `AppRun`이 있어야 한다. 런타임이 링크를 거친 경로를 넘길 수 있어 링크를 푼 경로로도 비교한다.
fn runs_inside_appdir(exe: &Path, appdir: Option<&OsStr>) -> bool {
    let is_mount = |dir: &Path| {
        dir.is_absolute() && dir.parent().is_some() && dir.join_local("AppRun").is_file()
    };
    let Some(dir) = appdir.map(Path::new).filter(|dir| is_mount(dir)) else {
        return false;
    };
    exe.starts_with(dir)
        || tasty_utils::path_resolve::canonical_native(dir)
            .is_ok_and(|dir| is_mount(&dir) && exe.starts_with(dir))
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// 지금 프로세스의 기준 진입점.
pub(crate) fn current_entry_point() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let appimage = std::env::var_os("APPIMAGE");
    let appdir = std::env::var_os("APPDIR");
    Ok(entry_point_of(&exe, appimage.as_deref(), appdir.as_deref()))
}

/// 감지 PATH에서 먼저 잡히는 `tasty`. 링크는 풀지 않고 찾은 자리를 돌려준다.
pub(crate) fn first_on_path(host_path: Option<&OsStr>, cwd: &Path) -> Option<PathBuf> {
    let path = host_path?;
    tasty_utils::execution::ExecutionContext::resolve("tasty", path, cwd)
        .ok()
        .map(|context| context.executable)
}

/// 두 경로가 링크를 풀어 같은 파일인지. 어느 쪽이든 풀지 못하면 다르다.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (
        tasty_utils::path_resolve::canonical_native(a),
        tasty_utils::path_resolve::canonical_native(b),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        std::fs::write(path, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn the_tar_launcher_is_the_entry_point_next_to_tasty_bin() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join_local("tasty.bin");
        touch(&bin);
        assert_eq!(entry_point_of(&bin, None, None), bin, "no launcher yet");
        touch(&dir.path().join_local("tasty"));
        assert_eq!(
            entry_point_of(&bin, None, None),
            dir.path().join_local("tasty")
        );
    }

    /// AppImage 안에서 도는 실행 파일과 그 AppImage 파일.
    struct AppImageFixture {
        _dir: tempfile::TempDir,
        image: PathBuf,
        appdir: PathBuf,
        exe: PathBuf,
    }

    fn appimage_fixture() -> AppImageFixture {
        let dir = tempfile::tempdir().unwrap();
        let root = tasty_utils::path_resolve::canonical_native(dir.path()).unwrap();
        let image = root.join_local("Tasty.AppImage");
        touch(&image);
        let appdir = root.join_local(".mount_tasty");
        let exe = appdir
            .join_local("usr")
            .join_local("bin")
            .join_local("tasty");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        touch(&exe);
        touch(&appdir.join_local("AppRun"));
        AppImageFixture {
            _dir: dir,
            image,
            appdir,
            exe,
        }
    }

    /// Linux에서 `APPDIR` 아래에서 돌면 AppImage 파일이 진입점이다. 다른 OS에서는 `APPIMAGE`를 무시한다.
    #[test]
    fn an_appimage_is_the_entry_point_when_running_inside_its_appdir() {
        let f = appimage_fixture();
        let expected = if cfg!(target_os = "linux") {
            f.image.clone()
        } else {
            f.exe.clone()
        };
        assert_eq!(
            entry_point_of(
                &f.exe,
                Some(f.image.as_os_str()),
                Some(f.appdir.as_os_str())
            ),
            expected
        );
    }

    /// 다른 앱에서 상속된 AppImage 경로는 tar 런처를 바꾸지 않는다(`APPDIR`이 없거나, 실행 파일이 그
    /// 아래에 없거나).
    #[test]
    fn an_inherited_appimage_of_another_app_keeps_the_tar_launcher() {
        let f = appimage_fixture();
        let install = tempfile::tempdir().unwrap();
        let bin = install.path().join_local("tasty.bin");
        touch(&bin);
        let launcher = install.path().join_local("tasty");
        touch(&launcher);
        let image = Some(f.image.as_os_str());
        assert_eq!(entry_point_of(&bin, image, None), launcher);
        assert_eq!(
            entry_point_of(&bin, image, Some(f.appdir.as_os_str())),
            launcher
        );
    }

    /// 물려받은 `APPDIR=/`는 실행 파일의 상위 경로여도 AppImage 마운트가 아니다. tar 설치는 다른 앱의
    /// 실행 가능한 AppImage를 물려받아도 런처를 고른다.
    #[test]
    fn an_inherited_root_appdir_keeps_the_tar_launcher() {
        let f = appimage_fixture();
        let install = tempfile::tempdir().unwrap();
        let bin = install.path().join_local("tasty.bin");
        touch(&bin);
        let launcher = install.path().join_local("tasty");
        touch(&launcher);
        assert_eq!(
            entry_point_of(&bin, Some(f.image.as_os_str()), Some(OsStr::new("/"))),
            launcher
        );
    }

    /// 바로 아래에 `AppRun`이 없는 `APPDIR`은 실행 파일을 담아도 AppImage 마운트가 아니다.
    #[test]
    fn an_appdir_without_apprun_keeps_the_tar_launcher() {
        let f = appimage_fixture();
        let install = tempfile::tempdir().unwrap();
        let bin = install
            .path()
            .join_local("opt")
            .join_local("tasty")
            .join_local("tasty.bin");
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        touch(&bin);
        let launcher = bin.with_file_name("tasty");
        touch(&launcher);
        assert_eq!(
            entry_point_of(
                &bin,
                Some(f.image.as_os_str()),
                Some(install.path().as_os_str())
            ),
            launcher
        );
    }

    /// 실행할 수 없는 일반 데이터 파일·빈 값·상대 경로·없는 파일·폴더인 `APPIMAGE`, 상대 경로
    /// `APPDIR`은 무시한다.
    #[test]
    fn an_appimage_value_that_is_not_an_executable_absolute_file_is_ignored() {
        let f = appimage_fixture();
        let data = f.image.with_file_name("notes.txt");
        std::fs::write(&data, "data").unwrap();
        let missing = f.image.with_file_name("Gone.AppImage");
        let appdir = Some(f.appdir.as_os_str());
        for value in [
            data.as_os_str(),
            OsStr::new(""),
            OsStr::new("Tasty.AppImage"),
            missing.as_os_str(),
            f.appdir.as_os_str(),
        ] {
            assert_eq!(
                entry_point_of(&f.exe, Some(value), appdir),
                f.exe,
                "{value:?}"
            );
        }
        assert_eq!(
            entry_point_of(
                &f.exe,
                Some(f.image.as_os_str()),
                Some(OsStr::new(".mount_tasty"))
            ),
            f.exe
        );
    }

    #[test]
    fn the_current_entry_point_exists() {
        let exe = std::env::current_exe().unwrap();
        assert!(entry_point_of(&exe, None, None).exists());
        // 상속된 `APPIMAGE`는 그 AppImage 안에서 돌 때만 쓰므로 어떤 값이 들어와도 있는 파일이다.
        assert!(current_entry_point().unwrap().exists());
    }

    #[test]
    fn other_installs_use_the_executable() {
        let exe = Path::new("/usr/bin/tasty");
        assert_eq!(entry_point_of(exe, None, None), exe);
    }

    #[test]
    fn first_on_path_keeps_the_found_place() {
        let name = if cfg!(windows) { "tasty.exe" } else { "tasty" };
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join_local("a");
        let second = dir.path().join_local("b");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        touch(&second.join_local(name));
        let path = std::env::join_paths([&first, &second]).unwrap();
        assert_eq!(
            first_on_path(Some(&path), dir.path()),
            Some(second.join_local(name))
        );
        assert_eq!(first_on_path(None, dir.path()), None);
    }
}
