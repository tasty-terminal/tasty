use super::{ShortcutError, is_shell_link_header};
use crate::local_path::LocalPathExt as _;
use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::os::windows::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use windows::Win32::Foundation::{
    E_ACCESSDENIED, E_OUTOFMEMORY, ERROR_FILE_NOT_FOUND, ERROR_FILENAME_EXCED_RANGE,
    ERROR_INSUFFICIENT_BUFFER, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, HWND, MAX_PATH,
    RPC_E_CHANGED_MODE, STG_E_ACCESSDENIED, STG_E_FILENOTFOUND, STG_E_PATHNOTFOUND,
    STG_E_SHAREVIOLATION,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{
    IShellLinkDataList, IShellLinkW, SLDF_HAS_DARWINID, SLDF_HAS_RELPATH, SLGP_RELATIVEPRIORITY,
    SLR_NO_UI, SLR_NOLINKINFO, SLR_NOSEARCH, SLR_NOTRACK, SLR_NOUPDATE, ShellLink,
};
use windows::core::{Error, HRESULT, HSTRING, Interface};

fn file_error(error: io::Error) -> ShortcutError {
    match error.raw_os_error() {
        Some(code) if code as u32 == ERROR_SHARING_VIOLATION.0 => ShortcutError::Denied,
        Some(code) if code as u32 == ERROR_FILENAME_EXCED_RANGE.0 => ShortcutError::TooLong,
        _ => match error.kind() {
            ErrorKind::NotFound => ShortcutError::LinkMissing,
            ErrorKind::PermissionDenied => ShortcutError::Denied,
            kind => ShortcutError::Io(kind),
        },
    }
}

pub(super) fn is_regular_file(path: &Path) -> Result<bool, ShortcutError> {
    let meta = fs::symlink_metadata(path).map_err(file_error)?;
    Ok(!meta.is_symlink() && meta.is_file())
}

fn shell_error(operation: &str, error: Error) -> ShortcutError {
    shell_error_with_default(operation, error, ShortcutError::Io(ErrorKind::Other))
}

fn shell_error_with_default(
    operation: &str,
    error: Error,
    default: ShortcutError,
) -> ShortcutError {
    let code = error.code();
    tracing::debug!(operation, hresult = ?code, "Windows Shell call failed");
    match code {
        E_OUTOFMEMORY => ShortcutError::Io(ErrorKind::OutOfMemory),
        E_ACCESSDENIED | STG_E_ACCESSDENIED | STG_E_SHAREVIOLATION => ShortcutError::Denied,
        STG_E_FILENOTFOUND | STG_E_PATHNOTFOUND => ShortcutError::LinkMissing,
        code if code == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0)
            || code == HRESULT::from_win32(ERROR_PATH_NOT_FOUND.0) =>
        {
            ShortcutError::LinkMissing
        }
        code if code == HRESULT::from_win32(ERROR_SHARING_VIOLATION.0) => ShortcutError::Denied,
        code if code == HRESULT::from_win32(ERROR_FILENAME_EXCED_RANGE.0)
            || code == HRESULT::from_win32(ERROR_INSUFFICIENT_BUFFER.0) =>
        {
            ShortcutError::TooLong
        }
        _ => default,
    }
}

struct Apartment;

impl Apartment {
    fn enter() -> Result<Option<Self>, ShortcutError> {
        // SAFETY: 예약 인자는 null이다. 현재 스레드에서 성공한 초기화만 Drop과 짝짓는다.
        let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if status == RPC_E_CHANGED_MODE {
            // 호출자가 다른 모드로 초기화했다. 그 초기화는 호출자가 해제한다.
            return Ok(None);
        }
        status.ok().map_err(|e| shell_error("CoInitializeEx", e))?;
        Ok(Some(Self))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: S_OK·S_FALSE에서만 만들며 같은 스레드에서 모든 COM 참조를 먼저 놓는다.
        unsafe { CoUninitialize() };
    }
}

fn shell_link() -> Result<IShellLinkW, ShortcutError> {
    // SAFETY: 호출 스레드의 COM 초기화 뒤에만 호출하고 집계 없이 시스템 ShellLink를 만든다.
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| shell_error("CoCreateInstance", e))
}

pub(super) fn read_one(link: &Path) -> Result<PathBuf, ShortcutError> {
    let name = HSTRING::from(link);
    if name.len() >= MAX_PATH as usize {
        return Err(ShortcutError::TooLong);
    }
    let mut header = [0; 76];
    fs::File::open(link)
        .map_err(file_error)?
        .read_exact(&mut header)
        .map_err(|e| match e.kind() {
            ErrorKind::UnexpectedEof => ShortcutError::Corrupt,
            _ => file_error(e),
        })?;
    if !is_shell_link_header(&header) {
        return Err(ShortcutError::Corrupt);
    }

    let _apartment = Apartment::enter()?;
    let shell = shell_link()?;
    let file: IPersistFile = shell.cast().map_err(|e| shell_error("IPersistFile", e))?;
    // SAFETY: NUL로 끝나는 절대 경로 name과 같은 스레드의 COM 객체가 호출 동안 살아 있다.
    unsafe { file.Load(&name, STGM_READ) }
        .map_err(|e| shell_error_with_default("Load", e, ShortcutError::Corrupt))?;
    let data: IShellLinkDataList = shell
        .cast()
        .map_err(|e| shell_error("IShellLinkDataList", e))?;
    // SAFETY: Load한 객체의 인터페이스를 같은 스레드에서 쓰며 출력은 바인딩이 소유한다.
    let flags = unsafe { data.GetFlags() }.map_err(|e| shell_error("GetFlags", e))?;
    if flags & SLDF_HAS_DARWINID.0 as u32 != 0 {
        // MSI 광고 바로가기의 아이콘 캐시 파일을 실행 대상으로 오인하지 않는다.
        return Err(ShortcutError::NoPathTarget);
    }

    let recorded = get_path(&shell, link, 0);
    if flags & SLDF_HAS_RELPATH.0 as u32 == 0 {
        return recorded;
    }
    let missing = match recorded {
        Ok(path) => match is_regular_file(&path) {
            Ok(_) => return Ok(path),
            Err(ShortcutError::LinkMissing) => ShortcutError::TargetMissing(path),
            Err(error) => return Err(error),
        },
        Err(ShortcutError::NoPathTarget) => ShortcutError::NoPathTarget,
        Err(error) => return Err(error),
    };

    // 상대 경로만 기록했거나 링크와 대상을 함께 옮겼으면 현재 링크 위치를 기준으로 확인한다.
    // SAFETY: 현재 링크의 NUL 종단 절대 경로를 같은 스레드의 메모리 객체에만 설정한다.
    unsafe { shell.SetRelativePath(&name, 0) }.map_err(|e| shell_error("SetRelativePath", e))?;
    let relative = get_path(&shell, link, SLGP_RELATIVEPRIORITY.0 as u32);
    if let Some(found) = existing_target(relative)? {
        return Ok(found);
    }
    let options = SLR_NO_UI | SLR_NOUPDATE | SLR_NOSEARCH | SLR_NOTRACK | SLR_NOLINKINFO;
    // SAFETY: 같은 스레드에서 사용하며 UI를 금지해 부모 창이 필요 없다. 저장·검색·추적도 금지한다.
    let resolution = unsafe { shell.Resolve(HWND::default(), options.0 as u32) };
    match resolution.map_err(|e| shell_error("Resolve", e)) {
        Ok(()) => existing_target(get_path(&shell, link, 0))?.ok_or(missing),
        Err(ShortcutError::Denied) => Err(ShortcutError::Denied),
        Err(ShortcutError::TooLong) => Err(ShortcutError::TooLong),
        Err(_) => Err(missing),
    }
}

fn existing_target(
    result: Result<PathBuf, ShortcutError>,
) -> Result<Option<PathBuf>, ShortcutError> {
    match result {
        Ok(path) => match is_regular_file(&path) {
            Ok(_) => Ok(Some(path)),
            Err(ShortcutError::LinkMissing) => Ok(None),
            Err(error) => Err(error),
        },
        Err(ShortcutError::NoPathTarget | ShortcutError::LinkMissing) => Ok(None),
        Err(error) => Err(error),
    }
}

fn get_path(shell: &IShellLinkW, link: &Path, flags: u32) -> Result<PathBuf, ShortcutError> {
    let mut buffer = vec![u16::MAX; 32768];
    // SAFETY: 바인딩이 쓰기 가능한 UTF-16 슬라이스 길이를 전달한다. 파일 정보 출력은 선택 사항이다.
    unsafe { shell.GetPath(&mut buffer, std::ptr::null_mut(), flags) }
        .map_err(|e| shell_error("GetPath", e))?;
    target_path(link, &buffer)
}

fn target_path(link: &Path, buffer: &[u16]) -> Result<PathBuf, ShortcutError> {
    let len = buffer
        .iter()
        .position(|&c| c == 0)
        .ok_or(ShortcutError::TooLong)?;
    if len == 0 {
        return Err(ShortcutError::NoPathTarget);
    }
    // GetPath의 문서상 최대 길이는 끝 NUL을 포함해 MAX_PATH다. 경계에서는 잘림을 구분할 수 없다.
    if len + 1 >= buffer.len() || len + 1 >= MAX_PATH as usize {
        return Err(ShortcutError::TooLong);
    }
    let path = PathBuf::from(OsString::from_wide(&buffer[..len]));
    if path.is_absolute() {
        return Ok(path);
    }
    if path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))) {
        return Err(ShortcutError::NoPathTarget);
    }
    let parent = link.parent().ok_or(ShortcutError::NoPathTarget)?;
    Ok(parent.join_local(path))
}

#[cfg(test)]
pub(super) fn write_link(link: &Path, target: &Path, args: &str, workdir: &Path, icon: &Path) {
    let _apartment = Apartment::enter().unwrap();
    let shell = shell_link().unwrap();
    let name = HSTRING::from(link);
    // SAFETY: 같은 스레드의 초기화된 객체에 호출 동안 살아 있는 NUL 종단 경로를 넘긴다.
    unsafe { shell.SetPath(&HSTRING::from(target)) }.unwrap();
    // SAFETY: name은 저장할 링크의 절대 경로이며 예약 인자는 0이다.
    unsafe { shell.SetRelativePath(&name, 0) }.unwrap();
    // SAFETY: 인수 문자열은 NUL로 끝나며 호출이 끝날 때까지 유지된다.
    unsafe { shell.SetArguments(&HSTRING::from(args)) }.unwrap();
    // SAFETY: 작업 폴더의 NUL 종단 UTF-16 버퍼가 호출보다 오래 산다.
    unsafe { shell.SetWorkingDirectory(&HSTRING::from(workdir)) }.unwrap();
    // SAFETY: 아이콘 경로 버퍼는 NUL로 끝나고 호출 뒤에 해제된다.
    unsafe { shell.SetIconLocation(&HSTRING::from(icon), 0) }.unwrap();
    let file: IPersistFile = shell.cast().unwrap();
    // SAFETY: 시험 폴더 안의 NUL 종단 절대 경로 name과 COM 객체가 저장이 끝날 때까지 살아 있다.
    unsafe { file.Save(&name, true) }.unwrap();
}
