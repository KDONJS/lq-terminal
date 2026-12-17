//! Terminal en macOS y Linux: termios para el modo crudo, ioctl para el tamaño y
//! secuencias ANSI para lo demás. Las teclas se decodifican de bytes (`ESC [ …`) a los
//! mismos `Key` que entrega la consola de Windows (códigos VK), así `editor.rs` no cambia.

use super::{out, Key, SysTime, INTERRUPTED};
use std::collections::VecDeque;
use std::io::{self, IsTerminal, Write};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

#[cfg(target_os = "macos")]
mod c {
    pub type Flag = u64;
    pub const NCCS: usize = 20;
    pub const ISIG: Flag = 0x80;
    pub const ICANON: Flag = 0x100;
    pub const IEXTEN: Flag = 0x400;
    pub const IXON: Flag = 0x200;
    pub const VMIN: usize = 16;
    pub const VTIME: usize = 17;
    pub const TIOCGWINSZ: u64 = 0x4008_7468;
    pub const SIGTSTP: i32 = 18;
    pub type Nfds = u32;
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Termios {
        pub iflag: Flag,
        pub oflag: Flag,
        pub cflag: Flag,
        pub lflag: Flag,
        pub cc: [u8; NCCS],
        pub ispeed: u64,
        pub ospeed: u64,
    }
}

#[cfg(not(target_os = "macos"))]
mod c {
    pub type Flag = u32;
    pub const NCCS: usize = 32;
    pub const ISIG: Flag = 0x1;
    pub const ICANON: Flag = 0x2;
    pub const IEXTEN: Flag = 0x8000;
    pub const IXON: Flag = 0x400;
    pub const VMIN: usize = 6;
    pub const VTIME: usize = 5;
    pub const TIOCGWINSZ: u64 = 0x5413;
    pub const SIGTSTP: i32 = 20;
    pub type Nfds = u64;
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Termios {
        pub iflag: Flag,
        pub oflag: Flag,
        pub cflag: Flag,
        pub lflag: Flag,
        pub line: u8,
        pub cc: [u8; NCCS],
        pub ispeed: u32,
        pub ospeed: u32,
    }
}

const ECHO: c::Flag = 0x8;
const ICRNL: c::Flag = 0x100;
const SIGINT: i32 = 2;

#[repr(C)]
#[derive(Default)]
struct Winsize {
    rows: u16,
    cols: u16,
    _x: u16,
    _y: u16,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: i64,
    zone: *const u8,
}

extern "C" {
    fn tcgetattr(fd: i32, t: *mut c::Termios) -> i32;
    fn tcsetattr(fd: i32, when: i32, t: *const c::Termios) -> i32;
    fn ioctl(fd: i32, req: u64, ...) -> i32;
    fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
    fn poll(fds: *mut PollFd, n: c::Nfds, ms: i32) -> i32;
    fn signal(sig: i32, f: usize) -> usize;
    fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
}

/// Modo de la terminal (termios), para restaurarlo.
pub type Mode = c::Termios;

/// Bytes ya leídos de la entrada que aún no son teclas (p. ej. lo que se tecleó mientras
/// se esperaba la respuesta de la posición del cursor), y teclas ya decodificadas.
static PENDING: Mutex<VecDeque<u8>> = Mutex::new(VecDeque::new());
static KEYS: Mutex<VecDeque<Key>> = Mutex::new(VecDeque::new());

extern "C" fn on_sigint(_: i32) {
    INTERRUPTED.store(true, Ordering::Relaxed);
}

/// Ctrl+C: la shell sobrevive (los hijos reciben SIGINT y terminan). Ctrl+Z se ignora: la
/// shell no tiene control de trabajos y se quedaría esperando a un hijo detenido.
// ponytail: sin control de trabajos (fg/bg); el ignorado de SIGTSTP lo heredan los hijos.
pub fn install_ctrl_handler() {
    unsafe {
        signal(SIGINT, on_sigint as extern "C" fn(i32) as usize);
        signal(c::SIGTSTP, 1 /* SIG_IGN */);
    }
}

/// En Unix la terminal ya habla UTF-8: no hay páginas de códigos que cambiar.
pub fn utf8_console() -> Option<(u32, u32)> {
    None
}

pub fn restore_console_cp(_: Option<(u32, u32)>) {}

/// Leer lo que ya está en pantalla no se puede desde una terminal Unix.
// ponytail: sin esto, «??» (explicar el error) no ve la salida; lucqa-term podría dársela.
pub fn read_rows(_from: i64, _to: i64) -> String {
    String::new()
}

pub fn input_mode() -> Option<Mode> {
    let mut t = std::mem::MaybeUninit::<Mode>::uninit();
    (unsafe { tcgetattr(0, t.as_mut_ptr()) } == 0).then(|| unsafe { t.assume_init() })
}

pub fn set_input_mode(mode: Mode) {
    unsafe { tcsetattr(0, 0 /* TCSANOW */, &mode) };
}

pub fn enable_vt() -> bool {
    io::stdout().is_terminal()
}

fn winsize() -> Option<(i64, i64)> {
    let mut ws = Winsize::default();
    let ok = unsafe { ioctl(1, c::TIOCGWINSZ, &mut ws as *mut Winsize) } == 0
        || unsafe { ioctl(0, c::TIOCGWINSZ, &mut ws as *mut Winsize) } == 0;
    (ok && ws.cols > 0 && ws.rows > 0).then_some((ws.cols as i64, ws.rows as i64))
}

pub fn width() -> usize {
    winsize().map_or(80, |(w, _)| (w as usize).max(20))
}

pub fn set_title(title: &str) {
    if io::stdout().is_terminal() {
        out(&format!("\x1b]0;{title}\x07"));
    }
}

/// Modo crudo: sin eco, sin línea, Ctrl+C y Ctrl+Z como teclas. Devuelve el anterior.
pub fn raw_input() -> Option<Mode> {
    let old = input_mode()?;
    let mut t = old;
    t.lflag &= !(c::ICANON | ECHO | c::ISIG | c::IEXTEN);
    t.iflag &= !(c::IXON | ICRNL);
    t.cc[c::VMIN] = 1;
    t.cc[c::VTIME] = 0;
    set_input_mode(t);
    Some(old)
}

/// ¿Llega un byte en `ms` milisegundos?
fn ready(ms: i32) -> bool {
    let mut p = PollFd { fd: 0, events: 1 /* POLLIN */, revents: 0 };
    unsafe { poll(&mut p, 1, ms) > 0 }
}

/// Siguiente byte de la entrada; `wait` en ms (-1: sin límite). None si no llegó.
fn byte(wait: i32) -> Option<u8> {
    if let Some(b) = PENDING.lock().unwrap().pop_front() {
        return Some(b);
    }
    if wait >= 0 && !ready(wait) {
        return None;
    }
    let mut b = 0u8;
    loop {
        match unsafe { read(0, &mut b, 1) } {
            1 => return Some(b),
            // EINTR (llegó una señal, p. ej. Ctrl+C con ISIG): se reintenta.
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => continue,
            _ => return None,
        }
    }
}

const VK_BACK: u16 = 0x08;
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_DELETE: u16 = 0x2E;

fn key(vk: u16, ch: u16) -> Key {
    Key { vk, ch, repeat: 1, ..Default::default() }
}

/// Modificadores de xterm (`ESC [ 1 ; m X`): m-1 = Mayús 1, Alt 2, Ctrl 4.
fn with_mods(mut k: Key, m: u32) -> Key {
    let m = m.saturating_sub(1);
    k.shift = m & 1 != 0;
    k.alt = m & 2 != 0;
    k.ctrl = m & 4 != 0;
    k
}

/// Tecla a partir de una secuencia `ESC [ params final` o `ESC O final`.
fn csi(params: &str, fin: u8) -> Option<Key> {
    let mut p = params.split(';').map(|n| n.parse::<u32>().unwrap_or(1));
    let first = p.next().unwrap_or(1);
    let mods = p.next().unwrap_or(1);
    let vk = match fin {
        b'A' => VK_UP,
        b'B' => VK_DOWN,
        b'C' => VK_RIGHT,
        b'D' => VK_LEFT,
        b'H' => VK_HOME,
        b'F' => VK_END,
        b'Z' => return Some(Key { shift: true, ..key(VK_TAB, 9) }),
        b'~' => match first {
            1 | 7 => VK_HOME,
            4 | 8 => VK_END,
            3 => VK_DELETE,
            _ => return None,
        },
        _ => return None,
    };
    Some(with_mods(key(vk, 0), mods))
}

/// Lee bytes hasta tener una tecla completa.
fn decode() -> io::Result<Key> {
    let b = byte(-1).ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
    Ok(match b {
        0x1B => match byte(30) {
            None => key(VK_ESCAPE, 0x1B),
            Some(b'[') | Some(b'O') => {
                let mut params = String::new();
                loop {
                    match byte(30) {
                        Some(c @ 0x40..=0x7E) => break csi(&params, c).unwrap_or_default(),
                        Some(c) => params.push(c as char),
                        None => break Key::default(),
                    }
                }
            }
            // Alt+tecla llega como ESC seguido de la tecla.
            Some(c) => {
                PENDING.lock().unwrap().push_front(c);
                Key { alt: true, ..decode()? }
            }
        },
        0x0D => key(VK_RETURN, 0x0D),
        // \n: salto de línea de un pegado (lucqa-term lo manda así) o Ctrl+J; no ejecuta.
        0x0A => Key { ctrl: true, ..key(VK_RETURN, 0x0A) },
        0x09 => key(VK_TAB, 0x09),
        0x7F => key(VK_BACK, 0x08),
        // Ctrl+Retroceso suele mandar 0x08: borra la palabra, como en Windows.
        0x08 => Key { ctrl: true, ..key(VK_BACK, 0x7F) },
        0x00..=0x1F => Key { ctrl: true, ..key(0x40 + b as u16, b as u16) },
        0x20..=0x7F => {
            let vk = if b.is_ascii_alphanumeric() { b.to_ascii_uppercase() as u16 } else { 0 };
            key(vk, b as u16)
        }
        _ => {
            // UTF-8 de varios bytes: se completa y se entrega en unidades UTF-16.
            let n = match b {
                0xF0.. => 4,
                0xE0.. => 3,
                _ => 2,
            };
            let mut v = vec![b];
            for _ in 1..n {
                match byte(30) {
                    Some(c) => v.push(c),
                    None => break,
                }
            }
            let s = String::from_utf8_lossy(&v).into_owned();
            let mut units = s.encode_utf16();
            let first = units.next().unwrap_or(0xFFFD);
            KEYS.lock().unwrap().extend(units.map(|u| key(0, u)));
            key(0, first)
        }
    })
}

pub fn read_key() -> io::Result<Key> {
    if let Some(k) = KEYS.lock().unwrap().pop_front() {
        return Ok(k);
    }
    loop {
        let k = decode()?;
        if k.vk != 0 || k.ch != 0 {
            return Ok(k);
        }
    }
}

pub fn key_waiting() -> bool {
    !KEYS.lock().unwrap().is_empty() || !PENDING.lock().unwrap().is_empty() || ready(0)
}

/// Posición del cursor (0-based) preguntando a la terminal (`ESC [ 6 n` → `ESC [ f ; c R`).
/// Lo que llegue antes de la respuesta (teclas escritas) se guarda para `read_key`.
fn cursor() -> Option<(i64, i64)> {
    let old = input_mode()?;
    let mut t = old;
    t.lflag &= !(c::ICANON | ECHO);
    set_input_mode(t);
    out("\x1b[6n");
    let mut seen = Vec::new();
    let mut pos = None;
    while let Some(b) = byte(500) {
        seen.push(b);
        if b == b'R' {
            if let Some(i) = seen.iter().rposition(|&c| c == 0x1B) {
                let body = String::from_utf8_lossy(&seen[i + 1..seen.len() - 1]).into_owned();
                if let Some((r, c)) = body.strip_prefix('[').and_then(|s| s.split_once(';')) {
                    if let (Ok(r), Ok(c)) = (r.parse::<i64>(), c.parse::<i64>()) {
                        seen.truncate(i);
                        pos = Some((c - 1, r - 1));
                        break;
                    }
                }
            }
        }
    }
    PENDING.lock().unwrap().extend(seen);
    set_input_mode(old);
    pos
}

/// (ancho, alto) de la ventana y (columna, fila) del cursor dentro de ella.
pub fn screen() -> ((i64, i64), (i64, i64)) {
    let (w, h) = winsize().unwrap_or((80, 24));
    (( w, h), cursor().unwrap_or((0, h - 1)))
}

pub fn goto(x: i64, y: i64) {
    out(&format!("\x1b[{};{}H", y.max(0) + 1, x.max(0) + 1));
}

/// Copia al portapapeles con la herramienta del sistema.
pub fn clipboard_set(s: &str) {
    let tools: &[&[&str]] = if cfg!(target_os = "macos") {
        &[&["pbcopy"]]
    } else {
        &[&["wl-copy"], &["xclip", "-selection", "clipboard"], &["xsel", "-ib"]]
    };
    for t in tools {
        let child = std::process::Command::new(t[0])
            .args(&t[1..])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut c) = child {
            if let Some(mut i) = c.stdin.take() {
                let _ = i.write_all(s.as_bytes());
            }
            let _ = c.wait();
            return;
        }
    }
}

/// Ctrl+L: limpia la pantalla dejando el prompt arriba; las filas de encima se empujan al
/// historial de la terminal con saltos de línea desde la última fila (como en Windows).
pub fn clear_keep_scrollback(top: i64) {
    let (_, h) = winsize().unwrap_or((80, 24));
    let start = top.max(0);
    goto(0, start);
    out("\x1b[J");
    if start > 0 {
        goto(0, h - 1);
        out(&"\n".repeat(start as usize));
    }
    goto(0, 0);
}

/// Convierte un FILETIME (100 ns desde 1601) a fecha/hora local.
pub fn local_time(ft: u64) -> SysTime {
    let secs = (ft / 10_000_000) as i64 - 11_644_473_600;
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    unsafe { localtime_r(&secs, &mut tm) };
    SysTime {
        year: (tm.year + 1900) as u16,
        month: (tm.mon + 1) as u16,
        dow: tm.wday as u16,
        day: tm.mday as u16,
        hour: tm.hour as u16,
        minute: tm.min as u16,
        second: tm.sec as u16,
        ms: ((ft / 10_000) % 1000) as u16,
    }
}

/// En Unix las rutas de red montadas parecen locales: no se distinguen.
pub fn is_remote(_p: &str) -> bool {
    false
}
