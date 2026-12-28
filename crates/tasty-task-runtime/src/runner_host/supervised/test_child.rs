//! 시험 바이너리에서 띄우는 감독. 시험 바이너리에는 제품의 감독 인자를 받는 `main` 이 없어, 무시되는 시험 하나를
//! 그 이름으로 다시 띄워 감독으로 쓴다. 그 바이너리는 [`supervise_if_asked`] 를 부르는 [`TEST_NAME`] 시험을 둔다.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tasty_run_supervisor::files::RunDir;
use tasty_run_supervisor::protocol::{Launch, RunId};
use tasty_utils::local_path::LocalPathExt as _;

/// 감독으로 다시 띄우는 시험의 이름.
pub const TEST_NAME: &str = "supervises_one_run_when_asked";
const FIXTURE_ARG: &str = "tasty-run-fixture=";

/// 이 크레이트의 시험은 늘 쓴다. 다른 크레이트의 시험 바이너리는 [`supervise_in_this_binary`] 로 켠다.
static IN_THIS_BINARY: AtomicBool = AtomicBool::new(cfg!(test));

/// 이 프로세스가 띄우는 감독을 제품의 실행 파일이 아니라 이 시험 바이너리로 띄운다.
pub fn supervise_in_this_binary() {
    IN_THIS_BINARY.store(true, Ordering::Release);
}

#[derive(Serialize, Deserialize)]
struct Fixture {
    dir: PathBuf,
    nonce: RunId,
    program: String,
    args: Vec<String>,
}

pub(super) fn command(dir: &RunDir, program: &str, args: &[String]) -> Option<Command> {
    if !IN_THIS_BINARY.load(Ordering::Acquire) {
        return None;
    }
    let path = dir.path().join_local("launch-fixture.json");
    let fixture = Fixture {
        dir: dir.path().to_path_buf(),
        nonce: dir.id().clone(),
        program: program.to_string(),
        args: args.to_vec(),
    };
    let bytes = serde_json::to_vec(&fixture).expect("a run fixture");
    std::fs::write(&path, bytes).expect("write the run fixture");
    let mut found = OsString::from(FIXTURE_ARG);
    found.push(path);
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    // 이름 밖의 거르기 인자는 맞는 시험이 없어 실행할 것을 늘리지 않는다.
    command
        .args([TEST_NAME, "--ignored", "--nocapture", "--test-threads=1"])
        .arg(found);
    Some(command)
}

/// 감독으로 다시 띄운 프로세스면 감독으로 돌고 끝낸다. 사람이 무시된 시험을 돌린 것이면 바로 돌아온다.
pub fn supervise_if_asked() {
    let asked = std::env::args().find_map(|a| a.strip_prefix(FIXTURE_ARG).map(PathBuf::from));
    let Some(path) = asked else {
        return;
    };
    let bytes = std::fs::read(path).expect("read the run fixture");
    let fixture: Fixture = serde_json::from_slice(&bytes).expect("a run fixture");
    let code = tasty_run_supervisor::supervise(Launch {
        dir: fixture.dir,
        id: fixture.nonce,
        program: fixture.program.into(),
        args: fixture.args.into_iter().map(OsString::from).collect(),
    });
    std::process::exit(i32::from(code != std::process::ExitCode::SUCCESS));
}

#[cfg(test)]
#[test]
#[ignore = "started by other tests as the supervisor of one run"]
fn supervises_one_run_when_asked() {
    supervise_if_asked();
}
