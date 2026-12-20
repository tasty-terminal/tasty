//! winit이 실행 중에 여는 공유 라이브러리를 이벤트 루프를 만들기 전에 확인한다.
//!
//! winit은 X11·Wayland 라이브러리를 링크하지 않고 실행 중에 연다(x11-dl, xkbcommon-dl, wayland-sys).
//! 그래서 패키지의 자동 의존성 분석과 `ldd`에 나오지 않는다. 없으면 이벤트 루프 생성이 패닉하거나
//! 어느 라이브러리인지 알 수 없는 오류로 끝나므로, 먼저 열어 보고 없는 이름과 설치 명령을 알린다.

use std::ffi::CString;

use tasty_utils::local_path::LocalPathExt as _;

use crate::gpu::BootErrorInfo;

/// 실행 중에 여는 라이브러리 하나와 그것을 제공하는 배포판별 패키지 이름.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Library {
    pub(crate) soname: &'static str,
    apt: &'static str,
    dnf: &'static str,
    zypper: &'static str,
    pacman: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    X11,
    Wayland,
}

const XKBCOMMON: Library = Library {
    soname: "libxkbcommon.so.0",
    apt: "libxkbcommon0",
    dnf: "libxkbcommon",
    zypper: "libxkbcommon0",
    pacman: "libxkbcommon",
};

/// X11 이벤트 루프가 여는 라이브러리. winit `platform_impl/linux/x11/xdisplay.rs`의 `XConnection::new`가
/// Xlib·Xcursor·Xlib_xcb·XInput2를, `platform_impl/linux/common/xkb/mod.rs`가 xkbcommon과
/// xkbcommon-x11을 연다. winit을 올릴 때 이 목록을 다시 맞춘다.
const X11: &[Library] = &[
    Library {
        soname: "libX11.so.6",
        apt: "libx11-6",
        dnf: "libX11",
        zypper: "libX11-6",
        pacman: "libx11",
    },
    Library {
        soname: "libX11-xcb.so.1",
        apt: "libx11-xcb1",
        dnf: "libX11-xcb",
        zypper: "libX11-xcb1",
        pacman: "libx11",
    },
    Library {
        soname: "libXcursor.so.1",
        apt: "libxcursor1",
        dnf: "libXcursor",
        zypper: "libXcursor1",
        pacman: "libxcursor",
    },
    Library {
        soname: "libXi.so.6",
        apt: "libxi6",
        dnf: "libXi",
        zypper: "libXi6",
        pacman: "libxi",
    },
    XKBCOMMON,
    Library {
        soname: "libxkbcommon-x11.so.0",
        apt: "libxkbcommon-x11-0",
        dnf: "libxkbcommon-x11",
        zypper: "libxkbcommon-x11-0",
        pacman: "libxkbcommon-x11",
    },
];

/// Wayland 이벤트 루프가 여는 라이브러리(wayland-sys의 client, xkbcommon-dl의 xkbcommon).
const WAYLAND: &[Library] = &[
    Library {
        soname: "libwayland-client.so.0",
        apt: "libwayland-client0",
        dnf: "libwayland-client",
        zypper: "libwayland-client0",
        pacman: "wayland",
    },
    XKBCOMMON,
];

/// 그 백엔드의 이벤트 루프가 여는 라이브러리 가운데 이 시스템에서 열리지 않는 것.
pub(crate) fn missing(backend: Backend) -> Vec<&'static Library> {
    missing_with(backend, loads)
}

fn missing_with(backend: Backend, loads: impl Fn(&str) -> bool) -> Vec<&'static Library> {
    of(backend)
        .iter()
        .filter(|library| !loads(library.soname))
        .collect()
}

fn of(backend: Backend) -> &'static [Library] {
    match backend {
        Backend::X11 => X11,
        Backend::Wayland => WAYLAND,
    }
}

/// 그 백엔드의 라이브러리 전부. 시험이 "모두 없는 시스템"을 만들 때 쓴다.
#[cfg(test)]
pub(crate) fn all(backend: Backend) -> Vec<&'static Library> {
    of(backend).iter().collect()
}

/// 동적 로더가 그 이름을 여는지. 연 라이브러리는 닫지 않는다. 곧 winit이 같은 이름을 다시 연다.
fn loads(soname: &str) -> bool {
    let Ok(name) = CString::new(soname) else {
        return false;
    };
    // SAFETY: 이벤트 루프를 만들기 직전, winit이 같은 이름을 여는 것과 같은 스레드에서 부른다.
    // - 포인터: name은 호출이 끝날 때까지 살아 있는 NUL 종료 문자열이고 dlopen은 포인터를 남기지 않는다.
    // - 초기화 루틴: 여는 이름은 위 두 목록뿐이고, 모두 winit이 이벤트 루프를 만들며 같은
    //   RTLD_LAZY | RTLD_LOCAL로 여는 라이브러리다. 여기서는 그 시점을 앞당길 뿐이다.
    // - 종료 루틴: 핸들을 dlclose에 넘기지 않으므로 언로드 루틴을 일으키지 않는다.
    // - 스레드: POSIX.1-2017 §2.9.1의 thread-safe가 아니어도 되는 함수 목록에 dlopen은 없다.
    let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
    !handle.is_null()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackageManager {
    Apt,
    Dnf,
    Zypper,
    Pacman,
}

impl PackageManager {
    /// `PATH`에서 처음 찾은 패키지 관리자. tar 묶음 런처(`scripts/build-linux.sh`)와 같은 순서로 본다.
    fn detect() -> Option<Self> {
        let path = std::env::var_os("PATH")?;
        let dirs: Vec<_> = std::env::split_paths(&path).collect();
        [
            ("apt-get", Self::Apt),
            ("dnf", Self::Dnf),
            ("zypper", Self::Zypper),
            ("pacman", Self::Pacman),
        ]
        .into_iter()
        .find(|(program, _)| dirs.iter().any(|dir| dir.join_local(program).is_file()))
        .map(|(_, manager)| manager)
    }
}

/// 없는 라이브러리를 설치하는 명령. 같은 패키지는 한 번만 적는다.
fn install_command(libraries: &[&Library], manager: PackageManager) -> String {
    let mut packages: Vec<&str> = Vec::new();
    for library in libraries {
        let package = match manager {
            PackageManager::Apt => library.apt,
            PackageManager::Dnf => library.dnf,
            PackageManager::Zypper => library.zypper,
            PackageManager::Pacman => library.pacman,
        };
        if !packages.contains(&package) {
            packages.push(package);
        }
    }
    let prefix = match manager {
        PackageManager::Apt => "sudo apt install",
        PackageManager::Dnf => "sudo dnf install",
        PackageManager::Zypper => "sudo zypper install",
        PackageManager::Pacman => "sudo pacman -S",
    };
    format!("{prefix} {}", packages.join(" "))
}

/// 없는 라이브러리와 설치 방법을 적은 부팅 오류 문구. 같은 내용을 로그에도 남긴다.
pub(crate) fn error_info(libraries: &[&Library]) -> BootErrorInfo {
    let info = error_info_for(libraries, PackageManager::detect());
    tracing::error!(
        "boot refused: shared libraries missing\n{}\n{}\n{}",
        info.title,
        info.body,
        info.hint
    );
    info
}

fn error_info_for(libraries: &[&Library], manager: Option<PackageManager>) -> BootErrorInfo {
    let names: Vec<&str> = libraries.iter().map(|library| library.soname).collect();
    let hint = match manager {
        Some(manager) => crate::i18n::t_fmt(
            "boot.missing_libraries.hint_install",
            &install_command(libraries, manager),
        ),
        None => crate::i18n::t("boot.missing_libraries.hint").to_string(),
    };
    BootErrorInfo {
        title: crate::i18n::t("boot.missing_libraries.title").to_string(),
        body: crate::i18n::t_fmt("boot.missing_libraries.body", &names.join(", ")),
        hint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_library_loads_and_an_unknown_name_does_not() {
        assert!(loads("libc.so.6"));
        assert!(!loads("libtasty-no-such-library.so.0"));
        assert!(!loads("lib\0c.so.6"));
    }

    #[test]
    fn only_the_libraries_that_do_not_load_are_reported() {
        let lacking = missing_with(Backend::X11, |name| name != "libxkbcommon-x11.so.0");
        let names: Vec<_> = lacking.iter().map(|library| library.soname).collect();
        assert_eq!(names, ["libxkbcommon-x11.so.0"]);
        assert!(missing_with(Backend::Wayland, |_| true).is_empty());
        assert_eq!(
            missing_with(Backend::Wayland, |_| false).len(),
            WAYLAND.len()
        );
    }

    #[test]
    fn the_install_command_names_each_package_once_for_the_package_manager() {
        let all: Vec<&Library> = X11.iter().collect();
        assert_eq!(
            install_command(&all, PackageManager::Apt),
            "sudo apt install libx11-6 libx11-xcb1 libxcursor1 libxi6 libxkbcommon0 libxkbcommon-x11-0"
        );
        // Arch는 libX11과 libX11-xcb를 한 패키지로 낸다.
        assert_eq!(
            install_command(&all, PackageManager::Pacman),
            "sudo pacman -S libx11 libxcursor libxi libxkbcommon libxkbcommon-x11"
        );
        let one: Vec<&Library> = X11
            .iter()
            .filter(|l| l.soname == "libxkbcommon-x11.so.0")
            .collect();
        assert_eq!(
            install_command(&one, PackageManager::Dnf),
            "sudo dnf install libxkbcommon-x11"
        );
        assert_eq!(
            install_command(&one, PackageManager::Zypper),
            "sudo zypper install libxkbcommon-x11-0"
        );
    }
}
