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
        let flags = OWNER_SECURITY_INFORMATION
            | DACL_SECURITY_INFORMATION
            | windows_sys::Win32::Security::GROUP_SECURITY_INFORMATION;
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

use std::os::windows::{
    ffi::OsStrExt,
    io::{FromRawHandle, RawHandle},
};
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Security::{
        ACL_REVISION, AddAccessAllowedAce, InitializeAcl, InitializeSecurityDescriptor,
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR,
        SetSecurityDescriptorControl, SetSecurityDescriptorDacl, SetSecurityDescriptorOwner,
    },
    Storage::FileSystem::{
        CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE, GetFullPathNameW,
        READ_CONTROL,
    },
    System::SystemServices::SECURITY_DESCRIPTOR_REVISION,
};

/// Create a new file with an owner-only DACL from its first instant. The caller must verify the
/// effective descriptor on the returned handle before writing any private data.
pub fn create_private(path: &Path) -> io::Result<File> {
    let security = PrivateSecurity::new()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: (&raw const security.descriptor).cast_mut().cast(),
        bInheritHandle: 0,
    };
    let name = wide_path(path)?;
    // SAFETY: name is a NUL-terminated wide string; attributes and the descriptor, SID and DACL
    // it points to live until the call returns; no template handle is passed. CREATE_NEW does
    // not follow an existing link, and FILE_FLAG_OPEN_REPARSE_POINT keeps it that way.
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE | READ_CONTROL,
            FILE_SHARE_NONE,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateFileW returned a new open handle that nothing else owns; File takes it over.
    Ok(unsafe { File::from_raw_handle(handle as RawHandle) })
}

/// The security descriptor of a new secret file: owner = current user SID, protected DACL with
/// one FullControl entry for that SID. The descriptor points into the SID and DACL buffers, which
/// are heap allocations owned by this value, so moving the value keeps them valid.
struct PrivateSecurity {
    _sid: Sid,
    _dacl: Vec<u32>,
    descriptor: SECURITY_DESCRIPTOR,
}

impl PrivateSecurity {
    fn new() -> io::Result<Self> {
        let sid = Sid::current_user()?;
        let dacl = private_dacl(&sid)?;
        // SAFETY: the descriptor contains only integer and pointer fields and is initialized below.
        let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let sd: PSECURITY_DESCRIPTOR = (&raw mut descriptor).cast();
        // SAFETY: sd points to writable SECURITY_DESCRIPTOR storage in this frame.
        if unsafe { InitializeSecurityDescriptor(sd, SECURITY_DESCRIPTOR_REVISION) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: sd was initialized above; the SID is a heap buffer kept in the returned value.
        if unsafe { SetSecurityDescriptorOwner(sd, sid.as_psid(), 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: sd was initialized above; dacl is an initialized ACL in a heap buffer kept in
        // the returned value.
        if unsafe { SetSecurityDescriptorDacl(sd, 1, dacl.as_ptr().cast::<ACL>(), 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: sd was initialized above; only the DACL protection bit is changed.
        if unsafe { SetSecurityDescriptorControl(sd, SE_DACL_PROTECTED, SE_DACL_PROTECTED) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            _sid: sid,
            _dacl: dacl,
            descriptor,
        })
    }
}

/// The NUL-terminated wide path for a direct CreateFileW or MoveFileExW call, converted by the
/// rules std uses for its own calls. Otherwise a path deeper than MAX_PATH, or a verbatim name
/// ending in a dot, would fail or mean another file only there.
pub(crate) fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a NUL character",
        ));
    }
    let mut out = crate::windows_long_path::to_long_path(wide, full_path_name)?;
    out.push(0);
    Ok(out)
}

/// GetFullPathNameW: absolute, with `.` and `..` resolved and `/` turned into `\`. Neither the
/// argument nor the result has a terminating NUL.
fn full_path_name(path: &[u16]) -> io::Result<Vec<u16>> {
    let name: Vec<u16> = path.iter().copied().chain([0]).collect();
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: name is NUL terminated; buf is writable for the length passed; the file part
        // pointer is optional.
        let len = unsafe {
            GetFullPathNameW(
                name.as_ptr(),
                buf.len() as u32,
                buf.as_mut_ptr(),
                ptr::null_mut(),
            )
        } as usize;
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        // On success the length excludes the NUL; otherwise it is the size needed with the NUL.
        if len < buf.len() {
            buf.truncate(len);
            return Ok(buf);
        }
        buf.resize(len + 1, 0);
    }
}

/// A DACL with one allow entry (FullControl) for `sid`, in owned 4-byte aligned storage.
fn private_dacl(sid: &Sid) -> io::Result<Vec<u32>> {
    // SAFETY: sid holds a valid SID.
    let sid_len = unsafe { GetLengthSid(sid.as_psid()) } as usize;
    let size = size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>() + sid_len;
    let mut buf = vec![0u32; size.div_ceil(4)];
    let acl = buf.as_mut_ptr().cast::<ACL>();
    // SAFETY: acl points to writable, aligned storage of at least `size` bytes.
    if unsafe { InitializeAcl(acl, (buf.len() * 4) as u32, ACL_REVISION) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: acl was initialized above with room for exactly this entry; sid is valid.
    if unsafe { AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, sid.as_psid()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buf)
}

/// Check both kinds of creation against the directory ACL. The eventual write must still
/// handle sharing, read-only media, network errors and changes to the ACL.
pub fn can_create_children(path: &Path) -> io::Result<bool> {
    use windows_sys::Win32::{
        Security::{
            AccessCheck, DuplicateToken, GENERIC_MAPPING, PRIVILEGE_SET, SecurityImpersonation,
            TOKEN_DUPLICATE,
        },
        Storage::FileSystem::{
            FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ,
            FILE_GENERIC_WRITE,
        },
    };
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let descriptor = Descriptor::of(&file)?;
    let mut primary = ptr::null_mut();
    // SAFETY: GetCurrentProcess has no preconditions.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: the process handle is valid and primary is writable.
    if unsafe { OpenProcessToken(process, TOKEN_DUPLICATE | TOKEN_QUERY, &mut primary) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let primary = Token(primary);
    let mut client = ptr::null_mut();
    // SAFETY: the token is live and the output is owned by this call.
    if unsafe { DuplicateToken(primary.0, SecurityImpersonation, &mut client) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let client = Token(client);
    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };
    let mut privileges = std::mem::MaybeUninit::<PRIVILEGE_SET>::uninit();
    let mut length = size_of::<PRIVILEGE_SET>() as u32;
    let mut granted = 0;
    let mut allowed = 0;
    // SAFETY: the self-relative descriptor and impersonation token stay alive and all output
    // buffers have the indicated sizes. No privilege data is read back.
    let ok = unsafe {
        AccessCheck(
            descriptor.as_ptr(),
            client.0,
            FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY,
            &mapping,
            privileges.as_mut_ptr(),
            &mut length,
            &mut granted,
            &mut allowed,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(allowed != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_path::LocalPathExt as _;

    /// Given a file created with the folder's inherited permissions, When its security is
    /// checked, Then it is not private (its DACL is not protected). A directory opens without
    /// following and is not a regular file.
    #[test]
    fn an_inherited_dacl_is_not_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("plain");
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
