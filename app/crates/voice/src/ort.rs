//! The few calls of Microsoft's ONNX Runtime that one small speech model needs, through its C interface.
//! Loaded only in the helper process, and only when the KittenTTS voices are used.

use std::{
    ffi::{c_char, c_void, CStr, CString},
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_core::{s, HSTRING};

type P = *mut c_void;
/// The interface only ever grows at its end, so these places hold for this and every later version.
const VERSION: u32 = 17;
mod at {
    pub const MESSAGE: usize = 2;
    pub const ENV: usize = 3;
    pub const NO_TELEMETRY: usize = 6;
    pub const SESSION: usize = 7;
    pub const RUN: usize = 9;
    pub const OPTIONS: usize = 10;
    pub const NO_ARENA: usize = 19;
    pub const THREADS: usize = 24;
    pub const TENSOR: usize = 49;
    pub const DATA: usize = 51;
    pub const TYPE: usize = 60;
    pub const COUNT: usize = 64;
    pub const SHAPE: usize = 65;
    pub const MEMORY: usize = 69;
    pub const FREE_STATUS: usize = 93;
    pub const FREE_VALUE: usize = 96;
    pub const FREE_SHAPE: usize = 99;
    pub const SETTING: usize = 130;
}
const FLOAT: i32 = 1;
const INT64: i32 = 7;

#[repr(C)]
struct Base {
    api: unsafe extern "C" fn(u32) -> *const *const c_void,
    version: unsafe extern "C" fn() -> *const c_char,
}

pub struct Model {
    api: *const *const c_void,
    session: P,
    memory: P,
}

/// Calls number `$n` of the interface.
macro_rules! call {
    ($api:expr, $n:expr, ($($t:ty),*) -> $r:ty, $($a:expr),*) => {
        std::mem::transmute::<*const c_void, unsafe extern "C" fn($($t),*) -> $r>(*$api.add($n))($($a),*)
    };
}

unsafe fn check(api: *const *const c_void, status: P) -> Result<(), String> {
    if status.is_null() {
        return Ok(());
    }
    let text = CStr::from_ptr(call!(api, at::MESSAGE, (P) -> *const c_char, status)).to_string_lossy().into_owned();
    call!(api, at::FREE_STATUS, (P) -> (), status);
    Err(text)
}

impl Model {
    pub fn open(dll: &Path, model: &Path, threads: i32) -> Result<Self, String> {
        unsafe {
            // By its full name: Windows carries an older one of its own.
            let lib = LoadLibraryExW(&HSTRING::from(dll), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(|e| e.message())?;
            let base = GetProcAddress(lib, s!("OrtGetApiBase")).ok_or("onnxruntime.dll is not the right file")?;
            let base = std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn() -> *const Base>(base)();
            let api = ((*base).api)(VERSION);
            if api.is_null() {
                return Err(format!("onnxruntime.dll {} is too old", CStr::from_ptr(((*base).version)()).to_string_lossy()));
            }
            let (mut env, mut options, mut session, mut memory) = (null_mut(), null_mut(), null_mut(), null_mut());
            check(api, call!(api, at::ENV, (i32, *const c_char, *mut P) -> P, 3, c"deepdive".as_ptr(), &mut env))?;
            check(api, call!(api, at::NO_TELEMETRY, (P) -> P, env))?;
            check(api, call!(api, at::OPTIONS, (*mut P) -> P, &mut options))?;
            check(api, call!(api, at::THREADS, (P, i32) -> P, options, threads))?;
            check(api, call!(api, at::NO_ARENA, (P) -> P, options))?;
            // Threads that wait must sleep; by default they burn the processor to be a little quicker.
            check(api, call!(api, at::SETTING, (P, *const c_char, *const c_char) -> P, options, c"session.intra_op.allow_spinning".as_ptr(), c"0".as_ptr()))?;
            let path: Vec<u16> = model.as_os_str().encode_wide().chain([0]).collect();
            check(api, call!(api, at::SESSION, (P, *const u16, P, *mut P) -> P, env, path.as_ptr(), options, &mut session))?;
            check(api, call!(api, at::MEMORY, (i32, i32, *mut P) -> P, 0, 0, &mut memory))?;
            // The environment, the options and the session live as long as the helper, so nothing is freed.
            Ok(Self { api, session, memory })
        }
    }

    /// Tokens, one row of a voice and the speed; back come the samples and how many frames each token took.
    pub fn speak(&self, tokens: &mut [i64], style: &mut [f32], speed: f32) -> Result<(Vec<f32>, Vec<i64>), String> {
        let mut speed = [speed];
        let ins = [
            self.tensor(tokens.as_mut_ptr() as _, tokens.len() * 8, &[1, tokens.len() as i64], INT64)?,
            self.tensor(style.as_mut_ptr() as _, style.len() * 4, &[1, style.len() as i64], FLOAT)?,
            self.tensor(speed.as_mut_ptr() as _, 4, &[1], FLOAT)?,
        ];
        let names = ["input_ids", "style", "speed", "waveform", "durations"].map(|n| CString::new(n).unwrap());
        let names: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
        let mut outs: [P; 2] = [null_mut(); 2];
        unsafe {
            let given = [ins[0].0, ins[1].0, ins[2].0];
            let status = call!(self.api, at::RUN, (P, *const c_void, *const *const c_char, *const P, usize, *const *const c_char, usize, *mut P) -> P,
                self.session, null(), names.as_ptr(), given.as_ptr(), 3, names[3..].as_ptr(), 2, outs.as_mut_ptr());
            check(self.api, status)?;
            let (wave, frames) = (Value(outs[0], self.api), Value(outs[1], self.api));
            Ok((self.read(&wave, FLOAT)?, self.read(&frames, INT64)?))
        }
    }

    /// `data` must outlive the tensor: it is used where it is.
    fn tensor(&self, data: P, bytes: usize, shape: &[i64], kind: i32) -> Result<Value, String> {
        let mut out = null_mut();
        unsafe {
            check(self.api, call!(self.api, at::TENSOR, (P, P, usize, *const i64, usize, i32, *mut P) -> P, self.memory, data, bytes, shape.as_ptr(), shape.len(), kind, &mut out))?;
        }
        Ok(Value(out, self.api))
    }

    unsafe fn read<T: Copy>(&self, v: &Value, kind: i32) -> Result<Vec<T>, String> {
        let (mut shape, mut count, mut found, mut data) = (null_mut(), 0usize, 0i32, null_mut());
        check(self.api, call!(self.api, at::SHAPE, (P, *mut P) -> P, v.0, &mut shape))?;
        let r = check(self.api, call!(self.api, at::COUNT, (P, *mut usize) -> P, shape, &mut count))
            .and_then(|_| check(self.api, call!(self.api, at::TYPE, (P, *mut i32) -> P, shape, &mut found)));
        call!(self.api, at::FREE_SHAPE, (P) -> (), shape);
        r?;
        if found != kind {
            return Err(format!("the voice model answers in a form DeepDive does not know ({found})"));
        }
        check(self.api, call!(self.api, at::DATA, (P, *mut P) -> P, v.0, &mut data))?;
        Ok(std::slice::from_raw_parts(data as *const T, count).to_vec())
    }
}

struct Value(P, *const *const c_void);
impl Drop for Value {
    fn drop(&mut self) {
        unsafe { call!(self.1, at::FREE_VALUE, (P) -> (), self.0) };
    }
}
