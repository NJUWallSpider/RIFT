use crate::config::Theme;
use ratatui::style::Color;
use std::time::Duration;

/// A resolved brand palette. `Theme::Auto` is resolved before drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
}

impl Mode {
    pub fn resolve(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self::Dark,
            Theme::Light => Self::Light,
            Theme::Auto => detect(),
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

/// Asks the terminal for its background over OSC 11; silent terminals read as dark.
fn detect() -> Mode {
    let mut options = terminal_colorsaurus::QueryOptions::default();
    options.timeout = Duration::from_millis(150);
    match terminal_colorsaurus::theme_mode(options) {
        Ok(terminal_colorsaurus::ThemeMode::Light) => Mode::Light,
        _ => Mode::Dark,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub background: Color,
    pub surface: Color,
    pub foreground: Color,
    pub muted: Color,
    pub faint: Color,
    pub hairline: Color,
    /// The rift itself: the new paradigm and the brand accent.
    pub rift: Color,
    /// The old paradigm: the native solver lane.
    pub old: Color,
    pub verifier: Color,
    pub primal: Color,
    pub dual: Color,
    pub ok: Color,
    pub warning: Color,
    pub error: Color,
}

impl From<Mode> for Palette {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Dark => Self {
                background: rgb(0x12151C),
                surface: rgb(0x1A1F29),
                foreground: rgb(0xF3F6FA),
                muted: rgb(0x9AA3B2),
                faint: rgb(0x5D6676),
                hairline: rgb(0x2A303C),
                rift: rgb(0xE8792F),
                old: rgb(0x8FA6C4),
                verifier: rgb(0xB9A3FA),
                primal: rgb(0xF3F6FA),
                dual: rgb(0x6FB7E8),
                ok: rgb(0x5CCB94),
                warning: rgb(0xE9B949),
                error: rgb(0xF2727A),
            },
            Mode::Light => Self {
                background: rgb(0xF6F7F9),
                surface: rgb(0xE9ECF1),
                foreground: rgb(0x12151C),
                muted: rgb(0x535C6B),
                faint: rgb(0x8C94A2),
                hairline: rgb(0xD3D8E0),
                rift: rgb(0xB24C0C),
                old: rgb(0x3D5778),
                verifier: rgb(0x7050A7),
                primal: rgb(0x12151C),
                dual: rgb(0x14619A),
                ok: rgb(0x16764A),
                warning: rgb(0x8A5A00),
                error: rgb(0xB3262F),
            },
        }
    }
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color) -> f64 {
        let Color::Rgb(r, g, b) = color else {
            unreachable!()
        };
        let channel = |value: u8| {
            let c = f64::from(value) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_colors_meet_wcag_contrast_on_both_backgrounds() {
        for mode in [Mode::Dark, Mode::Light] {
            let p = Palette::from(mode);
            for (name, color) in [
                ("foreground", p.foreground),
                ("muted", p.muted),
                ("rift", p.rift),
                ("old", p.old),
                ("dual", p.dual),
                ("ok", p.ok),
                ("warning", p.warning),
                ("error", p.error),
            ] {
                for (surface, bg) in [("background", p.background), ("surface", p.surface)] {
                    let ratio = contrast(color, bg);
                    assert!(ratio >= 4.5, "{mode:?} {name} on {surface}: {ratio:.2}");
                }
            }
        }
    }
}
