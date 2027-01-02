//! The icon near the clock and its menu, which is also the island's right-click menu.

use crate::logo;
use crate::mark::Kind;
use crate::shell::WM_TRAY;
use crate::story::View;
use crate::text::bitmap;
use deepdive_types::Mode;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
struct Face {
    /// A dot in the corner: something needs an answer.
    dot: bool,
    mode: Mode,
    behind: usize,
    kind: Kind,
}

pub struct Tray {
    window: HWND,
    size: i32,
    icon: HICON,
    face: Option<Face>,
}

pub fn make_icon(size: i32, px: &[u8]) -> HICON {
    unsafe {
        let Some((colour, bits)) = bitmap(HDC::default(), size, size) else { return HICON::default() };
        for (i, p) in px.chunks(4).enumerate() {
            // Icons want plain colours, not ones already multiplied by their transparency.
            let a = p[3].max(1) as u32;
            let f = |v: u8| (v as u32 * 255 / a).min(255) as u8;
            std::ptr::copy_nonoverlapping([f(p[0]), f(p[1]), f(p[2]), p[3]].as_ptr(), bits.add(i * 4), 4);
        }
        let mask = CreateBitmap(size, size, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: colour, ..Default::default() });
        let _ = DeleteObject(colour);
        let _ = DeleteObject(mask);
        icon.unwrap_or_default()
    }
}

impl Tray {
    pub fn new(window: HWND, scale: f32) -> Self {
        Self { window, size: (16.0 * scale).round() as i32, icon: HICON::default(), face: None }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.window, uID: 1, ..Default::default() };
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        (d.uCallbackMessage, d.hIcon) = (WM_TRAY, self.icon);
        if let Some(f) = self.face {
            let mut tip = format!("DeepDive, {} mode", crate::scene::mode_name(f.mode).to_lowercase());
            if f.dot {
                tip.push_str(", waiting for your answer");
            } else if f.behind > 0 {
                tip.push_str(&format!(", {} in the background", f.behind));
            }
            for (to, from) in d.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
                *to = from;
            }
        }
        d
    }

    /// Puts the icon there, also again after Explorer has restarted.
    pub fn add(&self) {
        unsafe {
            let mut d = self.data();
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }

    pub fn show(&mut self, mode: Mode, view: View, behind: usize, kind: Kind) {
        let face = Face { dot: matches!(view, View::Asking(_)), mode, behind, kind };
        if self.face == Some(face) {
            return;
        }
        let was = self.face.replace(face);
        if was.is_none_or(|w| (w.dot, w.kind) != (face.dot, kind)) {
            let old = std::mem::replace(&mut self.icon, make_icon(self.size, &logo::icon_of(kind, self.size, face.dot)));
            self.tell(was.is_none());
            unsafe {
                let _ = DestroyIcon(old);
            }
        } else {
            self.tell(false);
        }
    }

    fn tell(&self, first: bool) {
        if first {
            self.add();
        } else {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data());
            }
        }
    }

    pub fn remove(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// Shows the menu at the pointer and returns the number of what was picked, or 0.
pub fn menu(window: HWND, mode: Mode) -> u32 {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        let add = |id: usize, s: PCWSTR| {
            let _ = AppendMenuW(m, MF_STRING, id, s);
        };
        let line = || {
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        };
        add(1, w!("Type a request"));
        line();
        add(2, w!("Preview, changes nothing"));
        add(3, w!("Guide, points at things"));
        add(4, w!("Live, really does it"));
        let _ = CheckMenuRadioItem(m, 2, 4, 2 + mode as u32, MF_BYCOMMAND.0);
        line();
        add(6, w!("Undo the last action"));
        add(5, w!("Settings"));
        line();
        add(7, w!("Stop DeepDive"));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let front = GetForegroundWindow();
        let _ = SetForegroundWindow(window); // or the menu would stay open when clicking elsewhere
        let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, window, None);
        let _ = PostMessageW(window, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m);
        if GetForegroundWindow() == window && !front.is_invalid() && picked.0 != 1 {
            let _ = SetForegroundWindow(front);
        }
        picked.0 as u32
    }
}
