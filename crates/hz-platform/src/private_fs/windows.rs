//! Windows DACLs: private files and directories, the broad-access check, and
//! the grants a service installer gives its service account.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, GENERIC_ALL, GENERIC_READ, GENERIC_WRITE, HANDLE,
    LocalFree, WIN32_ERROR,
};
use windows_sys::Win32::Security::Authorization::{
    ACCESS_MODE, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE,
    SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW, SetNamedSecurityInfoW, SetSecurityInfo,
    TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_FLAGS, ACE_HEADER, ACL, CopySid, CreateWellKnownSid,
    DACL_SECURITY_INFORMATION, GetAce, GetLengthSid, GetSecurityDescriptorControl,
    GetTokenInformation, INHERIT_ONLY_ACE, INHERITED_ACE, InitializeSecurityDescriptor, IsValidSid,
    IsWellKnownSid, LookupAccountNameW, NO_INHERITANCE, OBJECT_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SID_NAME_USE, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    SetSecurityDescriptorControl, SetSecurityDescriptorDacl, TOKEN_QUERY, TOKEN_USER, TokenUser,
    UNPROTECTED_DACL_SECURITY_INFORMATION, WELL_KNOWN_SID_TYPE, WinAnonymousSid,
    WinAuthenticatedUserSid, WinBuiltinAdministratorsSid, WinBuiltinGuestsSid, WinBuiltinUsersSid,
    WinLocalSystemSid, WinWorldSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, DELETE, FILE_ALL_ACCESS, FILE_APPEND_DATA, FILE_GENERIC_EXECUTE,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_READ_DATA, FILE_WRITE_DATA, READ_CONTROL,
    REPLACEFILE_WRITE_THROUGH, ReplaceFileW, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::SystemServices::SECURITY_DESCRIPTOR_REVISION;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{BroadAccess, Readers};

/// Access for creating a private file: write it and replace its DACL.
const CREATE_ACCESS: u32 = GENERIC_WRITE | WRITE_DAC | READ_CONTROL;

/// `ACCESS_ALLOWED_ACE_TYPE` (winnt.h).
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

/// `SECURITY_MAX_SID_SIZE` (winnt.h).
const MAX_SID_SIZE: usize = 68;

/// Groups whose access makes a path "broadly" accessible.
const BROAD_GROUPS: [WELL_KNOWN_SID_TYPE; 5] = [
    WinWorldSid,
    WinAuthenticatedUserSid,
    WinBuiltinUsersSid,
    WinBuiltinGuestsSid,
    WinAnonymousSid,
];

const READ_MASK: u32 = FILE_READ_DATA | GENERIC_READ | GENERIC_ALL;
const WRITE_MASK: u32 = FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | GENERIC_WRITE
    | GENERIC_ALL
    | WRITE_DAC
    | WRITE_OWNER
    | DELETE;

fn win32(status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Memory returned by the security APIs (freed with `LocalFree`).
struct LocalMemory(*mut c_void);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: allocated by SetEntriesInAclW / GetNamedSecurityInfoW,
            // freed exactly once.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// A security identifier owned by this process.
#[derive(Clone)]
pub struct Sid {
    // u32 elements: a SID's sub-authorities need 4-byte alignment.
    buffer: Vec<u32>,
    len: usize,
}

impl PartialEq for Sid {
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Eq for Sid {}

impl std::fmt::Debug for Sid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sid({} bytes)", self.len)
    }
}

impl Sid {
    /// Copies the SID at `psid`.
    fn copy_from(psid: PSID) -> io::Result<Self> {
        // SAFETY: callers pass a SID pointer returned by a security API.
        if unsafe { IsValidSid(psid) } == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid SID"));
        }
        // SAFETY: `psid` is a valid SID.
        let len = unsafe { GetLengthSid(psid) };
        let mut buffer = vec![0u32; (len as usize).div_ceil(4)];
        // SAFETY: `buffer` holds at least `len` bytes.
        if unsafe { CopySid(len, buffer.as_mut_ptr().cast(), psid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            buffer,
            len: len as usize,
        })
    }

    /// The account the current process runs as.
    pub fn current_user() -> io::Result<Self> {
        let mut raw: HANDLE = ptr::null_mut();
        // SAFETY: the pseudo-handle of the current process; `raw` receives a
        // new token handle that `OwnedHandle` closes.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a valid handle we own.
        let token = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut len = 0u32;
        // SAFETY: a size query with a null buffer (fails with the needed size).
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                ptr::null_mut(),
                0,
                &mut len,
            )
        };
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        // u64 elements: TOKEN_USER holds a pointer and needs 8-byte alignment.
        let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: `buffer` is at least `len` bytes and suitably aligned.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast(),
                len,
                &mut len,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: GetTokenInformation(TokenUser) filled the buffer with a
        // TOKEN_USER whose SID points into the same buffer.
        let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        Self::copy_from(sid)
    }

    /// `NT AUTHORITY\SYSTEM`.
    pub fn local_system() -> io::Result<Self> {
        Self::well_known(WinLocalSystemSid)
    }

    /// `BUILTIN\Administrators`.
    pub fn administrators() -> io::Result<Self> {
        Self::well_known(WinBuiltinAdministratorsSid)
    }

    fn well_known(kind: WELL_KNOWN_SID_TYPE) -> io::Result<Self> {
        let mut buffer = vec![0u32; MAX_SID_SIZE.div_ceil(4)];
        let mut len = (buffer.len() * 4) as u32;
        // SAFETY: `buffer` holds `len` bytes; no domain SID is needed for
        // these well-known SIDs.
        if unsafe {
            CreateWellKnownSid(kind, ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut len)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            buffer,
            len: len as usize,
        })
    }

    /// The SID of an account name such as `NT SERVICE\hz-server`.
    pub fn lookup(account: &str) -> io::Result<Self> {
        let name: Vec<u16> = account.encode_utf16().chain(Some(0)).collect();
        let mut sid_len = 0u32;
        let mut domain_len = 0u32;
        let mut kind: SID_NAME_USE = 0;
        // SAFETY: a size query (fails with ERROR_INSUFFICIENT_BUFFER).
        let ok = unsafe {
            LookupAccountNameW(
                ptr::null(),
                name.as_ptr(),
                ptr::null_mut(),
                &mut sid_len,
                ptr::null_mut(),
                &mut domain_len,
                &mut kind,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
                return Err(error);
            }
        }
        let mut buffer = vec![0u32; (sid_len as usize).div_ceil(4).max(1)];
        let mut domain = vec![0u16; (domain_len as usize).max(1)];
        // SAFETY: both buffers have the sizes the first call asked for.
        let ok = unsafe {
            LookupAccountNameW(
                ptr::null(),
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut sid_len,
                domain.as_mut_ptr(),
                &mut domain_len,
                &mut kind,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            buffer,
            len: sid_len as usize,
        })
    }

    fn as_psid(&self) -> PSID {
        self.buffer.as_ptr().cast_mut().cast()
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `buffer` owns at least `len` initialized bytes.
        unsafe { std::slice::from_raw_parts(self.buffer.as_ptr().cast(), self.len) }
    }

    fn is_broad(&self) -> bool {
        BROAD_GROUPS
            .iter()
            // SAFETY: `self` is a valid SID.
            .any(|&group| unsafe { IsWellKnownSid(self.as_psid(), group) } != 0)
    }
}

/// File access rights, matching the `icacls` simple rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// `R`
    Read,
    /// `RX`
    ReadExecute,
    /// `M`: read, write, execute and delete.
    Modify,
    /// `F`
    Full,
}

impl Access {
    pub const fn mask(self) -> u32 {
        match self {
            Access::Read => FILE_GENERIC_READ,
            Access::ReadExecute => FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            Access::Modify => {
                FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE
            }
            Access::Full => FILE_ALL_ACCESS,
        }
    }
}

/// One allow entry: `inherit` makes it apply to everything below a
/// directory (`(OI)(CI)` in `icacls` terms).
#[derive(Debug, Clone, Copy)]
pub struct Grant<'a> {
    pub sid: &'a Sid,
    pub access: Access,
    pub inherit: bool,
}

fn new_acl(
    grants: &[Grant<'_>],
    mode: ACCESS_MODE,
    existing: *const ACL,
) -> io::Result<LocalMemory> {
    let entries: Vec<EXPLICIT_ACCESS_W> = grants
        .iter()
        .map(|grant| EXPLICIT_ACCESS_W {
            grfAccessPermissions: grant.access.mask(),
            grfAccessMode: mode,
            grfInheritance: if grant.inherit {
                SUB_CONTAINERS_AND_OBJECTS_INHERIT
            } else {
                NO_INHERITANCE
            },
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: grant.sid.as_psid().cast(),
            },
        })
        .collect();
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: the entries' SIDs live in `grants` for this call; `acl`
    // receives a new LocalAlloc'ed ACL.
    win32(unsafe { SetEntriesInAclW(entries.len() as u32, entries.as_ptr(), existing, &mut acl) })?;
    Ok(LocalMemory(acl.cast()))
}

/// The SIDs that a private path grants full control to.
fn private_sids(readers: Readers) -> io::Result<Vec<Sid>> {
    let mut sids = vec![Sid::current_user()?];
    if readers == Readers::OwnerAndAdministrators {
        for sid in [Sid::local_system()?, Sid::administrators()?] {
            if !sids.contains(&sid) {
                sids.push(sid);
            }
        }
    }
    Ok(sids)
}

fn full_control(sids: &[Sid], inherit: bool) -> Vec<Grant<'_>> {
    sids.iter()
        .map(|sid| Grant {
            sid,
            access: Access::Full,
            inherit,
        })
        .collect()
}

pub(super) fn create_private_file(path: &Path, readers: Readers) -> io::Result<File> {
    let sids = private_sids(readers)?;
    let acl = new_acl(&full_control(&sids, false), SET_ACCESS, ptr::null())?;
    // Exclusive until the private DACL is set: nobody can open the file (and
    // keep a handle) while it still carries the inherited ACL.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .access_mode(CREATE_ACCESS)
        .open(path)?;
    // SAFETY: the handle is open with WRITE_DAC and `acl` is a valid ACL.
    let set = win32(unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl.0.cast(),
            ptr::null(),
        )
    });
    if let Err(error) = set {
        drop(file);
        // Never leave a file with the inherited ACL behind.
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}

pub(super) fn create_private_dir(path: &Path, readers: Readers) -> io::Result<()> {
    let sids = private_sids(readers)?;
    create_dir_with_dacl(path, &full_control(&sids, true))
}

/// Creates the directory `path` (its parent must exist) with a protected DACL
/// made of `grants`, set atomically at creation.
pub fn create_dir_with_dacl(path: &Path, grants: &[Grant<'_>]) -> io::Result<()> {
    let acl = new_acl(grants, SET_ACCESS, ptr::null())?;
    // SAFETY: zero is a valid bit pattern for SECURITY_DESCRIPTOR, which
    // InitializeSecurityDescriptor then sets up.
    let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let sd: PSECURITY_DESCRIPTOR = (&raw mut descriptor).cast();
    // SAFETY: `sd` points to a SECURITY_DESCRIPTOR that outlives every use
    // below; `acl` stays alive until CreateDirectoryW returns.
    unsafe {
        if InitializeSecurityDescriptor(sd, SECURITY_DESCRIPTOR_REVISION) == 0
            || SetSecurityDescriptorDacl(sd, 1, acl.0.cast(), 0) == 0
            || SetSecurityDescriptorControl(sd, SE_DACL_PROTECTED, SE_DACL_PROTECTED) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let name = wide(path);
    // SAFETY: `name` is NUL-terminated and `attributes` is valid.
    if unsafe { CreateDirectoryW(name.as_ptr(), &attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Swaps `replacement` in for `replaced` with `ReplaceFileW`: the file keeps
/// its name, DACL, owner and attributes and gets the replacement's data;
/// `replacement` is gone afterwards. No backup file is kept.
pub fn replace_file(replaced: &Path, replacement: &Path) -> io::Result<()> {
    let replaced = wide(replaced);
    let replacement = wide(replacement);
    // SAFETY: both names are NUL-terminated; no backup name, no reserved
    // pointers.
    let ok = unsafe {
        ReplaceFileW(
            replaced.as_ptr(),
            replacement.as_ptr(),
            ptr::null(),
            REPLACEFILE_WRITE_THROUGH,
            ptr::null(),
            ptr::null(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Replaces the DACL of `path` with a protected one made of `grants`.
pub fn set_protected_dacl(path: &Path, grants: &[Grant<'_>]) -> io::Result<()> {
    let acl = new_acl(grants, SET_ACCESS, ptr::null())?;
    set_named_dacl(
        path,
        acl.0.cast(),
        DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
    )
}

/// Adds `grants` to the DACL of `path`, keeping its other entries and
/// whether it inherits from its parent.
pub fn grant(path: &Path, grants: &[Grant<'_>]) -> io::Result<()> {
    let current = NamedDacl::read(path)?;
    let protection = if current.protected()? {
        PROTECTED_DACL_SECURITY_INFORMATION
    } else {
        UNPROTECTED_DACL_SECURITY_INFORMATION
    };
    let acl = new_acl(grants, GRANT_ACCESS, current.dacl)?;
    set_named_dacl(path, acl.0.cast(), DACL_SECURITY_INFORMATION | protection)
}

fn set_named_dacl(
    path: &Path,
    acl: *const ACL,
    info: OBJECT_SECURITY_INFORMATION,
) -> io::Result<()> {
    let name = wide(path);
    // SAFETY: `name` is NUL-terminated and `acl` is a valid ACL.
    win32(unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            info,
            ptr::null_mut(),
            ptr::null_mut(),
            acl,
            ptr::null(),
        )
    })
}

/// The DACL of a path (it points into `_descriptor`).
struct NamedDacl {
    dacl: *const ACL,
    descriptor: LocalMemory,
}

impl NamedDacl {
    fn read(path: &Path) -> io::Result<Self> {
        let name = wide(path);
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `name` is NUL-terminated; the out pointers are valid.
        win32(unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut descriptor,
            )
        })?;
        Ok(Self {
            dacl,
            descriptor: LocalMemory(descriptor),
        })
    }

    fn protected(&self) -> io::Result<bool> {
        let mut control = 0u16;
        let mut revision = 0u32;
        // SAFETY: `descriptor` is a valid security descriptor.
        if unsafe { GetSecurityDescriptorControl(self.descriptor.0, &mut control, &mut revision) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(control & SE_DACL_PROTECTED != 0)
    }
}

/// An allow entry of a DACL.
#[derive(Debug, Clone)]
pub struct AllowedAce {
    pub sid: Sid,
    pub mask: u32,
    pub inherited: bool,
}

/// The allow entries that apply to `path` itself (inherit-only entries,
/// which only apply to children, are skipped). `None` for a NULL DACL,
/// which grants everyone full access.
pub fn allowed_aces(path: &Path) -> io::Result<Option<Vec<AllowedAce>>> {
    let named = NamedDacl::read(path)?;
    if named.dacl.is_null() {
        return Ok(None);
    }
    let dacl = named.dacl;
    // SAFETY: `dacl` is a valid ACL inside `named.descriptor`.
    let count = unsafe { (*dacl).AceCount };
    let mut aces = Vec::new();
    for index in 0..u32::from(count) {
        let mut ace: *mut c_void = ptr::null_mut();
        // SAFETY: `index < AceCount`; `ace` receives a pointer into the ACL.
        if unsafe { GetAce(dacl, index, &mut ace) } == 0 || ace.is_null() {
            continue;
        }
        // SAFETY: every ACE starts with an ACE_HEADER.
        let header = unsafe { *ace.cast::<ACE_HEADER>() };
        let flags = ACE_FLAGS::from(header.AceFlags);
        if header.AceType != ACCESS_ALLOWED_ACE_TYPE || flags & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        let allowed = ace.cast::<ACCESS_ALLOWED_ACE>();
        // SAFETY: an ACCESS_ALLOWED_ACE; its SID starts at `SidStart`.
        let (mask, sid) = unsafe { ((*allowed).Mask, (&raw mut (*allowed).SidStart).cast()) };
        aces.push(AllowedAce {
            sid: Sid::copy_from(sid)?,
            mask,
            inherited: flags & INHERITED_ACE != 0,
        });
    }
    Ok(Some(aces))
}

pub(super) fn broad_access(path: &Path) -> io::Result<BroadAccess> {
    let Some(aces) = allowed_aces(path)? else {
        return Ok(BroadAccess {
            read: true,
            write: true,
        });
    };
    let mut access = BroadAccess::default();
    for ace in aces.iter().filter(|ace| ace.sid.is_broad()) {
        access.read |= ace.mask & READ_MASK != 0;
        access.write |= ace.mask & WRITE_MASK != 0;
    }
    Ok(access)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_known_and_looked_up_sids() {
        let admins = Sid::administrators().unwrap();
        assert_eq!(admins, Sid::administrators().unwrap());
        assert_ne!(admins, Sid::local_system().unwrap());
        assert!(!admins.is_broad());
        assert!(Sid::well_known(WinBuiltinUsersSid).unwrap().is_broad());
        // "NT SERVICE" is not localized, and TrustedInstaller exists everywhere.
        let trusted = Sid::lookup(r"NT SERVICE\TrustedInstaller").unwrap();
        assert_ne!(trusted, admins);
        assert!(Sid::lookup(r"NT SERVICE\hz-no-such-service-46").is_err());
        assert!(!Sid::current_user().unwrap().is_broad());
    }

    #[test]
    fn directory_grants_are_protected_and_merged() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("data");
        let me = Sid::current_user().unwrap();
        let admins = Sid::administrators().unwrap();
        create_dir_with_dacl(
            &dir,
            &[
                Grant {
                    sid: &admins,
                    access: Access::Full,
                    inherit: true,
                },
                Grant {
                    sid: &me,
                    access: Access::Modify,
                    inherit: true,
                },
            ],
        )
        .unwrap();
        let aces = allowed_aces(&dir).unwrap().unwrap();
        assert!(aces.iter().all(|ace| !ace.inherited), "protected: {aces:?}");
        assert!(
            aces.iter()
                .any(|a| a.sid == me && a.mask == Access::Modify.mask())
        );

        let trusted = Sid::lookup(r"NT SERVICE\TrustedInstaller").unwrap();
        grant(
            &dir,
            &[Grant {
                sid: &trusted,
                access: Access::Read,
                inherit: true,
            }],
        )
        .unwrap();
        let aces = allowed_aces(&dir).unwrap().unwrap();
        assert!(aces.iter().all(|ace| !ace.inherited), "still protected");
        assert!(aces.iter().any(|a| a.sid == trusted));
        assert!(
            aces.iter().any(|a| a.sid == admins),
            "kept the other entries"
        );

        // Children inherit the directory's entries.
        let child = dir.join("file");
        std::fs::write(&child, b"x").unwrap();
        let child_aces = allowed_aces(&child).unwrap().unwrap();
        assert!(child_aces.iter().any(|a| a.sid == trusted && a.inherited));
        assert_eq!(broad_access(&child).unwrap(), BroadAccess::default());

        // Replacing the DACL drops the merged entry.
        set_protected_dacl(
            &child,
            &[Grant {
                sid: &me,
                access: Access::Full,
                inherit: false,
            }],
        )
        .unwrap();
        let child_aces = allowed_aces(&child).unwrap().unwrap();
        assert_eq!(child_aces.len(), 1);
        assert_eq!(child_aces[0].sid, me);
    }
}
