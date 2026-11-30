use crate::config::Theme;
use ratatui::style::Color;

#[derive(Clone, Copy)]
pub struct Palette {
    pub foreground: Color,
    pub background: Color,
    pub muted: Color,
    pub border: Color,
    pub primal: Color,
    pub dual: Color,
    pub adaptive_primal: Color,
    pub adaptive_dual: Color,
    pub warning: Color,
    pub error: Color,
}

impl From<Theme> for Palette {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::Auto => Self {
                foreground: Color::Reset,
                background: Color::Reset,
                muted: Color::Gray,
                border: Color::DarkGray,
                primal: Color::Green,
                dual: Color::Cyan,
                adaptive_primal: Color::Magenta,
                adaptive_dual: Color::Yellow,
                warning: Color::Yellow,
                error: Color::Red,
            },
            Theme::Dark => Self {
                foreground: Color::Rgb(230, 237, 243),
                background: Color::Rgb(13, 17, 23),
                muted: Color::Rgb(150, 162, 177),
                border: Color::Rgb(82, 99, 117),
                primal: Color::Rgb(88, 207, 154),
                dual: Color::Rgb(97, 190, 242),
                adaptive_primal: Color::Rgb(200, 157, 241),
                adaptive_dual: Color::Rgb(245, 194, 101),
                warning: Color::Rgb(245, 194, 101),
                error: Color::Rgb(253, 125, 132),
            },
            Theme::Light => Self {
                foreground: Color::Rgb(30, 41, 59),
                background: Color::Rgb(249, 250, 251),
                muted: Color::Rgb(81, 96, 113),
                border: Color::Rgb(110, 126, 143),
                primal: Color::Rgb(0, 110, 67),
                dual: Color::Rgb(0, 91, 151),
                adaptive_primal: Color::Rgb(119, 53, 173),
                adaptive_dual: Color::Rgb(132, 80, 0),
                warning: Color::Rgb(132, 80, 0),
                error: Color::Rgb(166, 38, 49),
            },
        }
    }
}
