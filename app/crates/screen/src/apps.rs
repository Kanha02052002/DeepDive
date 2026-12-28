//! The apps in the Start menu, and starting them.

use deepdive_types::{safe_address, safe_file, ScreenError, Way};
use std::{sync::mpsc, time::Duration};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Media::Audio::{eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator},
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    /// What Windows calls it: an app id, never something the model or the person typed.
    pub id: String,
}

/// The process that a launch started, when Windows says which one.
pub struct Started(pub HANDLE);
unsafe impl Send for Started {}
impl Drop for Started {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// The Windows shell wants a single-threaded apartment and can take its time, so it gets a thread of its own.
fn shell<T: Send + 'static>(ms: u64, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok() {
                let r = f();
                CoFreeUnusedLibrariesEx(0, 0);
                CoUninitialize();
                let _ = tx.send(r);
            }
        })
        .ok()?;
    rx.recv_timeout(Duration::from_millis(ms)).ok()
}

pub fn list() -> Vec<App> {
    shell(15_000, || unsafe {
        let mut out: Vec<App> = Vec::new();
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) else { return out };
        let Ok(all) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        let text = |i: &IShellItem, n| {
            let p = i.GetDisplayName(n).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        };
        loop {
            let mut one = [None];
            if all.Next(&mut one, None).is_err() {
                break;
            }
            let [Some(i)] = one else { break };
            if let (Some(name), Some(id)) = (text(&i, SIGDN_NORMALDISPLAY), text(&i, SIGDN_PARENTRELATIVEPARSING)) {
                out.push(App { name, id });
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    })
    .unwrap_or_default()
}

/// The app that `name` means: the exact name, or the only one that contains it.
pub fn find<'a>(apps: &'a [App], name: &str) -> Result<&'a App, ScreenError> {
    let want = name.trim().to_lowercase();
    if let Some(a) = apps.iter().find(|a| a.name.to_lowercase() == want) {
        return Ok(a);
    }
    let close: Vec<&App> = apps.iter().filter(|a| !want.is_empty() && a.name.to_lowercase().contains(&want)).collect();
    match close[..] {
        [one] => Ok(one),
        [] => Err(ScreenError::Failed("no app with that name is in the Start menu".into())),
        _ => Err(ScreenError::Failed("several apps have that name".into())),
    }
}

pub fn launch(app: &App, way: Way) -> Result<Started, ScreenError> {
    execute(format!("shell:AppsFolder\\{}", app.id), way, "the app")
}

/// Hands a website, folder or settings page to Windows. Checked here as well, whatever the caller did.
pub fn go(to: &str, way: Way) -> Result<(), ScreenError> {
    if !safe_address(to) {
        return Err(ScreenError::Refused("that is not a website, a known folder or a settings page".into()));
    }
    execute(to.to_string(), way, "it").map(drop)
}

/// Opens a document or a picture in its usual program. Checked here as well, whatever the caller did.
pub fn open_file(path: &str, way: Way) -> Result<(), ScreenError> {
    if !safe_file(path) {
        return Err(ScreenError::Refused("this kind of file could run something, so it is only shown in its folder".into()));
    }
    crate::files::there(path)?;
    execute(path.to_string(), way, "the file").map(drop)
}

/// Shows a file or folder, selected, in File Explorer.
pub fn reveal(path: &str) -> Result<(), ScreenError> {
    crate::files::there(path)?;
    let path = HSTRING::from(path);
    let done = shell(10_000, move || unsafe {
        let mut item = std::ptr::null_mut();
        SHParseDisplayName(&path, None, &mut item, 0, None)?;
        let r = SHOpenFolderAndSelectItems(item, None, 0);
        CoTaskMemFree(Some(item as _));
        r
    });
    match done {
        Some(Ok(())) => Ok(()),
        Some(Err(e)) => Err(ScreenError::Failed(format!("the folder could not be shown ({:#010x})", e.code().0))),
        None => Err(ScreenError::Unknown("Windows is taking long to show the folder".into())),
    }
}

/// Sets the volume or the mute of the speakers in use. Raising it from nothing also turns the sound on.
pub fn sound(percent: Option<u32>, mute: Option<bool>) -> Result<(), ScreenError> {
    let done = shell(3000, move || unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let v: IAudioEndpointVolume = all.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        if let Some(p) = percent {
            v.SetMasterVolumeLevelScalar(p.min(100) as f32 / 100.0, std::ptr::null())?;
        }
        if let Some(m) = mute.or(percent.filter(|p| *p > 0).map(|_| false)) {
            v.SetMute(m, std::ptr::null())?;
        }
        windows::core::Result::Ok(())
    });
    match done {
        Some(Ok(())) => Ok(()),
        Some(Err(e)) => Err(ScreenError::Failed(format!("the sound could not be changed ({:#010x})", e.code().0))),
        None => Err(ScreenError::Unknown("Windows is taking long to change the sound".into())),
    }
}

fn execute(file: String, way: Way, what: &'static str) -> Result<Started, ScreenError> {
    let r = shell(10_000, move || unsafe {
        let file = HSTRING::from(file);
        let mut e = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
            lpFile: PCWSTR(file.as_ptr()),
            // Only a request: many apps come to the front all the same.
            nShow: if way == Way::Front { SW_SHOWNORMAL } else { SW_SHOWNOACTIVATE }.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut e).map(|_| Started(e.hProcess))
    });
    match r {
        Some(Ok(s)) => Ok(s),
        Some(Err(e)) => Err(ScreenError::Failed(format!("{what} could not be opened ({:#010x})", e.code().0))),
        None => Err(ScreenError::Unknown(format!("Windows is taking long to open {what}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_must_be_clear() {
        let all: Vec<App> = ["Paint", "Paint 3D", "Calculator", "Word", "WordPad"].map(|n| App { name: n.into(), id: n.into() }).into();
        assert_eq!(find(&all, "paint").unwrap().name, "Paint");
        assert_eq!(find(&all, " calc ").unwrap().name, "Calculator");
        assert!(find(&all, "pa").is_err());
        assert!(find(&all, "").is_err());
        assert!(find(&all, "C:\\Windows\\regedit.exe").is_err());
    }

    /// Uses the real speakers' setting, so it is run by hand. It puts everything back.
    #[test]
    #[ignore]
    fn sound_goes_where_it_is_told() {
        let now = || {
            shell(3000, || unsafe {
                let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
                let v: IAudioEndpointVolume = all.GetDefaultAudioEndpoint(eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap();
                ((v.GetMasterVolumeLevelScalar().unwrap() * 100.0).round() as u32, v.GetMute().unwrap().as_bool())
            })
            .unwrap()
        };
        let before = now();
        let mut seen = vec![];
        for (p, m) in [(Some(12), None), (None, Some(true)), (None, Some(true)), (None, Some(false)), (Some(before.0), None), (None, Some(before.1))] {
            sound(p, m).unwrap();
            seen.push(now());
        }
        assert_eq!((seen[0], seen[1], seen[2].1, seen[3].1, seen[5]), ((12, false), (12, true), true, false, before));
    }
}
