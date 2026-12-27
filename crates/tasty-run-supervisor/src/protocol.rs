//! 감독과 부르는 쪽이 주고받는 값과 그 검증.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

use crate::capture::{CAPTURE_TAIL_CAP, DrainedStream};

/// `request.json` 과 `status.json` 의 형식 번호.
pub const VERSION: u16 = 1;

/// `status.json` 의 `error` 가 담는 최대 바이트.
pub const ERROR_CAP: usize = 2 * 1024;

/// 회차·task 식별자 하나의 최대 바이트.
const ID_CAP: usize = 512;

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// 실행 하나의 nonce. 32자리 소문자 hex 이고 실행 폴더의 이름이다.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RunId(String);

impl RunId {
    pub fn parse(text: &str) -> io::Result<Self> {
        let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
        if text.len() != 32 || !text.bytes().all(hex) {
            return Err(invalid("a run nonce is 32 lowercase hex digits"));
        }
        Ok(Self(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 이 실행의 묶음을 가리키는 Windows job 이름.
    pub fn job_name(&self) -> String {
        format!("Local\\tasty-run-{}", self.0)
    }
}

impl TryFrom<String> for RunId {
    type Error = io::Error;

    fn try_from(text: String) -> io::Result<Self> {
        Self::parse(&text)
    }
}

impl From<RunId> for String {
    fn from(id: RunId) -> Self {
        id.0
    }
}

/// 감독 인자에서 읽은 실행 하나. 프로그램과 인자는 받은 바이트 그대로다.
#[derive(Debug, PartialEq, Eq)]
pub struct Launch {
    pub dir: PathBuf,
    pub id: RunId,
    pub program: OsString,
    pub args: Vec<OsString>,
}

/// 감독 모드 인자 뒤의 `--dir <폴더> --nonce <nonce> -- <프로그램> [인자…]` 를 읽는다.
pub fn parse_args(mut args: impl Iterator<Item = OsString>) -> io::Result<Launch> {
    let mut named = |name: &str| {
        if args.next().as_deref() != Some(OsStr::new(name)) {
            return Err(invalid(format!("expected {name}")));
        }
        args.next()
            .ok_or_else(|| invalid(format!("{name} needs a value")))
    };
    let dir = PathBuf::from(named("--dir")?);
    let nonce = named("--nonce")?;
    let program = named("--")?;
    let id = RunId::parse(nonce.to_str().unwrap_or_default())?;
    if !dir.is_absolute() || dir.file_name() != Some(OsStr::new(id.as_str())) {
        return Err(invalid(
            "--dir must be an absolute path that ends with the nonce",
        ));
    }
    if program.is_empty() {
        return Err(invalid("the program is empty"));
    }
    Ok(Launch {
        dir,
        id,
        program,
        args: args.collect(),
    })
}

/// `request.json`. 프로그램과 인자는 감독의 인자로만 넘긴다. 환경과 report 토큰은 적지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub version: u16,
    pub nonce: RunId,
    pub attempt_id: String,
    pub workspace_id: u32,
    pub task_id: String,
    /// dispatch 가 정한 시작 시각(epoch ms).
    pub started_ms: u64,
    /// `input` 파일을 명령의 stdin 으로 흘려보낸다. 아니면 stdin 을 물려준다.
    pub has_input: bool,
    /// 이 prefix 로 시작하는 stderr 줄을 `markers.jsonl` 에 남긴다. 없으면 찾지 않는다.
    pub marker_prefix: Option<String>,
    pub parent_pid: u32,
    pub parent_started_at: u64,
}

impl Request {
    pub fn validate(&self, id: &RunId) -> io::Result<()> {
        check_version(self.version)?;
        check_nonce(&self.nonce, id)?;
        check_id("attempt_id", &self.attempt_id)?;
        check_id("task_id", &self.task_id)?;
        if self.marker_prefix.as_deref() == Some("") {
            return Err(invalid("marker_prefix is empty"));
        }
        Ok(())
    }
}

/// `ready.json`. 명령을 시작하기 전에 저장할 감독의 신원.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    pub nonce: RunId,
    pub supervisor_pid: u32,
    pub supervisor_started_at: u64,
    /// 이 부팅의 식별자. Windows 는 없다.
    pub boot_id: Option<String>,
}

/// `member.json`. 감독만 사라졌을 때 남은 명령을 알아보는 신원.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub nonce: RunId,
    pub command_pid: u32,
    pub command_started_at: Option<u64>,
}

/// 명령이 끝난 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    /// 종료 코드로 끝났다.
    Exited,
    /// Unix 신호로 끝났다.
    Signaled,
    /// 명령을 띄우지 못했다.
    SpawnFailed,
    /// 명령이 끝난 것은 확인했지만 종료 코드를 받지 못했다.
    WaitFailed,
}

/// 출력 한 줄기의 꼬리. 원래 바이트를 표준 padded Base64 로 적는다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamTail {
    pub data_b64: String,
    pub truncated: bool,
    pub dropped_bytes: u64,
}

impl From<&DrainedStream> for StreamTail {
    fn from(stream: &DrainedStream) -> Self {
        Self {
            data_b64: STANDARD.encode(&stream.data),
            truncated: stream.truncated,
            dropped_bytes: stream.dropped_bytes,
        }
    }
}

impl StreamTail {
    /// 원래 바이트로 되돌린다. 상한을 넘거나 잘림 표시가 맞지 않으면 오류다.
    pub fn decode(&self) -> io::Result<DrainedStream> {
        let data = STANDARD
            .decode(&self.data_b64)
            .map_err(|e| invalid(format!("an output tail is not Base64: {e}")))?;
        if data.len() > CAPTURE_TAIL_CAP {
            return Err(invalid("an output tail is over its limit"));
        }
        if self.truncated != (self.dropped_bytes > 0) {
            return Err(invalid("an output tail disagrees about its dropped bytes"));
        }
        Ok(DrainedStream {
            data,
            truncated: self.truncated,
            dropped_bytes: self.dropped_bytes,
        })
    }
}

/// `status.json`. 명령이 끝나고 두 출력을 끝까지 읽은 뒤의 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub version: u16,
    pub nonce: RunId,
    pub attempt_id: String,
    pub supervisor_pid: u32,
    pub supervisor_started_at: u64,
    pub kind: Finish,
    pub command_pid: Option<u32>,
    /// OS 가 준 종료 코드. Windows 의 DWORD 전체를 담는다.
    pub exit_code: Option<u32>,
    pub signal: Option<i32>,
    pub error: Option<String>,
    pub started_ms: u64,
    /// 명령의 종료와 출력 수집이 모두 끝난 시각(epoch ms).
    pub ended_ms: u64,
    pub stdout: StreamTail,
    pub stderr: StreamTail,
    /// 관찰한 표지 줄 수이자 마지막 줄의 seq. 없으면 0.
    pub marker_last_seq: u64,
    /// `markers.jsonl` 에 본문을 남기지 못한 표지 줄 수.
    pub marker_omitted: u64,
}

impl Status {
    pub fn validate(&self, id: &RunId) -> io::Result<()> {
        check_version(self.version)?;
        check_nonce(&self.nonce, id)?;
        check_id("attempt_id", &self.attempt_id)?;
        let found = (
            self.command_pid.is_some(),
            self.exit_code.is_some(),
            self.signal.is_some_and(|s| s > 0),
            self.error.is_some(),
        );
        let expected = match self.kind {
            Finish::Exited => (true, true, false, false),
            Finish::Signaled => (true, false, true, false),
            Finish::SpawnFailed => (false, false, false, true),
            Finish::WaitFailed => (true, false, false, true),
        };
        if found != expected || self.signal.is_some_and(|s| s <= 0) {
            return Err(invalid(format!(
                "the status fields do not match {:?}",
                self.kind
            )));
        }
        if self.error.as_ref().is_some_and(|e| e.len() > ERROR_CAP) {
            return Err(invalid("the status error is over its limit"));
        }
        if self.marker_omitted > self.marker_last_seq {
            return Err(invalid("more marker lines were omitted than seen"));
        }
        self.stdout.decode()?;
        self.stderr.decode()?;
        Ok(())
    }
}

/// `error` 에 담을 문장. 상한을 넘으면 글자 경계에서 자른다.
pub(crate) fn capped_error(mut text: String) -> String {
    let mut cut = text.len().min(ERROR_CAP);
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    text
}

fn check_version(version: u16) -> io::Result<()> {
    if version != VERSION {
        return Err(invalid(format!("unknown version {version}")));
    }
    Ok(())
}

pub(crate) fn check_nonce(found: &RunId, id: &RunId) -> io::Result<()> {
    if found != id {
        return Err(invalid("the nonce belongs to another run"));
    }
    Ok(())
}

fn check_id(name: &str, value: &str) -> io::Result<()> {
    if value.is_empty() || value.len() > ID_CAP {
        return Err(invalid(format!("{name} is empty or too long")));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/protocol_tests.rs"]
mod tests;
