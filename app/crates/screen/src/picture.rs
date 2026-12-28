//! What one window looks like, for a model that understands pictures. The picture lives only in memory.

use crate::{failed, snap::Uia, win, Res};
use deepdive_types::ScreenError;
use windows::{
    core::{w, Interface, PWSTR, VARIANT},
    Win32::{
        Foundation::*,
        Graphics::{Gdi::*, Imaging::*},
        Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
        System::Com::{StructuredStorage::*, *},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};

/// The long side of what is sent. Text in a window is still readable, and a model takes no more anyway.
const LONG: u32 = 1280;

/// Only this window, also when others cover it. Never one that shows a password field.
pub fn take(uia: &Uia, h: HWND) -> Res<String> {
    if !win::exists(h) {
        return Err(ScreenError::Closed);
    }
    if win::minimised(h) {
        return failed("the window is minimised");
    }
    if !win::answers(h, 700) {
        return failed("the app is not responding");
    }
    let pixels = pixels(h)?;
    // After taking it, so that a field that came up meanwhile counts too.
    if password(uia, h) {
        return Err(ScreenError::Refused("the window shows a password field".into()));
    }
    jpeg(&pixels).map(|j| base64(&j)).map_err(|e| ScreenError::Failed(format!("the picture could not be made ({:#010x})", e.code().0)))
}

/// Is a password field on show? When that cannot be found out, yes.
fn password(uia: &Uia, h: HWND) -> bool {
    let look = || unsafe {
        let secret = uia.auto.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true))?;
        let shown = uia.auto.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
        let both = uia.auto.CreateAndCondition(&secret, &shown)?;
        uia.auto.ElementFromHandle(h)?.FindFirst(TreeScope_Subtree, &both)
    };
    // "Nothing found" comes back as an error whose code says that all went well.
    !look().is_err_and(|e: windows::core::Error| e.code().is_ok())
}

struct Pixels {
    w: u32,
    h: u32,
    /// Four bytes each, from the top: blue, green, red, nothing.
    bytes: Vec<u8>,
}

fn pixels(h: HWND) -> Res<Pixels> {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(h, &mut r) };
    let (wide, high) = (r.right - r.left, r.bottom - r.top);
    if wide < 1 || high < 1 || wide > 16_000 || high > 16_000 {
        return failed("the window has no size");
    }
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(screen);
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: wide, biHeight: -high, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
        let mut at = std::ptr::null_mut();
        let made = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut at, None, 0);
        let mut out = failed("the picture could not be taken");
        if let Ok(map) = made {
            let before = SelectObject(dc, map);
            if PrintWindow(h, dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool() {
                let _ = GdiFlush();
                let bytes = std::slice::from_raw_parts(at as *const u8, wide as usize * high as usize * 4).to_vec();
                out = Ok(Pixels { w: wide as u32, h: high as u32, bytes });
            }
            SelectObject(dc, before);
            let _ = DeleteObject(map);
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}

/// The size to send: never larger than it is.
fn fit(w: u32, h: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= LONG {
        return (w, h);
    }
    let part = |n: u32| (n as u64 * LONG as u64 / long as u64).max(1) as u32;
    (part(w), part(h))
}

fn jpeg(p: &Pixels) -> windows::core::Result<Vec<u8>> {
    unsafe {
        let make: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let whole = make.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppBGR, p.w * 4, &p.bytes)?;
        let (w, h) = fit(p.w, p.h);
        let small = make.CreateBitmapScaler()?;
        small.Initialize(&whole, w, h, WICBitmapInterpolationModeFant)?;
        let plain = make.CreateFormatConverter()?;
        plain.Initialize(&small, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let stream = CreateStreamOnHGlobal(None, true)?;
        let to = make.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        to.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        to.CreateNewFrame(&mut frame, &mut options)?;
        let frame: IWICBitmapFrameEncode = frame.ok_or_else(windows::core::Error::empty)?;
        if let Some(o) = &options {
            let quality = PROPBAG2 { pstrName: PWSTR(w!("ImageQuality").0 as *mut u16), ..Default::default() };
            let _ = o.Write(1, &quality, &VARIANT::from(0.75f32));
        }
        frame.Initialize(options.as_ref())?;
        frame.SetSize(w, h)?;
        frame.WriteSource(&plain.cast::<IWICBitmapSource>()?, std::ptr::null())?;
        frame.Commit()?;
        to.Commit()?;
        let mut size = 0u64;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let (mut out, mut read) = (vec![0u8; size as usize], 0u32);
        stream.Read(out.as_mut_ptr() as *mut _, size as u32, Some(&mut read)).ok()?;
        out.truncate(read as usize);
        Ok(out)
    }
}

fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let n = three.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= three.len() { SIGNS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_as_everyone_writes_it() {
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        assert_eq!(base64(&[0xff, 0xd8, 0xff]), "/9j/");
    }

    #[test]
    fn the_long_side_is_held_down() {
        assert_eq!(fit(2560, 1440), (1280, 720));
        assert_eq!(fit(600, 3000), (256, 1280));
        assert_eq!(fit(400, 300), (400, 300));
    }

    #[test]
    fn a_jpeg_is_made() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let p = Pixels { w: 1600, h: 20, bytes: [10, 200, 30, 0].repeat(1600 * 20) };
        let j = jpeg(&p).unwrap();
        assert!(j.starts_with(&[0xff, 0xd8, 0xff]) && j.ends_with(&[0xff, 0xd9]), "{} bytes", j.len());
    }
}
