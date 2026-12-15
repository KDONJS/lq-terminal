//! Capa mínima sobre la consola de Windows (FFI directo a kernel32, sin crates).

use std::ffi::c_void;
use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};

type Handle = *mut c_void;

const STD_INPUT_HANDLE: u32 = -10i32 as u32;
const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
const ENABLE_PROCESSED_OUTPUT: u32 = 0x1;
const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x4;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct SmallRect {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

#[repr(C)]
#[derive(Default)]
struct ScreenInfo {
    size: Coord,
    cursor: Coord,
    attrs: u16,
    window: SmallRect,
    max: Coord,
}

#[repr(C)]
#[derive(Default)]
struct FileTime {
    lo: u32,
    hi: u32,
}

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

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(n: u32) -> Handle;
    fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
    fn SetConsoleMode(h: Handle, mode: u32) -> i32;
    fn SetConsoleCtrlHandler(f: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    fn GetConsoleScreenBufferInfo(h: Handle, info: *mut ScreenInfo) -> i32;
    fn SetConsoleTitleW(title: *const u16) -> i32;
    fn ReadConsoleInputW(h: Handle, recs: *mut InputRecord, n: u32, read: *mut u32) -> i32;
    fn PeekConsoleInputW(h: Handle, recs: *mut InputRecord, n: u32, read: *mut u32) -> i32;
    fn FileTimeToLocalFileTime(ft: *const FileTime, out: *mut FileTime) -> i32;
    fn FileTimeToSystemTime(ft: *const FileTime, out: *mut SysTime) -> i32;
    fn SetConsoleCursorPosition(h: Handle, pos: Coord) -> i32;
    fn ReadConsoleOutputCharacterW(h: Handle, buf: *mut u16, len: u32, at: Coord, read: *mut u32) -> i32;
    fn GetConsoleCP() -> u32;
    fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(m: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
    fn GlobalAlloc(flags: u32, size: usize) -> isize;
    fn GlobalLock(h: isize) -> *mut u16;
    fn GlobalUnlock(h: isize) -> i32;
    fn GlobalFree(h: isize) -> isize;
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleCP(cp: u32) -> i32;
    fn SetConsoleOutputCP(cp: u32) -> i32;
}

/// Pone la consola en UTF-8 (65001) para que los programas externos escriban tildes que
/// se lean bien al pasar por tuberías. Devuelve las páginas anteriores para restaurarlas.
pub fn utf8_console() -> Option<(u32, u32)> {
    unsafe {
        let old = (GetConsoleCP(), GetConsoleOutputCP());
        if old.0 == 0 {
            return None; // sin consola
        }
        SetConsoleCP(65001);
        SetConsoleOutputCP(65001);
        Some(old)
    }
}

pub fn restore_console_cp(old: Option<(u32, u32)>) {
    if let Some((i, o)) = old {
        unsafe {
            SetConsoleCP(i);
            SetConsoleOutputCP(o);
        }
    }
}

/// Texto de las filas `from..=to` del búfer de la consola (lo que se ve), sin espacios finales.
pub fn read_rows(from: i64, to: i64) -> String {
    let ((w, _), _) = screen();
    let h = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let mut out = String::new();
    let mut buf = vec![0u16; w.max(1) as usize];
    for y in from.max(0)..=to {
        let mut n = 0u32;
        let ok = unsafe { ReadConsoleOutputCharacterW(h, buf.as_mut_ptr(), w as u32, Coord { x: 0, y: y as i16 }, &mut n) };
        if ok == 0 {
            break;
        }
        out.push_str(String::from_utf16_lossy(&buf[..n as usize]).trim_end());
        out.push('\n');
    }
    out
}

/// INPUT_RECORD con un KEY_EVENT_RECORD dentro (los demás eventos miden lo mismo).
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct InputRecord {
    kind: u16,
    _pad: u16,
    down: i32,
    repeat: u16,
    vk: u16,
    scan: u16,
    ch: u16,
    ctrl: u32,
}

static COLOR: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// Ctrl+C / Ctrl+Break: el shell sobrevive; los procesos hijos reciben la señal y terminan,
/// y los internos largos (sleep, tail -f, find...) miran `interrupted()` para parar.
unsafe extern "system" fn on_ctrl(kind: u32) -> i32 {
    if kind <= 1 {
        INTERRUPTED.store(true, Ordering::Relaxed);
        1
    } else {
        0
    }
}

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

pub fn install_ctrl_handler() {
    unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
}

/// Modo de entrada de la consola, o None si stdin no es una consola (pipe, archivo).
pub fn input_mode() -> Option<u32> {
    let mut m = 0;
    let ok = unsafe { GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &mut m) };
    (ok != 0).then_some(m)
}

/// Restaura el modo de entrada (algunos programas lo dejan alterado al salir).
pub fn set_input_mode(mode: u32) {
    unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), mode) };
}

/// Activa las secuencias ANSI (colores) en la consola. Devuelve false si no se puede.
pub fn enable_vt() -> bool {
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut m = 0;
        if GetConsoleMode(h, &mut m) == 0 {
            return false;
        }
        SetConsoleMode(h, m | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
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

/// Ancho visible de la ventana de consola (80 si no se puede saber).
pub fn width() -> usize {
    let mut info = ScreenInfo::default();
    let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) };
    if ok == 0 {
        return 80;
    }
    (info.window.right - info.window.left + 1).max(20) as usize
}

pub fn set_title(title: &str) {
    let w: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    unsafe { SetConsoleTitleW(w.as_ptr()) };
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

/// Pone la entrada en modo crudo (sin eco, sin línea, Ctrl+C como tecla) y devuelve el
/// modo anterior para restaurarlo.
pub fn raw_input() -> Option<u32> {
    let old = input_mode()?;
    // fuera: procesado (1), línea (2), eco (4), ventana (8), ratón (0x10), VT (0x200)
    set_input_mode(old & !(0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x200));
    Some(old)
}

/// Espera la siguiente pulsación.
pub fn read_key() -> io::Result<Key> {
    let h = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    loop {
        let mut r = InputRecord::default();
        let mut n = 0;
        if unsafe { ReadConsoleInputW(h, &mut r, 1, &mut n) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // Alt+número del teclado numérico y algunos IME entregan el carácter al soltar Alt.
        let alt_code = r.down == 0 && r.vk == 0x12 && r.ch != 0;
        if n == 1 && r.kind == 1 && (r.down != 0 || alt_code) {
            let s = r.ctrl;
            return Ok(Key {
                vk: if alt_code { 0 } else { r.vk },
                ch: r.ch,
                ctrl: s & 0xC != 0 && !alt_code,
                alt: s & 0x3 != 0 && !alt_code,
                shift: s & 0x10 != 0,
                repeat: r.repeat.max(1),
            });
        }
    }
}

/// ¿Hay otra pulsación esperando? (al pegar texto no se redibuja carácter a carácter)
pub fn key_waiting() -> bool {
    let h = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let mut recs = [InputRecord::default(); 16];
    let mut n = 0;
    if unsafe { PeekConsoleInputW(h, recs.as_mut_ptr(), 16, &mut n) } == 0 {
        return false;
    }
    recs[..n as usize].iter().any(|r| r.kind == 1 && r.down != 0)
}

/// (ancho, alto) del búfer de la consola y (columna, fila) del cursor.
pub fn screen() -> ((i64, i64), (i64, i64)) {
    let mut info = ScreenInfo::default();
    unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) };
    ((info.size.x.max(1) as i64, info.size.y.max(1) as i64), (info.cursor.x as i64, info.cursor.y as i64))
}

pub fn goto(x: i64, y: i64) {
    let c = Coord { x: x.clamp(0, i16::MAX as i64) as i16, y: y.clamp(0, i16::MAX as i64) as i16 };
    unsafe { SetConsoleCursorPosition(GetStdHandle(STD_OUTPUT_HANDLE), c) };
}

/// Copia texto al portapapeles. user32 se carga solo al usarlo: la shell no lo necesita
/// para nada más (y cargarlo al arrancar cuesta tiempo y memoria).
pub fn clipboard_set(s: &str) {
    type F0 = unsafe extern "system" fn() -> i32;
    type Open = unsafe extern "system" fn(isize) -> i32;
    type Set = unsafe extern "system" fn(u32, isize) -> isize;
    let text: Vec<u16> = s.encode_utf16().chain([0]).collect();
    unsafe {
        let user32 = LoadLibraryW("user32.dll\0".encode_utf16().collect::<Vec<_>>().as_ptr());
        if user32.is_null() {
            return;
        }
        let f = |name: &[u8]| GetProcAddress(user32, name.as_ptr());
        let (open, empty, set, close) = (f(b"OpenClipboard\0"), f(b"EmptyClipboard\0"), f(b"SetClipboardData\0"), f(b"CloseClipboard\0"));
        if open.is_null() || empty.is_null() || set.is_null() || close.is_null() {
            return;
        }
        type P = *mut std::ffi::c_void;
        let open = std::mem::transmute::<P, Open>(open);
        let empty = std::mem::transmute::<P, F0>(empty);
        let set = std::mem::transmute::<P, Set>(set);
        let close = std::mem::transmute::<P, F0>(close);
        let h = GlobalAlloc(0x0002 /* GMEM_MOVEABLE */, text.len() * 2);
        if h == 0 {
            return;
        }
        let p = GlobalLock(h);
        if p.is_null() {
            GlobalFree(h);
            return;
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
        GlobalUnlock(h);
        if open(0) == 0 {
            GlobalFree(h);
            return;
        }
        empty();
        if set(13 /* CF_UNICODETEXT */, h) == 0 {
            GlobalFree(h); // si no lo aceptó, sigue siendo nuestro
        }
        close();
    }
}

pub fn out(s: &str) {
    let mut so = io::stdout().lock();
    let _ = so.write_all(s.as_bytes());
    let _ = so.flush();
}

/// Ctrl+L: deja la pantalla limpia con el prompt arriba, sin perder lo anterior.
/// `top` es la fila donde empieza el prompt.
/// 1) borra el prompt y la línea en edición (se vuelven a dibujar luego);
/// 2) empuja hacia el historial solo las filas que había encima, con saltos de línea
///    desde la última fila (vale en la consola clásica y en una terminal con ConPTY).
pub fn clear_keep_scrollback(top: i64) {
    let h = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let mut info = ScreenInfo::default();
    unsafe { GetConsoleScreenBufferInfo(h, &mut info) };
    let start = top.max(info.window.top as i64);
    let used = (start - info.window.top as i64) as usize;
    goto(0, start);
    out("\x1b[J");
    if used > 0 {
        goto(0, info.window.bottom as i64);
        out(&"\n".repeat(used));
    }
    unsafe { GetConsoleScreenBufferInfo(h, &mut info) };
    goto(0, info.window.top as i64);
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

/// Convierte un FILETIME (u64) a fecha/hora local.
pub fn local_time(ft: u64) -> SysTime {
    let utc = FileTime { lo: ft as u32, hi: (ft >> 32) as u32 };
    let mut local = FileTime::default();
    let mut st = SysTime::default();
    unsafe {
        FileTimeToLocalFileTime(&utc, &mut local);
        FileTimeToSystemTime(&local, &mut st);
    }
    st
}
