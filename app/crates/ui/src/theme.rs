//! Colours. One neutral ramp for a dark and one for a light Windows, and one yellow, kept for what needs the person: listening,
//! Live, the step under way and decisions.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Back,
    /// A chosen row, a group of settings.
    Raised,
    /// Hairlines and the island's rim.
    Line,
    Button,
    Text,
    Soft,
    /// The yellow as a surface or a mark.
    Accent,
    OnAccent,
    /// The yellow as words, dark enough to read on a light island.
    AccentText,
    /// Behind yellow words.
    Tint,
    /// A switch that is on.
    Run,
    OnRun,
    /// What is in the porthole.
    Water,
}

const ROLES: usize = 13;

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
        let c = [0x111214, 0x1F2124, 0x2B2D30, 0x2A2D31, 0xEDEEEF, 0x9DA1A7, 0xF5C542, 0x1C1703, 0xF5C542, 0x2F2A1A, 0xEDEEEF, 0x17181A, 0xE4E7EA];
        Self { high_contrast: false, light: false, colours: c.map(rgb) }
    }
}

impl Theme {
    pub fn light() -> Self {
        let c = [0xFCFCFB, 0xF3F3F1, 0xDCDCD8, 0xE3E3DF, 0x1B1C1E, 0x5D6065, 0xF5C542, 0x1C1703, 0x7D5200, 0xFAEABD, 0x1B1C1E, 0xFFFFFF, 0x3A4148];
        Self { high_contrast: false, light: true, colours: c.map(rgb) }
    }

    /// From Windows' own high contrast colours, each as 0xRRGGBB.
    pub fn high_contrast(window: u32, face: u32, text: u32, highlight: u32, on_highlight: u32) -> Self {
        let c = [window, face, text, face, text, text, highlight, on_highlight, text, window, highlight, on_highlight, text];
        let light = rgb(window).iter().map(|v| *v as u32).sum::<u32>() > 382;
        Self { high_contrast: true, light, colours: c.map(rgb) }
    }

    /// The yellow for small marks: darker on a light island, where the bright one could hardly be seen.
    pub fn mark(&self) -> [u8; 3] {
        if self.light && !self.high_contrast { [0xB5, 0x78, 0x00] } else { self.get(Role::Accent) }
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
            (Text, Back), (Soft, Back), (AccentText, Back), (Text, Raised), (Soft, Raised), (AccentText, Raised), (Text, Button), (Soft, Button), (OnAccent, Accent), (AccentText, Tint), (OnRun, Run),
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
