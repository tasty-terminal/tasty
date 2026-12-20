//! 프로세스 전역 상태를 같은 바이너리의 다른 시험이 건드려 잠금으로 막을 수 없는 시험을, 자기 바이너리의 새
//! 프로세스에서 혼자 다시 실행한다. tracing 콜사이트 관심 캐시가 그런 상태다
//! (`docs/dev-guide/unit-test-isolation.md`).

use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// [`rerun_alone`]이 띄운 자식을 표시한다. 값은 그 자식이 실행할 시험 이름이다.
const ENV: &str = "TASTY_TEST_RERUN_ALONE";

/// [`rerun_alone_in_temp_home`]의 부모가 자식에 준 홈. `TASTY_HOME`과 따로 전달해, 자식이 자기가 읽은 홈이
/// 바깥에서 물려받은 값이 아니라 부모가 만든 폴더인지 대조할 수 있다.
const HOME_ENV: &str = "TASTY_TEST_RERUN_HOME";

/// 부모에서는 `test`만 `--test-threads=1`인 자식으로 실행해 통과를 확인하고 true를 반환한다.
/// 그 자식 안에서는 false를 반환하므로 호출한 시험은 이때 본문을 실행한다.
///
/// `module`은 호출한 곳의 `module_path!()`다. 이름 필터 오류로 0개를 실행한 자식을 통과로 세지 않도록
/// 자식의 성공 종료와 `test result: ok. 1 passed`를 함께 확인한다. 실패하면 자식의 출력을 메시지에 싣는다.
pub fn rerun_alone(module: &str, test: &str) -> bool {
    let name = test_name(module, test);
    if is_child_for(&name) {
        return false;
    }
    if let Err(failure) = run_child(&name, child_command(&name)) {
        panic!("{failure}");
    }
    true
}

/// [`rerun_alone`]과 같되 자식의 `TASTY_HOME`을 빈 임시 폴더로 준다. 시험이 시작한 스레드도 모두 그 홈을 쓴다.
/// 부팅처럼 다른 스레드에서 홈을 쓰는 시험은 스레드 하나에만 적용되는 `IsolatedHome`으로 격리되지 않으므로
/// 이 함수를 쓴다.
///
/// 임시 폴더의 경로가 `TASTY_HOME`으로 그대로 읽히지 않으면 자식을 띄우지 않고 panic한다. 폴더는 자식이 끝난 뒤
/// 부모가 지우고, 지우지 못하면 자식이 통과했어도 panic한다.
pub fn rerun_alone_in_temp_home(module: &str, test: &str) -> bool {
    let name = test_name(module, test);
    if is_child_for(&name) {
        return false;
    }
    run_child_in_home(&name, tempfile::tempdir().expect("tempdir"));
    true
}

/// 하네스가 쓰는 시험 이름. `module_path!()`에서 크레이트 이름을 뺀다.
fn test_name(module: &str, test: &str) -> String {
    let module = module.split_once("::").map_or("", |(_, rest)| rest);
    if module.is_empty() {
        test.to_string()
    } else {
        format!("{module}::{test}")
    }
}

fn is_child_for(name: &str) -> bool {
    std::env::var_os(ENV).is_some_and(|running| running == name)
}

fn child_command(name: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name, "--test-threads=1"])
        .env(ENV, name);
    command
}

/// 자식이 통과하지 못하면 자식의 출력을 실은 메시지를 돌려준다.
fn run_child(name: &str, mut command: Command) -> Result<(), String> {
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    if output.status.success() && stdout.contains("test result: ok. 1 passed") {
        return Ok(());
    }
    Err(format!(
        "the run of {name} alone failed: {}\nstdout:\n{stdout}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn run_child_in_home(name: &str, home: TempDir) {
    let path = home.path().to_path_buf();
    if let Err(reason) = reads_back_as_home(&path) {
        panic!("{name} was not started: the temporary home {path:?} {reason}");
    }
    let mut command = child_command(name);
    command.env("TASTY_HOME", &path).env(HOME_ENV, &path);
    let child = run_child(name, command);
    let removed = home
        .close()
        .map_err(|error| format!("the temporary home {path:?} of {name} was not removed: {error}"));
    match (child, removed) {
        (Ok(()), Ok(())) => {}
        (Err(failure), Ok(())) | (Ok(()), Err(failure)) => panic!("{failure}"),
        (Err(child), Err(removed)) => panic!("{child}\n{removed}"),
    }
}

/// `tasty_home()`이 `TASTY_HOME`의 이 값을 같은 경로로 읽는지 본다. 그 함수는 UTF-8이 아닌 값을 무시하고 기본
/// 홈을 쓰며, 앞뒤 공백을 자른 뒤 경로를 해석한다.
fn reads_back_as_home(path: &Path) -> Result<(), String> {
    let text = path.to_str().ok_or("is not valid UTF-8")?;
    let read = tasty_utils::path_resolve::resolve_os_path(text.trim())
        .map_err(|error| format!("cannot be resolved: {error}"))?;
    if read == path {
        Ok(())
    } else {
        Err(format!("would be read as {read:?}"))
    }
}

/// [`rerun_alone`]의 자식 안에서만 참이다. 공유 도우미가 격리를 빠뜨린 호출을 거부할 때 쓴다.
pub fn is_rerun_alone() -> bool {
    std::env::var_os(ENV).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn the_test_body_runs_only_in_the_child_and_its_failure_reaches_the_parent() {
        if !rerun_alone(module_path!(), "child_body_for_the_rerun_check") {
            unreachable!("this test is not the one the child runs");
        }
        let failure = std::panic::catch_unwind(|| {
            rerun_alone(module_path!(), "child_body_that_fails_for_the_rerun_check")
        })
        .expect_err("a failing child fails its parent");
        let message = failure.downcast_ref::<String>().unwrap();
        assert!(message.contains("child failure marker"), "{message}");
    }

    #[test]
    fn a_name_that_matches_no_test_is_not_a_pass() {
        let failure = std::panic::catch_unwind(|| rerun_alone(module_path!(), "no_such_test"))
            .expect_err("zero tests run is not a pass");
        let message = failure.downcast_ref::<String>().unwrap();
        assert!(message.contains("no_such_test"), "{message}");
    }

    /// 자식 표지 없이 직접 실행되면 할 일이 없다.
    #[test]
    fn child_body_for_the_rerun_check() {
        if !is_rerun_alone() {
            return;
        }
        assert!(!rerun_alone(
            module_path!(),
            "child_body_for_the_rerun_check"
        ));
    }

    #[test]
    fn child_body_that_fails_for_the_rerun_check() {
        if std::env::var_os(ENV).is_some_and(|running| {
            running
                .to_string_lossy()
                .ends_with("fails_for_the_rerun_check")
        }) {
            panic!("child failure marker");
        }
    }

    /// `home`을 자식의 홈으로 주고 돌린 부모의 실패 메시지.
    fn failure_in_home(test: &str, home: TempDir) -> String {
        let name = test_name(module_path!(), test);
        let failure = std::panic::catch_unwind(move || run_child_in_home(&name, home))
            .expect_err("the parent must fail");
        failure.downcast_ref::<String>().unwrap().clone()
    }

    fn is_gone(path: &Path) -> bool {
        !path.try_exists().expect("look for the home")
    }

    #[test]
    fn a_thread_of_the_child_writes_to_the_temp_home() {
        assert!(rerun_alone_in_temp_home(
            module_path!(),
            "child_body_that_writes_to_its_home"
        ));
    }

    #[test]
    fn a_failing_child_is_reported_and_its_home_is_removed() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().to_path_buf();
        let message = failure_in_home("child_body_that_writes_to_its_home_and_fails", home);
        assert!(message.contains("child failure marker"), "{message}");
        assert!(is_gone(&path), "{path:?} was left");
    }

    /// 자식이 홈 자리를 파일로 바꿔 두면 폴더 삭제가 실패한다. 권한과 달리 root에서도 모든 OS에서 실패한다.
    #[test]
    fn a_home_that_cannot_be_removed_fails_the_parent() {
        let outer = tempfile::tempdir().unwrap();
        let home = || tempfile::tempdir_in(outer.path()).unwrap();
        let message = failure_in_home("child_body_that_replaces_its_home", home());
        assert!(message.contains("was not removed"), "{message}");
        assert!(!message.contains("alone failed"), "{message}");

        let message = failure_in_home("child_body_that_replaces_its_home_and_fails", home());
        assert!(message.contains("child failure marker"), "{message}");
        assert!(message.contains("was not removed"), "{message}");
    }

    #[track_caller]
    #[cfg(unix)]
    fn assert_refused_before_the_child(home: TempDir, reason: &str) {
        let path = home.path().to_path_buf();
        let message = failure_in_home("child_body_that_writes_to_its_home", home);
        assert!(message.contains("was not started"), "{message}");
        assert!(message.contains(reason), "{message}");
        assert!(is_gone(&path), "{path:?} was left");
    }

    /// macOS의 파일 시스템은 UTF-8이 아닌 이름을 만들지 못한다.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_home_that_is_not_utf8_is_refused_before_the_child_starts() {
        use std::os::unix::ffi::OsStrExt as _;
        let outer = tempfile::tempdir().unwrap();
        let parent = outer
            .path()
            .join_local(std::ffi::OsStr::from_bytes(b"not-utf8-\xff"));
        std::fs::create_dir(&parent).unwrap();
        assert_refused_before_the_child(
            tempfile::tempdir_in(&parent).unwrap(),
            "is not valid UTF-8",
        );
    }

    /// Windows는 이름 끝의 공백을 버린다.
    #[cfg(unix)]
    #[test]
    fn a_home_that_is_read_as_another_path_is_refused_before_the_child_starts() {
        let home = tempfile::Builder::new().suffix(" ").tempdir().unwrap();
        assert_refused_before_the_child(home, "would be read as");
    }

    /// 자식 표지 없이 직접 실행되면 자식의 본문은 할 일이 없다.
    fn runs_as_child(test: &str) -> bool {
        is_child_for(&test_name(module_path!(), test))
    }

    /// 다른 스레드가 읽은 홈. 부모가 준 폴더가 아니면 아무것도 쓰기 전에 실패한다.
    fn home_given_by_the_parent() -> std::path::PathBuf {
        let given = std::env::var_os(HOME_ENV).expect("the parent gives a home");
        let read = std::thread::spawn(tasty_utils::path::tasty_home)
            .join()
            .unwrap();
        assert_eq!(
            read.as_deref(),
            Some(Path::new(&given)),
            "the child must use the home its parent made"
        );
        given.into()
    }

    fn write_to_the_home() {
        let home = home_given_by_the_parent();
        std::fs::write(home.join_local("written"), b"x").expect("write to the home");
    }

    fn replace_the_home() {
        let home = home_given_by_the_parent();
        std::fs::remove_dir(&home).expect("remove the empty home");
        std::fs::write(&home, b"x").expect("put a file in its place");
    }

    #[test]
    fn child_body_that_writes_to_its_home() {
        if runs_as_child("child_body_that_writes_to_its_home") {
            write_to_the_home();
        }
    }

    #[test]
    fn child_body_that_writes_to_its_home_and_fails() {
        if runs_as_child("child_body_that_writes_to_its_home_and_fails") {
            write_to_the_home();
            panic!("child failure marker");
        }
    }

    #[test]
    fn child_body_that_replaces_its_home() {
        if runs_as_child("child_body_that_replaces_its_home") {
            replace_the_home();
        }
    }

    #[test]
    fn child_body_that_replaces_its_home_and_fails() {
        if runs_as_child("child_body_that_replaces_its_home_and_fails") {
            replace_the_home();
            panic!("child failure marker");
        }
    }
}
