//! Colours. One neutral ramp for a dark and one for a light Windows, and one bright colour, amber or orange, kept for the mark
//! and for what needs the person: Live, the step under way and decisions.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Back,
    /// A chosen row, a group of settings.
    Raised,
    /// Hairlines.
    Line,
    Button,
    Text,
    Soft,
    /// The bright colour as a surface.
    Accent,
    OnAccent,
    /// The bright colour as words, and in the mark when it asks or warns. Dark enough to read on a light island.
    AccentText,
    /// Behind such words.
    Tint,
    /// The button that acts, and a switch that is on.
    Run,
    OnRun,
    /// A dot of the mark that is lit.
    Cell,
    /// The thin edge round everything that floats.
    Edge,
}

const ROLES: usize = 14;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub high_contrast: bool,
    pub light: bool,
    colours: [[u8; 3]; ROLES],
}

const fn rgb(v: u32) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

impl Default for Theme {
    fn default() -> Self {
        let c = [0x1C1F1E, 0x272B29, 0x3F4543, 0x343937, 0xF3F5F0, 0xB3BAB5, 0xFFB224, 0x1A1300, 0xFF8A5C, 0x3A2A22, 0xF3F5F0, 0x1C1F1E, 0xFFC04D, 0x6B7370];
        Self { high_contrast: false, light: false, colours: c.map(rgb) }
    }
}

impl Theme {
    pub fn light() -> Self {
        let c = [0xF8F9F6, 0xF0F2ED, 0xCFD4CD, 0xE2E5DF, 0x171918, 0x505653, 0xFF6A2B, 0x171918, 0xC93A00, 0xFDEEE7, 0x171918, 0xF8F9F6, 0x171918, 0x171918];
        Self { high_contrast: false, light: true, colours: c.map(rgb) }
    }

    /// From Windows' own high contrast colours, each as 0xRRGGBB.
    pub fn high_contrast(window: u32, face: u32, text: u32, highlight: u32, on_highlight: u32) -> Self {
        let c = [window, face, text, face, text, text, highlight, on_highlight, text, window, highlight, on_highlight, text, text];
        let light = rgb(window).iter().map(|v| *v as u32).sum::<u32>() > 382;
        Self { high_contrast: true, light, colours: c.map(rgb) }
    }

    /// The bright colour for small marks: darker on a light island, where it could hardly be seen otherwise.
    pub fn mark(&self) -> [u8; 3] {
        if self.light && !self.high_contrast { self.get(Role::AccentText) } else { self.get(Role::Accent) }
    }

    /// The mark while it asks or warns.
    pub fn hot(&self) -> [u8; 3] {
        self.get(if self.high_contrast { Role::Accent } else { Role::AccentText })
    }

    /// How much of the text colour shows in a dot that is not lit.
    pub fn unlit(&self) -> f32 {
        if self.high_contrast { 0.22 } else if self.light { 0.13 } else { 0.11 }
    }

    /// Lies under what is drawn over other programs, so that it stands out from light and dark ones alike.
    pub fn under(&self) -> [u8; 3] {
        if self.high_contrast { self.get(Role::Back) } else if self.light { [255; 3] } else { [0x14, 0x16, 0x15] }
    }

    pub fn shade(&self) -> [u8; 3] {
        if self.light { [20, 24, 22] } else { [0; 3] }
    }

    pub fn get(&self, r: Role) -> [u8; 3] {
        self.colours[r as usize]
    }
}

pub fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(c: [u8; 3]) -> f32 {
        let f = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    }

    #[test]
    fn text_is_readable_on_every_surface_it_sits_on() {
        use Role::*;
        let pairs = [
            (Text, Back), (Soft, Back), (AccentText, Back), (Text, Raised), (Soft, Raised), (AccentText, Raised), (Text, Button), (Soft, Button), (OnAccent, Accent), (AccentText, Tint), (OnRun, Run), (Cell, Back),
        ];
        for (name, t) in [("dark", Theme::default()), ("light", Theme::light())] {
            for (a, b) in pairs {
                let (x, y) = (light(t.get(a)), light(t.get(b)));
                let ratio = (x.max(y) + 0.05) / (x.min(y) + 0.05);
                assert!(ratio >= 4.5, "{name}: {a:?} on {b:?} is only {ratio:.1}");
            }
        }
    }
}
