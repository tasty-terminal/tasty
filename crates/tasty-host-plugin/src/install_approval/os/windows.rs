//! Write the request's anchors as an administrator through UAC. The elevated process is the
//! system's own command interpreter running `reg`; no Tasty code is elevated.
use super::AuthResult;
use crate::install_approval::anchor::{Change, windows as store};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0},
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        SystemInformation::GetSystemDirectoryW,
        Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
    },
    UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    },
};

/// The system folder as the OS reports it. The environment is not consulted: it belongs to
/// the user and would let another program choose what runs elevated.
fn system_directory() -> Option<String> {
    let mut buffer = [0u16; 260];
    // SAFETY: the buffer is writable for the length passed.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    let path = String::from_utf16(&buffer[..length]).ok()?;
    // These would change how the command interpreter reads the quoted path.
    (!path.contains(['"', '%', '^', '!'])).then_some(path)
}

pub(super) fn authorize(changes: &[Change]) -> AuthResult {
    let Some(system) = system_directory() else {
        return AuthResult::Unavailable("system directory unavailable".into());
    };
    let parameters = match store::parameters(&system, changes) {
        Ok(parameters) => parameters,
        Err(reason) => return AuthResult::Failed(reason),
    };
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let file = wide(&format!("{system}\\cmd.exe"));
    let params = wide(&parameters);
    let directory = wide(&system);
    // SAFETY: the reserved pointer is null. Only successful initializations are balanced.
    let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    if hr < 0 {
        return AuthResult::Unavailable(format!("COM initialization failed: {hr}"));
    }
    // SAFETY: zero is valid for each optional field. The required pointers live through the call.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = windows_sys::core::w!("runas");
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.lpDirectory = directory.as_ptr();
    // SW_HIDE: the interpreter has nothing to show.
    info.nShow = 0;
    // SAFETY: the struct is initialized and the call completes before its strings are dropped.
    let result = if unsafe { ShellExecuteExW(&mut info) } == 0 {
        // SAFETY: read this thread's error immediately after the failed call.
        match unsafe { GetLastError() } {
            ERROR_CANCELLED => AuthResult::Cancelled,
            code => AuthResult::Unavailable(format!("runas: {code}")),
        }
    } else if info.hProcess.is_null() {
        AuthResult::Failed("missing UAC process handle".into())
    } else {
        let mut exit = 1;
        // SAFETY: the shell returned a non-null process handle owned by this call.
        let waited = unsafe { WaitForSingleObject(info.hProcess, INFINITE) };
        // SAFETY: the handle is still open and exit is writable.
        let finished =
            waited == WAIT_OBJECT_0 && unsafe { GetExitCodeProcess(info.hProcess, &mut exit) } != 0;
        // SAFETY: release the handle once after the last query.
        unsafe { CloseHandle(info.hProcess) };
        if finished && exit == 0 {
            AuthResult::Approved
        } else {
            AuthResult::Failed("approval write did not complete successfully".into())
        }
    };
    // SAFETY: this thread completed CoInitializeEx successfully above.
    unsafe { CoUninitialize() };
    result
}
