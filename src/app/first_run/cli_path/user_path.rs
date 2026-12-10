//! Windows의 CLI PATH 등록: ZIP 배치에서만 사용자 동의 뒤 사용자 환경 변수 Path(HKCU `Environment`) 끝에
//! 설치 폴더를 덧붙인다. 기존 문자열과 값 종류는 그대로 두고, 같은 폴더가 이미 있으면 쓰지 않는다.
//! MSI 설치와 출처를 모르는 설치는 어떤 상태에서도 쓰지 않는다. 판단은 문자열만 다루므로 모든 OS에서
//! 시험하고, 레지스트리 읽기·쓰기는 [`UserPathStore`] 포트가 맡는다.

use std::path::Path;

use super::{CliPathStatus, PathConsent, same_file};
use crate::app::first_run::wizard::ExternalEffect;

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
    /// 지금 실행 파일의 출처. MSI 제품 등록과 설치 폴더 구조를 대조하는 식별 방법이 정해지기 전까지는
    /// 출처를 단정하지 않는다.
    pub(crate) fn detect(_exe: &Path) -> Self {
        Self::Unknown
    }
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
    entry.trim().trim_end_matches(['\\', '/']).to_lowercase()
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
    let current = store.read()?;
    let Some(next) = appended(current.as_ref(), install_dir) else {
        return Ok(None);
    };
    store.write(&next)?;
    Ok(Some(ExternalEffect::UserPathAppended))
}

#[cfg(test)]
#[path = "user_path_tests.rs"]
mod tests;
