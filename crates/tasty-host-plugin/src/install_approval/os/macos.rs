//! Acquire and immediately discard an administrator right without executing a privileged tool.
use super::{AuthResult, Request};
use std::{
    ffi::{c_char, c_void},
    ptr,
};
#[repr(C)]
struct Item {
    name: *const c_char,
    length: usize,
    value: *mut c_void,
    flags: u32,
}
#[repr(C)]
struct Items {
    count: u32,
    items: *mut Item,
}
#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn AuthorizationCreate(
        rights: *const Items,
        environment: *const Items,
        flags: u32,
        auth: *mut *mut c_void,
    ) -> i32;
    fn AuthorizationCopyRights(
        auth: *mut c_void,
        rights: *const Items,
        environment: *const Items,
        flags: u32,
        granted: *mut *mut Items,
    ) -> i32;
    fn AuthorizationFree(auth: *mut c_void, flags: u32) -> i32;
}

const INTERACTION_ALLOWED: u32 = 1;
const EXTEND_RIGHTS: u32 = 1 << 1;
const DESTROY_RIGHTS: u32 = 1 << 3;

fn outcome(code: i32) -> AuthResult {
    match code {
        0 => AuthResult::Approved,
        -60006 => AuthResult::Cancelled,
        -60007 => {
            AuthResult::Unavailable("Authorization Services cannot interact with the user".into())
        }
        _ => AuthResult::Failed(format!("Authorization Services: {code}")),
    }
}

pub(super) fn authorize(request: &Request) -> AuthResult {
    let mut auth = ptr::null_mut();
    // SAFETY: create a fresh authorization with empty rights and a valid output pointer.
    let status = unsafe { AuthorizationCreate(ptr::null(), ptr::null(), 0, &mut auth) };
    if status != 0 {
        return outcome(status);
    }
    if auth.is_null() {
        return AuthResult::Unavailable("no authorization reference".into());
    }
    let mut right = Item {
        name: c"system.privilege.admin".as_ptr(),
        length: 0,
        value: ptr::null_mut(),
        flags: 0,
    };
    let rights = Items {
        count: 1,
        items: &mut right,
    };
    let mut prompt =
        format!("Tasty {:?} — {}", request.operation(), request.summary(512)).into_bytes();
    let mut message = Item {
        name: c"prompt".as_ptr(),
        length: prompt.len(),
        value: prompt.as_mut_ptr().cast(),
        flags: 0,
    };
    let environment = Items {
        count: 1,
        items: &mut message,
    };
    // SAFETY: both one-item arrays and the UTF-8 buffer live until the synchronous call returns.
    // No rights array is requested.
    let status = unsafe {
        AuthorizationCopyRights(
            auth,
            &rights,
            &environment,
            INTERACTION_ALLOWED | EXTEND_RIGHTS,
            ptr::null_mut(),
        )
    };
    // SAFETY: the owned reference is freed once on every result and not used afterwards.
    let freed = unsafe { AuthorizationFree(auth, DESTROY_RIGHTS) };
    outcome(if status == 0 { freed } else { status })
}
