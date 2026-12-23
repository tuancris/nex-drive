use crate::gfx::C;
use nex_core::Cat;

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: C,
    pub side: C,
    pub card: C,
    pub field: C,
    pub line: C,
    pub hover: C,
    pub text: C,
    pub sub: C,
    pub accent: C,
    pub accent2: C,
    pub sel: C,
    pub danger: C,
    pub ok: C,
    pub star: C,
}
const fn c(v: u32) -> C {
    C(v, 1.0)
}
pub const DARK: Theme = Theme {
    dark: true,
    bg: c(0x11141B),
    side: c(0x0C0F15),
    card: c(0x1A1F29),
    field: c(0x171B24),
    line: c(0x282F3D),
    hover: C(0xFFFFFF, 0.06),
    text: c(0xE9ECF3),
    sub: c(0x8D97AA),
    accent: c(0x3E8BFF),
    accent2: c(0x22C7D6),
    sel: C(0x3E8BFF, 0.20),
    danger: c(0xF0616D),
    ok: c(0x3CC48A),
    star: c(0xF6B73C),
};
pub const LIGHT: Theme = Theme {
    dark: false,
    bg: c(0xFFFFFF),
    side: c(0xF4F6FA),
    card: c(0xFFFFFF),
    field: c(0xFFFFFF),
    line: c(0xDFE4EC),
    hover: C(0x1B2A4A, 0.055),
    text: c(0x182033),
    sub: c(0x64708A),
    accent: c(0x1F6BEB),
    accent2: c(0x12AFC0),
    sel: C(0x1F6BEB, 0.13),
    danger: c(0xD13B4A),
    ok: c(0x1E9E68),
    star: c(0xE09A13),
};

/// Color of a file type.
pub fn tint(k: Cat) -> C {
    match k {
        Cat::Folder => c(0xF2B440),
        Cat::Image => c(0x2FA4F5),
        Cat::Video => c(0x9A6BF0),
        Cat::Audio => c(0xD9669E),
        Cat::Doc => c(0x3E7BE8),
        Cat::Archive => c(0xC08A4B),
        Cat::Code => c(0x22B3C4),
        Cat::Other => c(0x8492A9),
    }
}
