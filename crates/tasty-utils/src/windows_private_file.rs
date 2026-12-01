//! Windows private-file checks on an opened handle: open without following reparse points, then
//! read the owner and DACL. The accepted shape matches the secret-file contract of tasty-network
//! (tasty-network/docs/design/identity.md, file permissions): the owner is the current user SID,
//! the DACL is present, non-null and protected, and it holds exactly one non-inherited
//! access-allowed entry that grants FullControl to that SID.

use std::{
    ffi::c_void,
    fs::{File, Metadata, OpenOptions},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    ptr,
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, CopySid, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
        GetKernelObjectSecurity, GetLengthSid, GetSecurityDescriptorControl,
        GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation, INHERITED_ACE,
        IsValidSid, OWNER_SECURITY_INFORMATION, PSID, SE_DACL_PRESENT, SE_DACL_PROTECTED,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT,
    },
    System::{
        SystemServices::ACCESS_ALLOWED_ACE_TYPE,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

/// Open `path` for reading without following a reparse point (the point itself is opened).
/// Directories open too, so the caller can refuse them from the handle's metadata.
pub fn open_without_following(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// Whether the opened handle is a reparse point (a link or junction opened as itself).
pub fn is_reparse_point(meta: &Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Whether the opened file is owned by the current user and grants access to nobody else, in the
/// DACL shape described above. Errors reading the security are returned to the caller.
pub fn is_owned_and_private(file: &File) -> io::Result<bool> {
    let user = Sid::current_user()?;
    let descriptor = Descriptor::of(file)?;
    let Some(owner) = descriptor.owner()? else {
        return Ok(false);
    };
    // SAFETY: owner points into the live descriptor buffer; user holds a validated SID copy.
    if unsafe { EqualSid(owner, user.as_psid()) } == 0 {
        return Ok(false);
    }
    let Some(dacl) = descriptor.protected_dacl()? else {
        return Ok(false);
    };
    // SAFETY: dacl is non-null and points to an ACL inside the live descriptor buffer.
    if unsafe { (*dacl).AceCount } != 1 {
        return Ok(false);
    }
    let mut ace: *mut c_void = ptr::null_mut();
    // SAFETY: dacl is a valid ACL with one entry, so index 0 is in range; ace is a local.
    if unsafe { GetAce(dacl, 0, &mut ace) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetAce succeeded, so ace points to an entry inside the ACL that starts with an
    // ACE_HEADER.
    let header = unsafe { ace.cast::<ACE_HEADER>().read_unaligned() };
    if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE
        || u32::from(header.AceFlags) & INHERITED_ACE != 0
        || usize::from(header.AceSize) < size_of::<ACCESS_ALLOWED_ACE>()
    {
        return Ok(false);
    }
    let allowed = ace.cast::<ACCESS_ALLOWED_ACE>();
    // SAFETY: the type and size checked above make this entry an ACCESS_ALLOWED_ACE.
    let mask = unsafe { (*allowed).Mask };
    // SAFETY: same entry; SidStart is the first word of the SID stored at the end of the entry,
    // so taking its address reads nothing.
    let ace_sid: PSID = unsafe { &raw const (*allowed).SidStart }.cast_mut().cast();
    // SAFETY: ace_sid points to the SID inside the live entry; user holds a validated SID copy.
    Ok(mask == FILE_ALL_ACCESS && unsafe { EqualSid(ace_sid, user.as_psid()) } != 0)
}

/// Self-relative security descriptor (owner and DACL) of an opened file, in 8-byte aligned storage.
struct Descriptor(Vec<u64>);

impl Descriptor {
    fn of(file: &File) -> io::Result<Self> {
        let handle = file.as_raw_handle();
        let flags = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let mut length = 0;
        // SAFETY: the borrow keeps the handle live for this call; a null buffer of length 0 asks
        // for the required capacity, which the call stores in length.
        unsafe { GetKernelObjectSecurity(handle, flags, ptr::null_mut(), 0, &mut length) };
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        // SAFETY: the handle is live; buffer is writable, aligned and at least length bytes.
        let ok = unsafe {
            GetKernelObjectSecurity(
                handle,
                flags,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(buffer))
    }

    fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr().cast_mut().cast()
    }

    /// The owner SID, or None when the descriptor has no owner.
    fn owner(&self) -> io::Result<Option<PSID>> {
        let mut owner: PSID = ptr::null_mut();
        let mut defaulted = 0;
        // SAFETY: the buffer holds the descriptor the system wrote; both outputs are locals.
        if unsafe { GetSecurityDescriptorOwner(self.as_ptr(), &mut owner, &mut defaulted) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((!owner.is_null()).then_some(owner))
    }

    /// The DACL when it is present, non-null and protected from inheritance. An absent or null
    /// DACL grants everyone access even though it has no entries.
    fn protected_dacl(&self) -> io::Result<Option<*mut ACL>> {
        let mut control = 0;
        let mut revision = 0;
        // SAFETY: the buffer holds the descriptor the system wrote; both outputs are locals.
        if unsafe { GetSecurityDescriptorControl(self.as_ptr(), &mut control, &mut revision) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if control & SE_DACL_PRESENT == 0 || control & SE_DACL_PROTECTED == 0 {
            return Ok(None);
        }
        let mut present = 0;
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut defaulted = 0;
        // SAFETY: the buffer holds the descriptor the system wrote; all outputs are locals.
        let ok = unsafe {
            GetSecurityDescriptorDacl(self.as_ptr(), &mut present, &mut dacl, &mut defaulted)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((present != 0 && !dacl.is_null()).then_some(dacl))
    }
}

/// A copy of a SID in 4-byte aligned storage.
struct Sid(Vec<u32>);

impl Sid {
    fn as_psid(&self) -> PSID {
        self.0.as_ptr().cast_mut().cast()
    }

    fn current_user() -> io::Result<Self> {
        // SAFETY: GetCurrentProcess has no preconditions and returns a pseudo handle that needs
        // no closing.
        let process = unsafe { GetCurrentProcess() };
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: process is the pseudo handle of this process; token is a local output.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Token(token);
        let mut length = 0;
        // SAFETY: the token is open; a null buffer of length 0 asks for the required capacity,
        // which the call stores in length.
        unsafe { GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &mut length) };
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        // SAFETY: the token is open; buffer is writable, aligned and at least length bytes.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: success wrote a TOKEN_USER at the start of the aligned buffer, and its SID
        // pointer refers to the same buffer, which lives until this function returns.
        let sid = unsafe { buffer.as_ptr().cast::<TOKEN_USER>().read() }
            .User
            .Sid;
        Self::copy(sid)
    }

    fn copy(sid: PSID) -> io::Result<Self> {
        // SAFETY: sid points into the caller's live token information buffer.
        if unsafe { IsValidSid(sid) } == 0 {
            return Err(io::Error::other(
                "the process token has an invalid user SID",
            ));
        }
        // SAFETY: sid was validated above.
        let length = unsafe { GetLengthSid(sid) };
        let mut out = vec![0u32; (length as usize).div_ceil(4)];
        // SAFETY: out is writable and at least length bytes; sid is a valid SID of that length.
        if unsafe { CopySid(length, out.as_mut_ptr().cast(), sid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(out))
    }
}

/// A process token handle closed on drop.
struct Token(HANDLE);

impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: OpenProcessToken returned this handle open, and only this drop closes it.
        unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Given a file created with the folder's inherited permissions, When its security is
    /// checked, Then it is not private (its DACL is not protected). A directory opens without
    /// following and is not a regular file.
    #[test]
    fn an_inherited_dacl_is_not_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain");
        std::fs::write(&path, b"x").unwrap();
        let file = open_without_following(&path).unwrap();
        let meta = file.metadata().unwrap();
        assert!(meta.is_file() && !is_reparse_point(&meta));
        assert!(!is_owned_and_private(&file).unwrap());
        drop(file);
        let folder = open_without_following(dir.path()).unwrap();
        assert!(!folder.metadata().unwrap().is_file());
    }
}
