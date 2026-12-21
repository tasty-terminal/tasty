//! Windows의 CLI PATH 등록: ZIP 배치에서만 사용자 동의 뒤 사용자 환경 변수 Path(HKCU `Environment`) 끝에
//! 설치 폴더를 덧붙인다. 기존 문자열과 값 종류는 그대로 두고, 같은 폴더가 이미 있으면 쓰지 않는다.
//! MSI 설치와 출처를 모르는 설치는 어떤 상태에서도 쓰지 않는다. 판단은 문자열만 다루므로 모든 OS에서
//! 시험하고, 레지스트리 읽기·쓰기는 [`UserPathStore`] 포트가 맡는다.

use std::path::Path;
use tasty_utils::local_path::LocalPathExt as _;

use super::{CliPathStatus, PathConsent, same_file};
use crate::app::startup::first_run::wizard::ExternalEffect;

/// 실행 파일의 설치 출처. 이름과 감지 PATH로는 ZIP과 MSI를 가를 수 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallSource {
    /// MSI가 현재 실행 파일을 관리한다는 근거가 있다.
    Msi,
    /// MSI 근거가 없고 ZIP 배치임이 확인됐다.
    Zip,
    /// 어느 쪽도 확인하지 못했다. 등록 동작을 열지 않는다.
    Unknown,
}

impl InstallSource {
    /// GUI 패키지 전용 표식을 본다. MSI 위에 ZIP을 풀어 두 표식이 있으면 MSI를 우선한다.
    pub(crate) fn detect(exe: &Path) -> Self {
        let Some(dir) = exe.parent() else {
            return Self::Unknown;
        };
        if !exe.is_file() {
            return Self::Unknown;
        }
        match marker(&dir.join_local("tasty-msi.layout"), b"Tasty GUI MSI 1") {
            Ok(true) => Self::Msi,
            Ok(false)
                if marker(&dir.join_local("tasty-zip.layout"), b"Tasty GUI ZIP 1") == Ok(true) =>
            {
                Self::Zip
            }
            _ => Self::Unknown,
        }
    }
}

fn marker(path: &Path, expected: &[u8]) -> Result<bool, ()> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Ok(meta)
            if meta.is_file()
                && meta.len() == expected.len() as u64
                && std::fs::read(path).is_ok_and(|data| data == expected) =>
        {
            Ok(true)
        }
        _ => Err(()),
    }
}

#[cfg(windows)]
pub(crate) mod registry;

/// Path에는 확장 전의 UTF-16 문자열을 그대로 보존한다. 손실 변환한 값으로 덮어쓰지 않는다.
fn decode_path(bytes: &[u8], expandable: bool) -> Result<UserPathValue, String> {
    if !bytes.len().is_multiple_of(2) {
        return Err("invalid user Path byte length".into());
    }
    let units: Vec<_> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = units.strip_suffix(&[0]).unwrap_or(&units);
    if text.contains(&0) {
        return Err("embedded NUL in user Path".into());
    }
    Ok(UserPathValue {
        text: String::from_utf16(text).map_err(|e| e.to_string())?,
        expandable,
    })
}
fn encode_path(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// 사용자 Path 값. 확장 문자열(`%변수%`를 펼치는 종류)인지도 함께 든다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserPathValue {
    pub(crate) text: String,
    pub(crate) expandable: bool,
}

/// 사용자 Path 저장소. Windows에서는 HKCU `Environment`의 `Path` 값이다.
pub(crate) trait UserPathStore {
    /// 값이 없으면 `None`.
    fn read(&self) -> Result<Option<UserPathValue>, String>;
    fn write(&mut self, value: &UserPathValue) -> Result<(), String>;
}

/// 비교용 형태: 대소문자와 끝 구분자를 무시한다. `%변수%`는 펼치지 않는다.
fn normalized(entry: &str) -> String {
    entry
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
}

/// `text`의 항목 중 `dir`과 같은 폴더가 있는지.
pub(crate) fn contains_dir(text: &str, dir: &str) -> bool {
    let wanted = normalized(dir);
    text.split(';').any(|entry| normalized(entry) == wanted)
}

/// 끝에 `dir`을 덧붙인 값. 이미 있으면 `None`. 값이 없으면 확장 문자열로 새로 만든다.
pub(crate) fn appended(current: Option<&UserPathValue>, dir: &str) -> Option<UserPathValue> {
    let Some(current) = current else {
        return Some(UserPathValue {
            text: dir.to_owned(),
            expandable: true,
        });
    };
    if contains_dir(&current.text, dir) {
        return None;
    }
    let separator = if current.text.is_empty() || current.text.ends_with(';') {
        ""
    } else {
        ";"
    };
    Some(UserPathValue {
        text: format!("{}{separator}{dir}", current.text),
        expandable: current.expandable,
    })
}

/// 지금 상태. `found`는 감지 PATH에서 먼저 잡힌 `tasty`다.
pub(crate) fn detect(
    found: Option<&Path>,
    entry_point: &Path,
    store: &dyn UserPathStore,
    install_dir: &str,
) -> CliPathStatus {
    if let Some(found) = found {
        return if same_file(found, entry_point) {
            CliPathStatus::AlreadyOnPath
        } else {
            CliPathStatus::OtherFirst(found.to_path_buf())
        };
    }
    match store.read() {
        Ok(Some(value)) if contains_dir(&value.text, install_dir) => {
            CliPathStatus::UserPathUnobserved
        }
        Ok(_) => CliPathStatus::Unregistered,
        Err(reason) => CliPathStatus::Failed(reason),
    }
}

/// ZIP 배치이고 동의했으면 쓰기 직전에 읽은 값 끝에 설치 폴더를 덧붙인다. 이미 있으면 쓰지 않는다.
/// 쓴 경우만 외부 효과를 돌려준다.
pub(crate) fn register(
    source: InstallSource,
    consent: PathConsent,
    store: &mut dyn UserPathStore,
    install_dir: &str,
) -> Result<Option<ExternalEffect>, String> {
    if source != InstallSource::Zip || consent != PathConsent::Granted {
        return Ok(None);
    }
    if install_dir.trim().is_empty() || install_dir.contains([';', '\0', '"']) {
        return Err("invalid user Path entry".into());
    }
    let current = store.read()?;
    if install_dir.contains('%') && current.as_ref().is_none_or(|v| v.expandable) {
        return Err("cannot append a literal percent sign to an expandable user Path".into());
    }
    let Some(next) = appended(current.as_ref(), install_dir) else {
        return Ok(None);
    };
    store.write(&next)?;
    Ok(Some(ExternalEffect::UserPathAppended))
}

#[cfg(test)]
#[path = "tests/user_path_tests.rs"]
mod tests;
