#![deny(unsafe_code)]

//! `run` 명령 하나를 Tasty 보다 오래 사는 감독 프로세스로 돌리고 결과를 파일에 남긴다.
//!
//! 감독은 `tasty` 실행 파일 자신을 숨은 인자로 다시 띄운 프로세스다.
//!
//! ```text
//! <tasty> __run-supervise --dir <절대 실행 폴더> --nonce <32자리 소문자 hex> -- <프로그램> [인자…]
//! ```
//!
//! 부르는 쪽은 [`files::RunDir::create`] 로 실행 폴더를 만들고 `request.json`(매핑된 stdin 이 있으면
//! `input` 도)을 쓴 뒤 감독을 띄운다. Unix 에서는 감독을 새 프로세스 그룹의 리더로 띄운다. 명령의
//! 환경·cwd·매핑하지 않은 stdin 은 감독이 받은 것을 그대로 물려받는다. 감독이 `ready.json` 을 쓰면
//! 부르는 쪽은 그 신원을 저장한 다음 `go` 를 쓴다. **`go` 가 없으면 명령을 시작하지 않는다.**
//! 결과는 `status.json` 하나이고, stderr 표지 줄은 `markers.jsonl` 에 쌓인다. 파일마다의 뜻은
//! [`files`], 필드는 [`protocol`] 에 있다.
//!
//! 감독의 종료 코드는 명령의 결과가 아니다. 0 은 유효한 `status.json` 을 남겼다는 뜻(명령이 실패했어도),
//! 1 은 준비하거나 결과를 남기지 못했다는 뜻, 2 는 인자 문법 오류다.

pub mod capture;
pub mod files;
pub mod markers;
mod process;
pub mod protocol;
// reason: 신호 처리·프로세스 그룹·부팅 식별자는 libc 호출이다. 이 모듈 안에 가둔다
#[cfg(unix)]
#[allow(
    unsafe_code,
    reason = "signal dispositions, process groups and the boot identity need libc calls; this module bounds them"
)]
pub mod unix;
// reason: job object 는 Win32 호출로만 다룬다. 이 모듈 안에 가둔다
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "job objects are reachable only through Win32 calls; this module bounds them"
)]
pub mod windows;

use std::ffi::OsString;
use std::io;
use std::process::ExitCode;
use std::time::Duration;

use tasty_utils::process_start;

use files::RunDir;
use protocol::{Launch, Ready, Request, RunId};

/// 감독 모드를 고르는 첫 인자.
pub const SUPERVISE_ARG: &str = "__run-supervise";

/// `go` 와 부모의 생존을 다시 보는 간격.
const GO_POLL: Duration = Duration::from_millis(20);

/// 첫 인자가 [`SUPERVISE_ARG`] 면 감독으로 돌고 종료 코드를 돌려준다. 아니면 `None` 이다.
/// `args` 는 실행 파일 이름부터 시작한다. 잘못된 감독 인자도 일반 CLI 로 넘기지 않는다.
pub fn main_if_requested(mut args: impl Iterator<Item = OsString>) -> Option<ExitCode> {
    args.next()?;
    if args.next()? != SUPERVISE_ARG {
        return None;
    }
    Some(match protocol::parse_args(args) {
        Ok(launch) => supervise(launch),
        Err(e) => {
            note(&e);
            ExitCode::from(2)
        }
    })
}

/// 명령 하나를 감독한다. 종료 코드의 뜻은 크레이트 문서에 있다.
pub fn supervise(launch: Launch) -> ExitCode {
    match run(&launch) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            note(&e);
            ExitCode::FAILURE
        }
    }
}

fn run(launch: &Launch) -> io::Result<()> {
    let dir = RunDir::open(&launch.dir, &launch.id)?;
    let _owner = dir.hold_owner_lock()?;
    let request = dir
        .read_request()?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the run request is missing"))?;
    if dir.read_ready()?.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "this run was already supervised",
        ));
    }
    // Windows 의 job 핸들은 감독이 끝날 때까지 쥔다.
    let group = Group::prepare(&launch.id)?;
    let supervisor_pid = std::process::id();
    let ready = Ready {
        nonce: launch.id.clone(),
        supervisor_pid,
        supervisor_started_at: process_start::start_time(supervisor_pid)
            .ok_or_else(|| io::Error::other("the supervisor start time could not be read"))?,
        boot_id: group.boot_id(),
    };
    dir.publish_ready(&ready)?;
    if !wait_for_go(&dir, &request)? {
        return Err(io::Error::other(
            "the launcher ended before approving the run",
        ));
    }
    let status = process::run_one(launch, &request, &ready, &dir)?;
    dir.publish_status(&status)
}

/// 명령과 그 자손이 속할 묶음. 감독이 먼저 들어가고 명령이 물려받는다.
struct Group {
    #[cfg(unix)]
    boot_id: String,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}

#[cfg(unix)]
impl Group {
    fn prepare(_id: &RunId) -> io::Result<Self> {
        unix::prepare_supervisor()?;
        Ok(Self {
            boot_id: unix::boot_identity()?,
        })
    }

    fn boot_id(&self) -> Option<String> {
        Some(self.boot_id.clone())
    }
}

#[cfg(windows)]
impl Group {
    fn prepare(id: &RunId) -> io::Result<Self> {
        Ok(Self {
            _job: windows::join_run_job(id)?,
        })
    }

    fn boot_id(&self) -> Option<String> {
        None
    }
}

/// 승인을 기다린다. 부모가 끝났고 승인도 없으면 `false`. 부모가 살아 있거나 판정할 수 없으면 시간
/// 상한 없이 기다린다. 부모가 신원을 저장하는 데 걸리는 시간을 감독이 정할 수 없다.
fn wait_for_go(dir: &RunDir, request: &Request) -> io::Result<bool> {
    loop {
        if dir.read_go()? {
            return Ok(true);
        }
        let parent = process_start::lookup(request.parent_pid);
        if process_start::same_start(parent, request.parent_started_at) == Some(false) {
            // 위에서 읽은 뒤 승인하고 끝났을 수 있다.
            return dir.read_go();
        }
        tasty_utils::time::sleep(GO_POLL);
    }
}

/// 진단 한 줄을 stderr 에 쓴다. 감독은 로그 파일을 열지 않는다.
fn note(message: &dyn std::fmt::Display) {
    use std::io::Write as _;
    #[expect(
        clippy::let_underscore_must_use,
        reason = "The supervisor stderr is usually null or already closed."
    )]
    let _ = writeln!(io::stderr(), "tasty {SUPERVISE_ARG}: {message}"); // 읽는 쪽이 없는 진단이라 쓰지 못해도 할 일이 없다.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_supervise_argument_takes_the_process_over() {
        let ask = |args: &[&str]| main_if_requested(args.iter().map(OsString::from));
        assert_eq!(ask(&[]), None);
        assert_eq!(ask(&["tasty"]), None);
        assert_eq!(ask(&["tasty", "agent", SUPERVISE_ARG]), None);
        assert_eq!(
            ask(&["tasty", SUPERVISE_ARG, "--help"]),
            Some(ExitCode::from(2))
        );
    }
}
