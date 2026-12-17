//! Diagnóstico de lentitud: con LUCQA_TRACE=<archivo>, anota en él (con milisegundos desde el
//! arranque) cada tecla enviada, cada lectura de la shell, cada aviso a la ventana y cada
//! pintado. Sin la variable no hace nada.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Trace {
    start: Instant,
    file: Mutex<File>,
}

fn get() -> Option<&'static Trace> {
    static T: OnceLock<Option<Trace>> = OnceLock::new();
    T.get_or_init(|| {
        let path = std::env::var("LUCQA_TRACE").ok().filter(|p| !p.is_empty())?;
        let file = File::create(path).ok()?;
        Some(Trace { start: Instant::now(), file: Mutex::new(file) })
    })
    .as_ref()
}

pub fn on() -> bool {
    get().is_some()
}

pub fn now() -> Instant {
    Instant::now()
}

pub fn log(msg: std::fmt::Arguments) {
    if let Some(t) = get() {
        let ms = t.start.elapsed().as_secs_f64() * 1000.0;
        if let Ok(mut f) = t.file.lock() {
            let _ = writeln!(f, "{ms:.1}\t{msg}");
        }
    }
}

macro_rules! trace {
    ($($a:tt)*) => {
        if crate::trace::on() {
            crate::trace::log(format_args!($($a)*));
        }
    };
}
pub(crate) use trace;

/// Milisegundos desde el arranque (nunca 0, que se usa como «nada»).
pub fn ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Registro de esperas, siempre activo pero escribe muy poco: solo cuando la ventana se
/// queda ocupada o un programa tarda en reaccionar a las teclas. Va a ~/.lucqa_esperas.log
/// (la shell anota ahí también lo suyo) para saber dónde se atasca la escritura.
pub fn slow_log(msg: std::fmt::Arguments) {
    let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) else { return };
    let path = std::path::Path::new(&home).join(".lucqa_esperas.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{}  lucqa-term  {msg}", stamp());
    }
}

#[cfg(windows)]
fn stamp() -> String {
    let mut t = crate::win::SYSTEMTIME::default();
    unsafe { crate::win::GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

#[cfg(not(windows))]
fn stamp() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("{} s (UTC, desde 1970)", s)
}

macro_rules! slow {
    ($($a:tt)*) => {
        crate::trace::slow_log(format_args!($($a)*))
    };
}
pub(crate) use slow;
