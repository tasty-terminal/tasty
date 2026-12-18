//! Windows 사용자 환경 변수. 읽을 때는 쓰기 권한을 요청하지 않는다.
use std::path::Path;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::HSTRING;
use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ};
use winreg::{RegKey, RegValue};

use super::{
    ExternalEffect, InstallSource, PathConsent, UserPathStore, UserPathValue, decode_path,
    encode_path, register,
};

const ENVIRONMENT: &str = "Environment";

pub(crate) struct Registry;

impl UserPathStore for Registry {
    fn read(&self) -> Result<Option<UserPathValue>, String> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(ENVIRONMENT, KEY_QUERY_VALUE)
            .map_err(|e| e.to_string())?;
        let value = match key.get_raw_value("Path") {
            Ok(value) => value,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let expandable = match value.vtype {
            REG_SZ => false,
            REG_EXPAND_SZ => true,
            _ => return Err("unsupported registry type for user Path".into()),
        };
        decode_path(&value.bytes, expandable).map(Some)
    }

    fn write(&mut self, value: &UserPathValue) -> Result<(), String> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(ENVIRONMENT, KEY_SET_VALUE)
            .map_err(|e| e.to_string())?;
        let raw = RegValue {
            vtype: if value.expandable {
                REG_EXPAND_SZ
            } else {
                REG_SZ
            },
            bytes: encode_path(&value.text),
        };
        key.set_raw_value("Path", &raw).map_err(|e| e.to_string())?;
        let section = HSTRING::from(ENVIRONMENT);
        // SAFETY: NUL로 끝나는 UTF-16 문자열은 동기 호출이 반환될 때까지 살아 있다.
        let delivered = unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(section.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                2000,
                None,
            )
        };
        if delivered.0 == 0 {
            // 쓰기는 이미 끝났다. 재시도하여 같은 경로를 또 추가하지 않는다.
            tracing::warn!("user Path saved but environment change broadcast did not complete");
        }
        Ok(())
    }
}

/// 설치 표식과 등록할 폴더를 같은 실행 파일에서 구한다.
pub(crate) fn register_executable(
    exe: &Path,
    consent: PathConsent,
) -> Result<Option<ExternalEffect>, String> {
    if consent != PathConsent::Granted {
        return Ok(None);
    }
    let source = InstallSource::detect(exe);
    if source != InstallSource::Zip {
        return Ok(None);
    }
    let dir = exe
        .parent()
        .filter(|dir| dir.is_absolute())
        .and_then(Path::to_str)
        .ok_or("invalid executable directory")?;
    register(source, consent, &mut Registry, dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn no_consent_skips_the_registry_even_for_a_portable_layout() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join_local("tasty.exe");
        std::fs::write(&exe, b"fixture").unwrap();
        std::fs::write(
            dir.path().join_local("tasty-zip.layout"),
            b"Tasty GUI ZIP 1",
        )
        .unwrap();
        assert_eq!(InstallSource::detect(&exe), InstallSource::Zip);
        assert_eq!(register_executable(&exe, PathConsent::NotGranted), Ok(None));
    }
}
