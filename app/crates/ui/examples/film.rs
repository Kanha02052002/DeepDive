//! Draws what happens between two states, frame by frame: `cargo run --release --example film -- <folder> "<from>" "<to>" ...`.
//! Every pair of states becomes one picture with a frame for every second refresh of an ordinary screen.
use deepdive_ui::{demo::states, paint::Canvas, scene::*, stage::*, text::Text, theme::Theme};
use std::{fs, path::Path};

fn png(path: &Path, w: u32, h: u32, bgra: &[u8]) {
    let mut table = [0u32; 256];
    for (n, t) in table.iter_mut().enumerate() {
        *t = (0..8).fold(n as u32, |c, _| if c & 1 == 1 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 });
    }
    let crc = |d: &[u8]| !d.iter().fold(!0u32, |c, b| table[((c ^ *b as u32) & 255) as usize] ^ (c >> 8));
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let body = [kind, data].concat();
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    };
    chunk(b"IHDR", &[&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 2, 0, 0, 0]].concat());
    let mut raw = Vec::new();
    for y in 0..h as usize {
        raw.push(0);
        for p in bgra[y * w as usize * 4..(y + 1) * w as usize * 4].chunks(4) {
            raw.extend([p[2], p[1], p[0]]);
        }
    }
    let mut z = vec![0x78, 1];
    let last = raw.chunks(65535).count() - 1;
    for (i, c) in raw.chunks(65535).enumerate() {
        z.push((i == last) as u8);
        z.extend((c.len() as u16).to_le_bytes());
        z.extend((!(c.len() as u16)).to_le_bytes());
        z.extend(c);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), v| ((a + *v as u32) % 65521, (b + (a + *v as u32) % 65521) % 65521));
    z.extend((b << 16 | a).to_be_bytes());
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    fs::write(path, out).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(&args[0]);
    fs::create_dir_all(dir).unwrap();
    let text = Text::new();
    let env = Env { near: false, room: (560.0, 900.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 10_000, hide: false };
    let find = |n: &str| states().into_iter().find(|s| s.0 == n).unwrap_or_else(|| panic!("no state {n}")).1;
    for pair in args[1..].chunks(2) {
        let mut s = Stage::new();
        s.show(layout(&find(&pair[0]), &env, &text), 0.5, 1.0, true);
        (0..90).for_each(|_| { s.tick(1.0 / 60.0); });
        s.show(layout(&find(&pair[1]), &env, &text), 0.5, 1.0, true);
        let (columns, rows, cw, ch) = (3usize, 5usize, 560usize, 170usize);
        let mut sheet = vec![70u8; columns * cw * rows * ch * 4];
        for n in 0..columns * rows {
            let mut px = vec![0u8; cw * ch * 4];
            s.draw(&mut Canvas::new(&mut px, cw as u32, ch as u32, cw as f32 / 2.0, 14.0).unwrap(), &Theme::default(), &text);
            for y in 0..ch - 4 {
                for x in 0..cw - 4 {
                    let (i, o) = ((y * cw + x) * 4, (((n / columns) * ch + y) * columns * cw + (n % columns) * cw + x) * 4);
                    for k in 0..3 {
                        sheet[o + k] = (px[i + k] as u32 + 46 * (255 - px[i + 3] as u32) / 255) as u8;
                    }
                }
            }
            s.tick(1.0 / 60.0);
            s.tick(1.0 / 60.0);
        }
        png(&dir.join(format!("{}-to-{}.png", pair[0], pair[1]).replace(' ', "-")), (columns * cw) as u32, (rows * ch) as u32, &sheet);
    }
}
