//! The few Windows helpers everything else shares: see-through windows, screens and the person's display settings.

use crate::paint::{Canvas, R};
use crate::text::bitmap;
use crate::theme::Theme;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A window whose every pixel has its own transparency. Fully clear pixels let clicks through to what is below.
pub struct Surface {
    pub hwnd: HWND,
    dc: HDC,
    bitmap: Option<(HBITMAP, HGDIOBJ, *mut u8)>,
    w: i32,
    h: i32,
    /// How much of the picture is shown; it can be larger than that.
    size: SIZE,
    pub shown: bool,
}

impl Surface {
    /// `clicks` false makes all of it click-through, whatever is drawn.
    pub fn new(class: PCWSTR, title: PCWSTR, clicks: bool, owner: Option<HWND>) -> windows::core::Result<Self> {
        let mut ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if !clicks {
            ex |= WS_EX_TRANSPARENT;
        }
        unsafe {
            let hwnd = CreateWindowExW(ex, class, title, WS_POPUP, 0, 0, 0, 0, owner.unwrap_or_default(), None, instance(), None)?;
            Ok(Self { hwnd, dc: CreateCompatibleDC(None), bitmap: None, w: 0, h: 0, size: SIZE::default(), shown: false })
        }
    }

    fn drop_bitmap(&mut self) {
        if let Some((b, old, _)) = self.bitmap.take() {
            unsafe {
                SelectObject(self.dc, old);
                let _ = DeleteObject(b);
            }
        }
        (self.w, self.h) = (0, 0);
    }

    /// Draws `at`, in screen pixels, and shows it there. `exact` gives back memory that is no longer needed.
    pub fn show(&mut self, at: R, exact: bool, draw: impl FnOnce(&mut Canvas)) {
        let (w, h) = ((at.w.ceil() as i32).max(1), (at.h.ceil() as i32).max(1));
        let (nw, nh) = ((w + 15) & !15, (h + 15) & !15);
        if nw > self.w || nh > self.h || exact && (nw, nh) != (self.w, self.h) {
            let (nw, nh) = if exact { (nw, nh) } else { (nw.max(self.w), nh.max(self.h)) };
            self.drop_bitmap();
            let Some((b, bits)) = bitmap(self.dc, nw, nh) else { return };
            self.bitmap = Some((b, unsafe { SelectObject(self.dc, b) }, bits));
            (self.w, self.h) = (nw, nh);
        }
        let Some((_, _, bits)) = self.bitmap else { return };
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits, (self.w * h * 4) as usize) };
        let (x, y) = (at.x.round(), at.y.round());
        if let Some(mut c) = Canvas::new(pixels, self.w as u32, h as u32, 0.0, 0.0) {
            draw(&mut c);
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        self.size = SIZE { cx: w, cy: h };
        unsafe {
            let _ = UpdateLayeredWindow(self.hwnd, None, Some(&POINT { x: x as i32, y: y as i32 }), Some(&self.size), self.dc,
                Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
            if !self.shown {
                self.shown = true;
                let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }

    /// Replaces a small part of what is shown, `w` pixels wide with its corner at `x`, `y`. The rest is not touched.
    pub fn patch(&mut self, x: i32, y: i32, w: i32, pixels: &[u8]) {
        let Some((_, _, bits)) = self.bitmap.filter(|_| self.shown) else { return };
        let h = pixels.len() as i32 / 4 / w;
        if x < 0 || y < 0 || x + w > self.size.cx || y + h > self.size.cy {
            return;
        }
        let all = unsafe { std::slice::from_raw_parts_mut(bits, (self.w * self.size.cy * 4) as usize) };
        for (i, row) in pixels.chunks(w as usize * 4).enumerate() {
            let at = ((y + i as i32) * self.w + x) as usize * 4;
            all[at..at + row.len()].copy_from_slice(row);
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let (from, dirty) = (POINT::default(), RECT { left: x, top: y, right: x + w, bottom: y + h });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32, psize: &self.size, hdcSrc: self.dc, pptSrc: &from, pblend: &blend, dwFlags: ULW_ALPHA, prcDirty: &dirty,
            ..Default::default()
        };
        unsafe {
            let _ = UpdateLayeredWindowIndirect(self.hwnd, &info);
        }
    }

    pub fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
            self.drop_bitmap();
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.drop_bitmap();
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub handle: isize,
    pub whole: R,
    /// Without the taskbar and other docked bars.
    pub free: R,
    pub scale: f32,
}

fn rect(r: RECT) -> R {
    R::new(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)
}

pub fn monitor(m: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dx, mut dy) = (96, 96);
    unsafe {
        GetMonitorInfoW(m, &mut info).ok().ok()?;
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    Some(Monitor { handle: m.0 as isize, whole: rect(info.rcMonitor), free: rect(info.rcWork), scale: dx as f32 / 96.0 })
}

pub fn monitor_of(window: Option<HWND>) -> Option<Monitor> {
    let at = |p| unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY) };
    monitor(match window {
        Some(h) => unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY) },
        None => at(POINT::default()),
    })
}

pub fn monitor_at(x: f32, y: f32) -> Option<Monitor> {
    monitor(unsafe { MonitorFromPoint(POINT { x: x as i32, y: y as i32 }, MONITOR_DEFAULTTONEAREST) })
}

/// What the person has chosen in Windows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prefs {
    pub motion: bool,
    /// The text size slider under Accessibility: 1.0 to 2.25.
    pub zoom: f32,
    pub theme: Theme,
}

pub fn prefs() -> Prefs {
    let mut motion = BOOL(1);
    let mut contrast = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let (mut zoom, mut size) = (100u32, 4u32);
    let (mut light, mut size2) = (0u32, 4u32);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut motion as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let _ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, Some(&mut contrast as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor"), RRF_RT_REG_DWORD, None,
            Some(&mut zoom as *mut _ as _), Some(&mut size));
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None,
            Some(&mut light as *mut _ as _), Some(&mut size2));
    }
    let colour = |i| {
        let c = unsafe { GetSysColor(i) };
        (c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF
    };
    let theme = if contrast.dwFlags.contains(HCF_HIGHCONTRASTON) {
        Theme::high_contrast(colour(COLOR_WINDOW), colour(COLOR_BTNFACE), colour(COLOR_WINDOWTEXT), colour(COLOR_HIGHLIGHT), colour(COLOR_HIGHLIGHTTEXT))
    } else if light != 0 {
        Theme::light()
    } else {
        Theme::default()
    };
    Prefs { motion: motion.as_bool(), zoom: (zoom as f32 / 100.0).clamp(1.0, 2.25), theme }
}

/// Whether a window belongs to this program.
pub fn ours(h: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid == std::process::id()
}

/// "ctrl+shift+space" as Windows wants it: which modifiers, and which key.
pub fn parse_shortcut(s: &str) -> Option<(u32, u16)> {
    let (mut mods, mut key) = (0, None);
    for part in s.split('+') {
        let p = part.trim().to_lowercase();
        let mut one = |v| if key.is_none() { key = Some(v); true } else { false };
        let ok = match p.as_str() {
            "ctrl" | "control" => { mods |= 2; true }
            "shift" => { mods |= 4; true }
            "alt" => { mods |= 1; true }
            "win" | "windows" => { mods |= 8; true }
            "space" => one(0x20),
            "tab" => one(0x09),
            "enter" => one(0x0D),
            "insert" => one(0x2D),
            "home" => one(0x24),
            "end" => one(0x23),
            "pageup" => one(0x21),
            "pagedown" => one(0x22),
            "pause" => one(0x13),
            _ if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => one(p.to_uppercase().as_bytes()[0] as u16),
            _ => match p.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
                Some(n @ 1..=24) => one(0x6F + n),
                _ => false,
            },
        };
        if !ok {
            return None;
        }
    }
    // A key on its own would take that key away from every program.
    let alone = mods == 0 || mods == 4;
    key.filter(|k| !alone || (0x70..=0x87).contains(k)).map(|k| (mods, k))
}

/// The opposite, for the shortcut recorder.
pub fn name_shortcut(mods: u32, key: u16) -> Option<String> {
    let name = match key {
        0x20 => "space".into(),
        0x09 => "tab".into(),
        0x0D => "enter".into(),
        0x2D => "insert".into(),
        0x24 => "home".into(),
        0x23 => "end".into(),
        0x21 => "pageup".into(),
        0x22 => "pagedown".into(),
        0x13 => "pause".into(),
        0x30..=0x39 | 0x41..=0x5A => (key as u8 as char).to_lowercase().to_string(),
        0x70..=0x87 => format!("f{}", key - 0x6F),
        _ => return None,
    };
    let mut out = String::new();
    for (bit, m) in [(2, "ctrl+"), (1, "alt+"), (4, "shift+"), (8, "win+")] {
        if mods & bit != 0 {
            out.push_str(m);
        }
    }
    let s = out + &name;
    parse_shortcut(&s).map(|_| s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        assert_eq!(parse_shortcut("ctrl+shift+space"), Some((6, 0x20)));
        assert_eq!(parse_shortcut("Alt + F4"), Some((1, 0x73)));
        assert_eq!(parse_shortcut("f13"), Some((0, 0x7C)));
        for bad in ["space", "shift+a", "ctrl", "", "ctrl+a+b", "ctrl+nope"] {
            assert_eq!(parse_shortcut(bad), None, "{bad}");
        }
        assert_eq!(name_shortcut(6, 0x20).as_deref(), Some("ctrl+shift+space"));
        assert_eq!(name_shortcut(0, 0x41), None);
    }
}
