//! Caracteres especiales del tema, compartidos por la shell y la terminal.
//!
//! Los íconos (logos de svgl.app y los propios) van en el área de uso privado de Unicode
//! a partir de U+E900: ocupan una columna, como para conhost, y lucqa-term los dibuja en
//! color sobre esa celda y la siguiente (que la shell deja siempre en blanco).
//! Los separadores powerline (U+E0B0..U+E0B7) también los dibuja la terminal, a medida.

include!(concat!(env!("OUT_DIR"), "/icon_names.rs"));

pub const ICON_BASE: u32 = 0xE900;

#[allow(dead_code)]
pub fn icon(name: &str) -> Option<char> {
    let i = ICON_NAMES.iter().position(|n| *n == name)?;
    char::from_u32(ICON_BASE + i as u32)
}

#[allow(dead_code)]
pub fn icon_index(c: char) -> Option<usize> {
    let i = (c as u32).checked_sub(ICON_BASE)? as usize;
    (i < ICON_NAMES.len()).then_some(i)
}

#[allow(dead_code)]
pub fn is_powerline(c: char) -> bool {
    matches!(c as u32, 0xE0B0..=0xE0B7)
}
