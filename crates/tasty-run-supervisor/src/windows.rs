//! 실행 하나의 명령과 자손을 묶는 job object. 이름은 실행의 nonce 에서 나온다.
//!
//! job 핸들이 닫혀도 안의 프로세스를 끝내지 않는다. 감독이 먼저 끝나도 명령은 계속 돌아야 한다.

use std::io;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, SetLastError,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation, OpenJobObjectW,
    QueryInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::SystemServices::{JOB_OBJECT_QUERY, JOB_OBJECT_TERMINATE};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::protocol::RunId;

/// 이름으로 찾은 묶음의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupState {
    /// 그 이름의 job 이 없다. 구성원이 모두 끝났다는 증거는 아니다.
    Missing,
    /// job 이 있고 남은 프로세스가 이만큼이다.
    Active(u32),
}

fn wide(id: &RunId) -> Vec<u16> {
    id.job_name().encode_utf16().chain([0]).collect()
}

/// 새 job 을 만들어 이 프로세스를 넣는다. 같은 이름이 이미 있으면 거부한다. 돌려준 핸들은 감독이 끝날
/// 때까지 쥔다.
pub(crate) fn join_run_job(id: &RunId) -> io::Result<OwnedHandle> {
    let name = wide(id);
    // 이미 있던 job 인지는 성공한 호출 뒤의 마지막 오류로만 알 수 있어 먼저 비운다.
    // SAFETY: 스레드의 마지막 오류 값만 바꾼다.
    unsafe { SetLastError(0) };
    // SAFETY: 기본 보안 속성이고 name 은 NUL 로 끝나는 유효한 UTF-16 이다.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), name.as_ptr()) };
    // SAFETY: 위 호출이 남긴 값을 바로 읽는다.
    let error = unsafe { GetLastError() };
    let job = owned(raw, error)?;
    if error == ERROR_ALREADY_EXISTS {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the run job name is already taken",
        ));
    }
    // SAFETY: 자신을 가리키는 의사 핸들을 돌려줄 뿐이다.
    let me = unsafe { GetCurrentProcess() };
    // SAFETY: job 은 방금 만든 유효한 핸들이고 me 는 모든 권한을 가진 의사 핸들이다.
    if unsafe { AssignProcessToJobObject(raw_handle(&job), me) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut inside = 0;
    // SAFETY: 두 핸들이 유효하고 inside 는 쓸 수 있는 지역 변수다.
    if unsafe { IsProcessInJob(me, raw_handle(&job), &mut inside) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if inside == 0 {
        return Err(io::Error::other("the supervisor is not in the run job"));
    }
    Ok(job)
}

/// 실행의 묶음에 남은 프로세스 수를 본다.
pub fn probe_job(id: &RunId) -> io::Result<GroupState> {
    match open(id, JOB_OBJECT_QUERY)? {
        Some(job) => active(&job),
        None => Ok(GroupState::Missing),
    }
}

/// 실행의 묶음을 끝내고 남은 수를 본다. 종료는 비동기라 0 이 될 때까지 [`probe_job`] 으로 다시 본다.
pub fn stop_job(id: &RunId) -> io::Result<GroupState> {
    let Some(job) = open(id, JOB_OBJECT_QUERY | JOB_OBJECT_TERMINATE)? else {
        return Ok(GroupState::Missing);
    };
    // SAFETY: JOB_OBJECT_TERMINATE 로 연 유효한 핸들이다.
    if unsafe { TerminateJobObject(raw_handle(&job), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    active(&job)
}

fn open(id: &RunId, access: u32) -> io::Result<Option<OwnedHandle>> {
    let name = wide(id);
    // SAFETY: name 은 NUL 로 끝나는 유효한 UTF-16 이다. 실패하면 NULL 이다.
    let raw = unsafe { OpenJobObjectW(access, 0, name.as_ptr()) };
    // SAFETY: 위 호출이 남긴 값을 바로 읽는다.
    let error = unsafe { GetLastError() };
    if raw.is_null() && error == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    owned(raw, error).map(Some)
}

fn active(job: &OwnedHandle) -> io::Result<GroupState> {
    // SAFETY: POD 구조체이며 all-zero 가 유효하다.
    let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: JOB_OBJECT_QUERY 로 연 핸들이고 info 는 정보 클래스에 맞는 크기다.
    let ok = unsafe {
        QueryInformationJobObject(
            raw_handle(job),
            JobObjectBasicAccountingInformation,
            (&raw mut info).cast(),
            std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(GroupState::Active(info.ActiveProcesses))
}

fn raw_handle(job: &OwnedHandle) -> HANDLE {
    job.as_raw_handle() as HANDLE
}

/// `error` 는 `raw` 를 만든 호출의 마지막 오류다.
fn owned(raw: HANDLE, error: u32) -> io::Result<OwnedHandle> {
    if raw.is_null() {
        return Err(io::Error::from_raw_os_error(error.cast_signed()));
    }
    // SAFETY: raw 는 방금 연 유효한 단독 소유 핸들이다. drop 때 닫는다.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw.cast()) })
}
