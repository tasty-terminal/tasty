//! 같은 값 계약 밖의 파일시스템 단계: 아직 없는 이름을 포함한 경로의 실제 위치, 같은 위치인가.
//! 규칙은 docs/concepts/path-resolution.md의 '실제 위치'에 있다.

use crate::local_path::LocalPathExt as _;
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

/// 링크를 몇 번까지 따라가는지. 넘으면 고리로 보고 오류다.
const MAX_LINKS: usize = 40;

/// 이 플랫폼의 기본 볼륨이 이름의 대소문자를 구분하지 않는지. Windows(NTFS)와 macOS(APFS 기본)는
/// 구분하지 않는다. 볼륨마다 묻지 않으므로 대소문자를 구분하게 둔 볼륨·폴더에서는 판정이 더 넓게(같다
/// 쪽으로) 나온다. Linux는 구분한다.
const CASE_INSENSITIVE: bool = cfg!(any(windows, target_os = "macos"));

/// 절대 경로 `path`를 앞에서부터 한 성분씩 실제 위치로 푼다. 있는 성분의 링크는 그 자리에서 따라가고(링크
/// 대상의 `..`도 링크를 푼 뒤의 부모다), 없는 성분은 이름 그대로 붙인다. 없는 성분 뒤의 `..`는 그 이름을
/// 지우고, 그다음 성분부터는 다시 있는지 보고 링크를 따른다. 이는 부모 폴더를 만든 뒤 OS가 그 경로를 푸는
/// 방식과 같다. 상대 경로는 `InvalidInput` 오류이며, 먼저 [`super::resolve_path`] 등으로 푼다.
pub fn real_location(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not an absolute path", path.display()),
        ));
    }
    let mut walk = Walk::default();
    for component in path.components() {
        walk.step(component)?;
    }
    Ok(walk.real)
}

/// 두 경로가 링크를 모두 따른 뒤 같은 위치인지(같은 파일 판정). 대소문자를 구분하지 않는 플랫폼에서는 이름을
/// 대소문자 없이 비교한다. 없는 파일도 위치로 비교한다.
pub fn same_location(a: &Path, b: &Path) -> io::Result<bool> {
    let a = real_location(a)?;
    let b = real_location(b)?;
    Ok(equal_by(&a, &b, CASE_INSENSITIVE))
}

#[derive(Default)]
struct Walk {
    real: PathBuf,
    /// `real` 끝에 붙은, 아직 없는 이름의 개수.
    missing: usize,
    links: usize,
}

impl Walk {
    fn step(&mut self, component: Component<'_>) -> io::Result<()> {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                self.real.push(component.as_os_str());
                self.missing = 0;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                self.real.pop();
                self.missing = self.missing.saturating_sub(1);
            }
            Component::Normal(name) => self.step_name(name)?,
        }
        Ok(())
    }

    fn step_name(&mut self, name: &OsStr) -> io::Result<()> {
        let candidate = self.real.join_local(name);
        if self.missing > 0 {
            self.real = candidate;
            self.missing += 1;
            return Ok(());
        }
        match std::fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.file_type().is_symlink() => self.follow(&candidate),
            // 링크가 아닌 있는 이름: 실제 이름(대소문자·짧은 이름)으로 바꾼다.
            Ok(_) => {
                self.real = super::canonical(&candidate)?;
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.real = candidate;
                self.missing = 1;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn follow(&mut self, link: &Path) -> io::Result<()> {
        self.links += 1;
        if self.links > MAX_LINKS {
            return Err(io::Error::other(format!(
                "{} has too many levels of links",
                link.display()
            )));
        }
        let target = std::fs::read_link(link)?;
        let target = super::without_verbatim_prefix(target);
        if target.is_absolute() {
            self.real = PathBuf::new();
        }
        // 상대 대상은 링크가 있는 폴더(지금의 `real`) 기준이다.
        for component in target.components() {
            self.step(component)?;
        }
        Ok(())
    }
}

fn names_equal(a: &OsStr, b: &OsStr, case_insensitive: bool) -> bool {
    if a == b {
        return true;
    }
    match (case_insensitive, a.to_str(), b.to_str()) {
        (true, Some(a), Some(b)) => a.to_lowercase() == b.to_lowercase(),
        _ => false,
    }
}

/// 두 경로의 성분이 하나씩 같은지(이름 비교에 `case_insensitive`를 적용).
fn equal_by(a: &Path, b: &Path, case_insensitive: bool) -> bool {
    let mut b_parts = b.components();
    a.components().count() == b.components().count()
        && a.components().all(|x| {
            b_parts
                .next()
                .is_some_and(|y| names_equal(x.as_os_str(), y.as_os_str(), case_insensitive))
        })
}

#[cfg(test)]
mod tests;
