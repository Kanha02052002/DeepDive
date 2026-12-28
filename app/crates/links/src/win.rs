//! The few Windows calls that keep the pipe and the token file to the current user.

use std::{io, path::Path, path::PathBuf};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{CloseHandle, LocalFree, GENERIC_WRITE, HANDLE, HLOCAL},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
                SDDL_REVISION_1, SE_KERNEL_OBJECT,
            },
            Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
            GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
            TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{CreateFileW, WriteFile, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE},
        System::Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

/// Closes the handle when dropped.
pub struct Owned(pub HANDLE);
// A Windows handle may be used from any thread.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn sid_text(sid: PSID) -> io::Result<String> {
    unsafe {
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(sid, &mut text)?;
        let out = text.to_string().map_err(io::Error::other);
        let _ = LocalFree(HLOCAL(text.0.cast()));
        out
    }
}

pub fn my_sid() -> io::Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let token = Owned(token);
        // Aligned for TOKEN_USER; a SID is at most 68 bytes.
        let mut room = [0u64; 32];
        let mut used = 0;
        GetTokenInformation(token.0, TokenUser, Some(room.as_mut_ptr().cast()), 256, &mut used)?;
        sid_text((*room.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// Permissions that name the current user and no one else, and inherit nothing.
pub struct OnlyMe(PSECURITY_DESCRIPTOR);

impl OnlyMe {
    pub fn new() -> io::Result<Self> {
        let sid = my_sid()?;
        let mut out = PSECURITY_DESCRIPTOR::default();
        // The owner is set too: for an elevated program it would otherwise be the Administrators group.
        let text = HSTRING::from(format!("O:{sid}D:P(A;;GA;;;{sid})"));
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&text, SDDL_REVISION_1, &mut out, None)? };
        Ok(Self(out))
    }

    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0 .0,
            bInheritHandle: false.into(),
        }
    }
}
impl Drop for OnlyMe {
    fn drop(&mut self) {
        let _ = unsafe { LocalFree(HLOCAL(self.0 .0)) };
    }
}

/// Who owns an open pipe.
pub fn owner(handle: HANDLE) -> io::Result<String> {
    unsafe {
        let (mut sid, mut all) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
        GetSecurityInfo(handle, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut sid), None, None, None, Some(&mut all))
            .ok()?;
        let out = sid_text(sid);
        let _ = LocalFree(HLOCAL(all.0));
        out
    }
}

/// The program file a process was started from.
pub fn program(pid: u32) -> io::Result<PathBuf> {
    unsafe {
        let process = Owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        let mut room = vec![0u16; 32768];
        let mut len = room.len() as u32;
        QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, PWSTR(room.as_mut_ptr()), &mut len)?;
        Ok(HSTRING::from_wide(&room[..len as usize])?.to_os_string().into())
    }
}

/// 32 random bytes as text.
pub fn secret() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Replaces `path` with a file only the current user can open. It never exists with wider permissions.
pub fn write_private(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temp = path.with_extension("new");
    match std::fs::remove_file(&temp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let me = OnlyMe::new()?;
    unsafe {
        let file = Owned(CreateFileW(
            &HSTRING::from(temp.as_path()),
            GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            Some(&me.attributes()),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )?);
        let mut wrote = 0;
        WriteFile(file.0, Some(text.as_bytes()), Some(&mut wrote), None)?;
        if wrote as usize != text.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
    }
    std::fs::rename(temp, path)
}
