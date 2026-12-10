//! 이 프로세스의 부모 PID. 예약 CLI 가 기본 소유자(호출한 셸)를 정하는 데 쓴다.

/// 부모 PID. 읽을 수 없으면 None.
pub fn parent_pid() -> Option<u32> {
    imp::parent_pid()
}

#[cfg(unix)]
mod imp {
    pub(super) fn parent_pid() -> Option<u32> {
        let pid = std::os::unix::process::parent_id();
        // 부모가 먼저 끝나 init 에 입양됐으면 주인이 없다.
        (pid > 1).then_some(pid)
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    pub(super) fn parent_pid() -> Option<u32> {
        let me = std::process::id();
        // SAFETY: 인자만 받는 Win32 호출이다. 돌려받은 HANDLE 은 아래에서 닫는다.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: PROCESSENTRY32W 는 정수·배열만 가진 C 구조체라 0 으로 채운 값이 유효하다.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(0);
        let mut found = None;
        // SAFETY: 열린 snapshot 과 dwSize 를 정한 entry 를 넘긴다(Win32 요구사항).
        let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        while more {
            if entry.th32ProcessID == me {
                found = Some(entry.th32ParentProcessID);
                break;
            }
            // SAFETY: 위와 같다.
            more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        // SAFETY: 이 함수가 연 HANDLE 을 한 번만 닫는다.
        unsafe { CloseHandle(snapshot) };
        found.filter(|&p| p != 0)
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    pub(super) fn parent_pid() -> Option<u32> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_parent_of_a_test_process_is_alive() {
        let parent = super::parent_pid().expect("a test runner has a parent");
        assert!(super::super::process_alive::is_alive(parent));
    }
}
