//! 이 장비에서 예산을 설정해 도는 Tasty 인스턴스의 등록부.
//!
//! 장부는 인스턴스마다(그 홈의 memory) 따로라, 같은 장비에서 두 인스턴스가 저마다 예산을 나눠 주면
//! 합이 장비를 넘을 수 있다. 등록부는 그 상황을 알리는 데만 쓴다: 예산이 있는 인스턴스는 홈 밖의
//! 사용자별 디렉터리에 자기 기록(`<pid>.json`)을 두고, 다른 살아 있는 인스턴스의 기록이 있으면
//! 조회(`agent.budget_list`)와 설정 창이 경고한다. 기록은 판정에 쓰지 않는다.
//!
//! 디렉터리는 사용자마다 따로다. 다른 사용자의 인스턴스는 보이지 않는다.

use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};

use super::OwnerProbe;

/// 예산을 설정해 도는 인스턴스 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceRecord {
    pub pid: u32,
    /// 프로세스 시작 시각. PID 가 다시 쓰였는지 가른다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<u64>,
    /// 그 인스턴스의 데이터 홈.
    pub home: String,
}

/// 등록부 디렉터리. 만들 수 없거나 내 것이 아니면 없다(감지하지 않는다).
pub fn registry_dir() -> Option<PathBuf> {
    let dir = imp::location()?;
    imp::prepare(&dir).then_some(dir)
}

fn file_of(dir: &Path, pid: u32) -> PathBuf {
    dir.join_local(format!("{pid}.json"))
}

/// 이 인스턴스의 기록을 둔다. 예산이 없으면(`budget_set` 이 거짓) 기록을 지운다.
pub fn publish(dir: &Path, record: &InstanceRecord, budget_set: bool) -> std::io::Result<()> {
    let path = file_of(dir, record.pid);
    if !budget_set {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let body = serde_json::to_vec(record).map_err(std::io::Error::other)?;
    // 읽는 쪽이 반쯤 쓴 파일을 보지 않게 옆에 쓰고 이름을 바꾼다.
    let staged = dir.join_local(format!("{}.json.tmp", record.pid));
    std::fs::write(&staged, body)?;
    std::fs::rename(&staged, &path)
}

/// 이 인스턴스의 기록을 지운다(종료할 때). 없으면 아무것도 하지 않는다.
pub fn withdraw(dir: &Path, pid: u32) {
    drop(std::fs::remove_file(file_of(dir, pid)));
}

/// 나 말고 예산을 설정해 도는 살아 있는 인스턴스. 끝난 프로세스의 기록은 지운다. 생존을 판정할 수
/// 없는 기록은 싣지도 지우지도 않는다.
pub fn others(dir: &Path, me: u32, probe: &dyn OwnerProbe) -> Vec<InstanceRecord> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut live = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(record) = std::fs::read(&path)
            .ok()
            .and_then(|body| serde_json::from_slice::<InstanceRecord>(&body).ok())
        else {
            continue;
        };
        if record.pid == me {
            continue;
        }
        match probe.same_process(record.pid, record.start) {
            Some(true) => live.push(record),
            Some(false) => drop(std::fs::remove_file(&path)),
            None => {}
        }
    }
    live.sort_by_key(|r| r.pid);
    live
}

#[cfg(unix)]
mod imp {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::{Path, PathBuf};
    use tasty_utils::local_path::LocalPathExt as _;

    /// 사용자 런타임 디렉터리가 있으면 그 아래, 없으면 임시 디렉터리의 사용자별 이름이다.
    pub fn location() -> Option<PathBuf> {
        match std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            Some(runtime) => Some(PathBuf::from(runtime).join_local("tasty-budget")),
            None => {
                // SAFETY: geteuid 는 인자도 실패도 없다.
                let uid = unsafe { libc::geteuid() };
                // 이유: 같은 사용자의 인스턴스들이 서로의 기록을 읽는 공유 등록부다. 파일은 PID 로 가른다.
                Some(std::env::temp_dir().join_local(format!("tasty-budget-{uid}")))
            }
        }
    }

    /// 나만 쓰는 디렉터리로 만든다. 이미 있으면 내 소유의 실제 디렉터리일 때만 쓴다(공용 임시
    /// 디렉터리에 남이 만든 같은 이름을 따라가지 않는다).
    pub fn prepare(dir: &Path) -> bool {
        match std::fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // SAFETY: geteuid 는 인자도 실패도 없다.
                let uid = unsafe { libc::geteuid() };
                std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == uid)
            }
            Err(_) => false,
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use std::path::{Path, PathBuf};
    use tasty_utils::local_path::LocalPathExt as _;

    /// Windows 의 임시 디렉터리는 사용자마다 따로다.
    pub fn location() -> Option<PathBuf> {
        // 이유: 같은 사용자의 인스턴스들이 서로의 기록을 읽는 공유 등록부다. 파일은 PID 로 가른다.
        Some(std::env::temp_dir().join_local("tasty-budget"))
    }

    pub fn prepare(dir: &Path) -> bool {
        std::fs::create_dir_all(dir).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PID 1·2 는 살아 있고 3 은 끝났으며 4 는 판정할 수 없다.
    struct Probe;
    impl OwnerProbe for Probe {
        fn same_process(&self, pid: u32, start: Option<u64>) -> Option<bool> {
            match pid {
                1 | 2 => Some(start == Some(100)),
                3 => Some(false),
                _ => None,
            }
        }
    }

    fn record(pid: u32, start: u64) -> InstanceRecord {
        InstanceRecord {
            pid,
            start: Some(start),
            home: format!("/home/{pid}"),
        }
    }

    #[test]
    fn only_other_live_instances_with_a_budget_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        for r in [
            record(1, 100),
            record(2, 100),
            record(3, 100),
            record(4, 100),
        ] {
            publish(dir.path(), &r, true).unwrap();
        }
        assert_eq!(others(dir.path(), 1, &Probe), vec![record(2, 100)]);
        assert!(
            !file_of(dir.path(), 3).exists(),
            "the record of a process that ended is removed"
        );
        assert!(
            file_of(dir.path(), 4).exists(),
            "a record that cannot be judged is kept"
        );
    }

    #[test]
    fn a_reused_pid_is_not_the_recorded_instance() {
        let dir = tempfile::tempdir().unwrap();
        publish(dir.path(), &record(2, 77), true).unwrap();
        assert!(others(dir.path(), 1, &Probe).is_empty());
        assert!(!file_of(dir.path(), 2).exists());
    }

    #[test]
    fn clearing_the_budget_or_exiting_removes_the_record() {
        let dir = tempfile::tempdir().unwrap();
        publish(dir.path(), &record(2, 100), true).unwrap();
        assert_eq!(others(dir.path(), 1, &Probe).len(), 1);
        publish(dir.path(), &record(2, 100), false).unwrap();
        assert!(others(dir.path(), 1, &Probe).is_empty());
        publish(dir.path(), &record(2, 100), false).unwrap();

        publish(dir.path(), &record(2, 100), true).unwrap();
        withdraw(dir.path(), 2);
        withdraw(dir.path(), 2);
        assert!(others(dir.path(), 1, &Probe).is_empty());
    }

    #[test]
    fn a_missing_directory_and_stray_files_list_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(others(&dir.path().join_local("absent"), 1, &Probe).is_empty());
        std::fs::write(dir.path().join_local("2.json"), b"not json").unwrap();
        std::fs::write(dir.path().join_local("notes.txt"), b"{}").unwrap();
        assert!(others(dir.path(), 1, &Probe).is_empty());
    }
}
