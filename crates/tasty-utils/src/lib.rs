#![deny(unsafe_code)]

//! 다른 tasty 크레이트에 의존하지 않는 공용 경로·식별자·프로세스 유틸리티.
//! notify는 완료 로그의 경로와 쓰기를, target은 호스트·plugin이 공유하는 프로토콜 문구를 제공한다.
//! batch_writer는 저장소별 전담 writer가 공유하는 접수·묶음·완료·종료 실행기다.
//! file_replace는 설정 파일의 원자 교체·쓰기 잠금·내용 관측값이다.
//! process_start는 PID가 다시 쓰였는지 가르는 프로세스 시작 시각 조회다.
//! 테마·설정·DB 등 기능별 경로는 각 크레이트가 path::tasty_home 위에 정의한다.
//! path_input은 사람이 로컬 경로 칸에 넣은 값 하나를 해석 전에 보정한다.
//! path_resolve는 한 Tasty 프로세스 안에서 같은 입력을 같은 경로로 푸는 규칙이다.
//! shortcut_target은 Windows `.lnk`에 기록된 대상 경로를 링크를 실행하지 않고 읽는다.
//! loop_thread는 메인 루프 스레드에서 끝나는 시간을 정할 수 없는 일을 하지 못하게 하는 단언이다.
//! host_path는 원격 Tasty의 경로를 그 컴퓨터의 문법(POSIX·Windows)으로 잇고 나눈다.
//! socket_wake는 다른 스레드의 막힌 읽기까지 끝내는 소켓 닫기다(Windows는 진행 중 I/O 취소를 더한다).
//! socket_inherit는 소켓 핸들을 자식 프로세스가 물려받지 않게 한다(Windows만 동작한다).

pub mod batch_writer;
pub mod execution;
pub mod file_replace;
pub mod host_path;
pub mod html_address;
pub mod id;
pub mod local_path;
pub mod loop_thread;
pub mod notify;
pub mod path;
pub mod path_input;
pub mod path_probe;
pub mod path_resolve;
pub mod plugin_id;
pub mod plugin_namespaces;
pub mod poison;
pub mod process;
// reason: std에는 다른 프로세스의 시작 시각을 읽는 API가 없다. OS 조회를 이 모듈 안에 가둔다
#[cfg_attr(
    any(windows, target_os = "macos"),
    allow(
        unsafe_code,
        reason = "std has no query for another process start time; this module bounds the native process queries"
    )
)]
pub mod process_start;
pub mod save_error;

/// Strip one executable suffix, preserving names made up of the suffix alone.
pub fn program_stem(name: &str) -> &str {
    if name.len() > 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".exe") {
        &name[..name.len() - 4]
    } else {
        name
    }
}

#[test]
fn program_stem_only_removes_one_suffix() {
    for (name, expected) in [
        ("한글.ExE", "한글"),
        ("foo.exe.exe", "foo.exe"),
        (".exe", ".exe"),
        ("test.exe.bak", "test.exe.bak"),
        ("", ""),
    ] {
        assert_eq!(program_stem(name), expected);
    }
}
pub mod shell_family;
pub mod shortcut_target;
pub mod socket_inherit;
pub mod socket_wake;
pub mod target;
/// 시험 전용 대기 도우미. 의존 크레이트의 시험은 `test-support` 기능으로 켠다.
#[cfg(any(test, feature = "test-support"))]
pub mod test_wait;
pub mod thread_join;
pub mod time;
/// Full Windows file identity captured from a borrowed live file handle.
#[cfg(windows)]
// reason: stable std lacks full Windows file IDs; this module bounds the native query behind a safe borrowed-file API
#[allow(
    unsafe_code,
    reason = "stable std lacks full Windows file IDs; this module bounds the native query behind a safe borrowed-file API"
)]
pub mod windows_file_identity;
/// Win32 API를 직접 부를 때 넘길 경로 변환. 규칙은 모든 OS에서 시험한다.
#[cfg(any(windows, test))]
mod windows_long_path;
/// Windows private-file checks (owner and DACL) on a handle opened without following links.
#[cfg(windows)]
// reason: stable std lacks owner and DACL queries; this module bounds the native security calls behind a safe borrowed-file API
#[allow(
    unsafe_code,
    reason = "stable std lacks owner and DACL queries; this module bounds the native security calls behind a safe borrowed-file API"
)]
pub mod windows_private_file;
