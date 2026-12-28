//! Drawing into a block of premultiplied blue-green-red-alpha pixels, the order Windows wants. tiny-skia thinks they are
//! red-green-blue, so every colour is handed to it swapped.

use tiny_skia::{Color, FillRule, LineCap, Paint, Path, PathBuilder, PixmapMut, Stroke, Transform};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn grow(&self, by: f32) -> Self {
        Self::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
    }
    pub fn overlaps(&self, o: &R) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    /// The share of it that lies inside another one.
    pub fn inside(&self, o: &R) -> f32 {
        let (w, h) = (self.right().min(o.right()) - self.x.max(o.x), self.bottom().min(o.bottom()) - self.y.max(o.y));
        w.max(0.0) * h.max(0.0) / (self.w * self.h).max(1.0)
    }
    pub fn union(&self, o: &R) -> Self {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Self::new(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }
}

/// How strongly each pixel of a line of text is covered.
pub struct Mask {
    pub w: i32,
    pub h: i32,
    /// How far the first pixel lies left of where the text starts.
    pub pad: i32,
    pub cover: Vec<u8>,
}

pub struct Canvas<'a> {
    map: PixmapMut<'a>,
    /// What to add to a drawing position to get a pixel position.
    pub ox: f32,
    pub oy: f32,
    /// Text ends where the box that it lies in ends.
    pub clip: Option<R>,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u8], w: u32, h: u32, ox: f32, oy: f32) -> Option<Self> {
        Some(Self { map: PixmapMut::from_bytes(pixels, w, h)?, ox, oy, clip: None })
    }

    pub fn clear(&mut self, c: Option<[u8; 3]>) {
        self.map.fill(match c {
            Some([r, g, b]) => Color::from_rgba8(b, g, r, 255),
            None => Color::TRANSPARENT,
        });
    }

    fn paint(c: [u8; 3], alpha: f32) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba(c[2] as f32 / 255.0, c[1] as f32 / 255.0, c[0] as f32 / 255.0, alpha.clamp(0.0, 1.0)).unwrap());
        p.anti_alias = true;
        p
    }

    fn at(&self) -> Transform {
        Transform::from_translate(self.ox, self.oy)
    }

    pub fn fill(&mut self, path: &Path, c: [u8; 3], alpha: f32, turn: Transform) {
        if alpha > 0.003 {
            let at = turn.post_concat(self.at());
            self.map.fill_path(path, &Self::paint(c, alpha), FillRule::Winding, at, None);
        }
    }

    pub fn stroke(&mut self, path: &Path, width: f32, c: [u8; 3], alpha: f32, turn: Transform) {
        if alpha > 0.003 {
            let at = turn.post_concat(self.at());
            let stroke = Stroke { width, line_cap: LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
            self.map.stroke_path(path, &Self::paint(c, alpha), &stroke, at, None);
        }
    }

    pub fn round(&mut self, r: R, radius: f32, c: [u8; 3], alpha: f32) {
        if let Some(p) = rounded(r, [radius; 4]) {
            self.fill(&p, c, alpha, Transform::identity());
        }
    }

    pub fn outline(&mut self, r: R, radius: f32, width: f32, c: [u8; 3], alpha: f32) {
        if let Some(p) = rounded(r.grow(-width / 2.0), [radius - width / 2.0; 4]) {
            self.stroke(&p, width, c, alpha, Transform::identity());
        }
    }

    /// A filled rectangle with straight corners. Written by hand because the mark has hundreds of them in every frame.
    pub fn square(&mut self, r: R, c: [u8; 3], alpha: f32) {
        let (w, h) = (self.map.width() as i32, self.map.height() as i32);
        let (x0, y0) = (r.x + self.ox, r.y + self.oy);
        let (x1, y1) = (x0 + r.w, y0 + r.h);
        // How much of pixel `p` lies between `a` and `b`.
        let part = |p: i32, a: f32, b: f32| (b.min(p as f32 + 1.0) - a.max(p as f32)).clamp(0.0, 1.0);
        let ink = [c[2] as u32, c[1] as u32, c[0] as u32, 255];
        let data = self.map.data_mut();
        for y in (y0.floor() as i32).max(0)..(y1.ceil() as i32).min(h) {
            let tall = part(y, y0, y1) * alpha.clamp(0.0, 1.0) * 255.0;
            for x in (x0.floor() as i32).max(0)..(x1.ceil() as i32).min(w) {
                let i = ((y * w + x) * 4) as usize;
                over(&mut data[i..i + 4], ink, (tall * part(x, x0, x1)).round() as u32);
            }
        }
    }

    /// The soft shadow that a box at `r` throws, blurred by `soft`. Left out under the box itself, which covers it.
    pub fn shadow(&mut self, r: R, round: f32, down: f32, soft: f32, c: [u8; 3], alpha: f32) {
        let (w, h) = (self.map.width() as i32, self.map.height() as i32);
        let round = round.min(r.w.min(r.h) / 2.0);
        let (cx, cy) = (r.x + self.ox + r.w / 2.0, r.y + self.oy + r.h / 2.0);
        // How far a point lies outside a box with round corners; less than nothing inside it.
        let far = |x: f32, y: f32| {
            let (x, y) = (x.abs() - r.w / 2.0 + round, y.abs() - r.h / 2.0 + round);
            (if x > 0.0 && y > 0.0 { x.hypot(y) } else { x.max(y) }) - round
        };
        // A thin box throws less of it, and it fades in a smooth step over its edge.
        let deep = soft / 2.0;
        let step = |v: f32| 1.0 / (1.0 + (1.7 * v / deep).exp());
        let most = alpha.clamp(0.0, 1.0) * 255.0 * (1.0 - 2.0 * step(r.w.min(r.h) / 2.0));
        let reach = soft * 1.5;
        let fade: Vec<u32> = (0..=(reach * 8.0) as usize).map(|i| (step(i as f32 / 4.0 - reach) * most).round() as u32).collect();
        let ink = [c[2] as u32, c[1] as u32, c[0] as u32, 255];
        let (wide, tall) = (r.w / 2.0 + reach, r.h / 2.0 + reach);
        let data = self.map.data_mut();
        for py in ((cy + down - tall).floor() as i32).max(0)..((cy + down + tall).ceil() as i32).min(h) {
            let y = py as f32 + 0.5 - cy;
            for px in ((cx - wide).floor() as i32).max(0)..((cx + wide).ceil() as i32).min(w) {
                let x = px as f32 + 0.5 - cx;
                if far(x, y) > -1.0 {
                    let i = ((py * w + px) * 4) as usize;
                    let at = ((far(x, y - down) + reach) * 4.0).max(0.0) as usize;
                    over(&mut data[i..i + 4], ink, fade.get(at).copied().unwrap_or(0));
                }
            }
        }
    }

    /// One line of text with its top left corner at `x`, `y`, kept inside `clip`.
    pub fn text(&mut self, m: &Mask, x: f32, y: f32, c: [u8; 3], alpha: f32, clip: Option<R>) {
        let strength = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
        if strength == 0 {
            return;
        }
        let (w, h) = (self.map.width() as i32, self.map.height() as i32);
        let (left, top) = ((x + self.ox).round() as i32 - m.pad, (y + self.oy).round() as i32);
        let (mut x0, mut y0, mut x1, mut y1) = (left.max(0), top.max(0), (left + m.w).min(w), (top + m.h).min(h));
        for k in clip.iter().chain(&self.clip) {
            x0 = x0.max((k.x + self.ox).floor() as i32);
            y0 = y0.max((k.y + self.oy).round() as i32);
            x1 = x1.min((k.right() + self.ox).ceil() as i32);
            y1 = y1.min((k.bottom() + self.oy).round() as i32);
        }
        let data = self.map.data_mut();
        let ink = [c[2] as u32, c[1] as u32, c[0] as u32, 255];
        for py in y0..y1 {
            for px in x0..x1 {
                let a = m.cover[((py - top) * m.w + px - left) as usize] as u32 * strength / 256;
                let i = ((py * w + px) * 4) as usize;
                over(&mut data[i..i + 4], ink, a);
            }
        }
    }
}

/// A rectangle with its own radius for each corner: top left, top right, bottom right, bottom left.
pub fn rounded(r: R, radii: [f32; 4]) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let [a, b, c, d] = radii.map(|v| v.clamp(0.0, r.w.min(r.h) / 2.0));
    const K: f32 = 0.448;
    let mut p = PathBuilder::new();
    p.move_to(r.x + a, r.y);
    p.line_to(r.right() - b, r.y);
    p.cubic_to(r.right() - b * K, r.y, r.right(), r.y + b * K, r.right(), r.y + b);
    p.line_to(r.right(), r.bottom() - c);
    p.cubic_to(r.right(), r.bottom() - c * K, r.right() - c * K, r.bottom(), r.right() - c, r.bottom());
    p.line_to(r.x + d, r.bottom());
    p.cubic_to(r.x + d * K, r.bottom(), r.x, r.bottom() - d * K, r.x, r.bottom() - d);
    p.line_to(r.x, r.y + a);
    p.cubic_to(r.x, r.y + a * K, r.x + a * K, r.y, r.x + a, r.y);
    p.close();
    p.finish()
}

/// Lays a colour of strength `a`, up to 255, over one pixel.
fn over(d: &mut [u8], ink: [u32; 4], a: u32) {
    if a > 0 {
        for (d, ink) in d.iter_mut().zip(ink) {
            *d = ((ink * a + *d as u32 * (255 - a) + 127) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_are_blue_green_red_alpha() {
        let mut px = vec![0u8; 8 * 8 * 4];
        let mut c = Canvas::new(&mut px, 8, 8, 0.0, 0.0).unwrap();
        c.round(R::new(0.0, 0.0, 8.0, 8.0), 0.0, [0xF2, 0x6B, 0x3A], 1.0);
        let i = (4 * 8 + 4) * 4;
        assert_eq!(&px[i..i + 4], &[0x3A, 0x6B, 0xF2, 255]);
        let m = Mask { w: 8, h: 8, pad: 0, cover: vec![255; 64] };
        let mut c = Canvas::new(&mut px, 8, 8, 0.0, 0.0).unwrap();
        c.text(&m, 0.0, 0.0, [1, 2, 3], 1.0, None);
        assert_eq!(&px[i..i + 4], &[3, 2, 1, 255]);
    }

    #[test]
    fn squares_are_exact_and_soft_only_between_pixels() {
        let mut px = vec![0u8; 8 * 8 * 4];
        let mut c = Canvas::new(&mut px, 8, 8, 0.0, 0.0).unwrap();
        c.square(R::new(1.0, 1.0, 3.0, 3.0), [255; 3], 1.0);
        c.square(R::new(5.5, 1.0, 2.0, 1.0), [255; 3], 1.0);
        c.square(R::new(-3.0, 6.0, 40.0, 40.0), [255; 3], 0.5); // reaches beyond the picture
        let a = |x: usize, y: usize| px[(y * 8 + x) * 4 + 3];
        assert_eq!((a(0, 1), a(1, 1), a(3, 3), a(4, 3)), (0, 255, 255, 0));
        assert_eq!((a(5, 1), a(6, 1), a(7, 1), a(6, 2)), (128, 255, 128, 0));
        assert_eq!((a(0, 5), a(0, 6), a(7, 7)), (0, 128, 128));
    }

    #[test]
    fn a_shadow_fades_out_and_leaves_the_box_free() {
        let (mut px, at) = (vec![0u8; 160 * 140 * 4], R::new(40.0, 40.0, 80.0, 44.0));
        let mut c = Canvas::new(&mut px, 160, 140, 0.0, 0.0).unwrap();
        c.shadow(at, 12.0, 10.0, 24.0, [0; 3], 0.22);
        let a = |x: usize, y: usize| px[(y * 160 + x) * 4 + 3];
        assert_eq!((a(80, 62), a(1, 62), a(80, 1)), (0, 0, 0));
        assert!(a(80, 86) > 30 && a(80, 100) < a(80, 90) && a(80, 86) > a(80, 38), "darkest just below: {} {} {}", a(80, 86), a(80, 100), a(80, 38));
    }
}
