//! task 정의 파일. 데이터 홈의 `tasks/<task id>/<판 id>.json` 에 둔다.
//!
//! 판 하나가 파일 하나다. 같은 내용을 다시 저장하면 같은 파일에 같은 글이 다시 쓰이고, 그 판이 그
//! task 의 지금 판이 된다(가장 늦게 저장한 판). 판을 고쳐 쓰는 일은 없고, task 를 지울 때 모든 판을
//! 함께 지운다. 사람이 넣은 파일도 이름의 판 id 가 내용과 맞으면 읽힌다. 맞지 않으면 거절한다([`read`]).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;
use tasty_utils::local_path::LocalPathExt as _;

use super::{TaskDefError, check, id_for, valid_task_id, valid_version_id, version_id};

/// 데이터 홈 아래 정의 폴더 이름.
pub const TASKS_DIR: &str = "tasks";

/// 정의 폴더. 데이터 홈을 정할 수 없으면 없다.
pub fn tasks_dir() -> Option<PathBuf> {
    tasty_utils::path::tasty_home().map(|home| home.join_local(TASKS_DIR))
}

/// 옆에 쓰고 바꿔 넣어, 쓰다 끊겨도 읽는 쪽이 반쪽 파일을 보지 않는다. 옆 파일의 이름은 쓸 때마다 다르다.
pub fn write_beside(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Err(std::io::Error::other(format!(
            "{} has no file name",
            path.display()
        )));
    };
    std::fs::create_dir_all(dir)?;
    let partial = dir.join_local(format!(
        ".{name}.{}.{}.partial",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let written = std::fs::write(&partial, bytes).and_then(|()| std::fs::rename(&partial, path));
    if written.is_err()
        && let Err(cleanup) = std::fs::remove_file(&partial)
    {
        tracing::debug!(%cleanup, "partial definition file was not removed");
    }
    written
}

/// 저장된 판 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub id: String,
    pub version: String,
    pub path: PathBuf,
    saved: SystemTime,
}

fn io(error: std::io::Error) -> TaskDefError {
    TaskDefError::Io(error.to_string())
}

/// 내용을 저장한다. id 를 주지 않으면 내용에서 만든 id 를 쓴다. 이미 있는 판이면 같은 글을 다시 써
/// 그 판을 지금 판으로 만든다.
pub fn save(root: &Path, id: Option<&str>, content: &Value) -> Result<Stored, TaskDefError> {
    check(content)?;
    let id = id_for(id, content)?;
    let version = version_id(content);
    let path = root.join_local(&id).join_local(format!("{version}.json"));
    let text =
        serde_json::to_string_pretty(content).map_err(|e| TaskDefError::Io(e.to_string()))?;
    write_beside(&path, (text + "\n").as_bytes()).map_err(io)?;
    Ok(Stored {
        id,
        version,
        saved: tasty_utils::time::now_system(),
        path,
    })
}

/// task 하나의 저장된 판. 오래 저장한 것부터다(마지막이 지금 판).
pub fn versions(root: &Path, id: &str) -> Vec<Stored> {
    if !valid_task_id(id) {
        return Vec::new();
    }
    let mut out: Vec<Stored> = std::fs::read_dir(root.join_local(id))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let version = path
                .file_name()?
                .to_str()?
                .strip_suffix(".json")?
                .to_string();
            let saved = entry.metadata().ok()?.modified().ok()?;
            valid_version_id(&version).then(|| Stored {
                id: id.to_string(),
                version,
                path,
                saved,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.saved
            .cmp(&b.saved)
            .then_with(|| a.version.cmp(&b.version))
    });
    out
}

/// 저장된 task 전체. id 순이고 id 안에서는 오래 저장한 판부터다.
pub fn list(root: &Path) -> Vec<Stored> {
    let mut ids: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|id| valid_task_id(id))
        .collect();
    ids.sort();
    ids.iter().flat_map(|id| versions(root, id)).collect()
}

/// task 의 판 하나를 찾는다. 판을 주지 않으면 지금 판이다.
pub fn find(root: &Path, id: &str, version: Option<&str>) -> Result<Stored, TaskDefError> {
    if !valid_task_id(id) {
        return Err(TaskDefError::BadId(id.to_string()));
    }
    let all = versions(root, id);
    let found = match version {
        Some(version) => all.into_iter().find(|stored| stored.version == version),
        None => all.into_iter().next_back(),
    };
    found.ok_or_else(|| match version {
        Some(version) => TaskDefError::NotFound(format!("{id}@{version}")),
        None => TaskDefError::NotFound(id.to_string()),
    })
}

/// 저장된 판의 내용을 읽는다. 판은 고쳐 쓰지 않으므로, 내용이 파일 이름의 판 id 와 맞지 않으면
/// 거절한다.
pub fn read(stored: &Stored) -> Result<Value, TaskDefError> {
    let altered = || TaskDefError::Altered(stored.path.display().to_string());
    let bytes = std::fs::read(&stored.path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            TaskDefError::NotFound(format!("{}@{}", stored.id, stored.version))
        }
        _ => io(e),
    })?;
    // JSON 이 아닌 글도 저장한 내용이 아니다.
    let content: Value = serde_json::from_slice(&bytes).map_err(|_| altered())?;
    if version_id(&content) != stored.version {
        return Err(altered());
    }
    Ok(content)
}

/// task 를 모든 판과 함께 지운다.
pub fn delete(root: &Path, id: &str) -> Result<Vec<Stored>, TaskDefError> {
    if !valid_task_id(id) {
        return Err(TaskDefError::BadId(id.to_string()));
    }
    let all = versions(root, id);
    if all.is_empty() {
        return Err(TaskDefError::NotFound(id.to_string()));
    }
    for stored in &all {
        std::fs::remove_file(&stored.path).map_err(io)?;
    }
    // 다른 파일이 남아 있으면 폴더는 그대로 둔다.
    if let Err(error) = std::fs::remove_dir(root.join_local(id)) {
        tracing::debug!(id, %error, "task definition folder kept");
    }
    Ok(all)
}

#[cfg(test)]
#[path = "tests/files_tests.rs"]
mod tests;
