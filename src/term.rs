//! Capa mínima sobre la terminal, sin crates. Lo propio de cada sistema está en
//! `term/windows.rs` (API de consola de kernel32) y `term/unix.rs` (termios y secuencias ANSI).

use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[repr(C)]
#[derive(Default)]
pub struct SysTime {
    pub year: u16,
    pub month: u16,
    pub dow: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub ms: u16,
}

static COLOR: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed)
}

pub fn clear_interrupt() {
    INTERRUPTED.store(false, Ordering::Relaxed);
}

/// Fecha y hora local actual.
pub fn now() -> SysTime {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    local_time(d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
}

pub fn init_color() {
    let on = io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() && enable_vt();
    COLOR.store(on, Ordering::Relaxed);
}

pub fn color() -> bool {
    COLOR.load(Ordering::Relaxed)
}

/// Envuelve `s` en un código SGR si `on` y hay código.
pub fn sgr(code: &str, s: &str, on: bool) -> String {
    if on && !code.is_empty() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn paint(code: &str, s: &str) -> String {
    sgr(code, s, color())
}

pub enum Line {
    Text(String),
    Interrupted,
    Eof,
}

/// Una pulsación (solo bajadas de tecla).
#[derive(Clone, Copy, Default)]
pub struct Key {
    pub vk: u16,
    pub ch: u16,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub repeat: u16,
}

pub fn out(s: &str) {
    let mut so = io::stdout().lock();
    let _ = so.write_all(s.as_bytes());
    let _ = so.flush();
}

/// Filas que ocupa el prompt por encima de su última línea, y el ancho de esa línea.
pub fn prompt_shape(prompt: &str, w: i64) -> (i64, i64) {
    let plain = strip_ansi(prompt);
    let mut segs: Vec<&str> = plain.split('\n').collect();
    let last = segs.pop().unwrap_or("");
    let above = segs.iter().map(|s| ((str_width(s) as i64 + w - 1) / w).max(1)).sum();
    (above, str_width(last) as i64)
}

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            if it.peek() == Some(&'[') {
                it.next();
                for c in it.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            } else if it.peek() == Some(&']') {
                for c in it.by_ref() {
                    if c == '\x07' {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn str_width(s: &str) -> usize {
    crate::width::str_width(s)
}

/// Candidatos en columnas (de arriba abajo), con saltos \r\n.
pub fn columns(items: &[String], width: usize) -> String {
    let colw = items.iter().map(|s| str_width(s)).max().unwrap_or(0) + 2;
    let cols = ((width.max(20) - 1) / colw).max(1);
    let rows = items.len().div_ceil(cols);
    let mut out = String::new();
    for r in 0..rows {
        for c in 0..cols {
            if let Some(s) = items.get(c * rows + r) {
                out.push_str(s);
                if (c + 1) * rows + r < items.len() {
                    out.push_str(&" ".repeat(colw - str_width(s)));
                }
            }
        }
        out.push_str("\r\n");
    }
    out
}
