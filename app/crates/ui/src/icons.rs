//! Line icons on a grid of 16, written down as strokes: `r x y w h radius`, `c x y radius`, `l` through points, `z` the same
//! but closed, and `b` a curve from a point along two others to a fourth.

use crate::paint::{rounded, Canvas, R};
use tiny_skia::{PathBuilder, Transform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Mic, Settings, File, Folder, App, Disk, Bolt, Ask, Search, Tick, Close, Stop, Alert, Clock, Chip, Wave, Screen, Keyboard, Link, Down, Up, Back,
}

fn strokes(i: Icon) -> &'static str {
    match i {
        Icon::Mic => "r 5.5 1.5 5 8 2.5 b 3 7.5 3 14.2 13 14.2 13 7.5 l 8 12.5 8 14.5",
        Icon::Settings => "l 2 5 8 5 l 12 5 14 5 l 2 11 4 11 l 8 11 14 11 c 10 5 2 c 6 11 2",
        Icon::File => "z 4 1.5 9 1.5 12.5 5 12.5 14.5 4 14.5 l 9 1.5 9 5 12.5 5",
        Icon::Folder => "z 1.5 3 6 3 7.5 4.8 14.5 4.8 14.5 13 1.5 13",
        Icon::App => "r 2 2 5 5 1 r 9 2 5 5 1 r 2 9 5 5 1 r 9 9 5 5 1",
        Icon::Disk => "r 1.5 4 13 8 2 l 4 9.5 9 9.5 l 12 9.5 12.1 9.5",
        Icon::Bolt => "z 9 1.5 3.5 9 8 9 7 14.5 12.5 7 8 7",
        Icon::Ask => "z 2 3.5 14 3.5 14 11.5 7 11.5 4 14 4 11.5 2 11.5",
        Icon::Search => "c 7 7 4.5 l 10.5 10.5 14 14",
        Icon::Tick => "l 3.5 8.5 6.5 11.5 12.5 4.5",
        Icon::Close => "l 4 4 12 12 l 12 4 4 12",
        Icon::Stop => "r 4 4 8 8 1.5",
        Icon::Alert => "c 8 8 6.3 l 8 4.8 8 8.6 l 8 11.1 8 11.2",
        Icon::Clock => "c 8 8 6.3 l 8 4.5 8 8 10.5 9.5",
        Icon::Chip => "r 4 4 8 8 1.5 l 6.5 4 6.5 1.5 l 9.5 4 9.5 1.5 l 6.5 14.5 6.5 12 l 9.5 14.5 9.5 12 l 4 6.5 1.5 6.5 l 4 9.5 1.5 9.5 l 14.5 6.5 12 6.5 l 14.5 9.5 12 9.5",
        Icon::Wave => "l 2 7 2 9 l 5 4.5 5 11.5 l 8 2 8 14 l 11 5 11 11 l 14 7 14 9",
        Icon::Screen => "r 1.5 2.5 13 8.5 1.5 l 5.5 14 10.5 14",
        Icon::Keyboard => "r 1.5 4 13 8.5 1.5 l 4.5 7 4.6 7 l 8 7 8.1 7 l 11.5 7 11.6 7 l 5 10 11 10",
        Icon::Link => "c 4 8 2.3 c 12 8 2.3 l 6.3 8 9.7 8",
        Icon::Down => "l 4 6 8 10 12 6",
        Icon::Up => "l 4 10 8 6 12 10",
        Icon::Back => "l 10 3.5 5.5 8 10 12.5",
    }
}

/// Fills `at`, a square, with the icon.
pub fn draw(c: &mut Canvas, i: Icon, at: R, ink: [u8; 3], alpha: f32) {
    let u = at.w / 16.0;
    let mut b = PathBuilder::new();
    let mut parts = strokes(i).split(' ').peekable();
    while let Some(kind) = parts.next() {
        let mut n: Vec<f32> = Vec::new();
        while let Some(v) = parts.peek().and_then(|p| p.parse::<f32>().ok()) {
            n.push(v);
            parts.next();
        }
        match (kind, &n[..]) {
            ("r", &[x, y, w, h, r]) => {
                if let Some(p) = rounded(R::new(x, y, w, h), [r; 4]) {
                    b.push_path(&p);
                }
            }
            ("c", &[x, y, r]) => b.push_circle(x, y, r),
            ("b", &[x, y, a, e, f, g, s, t]) => {
                b.move_to(x, y);
                b.cubic_to(a, e, f, g, s, t);
            }
            (_, points) => {
                for (k, p) in points.chunks(2).enumerate() {
                    if k == 0 { b.move_to(p[0], p[1]) } else { b.line_to(p[0], p[1]) }
                }
                if kind == "z" {
                    b.close();
                }
            }
        }
    }
    if let Some(p) = b.finish() {
        c.stroke(&p, 1.5, ink, alpha, Transform::from_translate(at.x, at.y).pre_scale(u, u));
    }
}
