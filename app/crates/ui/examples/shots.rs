//! Draws every state off screen and saves one sheet per scale: `cargo run --release --example shots -- <folder>`.
use deepdive_ui::{companion::*, demo::states, mark::Kind, paint::{Canvas, R}, scene::*, stage::*, text::Text, theme::Theme};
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

/// How someone sounds who says a few words.
fn voice(t: f32) -> f32 {
    let on = if (t * 1.9).sin() > -0.6 { 1.0 } else { 0.1 };
    (on * (0.42 + 0.3 * (t * 8.3).sin() + 0.22 * (t * 13.7).sin())).clamp(0.02, 1.0)
}

/// A state as it looks a moment after it came.
fn stage(label: &str, scene: Scene, scale: f32, kind: Kind) -> Stage {
    let mut s = Stage::new();
    s.mark.kind = kind;
    s.show(scene, 0.5, scale, true);
    for i in 0..150 {
        s.level = voice(i as f32 / 60.0);
        s.tick(1.0 / 60.0);
    }
    if label == "asking" {
        s.touch.focus = s.scene.first;
    }
    s
}

/// Lays the shadows and then the island over a picture, with the point it hangs from at `x`, `y`.
fn place(sheet: &mut [u8], w: i32, h: i32, s: &Stage, x: i32, y: i32, theme: &Theme, text: &Text) {
    let mut lay = |b: R, draw: &dyn Fn(&mut Canvas)| {
        let (bw, bh) = (b.w as i32, b.h as i32);
        let mut buf = vec![0u8; (bw * bh * 4) as usize];
        draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap());
        over(sheet, w, h, &buf, bw, bh, x + b.x as i32, y + b.y as i32);
    };
    if !theme.high_contrast {
        lay(s.shade_bounds(), &|c| s.shade(c, theme));
    }
    lay(s.bounds(), &|c| s.draw(c, theme, text));
}

fn plain(w: i32, h: i32, f: impl Fn(i32, i32) -> u8) -> Vec<u8> {
    (0..w * h).flat_map(|i| { let v = f(i % w, i / w); [v, v, v, 255] }).collect()
}

/// Everything as it looks when left alone, then what shows more with the pointer on it.
fn all(env: Env, text: &Text) -> Vec<(String, Scene)> {
    let near = Env { near: true, ..env };
    let alone = states().into_iter().map(|(n, m)| (n.to_string(), layout(&m, &env, text)));
    let more = states().into_iter().filter_map(|(n, m)| {
        let (a, b) = (layout(&m, &env, text), layout(&m, &near, text));
        (a.items != b.items).then(|| (format!("{n}, pointed at"), b))
    });
    alone.chain(more).collect()
}

fn main() {
    let dir = std::env::args().nth(1).expect("a folder to save into");
    let dir = Path::new(&dir);
    fs::create_dir_all(dir).unwrap();
    let text = Text::new();
    let env = Env { near: false, room: (700.0, 760.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 10_000, hide: false };
    // Each state alone, on light and on dark, twice as large as on an ordinary screen.
    let big = Env { room: (1240.0, 1400.0), scale: 2.0, ..env };
    for (i, (name, scene)) in all(big, &text).into_iter().enumerate() {
        let s = stage(&name, scene, 2.0, Kind::Dots);
        let (cell, h) = (1240, s.bounds().bottom() as i32 + 110);
        let mut sheet = plain(cell * 2, h, |x, _| if x < cell { 224 } else { 46 });
        for (k, theme) in [Theme::light(), Theme::default()].iter().enumerate() {
            place(&mut sheet, cell * 2, h, &s, cell / 2 + k as i32 * cell, 24, theme, &text);
        }
        png(&dir.join(format!("{:02}-{}.png", i + 1, name.replace(", ", "-").replace(' ', "-"))), cell as u32 * 2, h as u32, &sheet);
    }
    text.forget_fonts();
    let hc = Theme::high_contrast(0x000000, 0x000000, 0xFFFFFF, 0x1AEBFF, 0x000000);
    let (dark, light) = (Theme::default(), Theme::light());
    let looks = [
        ("overview-light", 1.0, 1.0, light, Kind::Dots), ("overview-dark", 1.0, 1.0, dark, Kind::Dots), ("states-150", 1.5, 1.0, dark, Kind::Dots), ("states-contrast", 1.0, 1.0, hc, Kind::Dots),
        ("states-bigtext", 1.0, 2.0, light, Kind::Dots), ("states-brackets", 1.0, 1.0, light, Kind::Brackets), ("states-scope", 1.0, 1.0, dark, Kind::Scope),
    ];
    for (name, scale, zoom, theme, kind) in looks {
        let px = |n: f32| (n * scale) as i32;
        let (columns, cell) = if zoom > 1.0 { (3, px(900.0)) } else { (4, px(620.0)) };
        let env = Env { room: (cell as f32, 760.0 * scale), scale, text: zoom, ..env };
        let mut placed = Vec::new();
        let (mut y, mut row_h) = (px(16.0), 0);
        for (i, (label, scene)) in all(env, &text).into_iter().enumerate() {
            let stage = stage(&label, scene, scale, kind);
            if i % columns == 0 && i > 0 { y += row_h + px(40.0); row_h = 0; }
            row_h = row_h.max(stage.bounds().bottom() as i32);
            placed.push((stage, (i % columns) as i32 * cell + cell / 2, y));
        }
        let (w, h) = (cell * columns as i32, y + row_h + px(40.0));
        // Partly busy, as real windows are.
        let ground = if theme.light { 224 } else { 46 };
        let mut sheet = plain(w, h, |x, y| if x / cell == 1 { ground - 12 + ((x + y) / 8 % 2 * 24) as u8 } else { ground });
        let mut times = Vec::new();
        for (stage, x, y) in placed {
            let b = stage.bounds();
            let (bw, bh) = (b.w as i32, b.h as i32);
            let mut buf = vec![0u8; (bw * bh * 4) as usize];
            // With the words already drawn once, as in every frame of a movement but the first.
            stage.draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap(), &theme, &text);
            let t = std::time::Instant::now();
            for _ in 0..10 {
                stage.draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap(), &theme, &text);
            }
            times.push(t.elapsed().as_secs_f64() * 100.0);
            place(&mut sheet, w, h, &stage, x, y, &theme, &text);
        }
        png(&dir.join(format!("{name}.png")), w as u32, h as u32, &sheet);
        text.forget_fonts();
        println!("{name}: {w} x {h}, a frame takes {:.2} ms on average and {:.2} ms at most", times.iter().sum::<f64>() / times.len() as f64, times.iter().copied().fold(0.0, f64::max));
    }
    film(dir, &text);
    round(dir, &text);
    companions(dir, &text);
    pages(dir, &text);
    logos(dir);
}

/// One round of the mark at rest: every frame at its real size and five times as large, for each mark, and a page that plays it.
fn round(dir: &Path, text: &Text) {
    use deepdive_ui::mark::ROUND;
    let env = Env { near: false, room: (700.0, 760.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 10_000, hide: false };
    let rest = states().into_iter().find(|s| s.0 == "rest").unwrap().1;
    let (n, small, wide, col) = (ROUND as i32, 48, 200, 7);
    let block = 56 + (n / col) * wide + 16;
    let (w, h) = ((n * small).max(col * wide), block * 6);
    let mut sheet = plain(w, h, |_, y| if y / block % 2 == 0 { 224 } else { 46 });
    for (k, kind) in [Kind::Dots, Kind::Brackets, Kind::Scope].into_iter().enumerate() {
        for (j, theme) in [Theme::light(), Theme::default()].iter().enumerate() {
            let top = (k * 2 + j) as i32 * block;
            let mut film = vec![0u8; (n * small * small * 4) as usize];
            let mut s = stage("rest", layout(&rest, &env, text), 1.0, kind);
            while s.mark.frame() != 0 { s.mark.turn(true); }
            for f in 0..n {
                let mut one = plain(small, small, |_, _| if j == 0 { 224 } else { 46 });
                place(&mut one, small, small, &s, small / 2, 6, theme, text);
                over(&mut sheet, w, h, &one, small, small, f * small, top + 4);
                over(&mut film, n * small, small, &one, small, small, f * small, 0);
                let big: Vec<u8> = (0..190 * 190).flat_map(|i| { let at = ((i / 190 / 5 + 5) * small + i % 190 / 5 + 5) as usize * 4; one[at..at + 4].to_vec() }).collect();
                over(&mut sheet, w, h, &big, 190, 190, f % col * wide + 5, top + 56 + f / col * wide);
                s.mark.turn(true);
            }
            let name = ["dots", "brackets", "scope"][k];
            png(&dir.join(format!("round-{name}-{}.png", ["light", "dark"][j])), (n * small) as u32, small as u32, &film);
        }
    }
    png(&dir.join("rest-animation.png"), w as u32, h as u32, &sheet);
}

/// Changes from one state to another, a picture every 50 thousandths of a second.
fn film(dir: &Path, text: &Text) {
    let env = Env { near: false, room: (700.0, 760.0), scale: 1.0, text: 1.0, place: 0.5, scroll: 0.0, now: 10_000, hide: false };
    let scene = |name: &str| layout(&states().into_iter().find(|s| s.0 == name).unwrap().1, &env, text);
    let ways = [("rest", "typing a name"), ("typing", "typing with the menu"), ("listening", "listening with words"), ("listening is over", "thinking"), ("working", "asking"), ("asking", "result"), ("rest", "reply"), ("reply", "rest")];
    let (cell, tall, n) = (560, 330, 7);
    let (w, h) = (cell * n, tall * ways.len() as i32);
    let mut sheet = plain(w, h, |_, _| 224);
    let (theme, mut slow, mut shades) = (Theme::light(), 0.0f64, 0.0f64);
    for (row, (from, to)) in ways.into_iter().enumerate() {
        let mut s = stage(from, scene(from), 1.0, Kind::Dots);
        s.show(scene(to), 0.5, 1.0, true);
        for i in 0..n {
            place(&mut sheet, w, h, &s, i * cell + cell / 2, row as i32 * tall + 14, &theme, text);
            for (b, shade) in [(s.bounds(), false), (s.shade_bounds(), true)] {
                let mut buf = vec![0u8; (b.w * b.h * 4.0) as usize];
                let mut c = Canvas::new(&mut buf, b.w as u32, b.h as u32, -b.x, -b.y).unwrap();
                let t = std::time::Instant::now();
                if shade { s.shade(&mut c, &theme) } else { s.draw(&mut c, &theme, text) }
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                if shade { shades = shades.max(ms) } else { slow = slow.max(ms) }
            }
            for _ in 0..3 { s.tick(1.0 / 60.0); }
        }
    }
    println!("changes: at most {slow:.2} ms for the island and {shades:.2} ms for its shadow");
    png(&dir.join("changes.png"), w as u32, h as u32, &sheet);
}

fn over(sheet: &mut [u8], w: i32, h: i32, buf: &[u8], bw: i32, bh: i32, x: i32, y: i32) {
    for by in 0..bh.min(h - y).max(0) {
        for bx in 0..bw {
            let (sx, sy) = (x + bx, y + by);
            if sx < 0 || sx >= w || sy < 0 { continue; }
            let (d, s) = (((sy * w + sx) * 4) as usize, ((by * bw + bx) * 4) as usize);
            let a = buf[s + 3] as u32;
            for k in 0..3 { sheet[d + k] = (buf[s + k] as u32 + sheet[d + k] as u32 * (255 - a) / 255).min(255) as u8; }
        }
    }
}

fn companions(dir: &Path, text: &Text) {
    for (name, scale) in [("100", 1.0f32), ("200", 2.0)] {
        let px = |n: f32| (n * scale) as i32;
        let (cw, ch) = (px(330.0), px(150.0));
        let (w, h) = (cw * 3, ch * 4);
        let mut sheet = plain(w, h, |x, _| [246, 140, 24][(x / cw) as usize]);
        let screen = R::new(0.0, 0.0, w as f32, h as f32);
        for i in 0..12 {
            let (col, row) = (i % 3, i / 3);
            let theme = if col == 0 { Theme::light() } else { Theme::default() };
            let (x0, y0) = ((col * cw) as f32, (row * ch) as f32);
            let mut c = Companion::new();
            c.scale = scale;
            c.kind = [Kind::Dots, Kind::Brackets, Kind::Scope][if row == 3 { col as usize } else { 0 }];
            c.say(["Thinking", "Save as copy", "A name so long that it has to be cut before it covers half of the window", "Close"][row as usize], text, 1.0);
            let t = R::new(x0 + 40.0 * scale, y0 + 40.0 * scale, 110.0 * scale, 28.0 * scale);
            match row {
                0 => c.wait_at(x0 + 40.0 * scale, y0 + 40.0 * scale, screen, (0.0, 0.0)),
                1 => c.go(t, if col == 2 { R::new(0.0, 0.0, w as f32, t.bottom() + 9.0) } else { screen }, (0.0, 0.0)),
                2 => {
                    c.go(t, screen, (x0 + 300.0 * scale, y0 - 100.0 * scale));
                    c.alpha.at = 1.0;
                    for _ in 0..[20, 36, 60][col as usize] { c.tick(1.0 / 240.0); }
                }
                _ => c.go(t, screen, (0.0, 0.0)),
            }
            if row != 2 { c.finish(); }
            let mut lay = |b: R, x: f32, y: f32, draw: &dyn Fn(&mut Canvas)| {
                let (bw, bh) = (b.w as i32, b.h as i32);
                if bw <= 0 || bh <= 0 { return; }
                let mut buf = vec![0u8; (bw * bh * 4) as usize];
                draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap());
                over(&mut sheet, w, h, &buf, bw, bh, (x + b.x) as i32, (y + b.y) as i32);
            };
            for r in c.strips().into_iter().flatten() {
                lay(r, 0.0, 0.0, &|k| c.draw_ring(k, &theme));
            }
            lay(c.bounds(), c.x.at.round(), c.y.at.round(), &|k| c.draw(k, &theme, text));
        }
        png(&dir.join(format!("pointer-{name}.png")), w as u32, h as u32, &sheet);
    }
}

fn pages(dir: &Path, text: &Text) {
    use deepdive_ui::settings;
    for (name, scale, w) in [("100", 1.0f32, 880), ("light", 1.0, 880)] {
        let (cw, columns) = ((w as f32 * scale) as i32, 3);
        let theme = if name == "light" { Theme::light() } else { Theme::default() };
        let gap = 12;
        let laid: Vec<_> = settings::examples().into_iter().map(|(_, v)| settings::layout(&v, (cw as f32, 640.0 * scale), scale, 1.0, text)).collect();
        let rows: Vec<i32> = laid.chunks(columns).map(|r| r.iter().map(|l| l.height as i32).max().unwrap()).collect();
        let (sw, sh) = ((cw + gap) * columns as i32, rows.iter().map(|h| h + gap).sum::<i32>());
        let mut sheet = vec![200u8; (sw * sh * 4) as usize];
        for (i, l) in laid.iter().enumerate() {
            let h = rows[i / columns];
            let y = rows[..i / columns].iter().map(|h| h + gap).sum::<i32>();
            let mut buf = vec![0u8; (cw * h * 4) as usize];
            let mut c = Canvas::new(&mut buf, cw as u32, h as u32, 0.0, 0.0).unwrap();
            c.clear(Some(settings::back(&theme)));
            settings::draw(l, &mut c, 0.0, Touch::default(), &theme, text, scale, true, &deepdive_ui::logo::Logo::still(), &[]);
            over(&mut sheet, sw, sh, &buf, cw, h, (i % columns) as i32 * (cw + gap), y);
        }
        png(&dir.join(format!("settings-{name}.png")), sw as u32, sh as u32, &sheet);
        text.forget_fonts();
    }
}

/// The logo as it draws itself, and as an icon.
fn logos(dir: &Path) {
    use deepdive_ui::logo::{icon, icon_of, Logo};
    let (w, h) = (1280, 420);
    let mut sheet: Vec<u8> = (0..w * h).flat_map(|i| if i / w < h / 2 { [36, 33, 31, 255] } else { [250, 250, 250, 255] }).collect();
    for row in 0..2 {
        let mut l = Logo::default();
        for i in 0..8 {
            let at = R::new(30.0, 30.0, 100.0, 100.0);
            let mut buf = vec![0u8; 160 * 160 * 4];
            l.draw(&mut Canvas::new(&mut buf, 160, 160, 0.0, 0.0).unwrap(), at, 1.0);
            over(&mut sheet, w, h, &buf, 160, 160, i * 158, row * h / 2);
            for _ in 0..14 { l.tick(1.0 / 120.0); }
        }
        for (i, n) in [16, 20, 24, 32, 48].into_iter().enumerate() {
            over(&mut sheet, w, h, &icon(n, false), n, n, 30 + i as i32 * 60, row * h / 2 + 158);
            over(&mut sheet, w, h, &icon(n, true), n, n, 330 + i as i32 * 60, row * h / 2 + 158);
            over(&mut sheet, w, h, &icon_of(Kind::Brackets, n, false), n, n, 630 + i as i32 * 60, row * h / 2 + 158);
            over(&mut sheet, w, h, &icon_of(Kind::Scope, n, false), n, n, 930 + i as i32 * 60, row * h / 2 + 158);
        }
    }
    for n in [16, 20, 24, 32, 40, 48, 64, 256] {
        fs::write(dir.join(format!("logo-{n}.bgra")), icon(n, false)).unwrap();
    }
    png(&dir.join("logo.png"), w as u32, h as u32, &sheet);
}
