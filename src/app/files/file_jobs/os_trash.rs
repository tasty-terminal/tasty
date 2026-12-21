//! OS 휴지통 호출의 유일한 자리. 시험 빌드는 기본으로 실제 휴지통을 부르지 않는다. 실제 호출은 사용자
//! 휴지통에 시험 파일을 쌓고, macOS 에서는 Finder 를 부른다(이 호출에는 제한 시간이 없다).
//! 실제 구현의 계약은 Linux 의 격리한 자식 프로세스 시험만 잰다.

use super::Shared;
use super::leftover::FileId;
use std::path::{Path, PathBuf};
#[cfg(any(test, target_os = "macos"))]
use tasty_utils::local_path::LocalPathExt as _;

/// `path` 를 휴지통에 보낸다. 다시 볼 항목(`before`)이 있으면 그 항목을 읽은 경로를 보내, 휴지통이 받은
/// 경로와 다시 읽을 경로가 같게 한다. 크레이트는 이 경로를 다시 정규화하지만 결과는 같다(`target`).
#[cfg(not(test))]
pub(super) fn send(_shared: &Shared, path: &Path, before: &Before) -> Result<(), trash::Error> {
    trash::delete(sent(path, before))
}

#[cfg(test)]
pub(super) fn send(shared: &Shared, path: &Path, before: &Before) -> Result<(), trash::Error> {
    let path = sent(path, before);
    #[cfg(target_os = "linux")]
    if super::tests::in_isolated_trash_child() {
        return trash::delete(path);
    }
    let result = stand_in(shared, path);
    if shared
        .cancel_after_trash
        .load(std::sync::atomic::Ordering::Acquire)
    {
        shared.cancel();
    }
    result
}

/// 휴지통에 보내기 전에 읽은 항목. 휴지통이 성공을 돌려준 뒤 같은 경로를 다시 읽어 견준다.
pub(super) type Before = Option<(PathBuf, FileId)>;

/// 휴지통에 넘길 경로. 다시 볼 항목이 없으면(다른 OS, 경로를 만들지 못함) 받은 경로 그대로다.
/// `/..` 처럼 정규화하면 루트가 되는 경로는, 크레이트가 받은 경로 그대로면 `/` 로 정규화해 Finder 에
/// 넘긴다. 재확인하면(macOS·시험 빌드) 정규화한 `/` 를 넘기므로 크레이트가 부모 없는 루트로 보고
/// `TargetedRoot` 로 끝내며 루트를 휴지통에 보내지 않는다.
fn sent<'a>(path: &'a Path, before: &'a Before) -> &'a Path {
    before.as_ref().map_or(path, |(read, _)| read.as_path())
}

/// 휴지통에 보내기 전 항목(링크면 링크 자신)의 경로와 식별자. 남았는지 다시 볼 OS 가 아니거나 읽지 못하면
/// None.
#[cfg(any(target_os = "macos", test))]
pub(super) fn identity(path: &Path) -> Before {
    let sent = target(path).ok()?;
    let meta = sent.symlink_metadata().ok()?;
    let id = FileId::read(&sent, &meta).ok()?;
    Some((sent, id))
}

/// 휴지통 호출이 성공을 돌려줬는데 보내기 전의 그 항목이 그 자리에 그대로 있는가. macOS 의 `trash`
/// 크레이트는 Finder 에 보내는 `osascript` 가 0 으로 끝나면 항목을 다시 보지 않고 성공으로 돌려준다.
/// 그 자리에 다른 항목이 새로 생겼거나, 앞뒤 어느 쪽이든 식별자를 읽지 못하면 성공을 믿는다. 시험 빌드는
/// 대역으로 이 판정을 잰다.
#[cfg(any(target_os = "macos", test))]
pub(super) fn left_behind(before: Before) -> bool {
    let Some((sent, before)) = before else {
        return false;
    };
    sent.symlink_metadata()
        .and_then(|meta| FileId::read(&sent, &meta))
        .is_ok_and(|now| now == before)
}

/// 다른 OS 는 휴지통의 성공을 그대로 믿는다.
#[cfg(not(any(target_os = "macos", test)))]
pub(super) fn identity(_path: &Path) -> Before {
    None
}

/// 다른 OS 는 휴지통의 성공을 그대로 믿는다.
#[cfg(not(any(target_os = "macos", test)))]
pub(super) fn left_behind(_before: Before) -> bool {
    false
}

/// `trash` 크레이트(5.4)가 OS 에 넘기는 경로. 상대 경로는 현재 폴더에 붙이고, 부모만 정규화한 뒤 이름을
/// 다시 붙인다. 그래서 끝에 `/` 가 붙은 링크도 링크 자신을 보낸다. 이름이 없으면(`..` 로 끝나면) 정규화한
/// 부모다(`/..` 는 `/`, [`sent`] 참고). 만들지 못하면 크레이트와 같은 오류다(`canonicalize_paths`): 빈 경로와 정규화하지 못한 부모는
/// `CanonicalizePath`, 부모가 없으면(`/`) `TargetedRoot`, 현재 폴더를 모르면 `CouldNotAccess`.
#[cfg(any(target_os = "macos", test))]
fn target(path: &Path) -> Result<PathBuf, trash::Error> {
    if path.as_os_str().is_empty() {
        return Err(trash::Error::CanonicalizePath {
            original: path.to_path_buf(),
        });
    }
    let full = if path.is_relative() {
        let here = tasty_utils::path_resolve::absolute_native(".").map_err(|_| {
            trash::Error::CouldNotAccess {
                target: "[Current working directory]".into(),
            }
        })?;
        here.join_local(path)
    } else {
        path.to_path_buf()
    };
    let parent = full.parent().ok_or(trash::Error::TargetedRoot)?;
    let canonical = tasty_utils::path_resolve::canonical_native(parent).map_err(|_| {
        trash::Error::CanonicalizePath {
            original: parent.to_path_buf(),
        }
    })?;
    Ok(match full.file_name() {
        Some(name) => canonical.join_local(name),
        None => canonical,
    })
}

/// 휴지통을 대신해 크레이트가 OS 에 넘길 경로(`target`)의 항목을 지운다. 남기라고 한 항목은 같은 경로
/// 검사만 하고 지우지 않은 채, 새로 채우라고 한 항목은 옆으로 치우고 그 자리에 새 파일(링크였으면 같은
/// 곳을 가리키는 새 링크)을 둔 채 성공을 돌려준다.
#[cfg(test)]
fn stand_in(shared: &Shared, path: &Path) -> Result<(), trash::Error> {
    if let Some(description) = super::lock(&shared.trash_refusal).clone() {
        return Err(trash::Error::Unknown { description });
    }
    super::lock(&shared.trash_sent).push(path.to_path_buf());
    let asked = path;
    // 크레이트처럼 경로를 만들지 못하면 그 오류로 끝낸다. 받은 경로로 대신 지우지 않는다.
    let sent = target(asked)?;
    let path = sent.as_path();
    // 시험이 표시한 경로와 받은 경로를 크레이트가 넘길 경로로 견준다. 재확인하면 정규화한 경로를 받는다.
    let marked = |marks: &[PathBuf]| {
        marks
            .iter()
            .any(|m| m == asked || target(m).is_ok_and(|m| m == path))
    };
    if marked(&super::lock(&shared.trash_keeps)) {
        return within(&temp_limit(), path).map(drop);
    }
    if marked(&super::lock(&shared.trash_refills)) {
        let meta = within(&temp_limit(), path)?;
        // 치운 항목이 살아 있어야 새 항목이 그 식별자를 다시 받지 않는다. 휴지통으로 옮긴 경우와 같다.
        let unknown = |e: std::io::Error| trash::Error::Unknown {
            description: e.to_string(),
        };
        let parent = path.parent().expect("a checked path has a parent");
        // 이유: 치운 항목을 담은 폴더는 시험이 끝날 때까지 살아 있어야 한다. 지운 항목의 부모(시험이 소유한
        // 임시 폴더) 안에 생기므로 그 폴더가 drop될 때 함께 지워진다.
        let aside = tempfile::tempdir_in(parent).map_err(unknown)?.keep();
        let moved = aside.join_local("entry");
        std::fs::rename(path, &moved).map_err(unknown)?;
        // 링크 자리에는 같은 곳을 가리키는 새 링크를 둔다. 링크를 따라가 읽으면 같은 항목으로 보인다.
        if meta.is_symlink() {
            let points_to = std::fs::read_link(&moved).map_err(unknown)?;
            return relink(&points_to, path).map_err(unknown);
        }
        return std::fs::write(path, b"new").map_err(unknown);
    }
    remove_within(&temp_limit(), path)
}

/// 대역이 새로 채울 자리에 같은 곳을 가리키는 링크를 둔다.
#[cfg(all(test, unix))]
fn relink(points_to: &Path, path: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(points_to, path)
}

/// 링크 시험은 Unix 에서만 돈다. 다른 OS 의 대역은 링크를 새로 채우지 않는다.
#[cfg(all(test, not(unix)))]
fn relink(_points_to: &Path, _path: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "the stand-in refills links only on Unix",
    ))
}

/// 대역이 지울 수 있는 한계. 시험의 임시 항목이 놓이는 바로 그 자리다.
#[cfg(test)]
pub(super) fn temp_limit() -> std::path::PathBuf {
    let probe = tempfile::tempdir().expect("a temp folder");
    let temp = probe.path().parent().expect("its parent");
    tasty_utils::path_resolve::canonical_native(temp).expect("the temp folder")
}

/// 휴지통과 달리 되살릴 수 없으므로 `limit` 밖 경로면 항목이 있든 없든 시험을 멈춘다. 없는 항목은 휴지통처럼
/// 오류로 돌려준다. 있는지를 먼저 보지 않아야 시험이 없는 경로로 한계를 잴 수 있다.
#[cfg(test)]
pub(super) fn remove_within(limit: &Path, path: &Path) -> Result<(), trash::Error> {
    let meta = within(limit, path)?;
    let removed = if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    removed.map_err(|e| trash::Error::Unknown {
        description: e.to_string(),
    })
}

/// [`remove_within`] 의 경로 검사. 있는 항목이면 그 메타데이터다.
#[cfg(test)]
fn within(limit: &Path, path: &Path) -> Result<std::fs::Metadata, trash::Error> {
    let target = path.display().to_string();
    let parent = path
        .parent()
        .and_then(|parent| tasty_utils::path_resolve::canonical_native(parent).ok());
    let meta = path.symlink_metadata();
    let inside = parent.as_ref().is_some_and(|p| p.starts_with(limit));
    assert!(
        inside || (parent.is_none() && meta.is_err()),
        "a test sent {target} to the trash from outside {}",
        limit.display()
    );
    meta.map_err(|_| trash::Error::CouldNotAccess { target })
}
