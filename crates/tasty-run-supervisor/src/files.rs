//! 실행 폴더와 그 안의 파일.
//!
//! | 파일 | 쓰는 쪽 | 내용 |
//! |---|---|---|
//! | `request.json` | 부르는 쪽 | [`Request`] |
//! | `input` | 부르는 쪽 | 매핑된 stdin 바이트. 감독이 명령에 다 넘기면 지운다 |
//! | `owner.lock` | 감독 | 감독이 사는 동안 쥐는 배타 잠금 |
//! | `ready.json` | 감독 | [`Ready`] |
//! | `go` | 부르는 쪽 | 명령을 시작해도 된다는 승인. 내용은 nonce |
//! | `member.json` | 감독 | [`Member`] |
//! | `markers.jsonl` | 감독 | 표지 줄마다 한 줄([`crate::markers::MarkerRecord`]) |
//! | `status.json` | 감독 | [`Status`] |
//!
//! `owner.lock` 과 `markers.jsonl` 밖의 파일은 임시 파일에 다 쓴 뒤 이름을 바꿔 게시한다. 그래서 읽는
//! 쪽은 파일이 없거나 온전한 것만 본다. 디스크에 내리는 것은 결과뿐이다. 다른 파일은 전원이 꺼지면 함께 끝나는
//! 프로세스 사이의 전달에만 쓰고, 디스크가 바쁜 머신에서는 내리는 데 초 단위가 걸려 시작이 늦어진다.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tasty_utils::file_replace::{Options, replace_private, replace_with};
use tasty_utils::local_path::LocalPathExt as _;

use crate::protocol::{Member, Ready, Request, RunId, Status, check_nonce, invalid};

const REQUEST: &str = "request.json";
const INPUT: &str = "input";
const OWNER_LOCK: &str = "owner.lock";
const READY: &str = "ready.json";
const GO: &str = "go";
const MEMBER: &str = "member.json";
const MARKERS: &str = "markers.jsonl";
const STATUS: &str = "status.json";

const STATUS_READ_CAP: u64 = 256 * 1024;
const SMALL_READ_CAP: u64 = 64 * 1024;

/// 결과 게시를 다시 시도하기 전의 대기.
const STATUS_RETRIES: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(300),
    Duration::from_millis(900),
];

/// 실행 하나의 전용 폴더. 이름은 그 실행의 nonce 다.
#[derive(Debug)]
pub struct RunDir {
    path: PathBuf,
    id: RunId,
}

impl RunDir {
    /// `root` 아래에 새 폴더를 만든다. 같은 nonce 의 폴더가 있으면 실패한다.
    pub fn create(root: &Path, id: &RunId) -> io::Result<Self> {
        private_dir().recursive(true).create(root)?;
        let path = root.join_local(id.as_str());
        private_dir().create(&path)?;
        Ok(Self {
            path,
            id: id.clone(),
        })
    }

    /// 있는 실행 폴더 `dir` 를 연다. 이름이 nonce 가 아니거나 링크면 거부한다.
    pub fn open(dir: &Path, id: &RunId) -> io::Result<Self> {
        if dir.file_name() != Some(std::ffi::OsStr::new(id.as_str())) {
            return Err(invalid("the run folder name is not the nonce"));
        }
        let meta = fs::symlink_metadata(dir)?;
        #[cfg(windows)]
        let linked = tasty_utils::windows_private_file::is_reparse_point(&meta);
        #[cfg(not(windows))]
        let linked = false;
        // symlink_metadata 는 링크를 폴더로 답하지 않는다.
        if linked || !meta.is_dir() {
            return Err(invalid("the run folder is not a plain directory"));
        }
        Ok(Self {
            path: dir.to_path_buf(),
            id: id.clone(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn id(&self) -> &RunId {
        &self.id
    }

    /// [`crate::markers::read_after`] 로 읽는 표지 줄 파일.
    pub fn markers_path(&self) -> PathBuf {
        self.path.join_local(MARKERS)
    }

    pub fn write_request(&self, request: &Request) -> io::Result<()> {
        request.validate(&self.id)?;
        self.publish_json(REQUEST, request)
    }

    pub fn write_input(&self, bytes: &[u8]) -> io::Result<()> {
        self.publish(INPUT, bytes)
    }

    pub fn publish_go(&self) -> io::Result<()> {
        self.publish(GO, self.id.as_str().as_bytes())
    }

    pub fn publish_ready(&self, ready: &Ready) -> io::Result<()> {
        self.publish_json(READY, ready)
    }

    pub fn publish_member(&self, member: &Member) -> io::Result<()> {
        self.publish_json(MEMBER, member)
    }

    /// 결과를 게시한다. 실패하면 같은 바이트로 세 번까지 다시 시도한다.
    pub fn publish_status(&self, status: &Status) -> io::Result<()> {
        status.validate(&self.id)?;
        let bytes = serde_json::to_vec(status)?;
        publish_with(&bytes, |bytes| {
            replace_private(&self.path.join_local(STATUS), bytes)?;
            sync_dir(&self.path)?;
            self.path.parent().map_or(Ok(()), sync_dir)
        })
    }

    pub fn read_request(&self) -> io::Result<Option<Request>> {
        let found: Option<Request> = self.read_json(REQUEST, SMALL_READ_CAP)?;
        found.as_ref().map_or(Ok(()), |r| r.validate(&self.id))?;
        Ok(found)
    }

    pub fn read_ready(&self) -> io::Result<Option<Ready>> {
        let found: Option<Ready> = self.read_json(READY, SMALL_READ_CAP)?;
        found
            .as_ref()
            .map_or(Ok(()), |r| check_nonce(&r.nonce, &self.id))?;
        Ok(found)
    }

    /// 승인이 있는가. 다른 실행의 승인이면 오류다.
    pub fn read_go(&self) -> io::Result<bool> {
        match self.read_limited(GO, SMALL_READ_CAP)? {
            None => Ok(false),
            Some(bytes) if bytes == self.id.as_str().as_bytes() => Ok(true),
            Some(_) => Err(invalid("the approval belongs to another run")),
        }
    }

    pub fn read_member(&self) -> io::Result<Option<Member>> {
        let found: Option<Member> = self.read_json(MEMBER, SMALL_READ_CAP)?;
        found
            .as_ref()
            .map_or(Ok(()), |m| check_nonce(&m.nonce, &self.id))?;
        Ok(found)
    }

    pub fn read_status(&self) -> io::Result<Option<Status>> {
        let found: Option<Status> = self.read_json(STATUS, STATUS_READ_CAP)?;
        found.as_ref().map_or(Ok(()), |s| s.validate(&self.id))?;
        Ok(found)
    }

    /// 감독의 수명 잠금. 돌려받은 파일을 닫으면 풀린다. 다른 프로세스가 쥐고 있으면 오류다.
    pub fn hold_owner_lock(&self) -> io::Result<File> {
        let file = private_options()
            .create(true)
            .truncate(false)
            .open(self.path.join_local(OWNER_LOCK))?;
        file.try_lock()?;
        Ok(file)
    }

    /// 폴더를 안의 파일과 함께 지운다. 이미 없으면 지운 것으로 본다.
    pub fn remove(self) -> io::Result<()> {
        match fs::remove_dir_all(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub(crate) fn open_input(&self) -> io::Result<File> {
        File::open(self.path.join_local(INPUT))
    }

    pub(crate) fn remove_input(&self) -> io::Result<()> {
        match fs::remove_file(self.path.join_local(INPUT)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub(crate) fn create_markers(&self) -> io::Result<File> {
        private_options().create_new(true).open(self.markers_path())
    }

    fn publish_json(&self, name: &str, value: &impl Serialize) -> io::Result<()> {
        self.publish(name, &serde_json::to_vec(value)?)
    }

    fn publish(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let options = Options {
            new_mode: Some(0o600),
            sync: false,
        };
        replace_with(&self.path.join_local(name), bytes, options)
    }

    fn read_json<T: DeserializeOwned>(&self, name: &str, cap: u64) -> io::Result<Option<T>> {
        let Some(bytes) = self.read_limited(name, cap)? else {
            return Ok(None);
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| invalid(format!("{name}: {e}")))
    }

    fn read_limited(&self, name: &str, cap: u64) -> io::Result<Option<Vec<u8>>> {
        let path = self.path.join_local(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Err(invalid(format!("{name} is not a plain file"))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        let mut bytes = Vec::new();
        File::open(&path)?.take(cap + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > cap {
            return Err(invalid(format!("{name} is over its size limit")));
        }
        Ok(Some(bytes))
    }
}

/// `root` 에 있는 실행 폴더의 nonce. 이름이 nonce 가 아니거나 링크인 것은 빠진다. `root` 가 없으면 비어 있다.
pub fn run_ids(root: &Path) -> io::Result<Vec<RunId>> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry?;
        let id = entry.file_name().to_str().map(RunId::parse);
        if let Some(Ok(id)) = id
            && RunDir::open(&entry.path(), &id).is_ok()
        {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn publish_with(bytes: &[u8], mut write: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    for wait in STATUS_RETRIES {
        if write(bytes).is_ok() {
            return Ok(());
        }
        tasty_utils::time::sleep(wait);
    }
    write(bytes)
}

/// 소유자만 읽고 쓰는 파일로 여는 옵션. Windows 는 폴더의 ACL 을 물려받는다.
fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// 소유자만 여는 폴더. Windows 는 상위 폴더의 ACL 을 물려받는다.
fn private_dir() -> DirBuilder {
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets a mode"))]
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

/// 폴더 항목의 변경을 디스크에 내린다. Windows 에는 같은 연산이 없다.
fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path; // Windows 에서는 쓰지 않는 인자다. 버리는 실패는 없다.
    Ok(())
}

#[cfg(test)]
#[path = "tests/files_tests.rs"]
mod tests;
