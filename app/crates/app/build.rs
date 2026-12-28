//! Puts the logo into the programs, so that Explorer and the taskbar show it. The resource is written by hand as a small object
//! file, because the tools that usually do this are not part of a plain Rust installation.

use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let ico = fs::read("icon.ico").expect("icon.ico");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("icon.o");
    fs::write(&out, object(&ico)).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn object(ico: &[u8]) -> Vec<u8> {
    let n = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let long = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    // The group is the icon file's own table, with a number instead of a place for each picture.
    let mut group = ico[..6].to_vec();
    let mut blobs = Vec::new();
    for i in 0..n {
        let e = 6 + 16 * i;
        group.extend(&ico[e..e + 12]);
        group.extend((i as u16 + 1).to_le_bytes());
        blobs.push(ico[long(e + 12)..long(e + 12) + long(e + 8)].to_vec());
    }
    blobs.push(group);

    // Three levels of folders: kind, number, language. Sizes are known beforehand, so every place can be worked out.
    let (dir, entry) = (16, 8);
    let kinds = dir + 2 * entry;
    let (icons, groups) = (kinds, kinds + dir + n * entry);
    let langs = groups + dir + entry;
    let leaves = langs + (n + 1) * (dir + entry);
    let mut at = leaves + (n + 1) * 16;
    let folder = |ids: &[(usize, usize)]| {
        let mut d = vec![0u8; 14];
        d.extend((ids.len() as u16).to_le_bytes());
        for (id, to) in ids {
            d.extend((*id as u32).to_le_bytes());
            d.extend((*to as u32).to_le_bytes());
        }
        d
    };
    const SUB: usize = 0x8000_0000;
    let mut data = folder(&[(3, SUB | icons), (14, SUB | groups)]);
    let lang = |i: usize| langs + i * (dir + entry);
    data.extend(folder(&(0..n).map(|i| (i + 1, SUB | lang(i))).collect::<Vec<_>>()));
    data.extend(folder(&[(1, SUB | lang(n))]));
    for i in 0..=n {
        data.extend(folder(&[(0, leaves + i * 16)]));
    }
    let mut fix = Vec::new();
    for b in &blobs {
        fix.push(data.len() as u32);
        for v in [at as u32, b.len() as u32, 0, 0] {
            data.extend(v.to_le_bytes());
        }
        at += b.len().next_multiple_of(8);
    }
    for b in &blobs {
        data.extend(b);
        data.resize(data.len().next_multiple_of(8), 0);
    }

    let (raw, relocations) = (60u32, 60 + data.len() as u32);
    let symbols = relocations + 10 * fix.len() as u32;
    let mut o = Vec::new();
    o.extend(0x8664u16.to_le_bytes());
    o.extend(1u16.to_le_bytes());
    for v in [0, symbols, 1, 0] {
        o.extend(u32::to_le_bytes(v));
    }
    o.extend(b".rsrc\0\0\0");
    for v in [0, 0, data.len() as u32, raw, relocations, 0, fix.len() as u32, 0x4030_0040] {
        o.extend(u32::to_le_bytes(v));
    }
    o.extend(data);
    for f in fix {
        o.extend(f.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(3u16.to_le_bytes()); // counted from where the program is loaded
    }
    o.extend(b".rsrc\0\0\0");
    o.extend(0u32.to_le_bytes());
    o.extend([1, 0, 0, 0, 3, 0]);
    o.extend(4u32.to_le_bytes());
    o
}
