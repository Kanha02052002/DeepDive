//! What the computer knows about itself: disks, memory, battery, what it is, and what uses the most memory.

use crate::files;
use deepdive_types::{Fact, ScreenError};
use std::collections::HashMap;
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::CloseHandle,
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{Power::*, ProcessStatus::*, Registry::*, SystemInformation::*, Threading::*},
    },
};

/// "12 GB", counted the way Windows does.
pub fn size(bytes: u64) -> String {
    let n = bytes as f64;
    let (n, unit) = match bytes {
        0..=1023 => return format!("{bytes} bytes"),
        1024..=1_048_575 => (n / 1024.0, "KB"),
        1_048_576..=1_073_741_823 => (n / 1_048_576.0, "MB"),
        _ => (n / 1_073_741_824.0, "GB"),
    };
    if n < 10.0 { format!("{n:.1} {unit}") } else { format!("{n:.0} {unit}") }
}

fn memory() -> Option<MEMORYSTATUSEX> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok().map(|_| m)
}

fn registry(path: &str, name: &str) -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut len = size_of_val(&buffer) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr() as _), Some(&mut len)) };
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    r.is_ok().then(|| String::from_utf16_lossy(&buffer[..end]).trim().to_string()).filter(|s| !s.is_empty())
}

/// Program name and private memory of every process that can be asked, added up by name.
fn programs() -> Vec<(String, u64)> {
    let mut ids = vec![0u32; 4096];
    let mut used = 0;
    if unsafe { EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut used) }.is_err() {
        return vec![];
    }
    let mut sum: HashMap<String, u64> = HashMap::new();
    for id in &ids[..used as usize / 4] {
        let Ok(p) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *id) }) else { continue };
        let (mut path, mut len) = ([0u16; 600], 600u32);
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let ok = unsafe {
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len).is_ok()
                && GetProcessMemoryInfo(p, &mut m as *mut _ as _, size_of_val(&m) as u32).is_ok()
        };
        let _ = unsafe { CloseHandle(p) };
        if ok {
            let path = String::from_utf16_lossy(&path[..len as usize]);
            let name = path.rsplit('\\').next().unwrap_or(&path);
            *sum.entry(name.strip_suffix(".exe").unwrap_or(name).to_string()).or_default() += m.PrivateUsage as u64;
        }
    }
    let mut all: Vec<_> = sum.into_iter().collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.1));
    all
}

pub fn fact(f: Fact) -> Result<String, ScreenError> {
    let unknown = || ScreenError::Failed("Windows did not say".into());
    Ok(match f {
        Fact::Time => deepdive_types::trace::clock(),
        Fact::Disks => {
            let one = |d: String| {
                let (mut free, mut all) = (0u64, 0u64);
                unsafe { GetDiskFreeSpaceExW(&HSTRING::from(format!("{d}\\")), Some(&mut free), Some(&mut all), None) }.ok()?;
                Some(format!("Disk {} has {} free of {}.", d, size(free), size(all)))
            };
            let all: Vec<String> = files::drives().into_iter().filter_map(one).collect();
            if all.is_empty() { return Err(unknown()) } else { all.join(" ") }
        }
        Fact::Memory => {
            let m = memory().ok_or_else(unknown)?;
            format!("{} of {} memory is in use, {}%.", size(m.ullTotalPhys - m.ullAvailPhys), size(m.ullTotalPhys), m.dwMemoryLoad)
        }
        Fact::Battery => {
            let mut p = SYSTEM_POWER_STATUS::default();
            unsafe { GetSystemPowerStatus(&mut p) }.map_err(|_| unknown())?;
            if p.BatteryFlag & 128 != 0 || p.BatteryLifePercent > 100 {
                return Ok("This computer has no battery.".into());
            }
            let left = (p.BatteryLifeTime != u32::MAX && p.ACLineStatus == 0).then(|| format!(", about {} h {} min left", p.BatteryLifeTime / 3600, p.BatteryLifeTime % 3600 / 60));
            format!("The battery is at {}%, {}{}.", p.BatteryLifePercent, if p.ACLineStatus == 1 { "plugged in" } else { "not plugged in" }, left.unwrap_or_default())
        }
        Fact::System => {
            const WINDOWS: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
            let build = registry(WINDOWS, "CurrentBuildNumber").unwrap_or_default();
            // Windows 11 still calls itself 10 here.
            let name = registry(WINDOWS, "ProductName").unwrap_or("Windows".into());
            let name = if build.parse::<u32>().is_ok_and(|b| b >= 22000) { name.replace("Windows 10", "Windows 11") } else { name };
            let chip = registry("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString");
            let screen: Vec<String> = (0..4)
                .filter_map(|i| registry(&format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{i:04}"), "DriverDesc"))
                .collect();
            let mut out = vec![format!("{name}, build {build}.")];
            out.extend(chip.map(|c| format!("Processor: {c}.")));
            if !screen.is_empty() {
                out.push(format!("Graphics: {}.", screen.join(", ")));
            }
            out.extend(memory().map(|m| format!("Memory: {}.", size(m.ullTotalPhys))));
            out.join(" ")
        }
        Fact::Busy => {
            let all = programs();
            if all.is_empty() {
                return Err(unknown());
            }
            let top: Vec<String> = all.iter().take(5).map(|(n, b)| format!("{n} {}", size(*b))).collect();
            format!("Using the most memory: {}.", top.join(", "))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer() {
        for f in [Fact::Disks, Fact::Memory, Fact::Battery, Fact::System, Fact::Busy] {
            let s = fact(f).unwrap();
            println!("{s}");
            assert!(s.ends_with('.') && s.len() > 15);
        }
        assert_eq!((size(5), size(2048), size(27 * 1_073_741_824)), ("5 bytes".into(), "2.0 KB".into(), "27 GB".into()));
    }
}
