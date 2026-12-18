//! WebView2의 원격 HTTP 전용 저장소. 브라우저가 controller보다 늦게 종료될 수 있다.
//! Tasty가 소유한 표식과 배타적 잠금을 모두 확인한 뒤 그 아래의 data만 지운다.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

const LEASE: &str = ".tasty-http-v1";
const OWNER: &[u8] = b"Tasty WebView2 HTTP v1";

pub(crate) struct Profile {
    data: PathBuf,
    lease: Option<File>,
}

impl Profile {
    pub(crate) fn new(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let dir = tempfile::Builder::new().prefix("http-").tempdir_in(root)?;
        let mut lease = File::create_new(dir.path().join_local(LEASE))?;
        // 완성된 표식은 잠금을 가진 동안에만 보인다. 생성 도중에는 회수하지 않는다.
        lease.try_lock()?;
        lease.write_all(OWNER)?;
        let data = dir.path().join_local("data");
        fs::create_dir(&data)?;
        // 이유: WebView2가 파일을 늦게 놓아 Profile 해제와 GUI 종료·다음 시작 때 회수한다.
        drop(dir.keep());
        Ok(Self {
            data,
            lease: Some(lease),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.data
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        drop(self.lease.take());
        if let Some(dir) = self.data.parent() {
            reclaim(dir);
        }
    }
}

/// 잠겼거나 출처를 알 수 없는 디렉터리는 그대로 둔다. 브라우저가 파일을 쥔 경우만 재시도한다.
fn reclaim(dir: &Path) -> bool {
    let marker = dir.join_local(LEASE);
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !marker
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == OWNER.len() as u64)
    {
        return false;
    }
    let Ok(mut lease) = OpenOptions::new().read(true).write(true).open(&marker) else {
        return false;
    };
    if lease.try_lock().is_err() {
        return false;
    }
    let mut contents = [0; OWNER.len()];
    if lease.read_exact(&mut contents).is_err() || contents != OWNER {
        return false;
    }
    let data = dir.join_local("data");
    if let Err(e) = fs::remove_dir_all(&data)
        && e.kind() != io::ErrorKind::NotFound
    {
        tracing::debug!("WebView2 HTTP profile cleanup deferred: {e}");
        return true;
    }
    drop(lease);
    if fs::remove_file(marker).is_ok()
        && let Err(e) = fs::remove_dir(dir)
    {
        tracing::debug!("WebView2 HTTP container retained: {e}");
    }
    false
}

fn sweep(root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    let mut retry = false;
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("http-")
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            retry |= reclaim(&entry.path());
        }
    }
    retry
}

#[cfg(windows)]
pub(crate) struct Cleanup(Option<PathBuf>);

#[cfg(windows)]
impl Cleanup {
    pub(crate) fn start() -> Self {
        let root = tasty_utils::path::tasty_home().map(|h| h.join_local("webview/http"));
        if let Some(root) = &root {
            sweep(root);
        }
        Self(root)
    }
}

#[cfg(windows)]
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(root) = &self.0 {
            // 이벤트 루프가 끝난 뒤에만 기다린다. 한 폴더가 남아도 전체 대기는 한 번만 제한한다.
            for delay in [0, 20, 50, 100, 200, 400, 800] {
                if delay != 0 {
                    tasty_utils::time::sleep(std::time::Duration::from_millis(delay));
                }
                if !sweep(root) {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reclaim_only_abandoned_profiles_of_this_home() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let live = Profile::new(root.path()).unwrap();
        let abandoned = Profile::new(root.path()).unwrap();
        let foreign = Profile::new(other.path()).unwrap();
        let old = root.path().join_local("http-old/data");
        fs::create_dir_all(&old).unwrap();
        fs::write(live.path().join_local("file"), "live").unwrap();
        // 강제 종료처럼 Drop 없이 운영체제 잠금만 놓는다.
        let abandon = |mut p: Profile| {
            let data = std::mem::take(&mut p.data);
            drop(p);
            data
        };
        let orphan = abandon(abandoned);
        let untouched = abandon(foreign);
        assert!(!sweep(root.path()));
        assert!(live.path().join_local("file").is_file());
        assert!(old.is_dir() && untouched.is_dir());
        assert!(!orphan.parent().unwrap().exists());
        let dir = live.path().parent().unwrap().to_owned();
        drop(live);
        assert!(!dir.exists());
    }
}
