//! Draws every state off screen and saves one sheet per scale: `cargo run --release --example shots -- <folder>`.
use deepdive_ui::{companion::*, demo::states, paint::{Canvas, R}, scene::*, stage::*, text::Text, theme::Theme};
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
    let dir = std::env::args().nth(1).expect("a folder to save into");
    let dir = Path::new(&dir);
    fs::create_dir_all(dir).unwrap();
    let text = Text::new();
    let hc = Theme::high_contrast(0x000000, 0x000000, 0xFFFFFF, 0x1AEBFF, 0x000000);
    let looks = [("100", 1.0, 1.0, Theme::default()), ("light", 1.0, 1.0, Theme::light()), ("150", 1.5, 1.0, Theme::default()), ("200", 2.0, 1.0, Theme::default()), ("contrast", 1.0, 1.0, hc), ("bigtext", 1.0, 2.0, Theme::default())];
    for (name, scale, zoom, theme) in looks {
        let px = |n: f32| (n * scale) as i32;
        let columns = if zoom > 1.0 { 2 } else { 3 };
        let cell = if zoom > 1.0 { px(900.0) } else { px(700.0) };
        let env = Env { near: false, room: (cell as f32, 760.0 * scale), scale, text: zoom, place: 0.5, scroll: 0.0, now: 10_000 };
        let mut placed = Vec::new();
        let (mut y, mut row_h) = (0, 0);
        // Everything as it looks when left alone, then the small ones again with the pointer on them.
        let near = Env { near: true, ..env };
        let small = states().into_iter().filter(|(_, m)| layout(m, &env, &text).h < 60.0 * scale * zoom);
        let all: Vec<_> = states().into_iter().map(|s| (s, env)).chain(small.map(|s| (s, near))).collect();
        for (i, ((label, m), env)) in all.into_iter().enumerate() {
            let mut stage = Stage::new();
            stage.show(layout(&m, &env, &text), 0.5, scale, false);
            if label == "listening" {
                for l in [0.3, 0.5, 0.9, 0.7, 0.4, 0.8, 1.0, 0.6, 0.75] {
                    stage.level = l;
                    for _ in 0..5 { stage.tick(0.0101); }
                }
            }
            stage.port.finish();
            if label == "asking" { stage.touch.focus = stage.scene.first; }
            if i % columns == 0 && i > 0 { y += row_h + px(34.0); row_h = 0; }
            row_h = row_h.max(stage.bounds().h as i32);
            placed.push((stage, (i % columns) as i32 * cell, y));
        }
        let (w, h) = (cell * columns as i32, y + row_h + px(20.0));
        let mut sheet: Vec<u8> = (0..w * h).flat_map(|i| {
            // Half light, half busy, as real windows are.
            let (x, y) = (i % w, i / w);
            let v = if x < cell { 238 } else if x < 2 * cell { 120 + ((x + y) / 8 % 2 * 18) as u8 } else { 30 };
            [v, v, v, 255]
        }).collect();
        let mut slowest = 0.0f64;
        for (stage, x, y) in placed {
            let b = stage.bounds();
            let (bw, bh) = (b.w as i32, b.h as i32);
            let mut buf = vec![0u8; (bw * bh * 4) as usize];
            stage.draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap(), &theme, &text);
            // Again with the words already drawn once, as in every frame of a movement but the first.
            let t = std::time::Instant::now();
            for _ in 0..20 {
                stage.draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap(), &theme, &text);
            }
            slowest = slowest.max(t.elapsed().as_secs_f64() * 50.0);
            buf.fill(0);
            stage.draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap(), &theme, &text);
            over(&mut sheet, w, h, &buf, bw, bh, x + cell / 2 + b.x as i32, y);
        }
        png(&dir.join(format!("states-{name}.png")), w as u32, h as u32, &sheet);
        text.forget_fonts();
        println!("{name}: {w} x {h}, slowest state takes {slowest:.2} ms to draw");
    }
    companions(dir, &text);
    pages(dir, &text);
    logos(dir);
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
    for (name, scale) in [("100", 1.0f32), ("150", 1.5), ("200", 2.0)] {
        let px = |n: f32| (n * scale) as i32;
        let (cw, ch) = (px(330.0), px(150.0));
        let (w, h) = (cw * 3, ch * 3);
        let mut sheet: Vec<u8> = (0..w * h).flat_map(|i| {
            let v = [246, 140, 24][(i % w / cw) as usize];
            [v, v, v, 255]
        }).collect();
        let cases = [
            (Mood::Listening, "Listening", 0.0), (Mood::Thinking, "Thinking", 0.0), (Mood::Asking, "Waiting for you", 0.0),
            (Mood::Acting, "“Save as copy”", 0.0), (Mood::Calm, "“File name”", 0.0), (Mood::Acting, "“Close”", 0.0),
            (Mood::Calm, "“Bold”", 0.09), (Mood::Calm, "“Bold”", 0.16), (Mood::Acting, "“A name so long that it has to be cut before it covers half of the window”", 0.0),
        ];
        for (i, (mood, label, at)) in cases.into_iter().enumerate() {
            let (col, row) = ((i % 3) as i32, (i / 3) as i32);
            let (x0, y0) = ((col * cw) as f32, (row * ch) as f32);
            let mut c = Companion::new();
            c.scale = scale;
            c.mood = mood;
            c.beat = 1;
            c.say(label, text, 1.0);
            let screen = R::new(0.0, 0.0, w as f32, h as f32);
            if row == 1 || i == 8 {
                let t = R::new(x0 + 30.0 * scale, y0 + 80.0 * scale, 90.0 * scale, 28.0 * scale);
                c.go(t, if i == 5 { R::new(0.0, t.y - 10.0, w as f32, h as f32) } else { screen }, (0.0, 0.0));
            } else if row == 2 {
                c.go(R::new(x0 + 150.0 * scale, y0 + 120.0 * scale, 20.0, 20.0), screen, (x0 - 700.0 * scale, y0 - 100.0 * scale));
                c.alpha.at = 1.0;
                for _ in 0..(at * 240.0) as i32 { c.tick(1.0 / 240.0); }
                c.ring = None;
            } else {
                c.wait_at(x0 + 40.0 * scale, y0 + 40.0 * scale, screen, (0.0, 0.0));
            }
            if mood == Mood::Listening { c.hear(0.8); }
            if at == 0.0 { c.finish(); }
            for r in c.strips().into_iter().flatten() {
                let (bw, bh) = (r.w as i32, r.h as i32);
                if bw <= 0 || bh <= 0 { continue; }
                let mut buf = vec![0u8; (bw * bh * 4) as usize];
                c.draw_ring(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -r.x, -r.y).unwrap(), &Theme::default());
                over(&mut sheet, w, h, &buf, bw, bh, r.x as i32, r.y as i32);
            }
            let b = c.bounds();
            let (bw, bh) = (b.w as i32, b.h as i32);
            let mut buf = vec![0u8; (bw * bh * 4) as usize];
            c.draw(&mut Canvas::new(&mut buf, bw as u32, bh as u32, -b.x, -b.y).unwrap(), &Theme::default(), text);
            over(&mut sheet, w, h, &buf, bw, bh, (c.x.at + b.x) as i32, (c.y.at + b.y) as i32);
        }
        png(&dir.join(format!("companion-{name}.png")), w as u32, h as u32, &sheet);
    }
}

fn pages(dir: &Path, text: &Text) {
    use deepdive_ui::settings;
    for (name, scale, w) in [("100", 1.0f32, 880), ("light", 1.0, 880), ("150", 1.5, 880), ("200", 2.0, 880), ("narrow", 1.0, 420)] {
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
            settings::draw(l, &mut c, 0.0, Touch::default(), &theme, text, scale, true, &deepdive_ui::logo::Logo::still());
            over(&mut sheet, sw, sh, &buf, cw, h, (i % columns) as i32 * (cw + gap), y);
        }
        png(&dir.join(format!("settings-{name}.png")), sw as u32, sh as u32, &sheet);
        text.forget_fonts();
    }
}

/// The logo as it draws itself, and as an icon.
fn logos(dir: &Path) {
    use deepdive_ui::logo::{icon, Logo};
    let (w, h) = (1280, 420);
    let mut sheet: Vec<u8> = (0..w * h).flat_map(|i| if i / w < h / 2 { [36, 33, 31, 255] } else { [250, 250, 250, 255] }).collect();
    for row in 0..2 {
        let mut l = Logo::default();
        for i in 0..8 {
            let at = R::new(30.0, 30.0, 100.0, 100.0);
            let mut buf = vec![0u8; 160 * 160 * 4];
            l.draw(&mut Canvas::new(&mut buf, 160, 160, 0.0, 0.0).unwrap(), at, 1.0);
            over(&mut sheet, w, h, &buf, 160, 160, i * 158, row * h / 2);
            for _ in 0..22 { l.tick(1.0 / 120.0); }
        }
        for (i, n) in [16, 20, 24, 32, 48].into_iter().enumerate() {
            over(&mut sheet, w, h, &icon(n, false), n, n, 30 + i as i32 * 60, row * h / 2 + 158);
            over(&mut sheet, w, h, &icon(n, true), n, n, 430 + i as i32 * 60, row * h / 2 + 158);
        }
    }
    for n in [16, 20, 24, 32, 40, 48, 64, 256] {
        fs::write(dir.join(format!("logo-{n}.bgra")), icon(n, false)).unwrap();
    }
    png(&dir.join("logo.png"), w as u32, h as u32, &sheet);
}
