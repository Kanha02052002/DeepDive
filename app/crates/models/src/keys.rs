//! API keys, in one encrypted file: `%LOCALAPPDATA%\DeepDive\keys.dat`. Windows encrypts it for this account on this
//! computer (DPAPI), so a copy of it is of no use anywhere else. Keys can be saved, removed and looked for, but nothing
//! outside this crate can read one back.
//!
//! Earlier versions kept them in Windows Credential Manager. A key that is still there moves here when DeepDive starts, or when it is first needed.

use deepdive_types::ModelError;
use std::{
    collections::BTreeMap,
    ffi::c_void,
    fmt, fs,
    path::PathBuf,
    ptr::null_mut,
    sync::{Mutex, MutexGuard},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL},
        Security::{Credentials::*, Cryptography::*},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

/// A key in memory. Printing it for debugging shows only that it is one.
#[doc(hidden)]
pub struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "(key)")
    }
}

impl Secret {
    pub(crate) fn new(text: String) -> Self {
        Self(text)
    }
    pub(crate) fn text(&self) -> &str {
        &self.0
    }
    /// True when `text` holds the start of the key or any four signs of its secret part in a row: services like to show
    /// how a key starts and ends.
    pub(crate) fn seen_in(&self, text: &str) -> bool {
        let plain = |t: &str| t.split_whitespace().collect::<String>().to_lowercase();
        let (text, key) = (plain(text), plain(&self.0));
        // The same in everybody's key, and parts of it are in ordinary words: "r-v1" is in "decider-v1.3".
        let public = ["sk-or-v1-", "sk-proj-", "sk-svcacct-", "sk-ant-api03-"].into_iter().find(|p| key.starts_with(p)).map_or(0, str::len);
        let (start, secret) = (&key.as_bytes()[..key.len().min(4)], &key.as_bytes()[public..]);
        let has = |part: &[u8]| !part.is_empty() && text.as_bytes().windows(part.len()).any(|t| t == part);
        has(start) || secret.windows(secret.len().clamp(1, 4)).any(has)
    }
}

type Keys = BTreeMap<String, String>;

/// Says what the file is, and which form of it.
const HEAD: &[u8] = b"DeepDive keys 1\n";
/// Not a secret: it only keeps other programs from opening the file by mistake.
const SALT: &[u8] = b"DeepDive/keys.dat";

fn place() -> PathBuf {
    #[cfg(test)]
    return std::env::temp_dir().join(format!("deepdive-test-keys-{}", std::process::id())).join("keys.dat");
    #[cfg(not(test))]
    match std::env::var_os("DEEPDIVE_HOME") {
        Some(home) => PathBuf::from(home).join("keys.dat"),
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("DeepDive\\keys.dat"),
    }
}

/// One change at a time, also between the island and the command line.
struct Alone(#[allow(dead_code)] MutexGuard<'static, ()>, HANDLE);

fn alone() -> Alone {
    static LOCK: Mutex<()> = Mutex::new(());
    let here = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let all = unsafe { CreateMutexW(None, false, w!("Local\\DeepDiveKeys")) }.unwrap_or_default();
    if !all.is_invalid() {
        unsafe { WaitForSingleObject(all, 5000) };
    }
    Alone(here, all)
}

impl Drop for Alone {
    fn drop(&mut self) {
        if !self.1.is_invalid() {
            unsafe {
                let _ = ReleaseMutex(self.1);
                let _ = CloseHandle(self.1);
            }
        }
    }
}

fn crypt(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
    let (from, salt, mut to) = (blob(data), blob(SALT), CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() });
    unsafe {
        match lock {
            true => CryptProtectData(&from, PCWSTR::null(), Some(&salt), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to),
            false => CryptUnprotectData(&from, None, Some(&salt), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to),
        }
        .ok()?;
        let out = std::slice::from_raw_parts_mut(to.pbData, to.cbData as usize);
        let copy = out.to_vec();
        wipe(out);
        LocalFree(HLOCAL(to.pbData as *mut c_void));
        Some(copy)
    }
}

/// Overwrites it in a way that is not optimised away.
fn wipe(b: &mut [u8]) {
    b.iter_mut().for_each(|x| unsafe { std::ptr::write_volatile(x, 0) });
}

/// Nothing when there is a file that cannot be opened: from another account or computer, or damaged.
fn all() -> Option<Keys> {
    let Ok(file) = fs::read(place()) else { return Some(Keys::new()) };
    let mut plain = crypt(file.strip_prefix(HEAD)?, false)?;
    let keys = serde_json::from_slice(&plain).ok();
    wipe(&mut plain);
    keys
}

fn keep(keys: &Keys) -> Result<(), String> {
    let place = place();
    let mut plain = serde_json::to_vec(keys).map_err(|e| e.to_string())?;
    let locked = crypt(&plain, true);
    wipe(&mut plain);
    let locked = locked.ok_or("Windows could not encrypt it")?;
    let write = || {
        fs::create_dir_all(place.parent().unwrap())?;
        // Written beside it and then put in its place, so that a power cut leaves the old file or the new one.
        let next = place.with_extension("new");
        fs::write(&next, [HEAD, &locked].concat())?;
        fs::File::options().write(true).open(&next)?.sync_all()?;
        fs::rename(&next, &place)
    };
    write().map_err(|e: std::io::Error| e.to_string())
}

fn fine(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control)
}

/// It becomes part of a header, so a line break could add headers of its own.
fn like_a_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 2048 && s.chars().all(|c| c.is_ascii_graphic())
}

/// Saves or replaces a key. Spaces around it, common when pasting, are dropped.
pub fn save(name: &str, secret: &str) -> Result<(), ModelError> {
    if !fine(name) {
        return Err(ModelError::Key("give the key a short name".into()));
    }
    let secret = secret.trim();
    if !like_a_key(secret) {
        return Err(ModelError::Key("that does not look like a key: it must be one word of plain letters, digits and signs".into()));
    }
    let _alone = alone();
    put(name, secret).map_err(|e| ModelError::Key(format!("the key could not be saved: {e}")))?;
    old::delete(name);
    Ok(())
}

fn put(name: &str, secret: &str) -> Result<(), String> {
    let mut keys = all().unwrap_or_else(|| {
        // Nobody can open it any more, but it is not ours to throw away.
        let _ = fs::rename(place(), place().with_extension("unreadable"));
        Keys::new()
    });
    keys.insert(name.into(), secret.into());
    keep(&keys)?;
    if all().is_some_and(|k| k.get(name).is_some_and(|k| k == secret)) { Ok(()) } else { Err("it was not kept; try again".into()) }
}

/// Fine when there is no such key.
pub fn delete(name: &str) -> Result<(), ModelError> {
    if !fine(name) {
        return Ok(());
    }
    let _alone = alone();
    old::delete(name);
    let failed = |e: String| ModelError::Key(format!("the key could not be removed: {e}"));
    let Some(mut keys) = all() else { return Ok(()) };
    if keys.remove(name).is_some() {
        keep(&keys).map_err(failed)?;
    }
    if old::read(name).is_some() { Err(failed("Windows Credential Manager still has it".into())) } else { Ok(()) }
}

pub fn exists(name: &str) -> bool {
    read(name).is_some()
}

pub(crate) fn read(name: &str) -> Option<Secret> {
    if !fine(name) {
        return None;
    }
    let _alone = alone();
    if let Some(k) = all().and_then(|mut k| k.remove(name)).filter(|k| like_a_key(k)) {
        return Some(Secret(k));
    }
    let k = old::read(name).filter(|k| like_a_key(k))?;
    // Removed there only once it is safely here.
    if put(name, &k).is_ok() {
        old::delete(name);
    }
    Some(Secret(k))
}

/// Windows Credential Manager, where earlier versions kept them as "DeepDive/<name>".
mod old {
    use super::*;

    fn target(name: &str) -> HSTRING {
        HSTRING::from(format!("DeepDive/{name}"))
    }

    pub fn delete(name: &str) {
        let _ = unsafe { CredDeleteW(&target(name), CRED_TYPE_GENERIC, 0) };
    }

    pub fn read(name: &str) -> Option<String> {
        let mut found: *mut CREDENTIALW = null_mut();
        unsafe {
            CredReadW(&target(name), CRED_TYPE_GENERIC, 0, &mut found).ok()?;
            let c = &*found;
            let bytes = if c.CredentialBlobSize == 0 { &[][..] } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) };
            let text = String::from_utf8(bytes.to_vec()).ok();
            CredFree(found as *const _);
            text
        }
    }

    #[cfg(test)]
    pub fn save(name: &str, secret: &str) {
        use windows::{core::PWSTR, Win32::Foundation::FILETIME};
        let mut target: Vec<u16> = target(name).as_wide().iter().copied().chain([0]).collect();
        let mut blob = secret.as_bytes().to_vec();
        let c = CREDENTIALW {
            Flags: CRED_FLAGS(0), Type: CRED_TYPE_GENERIC, TargetName: PWSTR(target.as_mut_ptr()), Comment: PWSTR::null(), LastWritten: FILETIME::default(),
            CredentialBlobSize: blob.len() as u32, CredentialBlob: blob.as_mut_ptr(), Persist: CRED_PERSIST_LOCAL_MACHINE, AttributeCount: 0, Attributes: null_mut(),
            TargetAlias: PWSTR::null(), UserName: PWSTR::null(),
        };
        unsafe { CredWriteW(&c, 0) }.unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(what: &str) -> String {
        format!("test-{}-{what}", std::process::id())
    }

    #[test]
    fn save_look_and_remove() {
        let name = name("keys");
        assert!(!exists(&name));
        for bad in ["", "  ", "two words", "line\nbreak", "sk-\u{e9}"] {
            let e = save(&name, bad).unwrap_err();
            assert!(bad.trim().is_empty() || !format!("{e} {e:?}").contains(bad));
        }
        save(&name, "  not-a-real-key-1 \n").unwrap();
        assert_eq!(read(&name).unwrap().text(), "not-a-real-key-1");
        assert_eq!(format!("{:?}", read(&name).unwrap()), "(key)");
        save(&name, "not-a-real-key-2").unwrap();
        assert_eq!(read(&name).unwrap().text(), "not-a-real-key-2");
        // Neither the key nor what it is for can be read in the file.
        let file = String::from_utf8_lossy(&fs::read(place()).unwrap()).into_owned();
        assert!(file.starts_with("DeepDive keys 1\n") && !file.contains("not-a-real") && !file.contains(&name));
        delete(&name).unwrap();
        assert!(!exists(&name));
        delete(&name).unwrap();
        assert!(!exists("") && !exists("a\nb"));
    }

    #[test]
    fn a_key_from_an_earlier_version_moves_here() {
        let name = name("moves");
        old::save(&name, "not-a-real-key-3");
        assert_eq!(read(&name).unwrap().text(), "not-a-real-key-3");
        assert!(old::read(&name).is_none(), "it is still in the old place");
        assert_eq!(read(&name).unwrap().text(), "not-a-real-key-3");
        delete(&name).unwrap();
        // Removing also counts for one that never moved.
        old::save(&name, "not-a-real-key-4");
        delete(&name).unwrap();
        assert!(!exists(&name) && old::read(&name).is_none());
    }

    #[test]
    fn what_is_locked_opens_only_whole() {
        let locked = crypt(b"text", true).unwrap();
        assert_eq!(crypt(&locked, false).unwrap(), b"text");
        let mut broken = locked.clone();
        *broken.last_mut().unwrap() ^= 1;
        assert!(crypt(&broken, false).is_none() && crypt(b"", false).is_none());
    }

    #[test]
    fn several_at_once() {
        std::thread::scope(|s| {
            for i in 0..6 {
                s.spawn(move || {
                    let name = name(&format!("many{i}"));
                    for _ in 0..15 {
                        save(&name, "not-a-real-key").unwrap();
                        assert!(exists(&name));
                        delete(&name).unwrap();
                        assert!(!exists(&name));
                    }
                });
            }
        });
    }
}
