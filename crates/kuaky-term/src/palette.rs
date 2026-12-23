//! Colores ANSI de kuaky (16 base + cubo 6×6×6 + grises), pensados para fondo oscuro. Con
//! un tema claro cambian el texto y el fondo, y lo demás se oscurece hasta poder leerse.

use std::sync::{PoisonError, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn hex(v: u32) -> Self {
        Self { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8 }
    }

    pub fn dim(self) -> Self {
        Self {
            r: (self.r as f32 * 0.66) as u8,
            g: (self.g as f32 * 0.66) as u8,
            b: (self.b as f32 * 0.66) as u8,
        }
    }
}

pub const FOREGROUND: Rgb = Rgb::hex(0xd8dbe2);
pub const DIM_FOREGROUND: Rgb = Rgb::hex(0x8a909c);
pub const BACKGROUND: Rgb = Rgb::hex(0x0b0c0f);
pub const CURSOR: Rgb = Rgb::hex(0x5eead4);
pub const SELECTION: Rgb = Rgb::hex(0x264f4a);

static LIGHT: RwLock<Option<(Rgb, Rgb)>> = RwLock::new(None);

/// Texto y fondo del tema claro en uso; `None` con uno oscuro.
pub fn set_light_colors(colors: Option<(Rgb, Rgb)>) {
    *LIGHT.write().unwrap_or_else(PoisonError::into_inner) = colors;
}

pub(crate) fn light_colors() -> Option<(Rgb, Rgb)> {
    *LIGHT.read().unwrap_or_else(PoisonError::into_inner)
}

/// `text` con contraste para leerse sobre `back` (4.5:1), sin cambiarle el tono.
pub(crate) fn legible(text: Rgb, back: Rgb) -> Rgb {
    let light = |c: Rgb| {
        let part = |v: u8| (v as f32 / 255.).powi(2);
        0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
    };
    let behind = light(back);
    let reads = |c: Rgb| {
        let l = light(c);
        (l.max(behind) + 0.05) / (l.min(behind) + 0.05) >= 4.5
    };
    // Lo mismo a los tres: multiplicar apagaba los colores claros (el rojo salía café).
    let step = |v: u8| if behind > 0.18 { v.saturating_sub(8) } else { v.saturating_add(8) };
    let mut out = text;
    for _ in 0..32 {
        if reads(out) {
            break;
        }
        out = Rgb { r: step(out.r), g: step(out.g), b: step(out.b) };
    }
    out
}

const BASE: [u32; 16] = [
    0x1c1f26, // negro
    0xf87171, // rojo
    0x4ade80, // verde
    0xfacc15, // amarillo
    0x60a5fa, // azul
    0xc084fc, // magenta
    0x5eead4, // cian
    0xd8dbe2, // blanco
    0x555b66, // negro brillante
    0xfca5a5,
    0x86efac,
    0xfde047,
    0x93c5fd,
    0xd8b4fe,
    0x99f6e4,
    0xffffff,
];

pub fn color_for_index(i: usize) -> Rgb {
    match i {
        0..=15 => Rgb::hex(BASE[i]),
        16..=231 => {
            let i = i - 16;
            let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
            Rgb { r: level(i / 36), g: level((i / 6) % 6), b: level(i % 6) }
        }
        232..=255 => {
            let v = (8 + (i - 232) * 10) as u8;
            Rgb { r: v, g: v, b: v }
        }
        _ => FOREGROUND,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xterm_256_table() {
        assert_eq!(color_for_index(16), Rgb::hex(0x000000));
        assert_eq!(color_for_index(231), Rgb::hex(0xffffff));
        assert_eq!(color_for_index(196), Rgb::hex(0xff0000));
        assert_eq!(color_for_index(232), Rgb::hex(0x080808));
    }

    #[test]
    fn colors_read_on_light_and_dark_backgrounds() {
        let (paper, ink) = (Rgb::hex(0xf3ebdb), Rgb::hex(0x14130f));
        assert_eq!(legible(ink, paper), ink, "lo que ya se lee no cambia");
        for i in 0..256 {
            let c = legible(color_for_index(i), paper);
            assert!(c.g < 0x80, "{i}: {c:?}");
        }
        // El rojo sigue siendo rojo, y sobre un bloque oscuro el texto se aclara.
        for i in [1, 9] {
            let red = legible(color_for_index(i), paper);
            assert!(red.r > red.g * 2 && red.r > red.b * 2, "{i}: {red:?}");
        }
        assert!(legible(ink, SELECTION).g > 0xa0);
    }
}
