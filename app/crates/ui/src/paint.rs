//! Drawing into a block of premultiplied blue-green-red-alpha pixels, the order Windows wants. tiny-skia thinks they are
//! red-green-blue, so every colour is handed to it swapped.

use tiny_skia::{BlendMode, Color, FillRule, LineCap, Paint, Path, PathBuilder, PixmapMut, Stroke, Transform};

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
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u8], w: u32, h: u32, ox: f32, oy: f32) -> Option<Self> {
        Some(Self { map: PixmapMut::from_bytes(pixels, w, h)?, ox, oy })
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

    /// Makes everything outside `shapes`, which must not overlap, fully transparent.
    pub fn cut_outside(&mut self, shapes: &[Path]) {
        let mut b = PathBuilder::new();
        let (w, h) = (self.map.width() as f32, self.map.height() as f32);
        if let Some(r) = tiny_skia::Rect::from_xywh(-self.ox - 1.0, -self.oy - 1.0, w + 2.0, h + 2.0) {
            b.push_rect(r);
        }
        for s in shapes {
            b.push_path(s);
        }
        if let Some(p) = b.finish() {
            let paint = Paint { blend_mode: BlendMode::Clear, anti_alias: true, ..Default::default() };
            self.map.fill_path(&p, &paint, FillRule::EvenOdd, self.at(), None);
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
        if let Some(k) = clip {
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
                if a > 0 {
                    let i = ((py * w + px) * 4) as usize;
                    for (d, ink) in data[i..i + 4].iter_mut().zip(ink) {
                        *d = ((ink * a + *d as u32 * (255 - a) + 127) / 255) as u8;
                    }
                }
            }
        }
    }
}

/// A rectangle with its own radius for each corner: top left, top right, bottom right, bottom left.
pub fn rounded(r: R, radii: [f32; 4]) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    // A shape hanging from an edge may use its full height for a corner.
    let most = if radii[0] == 0.0 && radii[1] == 0.0 { r.h.min(r.w / 2.0) } else { r.w.min(r.h) / 2.0 };
    let [a, b, c, d] = radii.map(|v| v.clamp(0.0, most));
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

/// What hangs from the top edge of the screen: flared outwards by `flare` where it meets the edge, round at the bottom. Goes on
/// a little above the edge, so that nothing drawn along its outline shows there.
pub fn hanging(r: R, radius: f32, flare: f32) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let flare = flare.min(r.h * 0.45).max(0.0);
    let c = radius.min(r.w / 2.0).min(r.h - flare).max(0.0);
    const K: f32 = 0.448;
    let (l, t, e, b) = (r.x, r.y, r.right(), r.bottom());
    let mut p = PathBuilder::new();
    p.move_to(l - flare, t - 4.0);
    p.line_to(e + flare, t - 4.0);
    p.line_to(e + flare, t);
    p.cubic_to(e + flare * K, t, e, t + flare * K, e, t + flare);
    p.line_to(e, b - c);
    p.cubic_to(e, b - c * K, e - c * K, b, e - c, b);
    p.line_to(l + c, b);
    p.cubic_to(l + c * K, b, l, b - c * K, l, b - c);
    p.line_to(l, t + flare);
    p.cubic_to(l, t + flare * K, l - flare * K, t, l - flare, t);
    p.close();
    p.finish()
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
    fn outside_the_shape_is_fully_clear_so_clicks_pass_through() {
        let mut px = vec![0u8; 40 * 40 * 4];
        let mut c = Canvas::new(&mut px, 40, 40, 0.0, 0.0).unwrap();
        c.clear(Some([9, 9, 9]));
        c.cut_outside(&[rounded(R::new(10.0, 0.0, 20.0, 20.0), [0.0, 0.0, 6.0, 6.0]).unwrap()]);
        let alpha = |x: usize, y: usize| px[(y * 40 + x) * 4 + 3];
        assert_eq!((alpha(5, 5), alpha(35, 5), alpha(20, 30)), (0, 0, 0));
        assert!(alpha(10, 19) < 60);
        assert_eq!((alpha(20, 10), alpha(11, 1)), (255, 255));
    }
}
