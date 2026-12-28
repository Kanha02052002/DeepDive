//! Text through GDI, which every Windows program already has loaded. Each line is drawn once, white on black, and kept as
//! a map of how covered each pixel is; tinting and fading then need no further calls into Windows.

use crate::paint::Mask;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use windows::{core::PCWSTR, Win32::Foundation::*, Win32::Graphics::Gdi::*};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Font {
    pub px: i32,
    pub bold: bool,
    /// All characters equally wide, for counts and short labels.
    pub mono: bool,
}

struct Made {
    font: HFONT,
    line: i32,
    rise: i32,
}

/// Which typeface a line needs. Left to itself, GDI draws Chinese and Japanese from old fonts made of whole pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Face {
    Usual,
    Chinese,
    Japanese,
    Korean,
}

fn face(s: &[u16]) -> Face {
    let has = |a: u16, b: u16| s.iter().any(|c| (a..b).contains(c));
    if has(0x3040, 0x3100) {
        Face::Japanese
    } else if has(0xAC00, 0xD7B0) || has(0x1100, 0x1200) {
        Face::Korean
    } else if has(0x3400, 0xA000) || has(0x3000, 0x3040) || has(0xFF00, 0xFFF0) {
        Face::Chinese
    } else {
        Face::Usual
    }
}

struct Pad {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Drop for Pad {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Text {
    dc: HDC,
    fonts: RefCell<HashMap<(Font, Face), Made>>,
    lines: RefCell<HashMap<Font, HashMap<String, Rc<Mask>>>>,
    pad: RefCell<Option<Pad>>,
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        self.forget_fonts();
        unsafe {
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Direction overrides and control characters could make a question read differently from what it does.
pub fn clean(s: &str) -> String {
    let odd = |c: char| c.is_control() || matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    s.chars().filter(|&c| c == '\n' || !odd(c)).collect()
}

impl Text {
    pub fn new() -> Self {
        let dc = unsafe { CreateCompatibleDC(None) };
        Self { dc, fonts: Default::default(), lines: Default::default(), pad: Default::default() }
    }

    pub fn make_font(font: Font) -> HFONT {
        Self::make(font, Face::Usual)
    }

    fn make(font: Font, face: Face) -> HFONT {
        let name = match face {
            Face::Usual if font.mono => mono(),
            Face::Usual if font.bold => "Segoe UI Variable Text Semibold",
            Face::Usual => "Segoe UI Variable Text",
            Face::Chinese => "Microsoft YaHei UI",
            Face::Japanese => "Yu Gothic UI",
            Face::Korean => "Malgun Gothic",
        };
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let (weight, pitch) = (if font.bold { 600 } else { 400 }, VARIABLE_PITCH.0 as u32 | FF_SWISS.0 as u32);
        unsafe {
            CreateFontW(-font.px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_TT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32, pitch, PCWSTR(name.as_ptr()))
        }
    }

    fn with<T>(&self, font: Font, face: Face, f: impl FnOnce(&Made) -> T) -> T {
        let mut fonts = self.fonts.borrow_mut();
        let made = fonts.entry((font, face)).or_insert_with(|| unsafe {
            let made = Self::make(font, face);
            SelectObject(self.dc, made);
            let mut m = TEXTMETRICW::default();
            let _ = GetTextMetricsW(self.dc, &mut m);
            Made { font: made, line: m.tmHeight, rise: m.tmAscent }
        });
        unsafe { SelectObject(self.dc, made.font) };
        f(made)
    }

    pub fn line(&self, font: Font) -> f32 {
        self.with(font, Face::Usual, |m| m.line as f32)
    }

    /// How many UTF-16 units of `s` fit into `room`, and how wide all of it is.
    fn fit(&self, s: &[u16], font: Font, room: i32) -> (usize, i32) {
        if s.is_empty() {
            return (0, 0);
        }
        let (mut fit, mut size) = (0i32, SIZE::default());
        self.with(font, face(s), |_| unsafe {
            let _ = GetTextExtentExPointW(self.dc, PCWSTR(s.as_ptr()), s.len() as i32, room, Some(&mut fit), None, &mut size);
        });
        (fit as usize, size.cx)
    }

    pub fn width(&self, s: &str, font: Font) -> f32 {
        self.fit(&s.encode_utf16().collect::<Vec<_>>(), font, i32::MAX).1 as f32
    }

    /// Shortened with an ellipsis if it does not fit on one line.
    pub fn cut(&self, s: &str, font: Font, room: f32) -> String {
        let s = s.replace('\n', " ");
        if self.width(&s, font) <= room {
            return s;
        }
        let units: Vec<u16> = s.encode_utf16().collect();
        let n = self.fit(&units, font, (room - self.width("…", font)).max(0.0) as i32).0;
        String::from_utf16_lossy(&units[..whole(&units, n)]).trim_end().to_string() + "…"
    }

    pub fn wrap(&self, s: &str, font: Font, room: f32) -> Vec<String> {
        let mut out = Vec::new();
        for part in s.trim_end().split('\n') {
            let units: Vec<u16> = part.encode_utf16().collect();
            let mut rest = &units[..];
            loop {
                let look = &rest[..whole(rest, rest.len().min(600))];
                let n = self.fit(look, font, room as i32).0;
                if n >= rest.len() {
                    out.push(String::from_utf16_lossy(rest));
                    break;
                }
                let space = (1..=n).rev().find(|&i| rest[i] == 32);
                // Always at least one whole character, or this would never end.
                let one = if (0xD800..0xDC00).contains(&rest[0]) { 2.min(rest.len()) } else { 1 };
                let end = space.unwrap_or_else(|| whole(rest, n).max(one));
                out.push(String::from_utf16_lossy(&rest[..end]));
                rest = &rest[end..];
                while rest.first() == Some(&32) {
                    rest = &rest[1..];
                }
                if rest.is_empty() {
                    break;
                }
            }
        }
        out
    }

    pub fn mask(&self, s: &str, font: Font) -> Rc<Mask> {
        if let Some(m) = self.lines.borrow().get(&font).and_then(|l| l.get(s)) {
            return m.clone();
        }
        let m = Rc::new(self.draw(s, font));
        self.lines.borrow_mut().entry(font).or_default().insert(s.to_string(), m.clone());
        m
    }

    fn draw(&self, s: &str, font: Font) -> Mask {
        let units: Vec<u16> = s.encode_utf16().collect();
        let side = 2 + font.px / 8;
        let (w, h) = (self.fit(&units, font, i32::MAX).1 + 2 * side, self.line(font) as i32);
        let mut cover = vec![0u8; (w * h) as usize];
        let mut pad = self.pad.borrow_mut();
        if pad.as_ref().is_none_or(|p| p.w < w || p.h < h) {
            *pad = None;
            *pad = new_pad((w + 63) & !63, h);
        }
        if let Some(p) = pad.as_ref() {
            let rise = self.with(font, Face::Usual, |m| m.rise);
            let (made, own) = self.with(font, face(&units), |m| (m.font, m.rise));
            unsafe {
                std::ptr::write_bytes(p.bits, 0, (p.w * p.h) as usize);
                SelectObject(p.dc, made);
                let _ = TextOutW(p.dc, side, rise - own, &units);
                let _ = GdiFlush();
                for y in 0..h {
                    for x in 0..w {
                        // ClearType gives three samples across each pixel; their average is a smooth grey that needs no
                        // knowledge of what lies behind.
                        let v = *p.bits.add((y * p.w + x) as usize);
                        let sum = (v & 255) + (v >> 8 & 255) + (v >> 16 & 255);
                        cover[(y * w + x) as usize] = (sum / 3) as u8;
                    }
                }
                SelectObject(p.dc, GetStockObject(SYSTEM_FONT));
            }
        }
        Mask { w, h, pad: side, cover }
    }

    /// Frees every drawn line. Called once things have come to rest.
    pub fn forget_lines(&self) {
        *self.lines.borrow_mut() = HashMap::new();
        *self.pad.borrow_mut() = None;
    }

    /// Called when the scale changes.
    pub fn forget_fonts(&self) {
        self.forget_lines();
        for (_, m) in self.fonts.borrow_mut().drain() {
            unsafe {
                SelectObject(self.dc, GetStockObject(SYSTEM_FONT));
                let _ = DeleteObject(m.font);
            }
        }
    }
}

/// The font for counts and short labels. Not every Windows has the first one.
fn mono() -> &'static str {
    static NAME: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    NAME.get_or_init(|| unsafe {
        let name: Vec<u16> = "Cascadia Mono\0".encode_utf16().collect();
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET.0 as u32, 0, 0, 0, 0, PCWSTR(name.as_ptr()));
        let old = SelectObject(dc, font);
        let mut got = [0u16; 32];
        GetTextFaceW(dc, Some(&mut got));
        SelectObject(dc, old);
        let _ = DeleteObject(font);
        let _ = DeleteDC(dc);
        if got.starts_with(&name) { "Cascadia Mono" } else { "Consolas" }
    })
}

/// The largest cut at or before `n` that does not split a surrogate pair.
fn whole(s: &[u16], n: usize) -> usize {
    if n > 0 && n < s.len() && (0xDC00..0xE000).contains(&s[n]) { n - 1 } else { n }
}

fn new_pad(w: i32, h: i32) -> Option<Pad> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let (bitmap, bits) = bitmap(dc, w, h)?;
        let old = SelectObject(dc, bitmap);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xFFFFFF));
        Some(Pad { dc, bitmap, old, bits: bits as *mut u32, w, h })
    }
}

/// A top-down picture whose pixels can be written directly.
pub fn bitmap(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
    let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let b = unsafe { CreateDIBSection(dc, &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
    Some((b, bits as *mut u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    const F: Font = Font { px: 14, bold: false, mono: false };

    #[test]
    fn wrapping_loses_nothing_and_fits() {
        let t = Text::new();
        let s = "Press the button called Save as copy, then wait until the window has settled again.";
        for room in [70.0, 120.0, 300.0, 2000.0] {
            let lines = t.wrap(s, F, room);
            assert_eq!(lines.join(" "), s);
            assert!(lines.iter().all(|l| t.width(l, F) <= room));
        }
        let long = "Pneumonoultramicroscopicsilicovolcanoconiosis";
        let lines = t.wrap(long, F, 50.0);
        assert_eq!(lines.concat(), long);
        assert!(lines.iter().all(|l| t.width(l, F) <= 50.0));
        assert_eq!(t.wrap("a\n\nb", F, 100.0), ["a", "", "b"]);
        assert_eq!(t.wrap("😀😀😀😀😀", F, 1.0).concat(), "😀😀😀😀😀");
        assert!(t.width(&t.cut(s, F, 100.0), F) <= 100.0);
    }

    #[test]
    fn text_has_real_grey_edges_and_other_scripts_draw() {
        let t = Text::new();
        for s in ["Save", "保存", "保存する", "저장", "احفظ", "सहेजें"] {
            let m = t.mask(s, F);
            let most = *m.cover.iter().max().unwrap();
            assert!(most > 150 && m.cover.iter().any(|&c| c > 20 && c < 150), "{s}: strongest pixel {most}");
        }
    }

    #[test]
    fn direction_tricks_are_removed() {
        assert_eq!(clean("Delete \u{202E}gpj.exe\u{7}\nnow"), "Delete gpj.exe\nnow");
    }
}
