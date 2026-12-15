//! lucqa-term: terminal ligera con ventana propia (Win32 + GDI + ConPTY, sin crates).
//!
//! Pestañas (Ctrl+Mayús+T), modo Quake (`--quake`: baja desde arriba con Win+º),
//! Ctrl+clic en rutas y URLs, búsqueda en el historial (Ctrl+Mayús+F) y progreso en la
//! barra de tareas para las órdenes largas.
#![windows_subsystem = "windows"]

mod agents;
mod gdip;
#[path = "../../glyphs.rs"]
mod glyphs;
mod links;
mod menu;
mod opts;
mod pty;
#[path = "../../ssh.rs"]
#[allow(dead_code)] // la terminal solo usa los servidores de config
mod ssh;
mod taskbar;
mod vt;
mod win;
#[path = "../../width.rs"]
mod width;

use pty::Pty;
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};
use vt::{Cell, Color, Row, Term, BOLD, DIM, INVERSE, UNDER};
use win::*;

// ---------------------------------------------------------------- tema

const BG: u32 = 0x16161E;
const FG: u32 = 0xC8D0F0;
const CURSOR: u32 = 0xE8B86C;
const SEL_BG: u32 = 0x33467C;
const BAR_BG: u32 = 0x0E0E14;
const TAB_BG: u32 = 0x1F2030;
const TAB_DIM: u32 = 0x7A82A8;
const HIT_BG: u32 = 0x5A4520;
const HIT_CUR: u32 = 0xE0AF68;
const LINK: u32 = 0x7AA2F7;
const TAB_HOVER: u32 = 0x2A2D42; // fondo al pasar el ratón por la barra
const CLOSE_RED: u32 = 0xC42B1C; // el rojo del botón cerrar de Windows
const ANSI: [u32; 16] = [
    0x1F2030, 0xF7768E, 0x9ECE6A, 0xE0AF68, 0x7AA2F7, 0xBB9AF7, 0x7DCFFF, 0xA9B1D6, //
    0x545C7E, 0xFF8FA3, 0xB5E07F, 0xF0C27F, 0x91B4FF, 0xCBB0FF, 0x9EDBFF, 0xE0E6FF,
];
const FONT_PT: i32 = 11;

/// Tamaño de letra inicial: LUCQA_FONT_SIZE (puntos) o 11.
fn font_pt() -> i32 {
    env::var("LUCQA_FONT_SIZE").ok().and_then(|s| s.trim().parse().ok()).map_or(FONT_PT, |p: i32| p.clamp(6, 40))
}
const PAD: i32 = 8; // a 96 ppp

fn palette(i: u8) -> u32 {
    match i {
        0..=15 => rgb(ANSI[i as usize]),
        16..=231 => {
            let i = i as u32 - 16;
            let lv = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            lv(i / 36) | lv((i / 6) % 6) << 8 | lv(i % 6) << 16
        }
        _ => {
            let g = 8 + (i as u32 - 232) * 10;
            g | g << 8 | g << 16
        }
    }
}

fn blend(a: u32, b: u32) -> u32 {
    let ch = |s: u32| ((((a >> s) & 0xFF) + ((b >> s) & 0xFF)) / 2) << s;
    ch(0) | ch(8) | ch(16)
}

// ---------------------------------------------------------------- estado compartido

const WM_APP_DIRTY: u32 = WM_APP + 1; // wparam: id de la pestaña
const WM_APP_EXIT: u32 = WM_APP + 2; // wparam: id de la pestaña cuya shell terminó
const WM_APP_TOGGLE: u32 = WM_APP + 3; // otra instancia de --quake pide mostrar/ocultar
const TIMER_BUSY: usize = 1;
const TIMER_SLIDE: usize = 2;
const TIMER_SYNC: usize = 3; // salida sincronizada (2026): pintar igualmente si tarda
const TIMER_AGENT: usize = 4; // mira si los agentes que trabajaban han parado
const TIMER_TIP: usize = 5; // el ratón lleva un rato sobre una pestaña: su ficha
const TIMER_STATS: usize = 6; // ficha abierta: memoria y CPU al día
const WM_APP_TRAY: u32 = WM_APP + 4; // el aviso de Windows (o su ícono) se pulsó o se fue
const BUSY_DELAY: Duration = Duration::from_millis(1500);

struct Shared {
    id: usize,
    term: Mutex<Term>,
    pty: Pty,
    dirty: AtomicBool,
}

impl Shared {
    fn term(&self) -> MutexGuard<'_, Term> {
        self.term.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Hilo lector: salida de la shell -> emulador -> aviso a la ventana (como mucho uno pendiente).
fn spawn_reader(sh: Arc<Shared>, hwnd: HWND) {
    thread::spawn(move || {
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = sh.pty.read(&mut buf);
            if n == 0 {
                break;
            }
            let replies = {
                let mut t = sh.term();
                t.feed(&buf[..n]);
                std::mem::take(&mut t.replies)
            };
            if !replies.is_empty() {
                sh.pty.write(&replies);
            }
            if hwnd != 0 && !sh.dirty.swap(true, Ordering::AcqRel) {
                unsafe { PostMessageW(hwnd, WM_APP_DIRTY, sh.id, 0) };
            }
        }
    });
}

/// Qué ejecutar: los argumentos, o lucqa.exe junto a este ejecutable, o cmd.exe.
fn shell_command(args: &[String]) -> String {
    if !args.is_empty() {
        return args
            .iter()
            .map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() })
            .collect::<Vec<_>>()
            .join(" ");
    }
    let lucqa = env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("lucqa.exe")));
    match lucqa {
        Some(p) if p.is_file() => format!("\"{}\"", p.display()),
        _ => "cmd.exe".into(),
    }
}

// ---------------------------------------------------------------- fuentes

struct Fonts {
    normal: isize,
    bold: isize,
    sym: [isize; 2], // Segoe UI Symbol (normal y reducida) para lo que la fuente no tiene
    ui: isize,       // Segoe UI: títulos de las pestañas
    glyphs: isize,   // Segoe Fluent Icons (o MDL2): botones de la barra; 0 si no hay
    icon: isize,     // el gatito a 16 px (escalado), para las pestañas
    cw: i32,
    ch: i32,
}

impl Fonts {
    fn new(dpi: u32, pt: i32) -> Fonts {
        let h = -((pt * dpi as i32 + 36) / 72);
        let create = |face: &str, weight: i32| unsafe {
            CreateFontW(h, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5 /* ClearType */, 0x31, wide(face).as_ptr())
        };
        unsafe {
            let dc = GetDC(0);
            // LUCQA_FONT si existe; si no Cascadia Mono (Windows 11) o Consolas.
            let user = env::var("LUCQA_FONT").ok().filter(|f| !f.trim().is_empty());
            let mut face = "Consolas".to_string();
            for f in user.iter().map(String::as_str).chain(["Cascadia Mono", "Consolas"]) {
                let font = create(f, 400);
                let old = SelectObject(dc, font);
                let mut buf = [0u16; 64];
                let n = GetTextFaceW(dc, 64, buf.as_mut_ptr()).max(0) as usize;
                SelectObject(dc, old);
                DeleteObject(font);
                if String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').eq_ignore_ascii_case(f) {
                    face = f.to_string();
                    break;
                }
            }
            // Fuente de íconos de Windows 11 (o la de Windows 10), como Windows Terminal.
            let px = |v: i32| -(v * dpi as i32 / 96);
            let mut glyphs = 0;
            for f in ["Segoe Fluent Icons", "Segoe MDL2 Assets"] {
                let font = CreateFontW(px(10), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(f).as_ptr());
                let old = SelectObject(dc, font);
                let mut buf = [0u16; 64];
                let n = GetTextFaceW(dc, 64, buf.as_mut_ptr()).max(0) as usize;
                SelectObject(dc, old);
                if String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').eq_ignore_ascii_case(f) {
                    glyphs = font;
                    break;
                }
                DeleteObject(font);
            }
            let ui = CreateFontW(px(12), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
            let s16 = 16 * dpi as i32 / 96;
            let icon = LoadImageW(GetModuleHandleW(null()), std::ptr::without_provenance(1), IMAGE_ICON, s16, s16, 0);
            let normal = create(&face, 400);
            let bold = create(&face, 700);
            let old = SelectObject(dc, normal);
            let mut tm = TEXTMETRICW::default();
            GetTextMetricsW(dc, &mut tm);
            SelectObject(dc, old);
            ReleaseDC(0, dc);
            let symbol = |h: i32| CreateFontW(h, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI Symbol").as_ptr());
            let sym = [symbol(h * 9 / 10), symbol(h * 7 / 10)];
            Fonts { normal, bold, sym, ui, glyphs, icon, cw: tm.tmAveCharWidth.max(1), ch: tm.tmHeight.max(1) }
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.normal);
            DeleteObject(self.bold);
            DeleteObject(self.sym[0]);
            DeleteObject(self.sym[1]);
            DeleteObject(self.ui);
            if self.glyphs != 0 {
                DeleteObject(self.glyphs);
            }
            if self.icon != 0 {
                DestroyIcon(self.icon);
            }
        }
    }
}

// ---------------------------------------------------------------- ventana

#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: u32,
    bg: u32,
    bold: bool,
    under: bool,
}

type Pos = (u64, usize); // (línea absoluta, columna)

/// Marcas sobre celdas al dibujar: resultados de búsqueda y el enlace bajo el ratón.
const MARK_HIT: u8 = 1;
const MARK_CUR: u8 = 2;
const MARK_LINK: u8 = 3;

struct Tab {
    sh: Arc<Shared>,
    scroll: usize, // líneas que el usuario ha subido en el historial
    sel: Option<(Pos, Pos)>,
    title: String,
    cwd: Option<String>,
    progress: (u8, u8), // OSC 9;4: 0 nada, 1 valor, 2 error, 3 ocupado, 4 pausa
    busy_since: Instant,
    name: Option<String>, // nombre puesto a mano (manda sobre el título del programa)
    agent: agents::Agent, // en qué está el agente que corre en ella
    glyph: String,        // símbolo de estado con el que empieza su título
    anim_at: Instant,     // la última vez que ese símbolo cambió
    flips: u8,            // cambios seguidos del símbolo (uno solo no es una animación)
    since: Instant,       // desde cuándo está en su estado
    unseen: bool,         // terminó o pidió algo sin que se estuviera mirando
    left_check: Option<Instant>, // el agente salió: mirar luego si quedaron procesos vivos
    stats: Option<agents::Stats>,
}

impl Tab {
    /// Lo que se ve en la pestaña. Con un nombre propio, el estado que el programa pone al
    /// principio del título (la ruedita de Claude Code mientras trabaja, ✳ al terminar…)
    /// se sigue viendo delante del nombre.
    fn label(&self) -> String {
        let auto = tab_label(&self.title);
        match (&self.name, status_of(auto)) {
            (Some(n), Some(g)) => format!("{g} {n}"),
            (Some(n), None) => n.clone(),
            (None, _) => auto.to_string(),
        }
    }

    fn busy_shown(&self) -> bool {
        self.progress.0 == 3 && self.busy_since.elapsed() >= BUSY_DELAY
    }
}

/// Pestaña a la que se le está cambiando el nombre (en la propia pestaña).
struct Rename {
    id: usize,    // su shell (los índices cambian al mover o cerrar pestañas)
    text: String,
    all: bool,    // todo el texto elegido: lo primero que se escriba lo sustituye
    high: u16,    // mitad alta de un carácter UTF-16 doble (emoji)
}

struct Find {
    query: String,
    hits: Vec<(u64, usize, usize)>, // (línea absoluta, columna inicial, final)
    cur: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum BarHit {
    Tab(usize),
    Close(usize),
    New,
    Menu,
    Min,
    Max,
    Quit,
}

/// Geometría de la barra (en píxeles de la ventana).
struct Bar {
    h: i32,
    tab0: i32,
    tab_w: i32,
    n: usize,
    plus: RECT,
    menu: RECT,
    caption: Option<[RECT; 3]>, // minimizar, maximizar, cerrar (no en el modo Quake)
}

impl Bar {
    fn tab(&self, i: usize) -> RECT {
        let left = self.tab0 + i as i32 * self.tab_w;
        RECT { left, top: self.h / 6, right: left + self.tab_w, bottom: self.h }
    }

    /// La × de una pestaña.
    fn close(&self, i: usize, s: impl Fn(i32) -> i32) -> RECT {
        let r = self.tab(i);
        let mid = (r.top + r.bottom) / 2;
        RECT { left: r.right - s(32), top: mid - s(12), right: r.right - s(8), bottom: mid + s(12) }
    }
}

/// Primera orden de las pestañas SSH: la N-ésima abre el servidor N de ~/.ssh/config.
const SSH_BASE: usize = 100;

struct App {
    hwnd: HWND,
    cmd: String,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    fonts: Fonts,
    dpi: u32,
    pt: i32,
    back: (isize, isize, i32, i32), // DC, bitmap, ancho, alto del búfer de dibujo
    focused: bool,
    selecting: bool,
    last_dbl: Option<(Instant, Pos)>, // para reconocer el triple clic
    high: u16,
    gfx: gdip::Gfx, // logos y separadores powerline (GDI+, se arranca al necesitarlo)
    find: Option<Find>,
    hover: Option<(u64, usize, usize)>, // enlace bajo el ratón con Ctrl pulsado
    taskbar: Option<taskbar::Taskbar>,
    tb_state: (u32, u8),
    quake: bool,
    slide: Option<(bool, u8)>, // animación del modo Quake: (mostrando, fotograma)
    mouse_btn: Option<u8>,     // botón pulsado que se está informando al programa
    row_cache: Vec<u64>,       // huella de cada fila ya dibujada en el búfer
    frame_key: (i32, i32, i32, i32, i32, usize),
    eco: bool,                 // modo eficiencia (minimizada u oculta)
    bar_hover: Option<BarHit>, // lo que hay bajo el ratón en la barra
    bar_press: Option<BarHit>, // botón de la ventana pulsado (actúa al soltar)
    drag_tab: Option<usize>,   // pestaña que se está arrastrando
    tracking: bool,            // ya se pidió WM_MOUSELEAVE
    menu: Option<menu::Menu>, // menú abierto (▾, clic derecho en una pestaña o Ctrl+,)
    rename: Option<Rename>,   // nombre de pestaña en edición
    tray: Option<agents::Tray>, // aviso de Windows pendiente
    tip: Option<usize>,       // ficha de la pestaña (id) bajo el ratón
    ssh_hosts: Vec<String>,   // los del último menú SSH abierto
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Ventana con barra de título propia (todas menos la del modo Quake).
static CUSTOM_FRAME: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: usize, l: isize) -> isize {
    if m == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    // Sin la barra de título de Windows: el área de cliente llega hasta arriba (los bordes
    // de los lados y de abajo se quedan, para redimensionar). Maximizada, Windows saca el
    // marco fuera de la pantalla, así que se descuenta arriba también.
    if m == WM_NCCALCSIZE && w == 1 && CUSTOM_FRAME.load(Ordering::Relaxed) {
        let p = &mut *(l as *mut NcCalcSize);
        let top = p.rgrc[0].top;
        DefWindowProcW(h, m, w, l);
        p.rgrc[0].top = top;
        if IsZoomed(h) != 0 {
            let dpi = GetDpiForWindow(h);
            p.rgrc[0].top += GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        }
        return 0;
    }
    // try_borrow: si Windows nos reentra (p. ej. SetWindowPos -> WM_SIZE), cae al manejo por defecto.
    let r = APP.with(|a| match a.try_borrow_mut() {
        Ok(mut g) => g.as_mut().and_then(|app| app.handle(m, w, l)),
        Err(_) => None,
    });
    r.unwrap_or_else(|| DefWindowProcW(h, m, w, l))
}

/// Menús oscuros, como el resto de la ventana. Es una función de uxtheme sin nombre
/// público (ordinal 135, la usan el Bloc de notas++ y otros); si no está, quedan claros.
fn dark_menus() {
    unsafe {
        let ux = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if ux == 0 {
            return;
        }
        let set = GetProcAddress(ux, std::ptr::without_provenance(135));
        let flush = GetProcAddress(ux, std::ptr::without_provenance(136));
        if !set.is_null() {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            set(2); // ForceDark
        }
        if !flush.is_null() {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

fn key(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}

/// Una fila como un carácter por columna ('\0' en la segunda mitad de los anchos).
/// Huella de una fila tal como se ve: si no cambia, no hace falta volver a dibujarla.
fn row_hash(row: &[Cell], sel: Option<(Pos, Pos)>, marks: &[(usize, usize, u8)], cursor: Option<(usize, bool)>) -> u64 {
    // FNV-1a: rápido y suficiente para detectar cambios.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x100_0000_01b3);
    };
    let color = |c: vt::Color| match c {
        vt::Color::Default => 1u64 << 40,
        vt::Color::Idx(i) => (2u64 << 40) | i as u64,
        vt::Color::Rgb(r, g, b) => (3u64 << 40) | (r as u64) << 16 | (g as u64) << 8 | b as u64,
    };
    mix(row.len() as u64);
    for c in row {
        mix(c.ch as u64 | (c.wide as u64) << 32 | (c.attr.flags as u64) << 40 | (c.link as u64) << 48);
        mix(color(c.attr.fg) ^ color(c.attr.bg).rotate_left(21));
    }
    if let Some(((a, ax), (b, bx))) = sel {
        mix(a ^ b.rotate_left(17) ^ (ax as u64) << 3 ^ (bx as u64) << 29 ^ 0x5e1);
    }
    for &(a, b, k) in marks {
        mix((a as u64) | (b as u64) << 20 | (k as u64) << 40 | 1 << 60);
    }
    if let Some((x, f)) = cursor {
        mix(x as u64 | (f as u64) << 20 | 1 << 62);
    }
    h
}

fn row_chars(row: &Row) -> Vec<char> {
    row.iter().map(|c| if c.wide == 2 { '\0' } else { c.ch }).collect()
}

/// (x, y) de un lParam de ratón.
fn xy(l: isize) -> (i32, i32) {
    ((l & 0xFFFF) as i16 as i32, ((l >> 16) & 0xFFFF) as i16 as i32)
}

impl App {
    fn pad(&self) -> i32 {
        PAD * self.dpi as i32 / 96
    }

    /// Píxeles a 96 ppp -> píxeles de esta pantalla.
    fn s(&self, px: i32) -> i32 {
        px * self.dpi as i32 / 96
    }

    /// Alto de la barra: siempre en la ventana normal (es la barra de título); en el
    /// modo Quake solo con dos pestañas o más.
    fn bar_h(&self) -> i32 {
        if !self.quake || self.tabs.len() > 1 {
            self.s(36)
        } else {
            0
        }
    }

    /// Coordenada y de la primera fila de texto.
    fn top(&self) -> i32 {
        self.pad() + self.bar_h()
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn invalidate(&self) {
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    fn grid_size_for(&self, tabs: usize) -> (usize, usize) {
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let p = self.pad();
        let bar = if !self.quake || tabs > 1 { self.s(36) } else { 0 };
        let cols = ((rc.right - 2 * p) / self.fonts.cw).max(2) as usize;
        let rows = ((rc.bottom - 2 * p - bar) / self.fonts.ch).max(1) as usize;
        (cols, rows)
    }

    fn handle(&mut self, m: u32, w: usize, l: isize) -> Option<isize> {
        // Cambiando el nombre de una pestaña: un clic en el recuadro sigue escribiendo; en
        // cualquier otro sitio lo da por bueno (como el Explorador) y el clic hace lo suyo.
        if self.rename.is_some() && matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN) {
            let (x, y) = xy(l);
            let field = self.rename_index().map(|i| self.rename_field(&self.bar(), i));
            if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) && field.is_some_and(|f| x >= f.left && x < f.right && y >= f.top && y < f.bottom) {
                if let Some(r) = &mut self.rename {
                    r.all = m == WM_LBUTTONDBLCLK; // doble clic: todo elegido
                }
                self.invalidate();
                return Some(0);
            }
            self.end_rename(true);
        }
        // Doble clic en la barra: en una pestaña, cambiarle el nombre; en lo demás el segundo
        // clic no cuenta (si no, un doble clic en la × cerraría dos pestañas, o en + abriría dos).
        if m == WM_LBUTTONDBLCLK && xy(l).1 < self.bar_h() {
            if let Some(BarHit::Tab(i)) = self.bar_hit(l) {
                self.start_rename(i);
            }
            return Some(0);
        }
        if self.menu.is_some() {
            if let Some(r) = self.menu_mouse(m, w, l) {
                return r;
            }
        }
        // Doble clic: con un programa que usa el ratón (vim, htop…) es una pulsación más.
        let m = if m == WM_LBUTTONDBLCLK && self.tab().sh.term().mouse != 0 { WM_LBUTTONDOWN } else { m };
        match m {
            WM_NCHITTEST if !self.quake => return Some(self.hit_test(w, l)),
            WM_MOUSEMOVE if self.drag_tab.is_some() => {
                self.drag_to(xy(l).0);
                return Some(0);
            }
            WM_MOUSEMOVE => {
                let hit = if xy(l).1 < self.bar_h() { self.bar_hit(l) } else { None };
                self.set_bar_hover(hit);
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.set_bar_hover(None);
                return Some(0);
            }
            WM_LBUTTONUP if self.drag_tab.is_some() => {
                self.drag_tab = None;
                unsafe { ReleaseCapture() };
                return Some(0);
            }
            WM_LBUTTONUP if self.bar_press.is_some() => {
                self.release_bar(l);
                return Some(0);
            }
            WM_RBUTTONDOWN if xy(l).1 < self.bar_h() => {
                if let Some(BarHit::Tab(i) | BarHit::Close(i)) = self.bar_hit(l) {
                    let (x, y) = xy(l);
                    self.open_menu(x, y, i, true);
                }
                return Some(0);
            }
            _ => {}
        }
        if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MOUSEMOVE | WM_MOUSEWHEEL)
            && self.mouse_report(m, w, l)
        {
            return Some(0);
        }
        match m {
            WM_PAINT => self.paint(),
            WM_ERASEBKGND => return Some(1),
            WM_APP_DIRTY => self.on_dirty(w),
            WM_APP_EXIT => self.remove_tab(w),
            WM_APP_TOGGLE | WM_HOTKEY => self.toggle(),
            WM_TIMER if w == TIMER_BUSY => {
                unsafe { KillTimer(self.hwnd, TIMER_BUSY) };
                self.update_taskbar();
                self.invalidate();
            }
            WM_TIMER if w == TIMER_SLIDE => self.slide_step(),
            WM_TIMER if w == TIMER_AGENT => self.agent_tick(),
            WM_TIMER if w == TIMER_TIP => {
                unsafe { KillTimer(self.hwnd, TIMER_TIP) };
                if let Some(BarHit::Tab(i) | BarHit::Close(i)) = self.bar_hover {
                    if self.menu.is_none() && self.drag_tab.is_none() {
                        self.refresh_stats(i);
                        self.tip = Some(self.tabs[i].sh.id);
                        unsafe { SetTimer(self.hwnd, TIMER_STATS, 1000, null()) };
                        self.invalidate();
                    }
                }
            }
            WM_TIMER if w == TIMER_STATS => match self.tip.and_then(|id| self.tabs.iter().position(|t| t.sh.id == id)) {
                Some(i) => {
                    self.refresh_stats(i);
                    self.invalidate();
                }
                None => unsafe {
                    KillTimer(self.hwnd, TIMER_STATS);
                },
            },
            WM_APP_TRAY => match l as u32 & 0xFFFF {
                agents::NIN_BALLOONUSERCLICK | WM_LBUTTONUP => self.tray_click(),
                agents::NIN_BALLOONTIMEOUT => {
                    if let Some(t) = &mut self.tray {
                        t.remove();
                    }
                }
                _ => {}
            },
            WM_CLOSE => {
                self.save_session();
                return None; // y Windows la cierra
            }
            WM_ENDSESSION if w != 0 => self.save_session(),
            WM_TIMER if w == TIMER_SYNC => {
                unsafe { KillTimer(self.hwnd, TIMER_SYNC) };
                self.invalidate();
            }
            WM_SIZE => {
                self.menu = None; // su sitio ya no vale
                self.set_eco(w == SIZE_MINIMIZED);
                self.on_size();
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                self.focused = m == WM_SETFOCUS;
                if !self.focused {
                    self.menu = None; // como los menús de Windows: se cierran al ir a otra ventana
                    self.end_rename(true);
                }
                // 1004: el programa (vim, Claude Code...) quiere saber si tiene el foco.
                if self.tab().sh.term().focus_events {
                    self.tab().sh.pty.write(if self.focused { b"\x1b[I" } else { b"\x1b[O" });
                }
                if self.focused {
                    self.tab_mut().unseen = false;
                }
                if self.focused && self.tab().progress.0 == 2 {
                    // El aviso de "falló" ya se vio: se quita al volver a la ventana.
                    self.tab_mut().progress = (0, 0);
                    self.update_taskbar();
                }
                self.invalidate();
            }
            WM_CHAR | WM_SYSCHAR if self.menu.is_some() => {}
            WM_CHAR if self.rename.is_some() => self.rename_char(w as u16),
            WM_SYSCHAR if self.rename.is_some() => {}
            WM_CHAR => self.on_char(w as u16),
            WM_SYSCHAR if w != ' ' as usize => {
                // Alt+tecla -> ESC + tecla (como en xterm)
                if let Some(c) = char::from_u32(w as u32) {
                    self.send(format!("\x1b{c}").as_bytes());
                }
            }
            WM_SYSCOMMAND if w & 0xFFF0 == SC_KEYMENU && l == 0 => {} // Alt suelta: no abrir menú
            WM_KEYDOWN | WM_SYSKEYDOWN => return self.on_key(w),
            WM_KEYUP if w == VK_CONTROL as usize && self.hover.is_some() => {
                self.hover = None;
                self.invalidate();
            }
            WM_SETCURSOR if (l & 0xFFFF) == 1 => {
                let cursor = if self.hover.is_some() {
                    IDC_HAND
                } else if self.mouse_over_bar() || self.menu.is_some() {
                    IDC_ARROW
                } else {
                    return None;
                };
                unsafe { SetCursor(LoadCursorW(0, cursor)) };
                return Some(1);
            }
            WM_MOUSEWHEEL => {
                let delta = ((w >> 16) & 0xFFFF) as i16 as i32;
                if key(VK_CONTROL) {
                    self.zoom(if delta > 0 { 1 } else { -1 });
                } else {
                    self.scroll_by(delta / 40); // 3 líneas por paso
                }
            }
            WM_LBUTTONDBLCLK => {
                // Doble clic: la palabra (o ruta) bajo el ratón; triple: la línea entera.
                let p = self.cell_at(l);
                self.tab_mut().sel = self.word_at(p);
                self.last_dbl = Some((Instant::now(), p));
                self.sel_to_editor();
                self.invalidate();
            }
            WM_LBUTTONDOWN if self.last_dbl.is_some_and(|(t, p)| t.elapsed().as_millis() < 500 && p.0 == self.cell_at(l).0) => {
                let p = self.cell_at(l);
                self.last_dbl = None;
                let cols = self.tab().sh.term().cols;
                self.tab_mut().sel = Some(((p.0, 0), (p.0, cols)));
                self.sel_to_editor();
                self.invalidate();
            }
            WM_DROPFILES => self.drop_files(w),
            WM_LBUTTONDOWN => {
                if xy(l).1 < self.bar_h() {
                    self.click_bar(l, false);
                    return Some(0);
                }
                if w & MK_CONTROL != 0 {
                    if let Some((_, _, link)) = self.link_at(l) {
                        links::open(&link);
                        return Some(0);
                    }
                }
                let p = self.cell_at(l);
                self.tab_mut().sel = Some((p, p));
                self.selecting = true;
                unsafe { SetCapture(self.hwnd) };
                self.invalidate();
            }
            WM_MBUTTONDOWN if xy(l).1 < self.bar_h() => self.click_bar(l, true),
            WM_MOUSEMOVE if self.selecting => {
                let p = self.cell_at(l);
                if let Some((a, _)) = self.tab().sel {
                    self.tab_mut().sel = Some((a, p));
                }
                self.invalidate();
            }
            WM_MOUSEMOVE => {
                let hover = if w & MK_CONTROL != 0 { self.link_at(l).map(|(abs, c, _)| (abs, c.0, c.1)) } else { None };
                if hover != self.hover {
                    self.hover = hover;
                    self.invalidate();
                }
            }
            WM_LBUTTONUP if self.selecting => {
                self.selecting = false;
                unsafe { ReleaseCapture() };
                self.sel_to_editor();
                if matches!(self.tab().sel, Some((a, b)) if a == b) {
                    self.tab_mut().sel = None;
                }
                self.invalidate();
            }
            WM_RBUTTONDOWN => {
                // Como la consola clásica: con selección copia, sin selección pega.
                if self.tab().sel.is_some() {
                    self.copy();
                } else {
                    self.paste();
                }
            }
            WM_DPICHANGED => {
                self.menu = None;
                self.dpi = (w & 0xFFFF) as u32;
                self.fonts = Fonts::new(self.dpi, self.pt);
                let r = unsafe { &*(l as *const RECT) };
                unsafe {
                    SetWindowPos(self.hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE)
                };
                self.on_size();
            }
            _ => return None,
        }
        Some(0)
    }

    fn on_size(&mut self) {
        let (cols, rows) = self.grid_size_for(self.tabs.len());
        for tab in &self.tabs {
            let changed = {
                let mut t = tab.sh.term();
                let c = t.cols != cols || t.rows != rows;
                t.resize(cols, rows);
                c
            };
            if changed {
                tab.sh.pty.resize(cols as i16, rows as i16);
            }
        }
        self.invalidate();
    }

    // ------------------------------------------------------------ pestañas

    fn new_tab(&mut self) -> bool {
        // La pestaña nueva empieza en la carpeta de la actual (si la shell la avisó).
        let cwd = self.tabs.get(self.active).and_then(|t| t.cwd.clone());
        self.new_tab_in(cwd, None)
    }

    /// Pestaña nueva en `cwd`; con `run`, la shell lo ejecuta como su primera orden.
    fn new_tab_in(&mut self, cwd: Option<String>, run: Option<&str>) -> bool {
        let (cols, rows) = self.grid_size_for(self.tabs.len() + 1);
        let lucqa = self.cmd.to_lowercase().contains("lucqa");
        if let (Some(r), true) = (run, lucqa) {
            env::set_var("LUCQA_RUN", r);
        }
        let spawned = Pty::spawn(&self.cmd, cols as i16, rows as i16, cwd.as_deref());
        env::remove_var("LUCQA_RUN");
        let pty = match spawned {
            Ok(p) => p,
            Err(e) => {
                unsafe { MessageBoxW(self.hwnd, wide(&e.to_string()).as_ptr(), wide("lucqa-term").as_ptr(), 0x10) };
                return false;
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        let sh = Arc::new(Shared { id, term: Mutex::new(Term::new(cols, rows)), pty, dirty: AtomicBool::new(false) });
        spawn_reader(sh.clone(), self.hwnd);
        let (waiter, hwnd) = (sh.clone(), self.hwnd);
        thread::spawn(move || {
            waiter.pty.wait_exit();
            unsafe { PostMessageW(hwnd, WM_APP_EXIT, waiter.id, 0) }; // la shell terminó
        });
        // Sin carpeta pedida, la de la terminal (hasta que la shell diga la suya).
        let cwd = cwd.or_else(|| env::current_dir().ok().map(|d| d.display().to_string()));
        self.tabs.push(Tab { sh, scroll: 0, sel: None, title: "lucqa".into(), cwd, progress: (0, 0), busy_since: Instant::now(), name: None,
            agent: agents::Agent::No, glyph: String::new(), anim_at: Instant::now(), flips: 0, since: Instant::now(),
            unseen: false, left_check: None, stats: None });
        self.switch_to(self.tabs.len() - 1);
        self.on_size();
        true
    }

    fn switch_to(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.active = i;
            if self.focused {
                self.tabs[i].unseen = false;
            }
            self.find = None;
            self.hover = None;
            self.sync_title();
            self.update_taskbar();
            self.invalidate();
        }
    }

    fn close_tab(&mut self, i: usize) {
        if let Some(t) = self.tabs.get(i) {
            t.sh.pty.kill(); // su hilo de espera avisará con WM_APP_EXIT
        }
    }

    fn remove_tab(&mut self, id: usize) {
        let Some(i) = self.tabs.iter().position(|t| t.sh.id == id) else { return };
        if self.rename.as_ref().is_some_and(|r| r.id == id) {
            self.rename = None; // se cerró mientras se le cambiaba el nombre
        }
        let tab = self.tabs.remove(i);
        // Cerrar la pseudoconsola libera su conhost; puede esperar, así que en otro hilo.
        thread::spawn(move || tab.sh.pty.close());
        if self.tabs.is_empty() {
            self.save_session(); // se cerraron todas: no hay nada que recuperar
            unsafe { DestroyWindow(self.hwnd) };
            return;
        }
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.switch_to(self.active);
        self.on_size();
    }

    /// Dónde va cada cosa en la barra.
    fn bar(&self) -> Bar {
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let (w, h, s) = (rc.right, self.bar_h(), |v| self.s(v));
        let btn = s(46);
        let caption = (!self.quake).then(|| {
            let r = |k: i32| RECT { left: w - btn * k, top: 0, right: w - btn * (k - 1), bottom: h };
            [r(3), r(2), r(1)]
        });
        // A la derecha queda siempre un hueco libre para arrastrar la ventana.
        let right = if caption.is_some() { w - 3 * btn - s(40) } else { w - s(8) };
        let tab0 = s(8);
        let n = self.tabs.len().max(1);
        let avail = right - tab0 - s(72);
        let tab_w = (avail / n as i32).clamp(s(44), s(220));
        let top = h / 6 + (h - h / 6 - s(28)) / 2;
        let px = tab0 + n as i32 * tab_w + s(4);
        let plus = RECT { left: px, top, right: px + s(36), bottom: top + s(28) };
        let menu = RECT { left: plus.right, top, right: plus.right + s(28), bottom: top + s(28) };
        Bar { h, tab0, tab_w, n, plus, menu, caption }
    }

    fn mouse_over_bar(&self) -> bool {
        let mut pt = POINT::default();
        unsafe {
            GetCursorPos(&mut pt);
            ScreenToClient(self.hwnd, &mut pt);
        }
        pt.y >= 0 && pt.y < self.bar_h()
    }

    /// Qué parte de la ventana hay bajo el ratón. La barra de título es nuestra: lo que no
    /// es una pestaña ni un botón sirve para moverla (y doble clic la maximiza); los
    /// bordes laterales e inferior los resuelve Windows y el de arriba, nosotros.
    fn hit_test(&self, w: usize, l: isize) -> isize {
        let def = unsafe { DefWindowProcW(self.hwnd, WM_NCHITTEST, w, l) };
        if def != HTCLIENT {
            return def;
        }
        let mut p = POINT { x: xy(l).0, y: xy(l).1 };
        unsafe { ScreenToClient(self.hwnd, &mut p) };
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        let edge = self.s(6);
        if p.y < edge && unsafe { IsZoomed(self.hwnd) } == 0 {
            return if p.x < edge * 2 {
                HTTOPLEFT
            } else if p.x >= rc.right - edge * 2 {
                HTTOPRIGHT
            } else {
                HTTOP
            };
        }
        if p.y < self.bar_h() && self.bar_hit(((p.y as isize) << 16) | (p.x as isize & 0xFFFF)).is_none() {
            return HTCAPTION;
        }
        HTCLIENT
    }

    /// Qué hay bajo un punto de la barra (None: hueco libre, sirve para mover la ventana).
    fn bar_hit(&self, l: isize) -> Option<BarHit> {
        let (x, y) = xy(l);
        let b = self.bar();
        if y < 0 || y >= b.h {
            return None;
        }
        let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if let Some([min, max, quit]) = &b.caption {
            for (r, hit) in [(min, BarHit::Min), (max, BarHit::Max), (quit, BarHit::Quit)] {
                if x >= r.left && x < r.right {
                    return Some(hit);
                }
            }
        }
        if x >= b.tab0 && x < b.tab0 + b.n as i32 * b.tab_w && y >= b.tab(0).top {
            let i = ((x - b.tab0) / b.tab_w) as usize;
            return Some(if inside(&b.close(i, |v| self.s(v))) { BarHit::Close(i) } else { BarHit::Tab(i) });
        }
        if inside(&b.plus) {
            return Some(BarHit::New);
        }
        inside(&b.menu).then_some(BarHit::Menu)
    }

    fn click_bar(&mut self, l: isize, middle: bool) {
        self.hide_tip();
        match self.bar_hit(l) {
            Some(BarHit::Tab(i) | BarHit::Close(i)) if middle => self.close_tab(i),
            Some(BarHit::Tab(i)) => {
                // Pulsar elige la pestaña; arrastrar la cambia de sitio.
                self.switch_to(i);
                self.drag_tab = Some(i);
                unsafe { SetCapture(self.hwnd) };
            }
            Some(BarHit::Close(i)) => self.close_tab(i),
            Some(BarHit::New) => {
                self.new_tab();
            }
            Some(BarHit::Menu) => {
                let r = self.bar().menu;
                self.open_menu(r.left, r.bottom + self.s(4), self.active, false);
            }
            Some(hit @ (BarHit::Min | BarHit::Max | BarHit::Quit)) => {
                // Los botones de la ventana actúan al soltar, como los de Windows.
                self.bar_press = Some(hit);
                unsafe { SetCapture(self.hwnd) };
            }
            None => {}
        }
    }

    /// Botón de la ventana soltado: si sigue encima del mismo, se hace.
    fn release_bar(&mut self, l: isize) {
        let press = self.bar_press.take();
        unsafe { ReleaseCapture() };
        if press.is_none() || self.bar_hit(l) != press {
            self.invalidate();
            return;
        }
        unsafe {
            match press {
                Some(BarHit::Min) => {
                    ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                Some(BarHit::Max) => {
                    ShowWindow(self.hwnd, if IsZoomed(self.hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE });
                }
                Some(BarHit::Quit) => {
                    PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                }
                _ => {}
            }
        }
    }

    /// Arrastrando una pestaña: pasa al hueco que hay bajo el ratón.
    fn drag_to(&mut self, x: i32) {
        let Some(i) = self.drag_tab else { return };
        let b = self.bar();
        let j = ((x - b.tab0).max(0) / b.tab_w.max(1)) as usize;
        let j = j.min(self.tabs.len() - 1);
        if j != i {
            let t = self.tabs.remove(i);
            self.tabs.insert(j, t);
            self.active = j;
            self.drag_tab = Some(j);
            self.invalidate();
        }
    }

    /// Resalta lo que hay bajo el ratón en la barra (y pide aviso cuando salga).
    fn set_bar_hover(&mut self, hit: Option<BarHit>) {
        if hit == self.bar_hover {
            return;
        }
        // La ficha de una pestaña sale si el ratón se queda un rato encima de ella.
        let tab_of = |h: Option<BarHit>| match h {
            Some(BarHit::Tab(i) | BarHit::Close(i)) => Some(i),
            _ => None,
        };
        if tab_of(hit) != tab_of(self.bar_hover) {
            self.hide_tip();
            if tab_of(hit).is_some() {
                unsafe { SetTimer(self.hwnd, TIMER_TIP, 700, null()) };
            }
        }
        self.bar_hover = hit;
        if hit.is_some() && !self.tracking {
            let mut t = TrackMouse { size: std::mem::size_of::<TrackMouse>() as u32, flags: TME_LEAVE, hwnd: self.hwnd, hover: 0 };
            unsafe { TrackMouseEvent(&mut t) };
            self.tracking = true;
        }
        let h = self.bar_h();
        let r = RECT { left: 0, top: 0, right: 1 << 15, bottom: h };
        unsafe { InvalidateRect(self.hwnd, &r, 0) };
    }

    /// Menú de la ▾ (todas las acciones con sus atajos, y Opciones) o de una pestaña
    /// (clic derecho), con la esquina en (x, y).
    fn open_menu(&mut self, x: i32, y: i32, tab: usize, of_tab: bool) {
        use menu::Item;
        let c = Item::cmd;
        self.end_rename(true);
        let items = if of_tab {
            let mut v = vec![c(1, '\u{E710}', "Nueva pestaña", "Ctrl+Mayús+T"), Item::Sep, c(13, '\u{E8AC}', "Cambiar nombre", "Doble clic")];
            let procs = self.proc_items(tab);
            if self.tabs.get(tab).is_some_and(|t| t.name.is_some()) {
                v.push(c(14, '\u{E72C}', "Nombre automático", ""));
            }
            v.push(Item::Sep);
            v.extend(procs);
            v.extend([Item::Sep, c(9, '\u{E711}', "Cerrar esta pestaña", ""), c(10, '\u{E74D}', "Cerrar las demás pestañas", "")]);
            v
        } else {
            vec![
                c(1, '\u{E710}', "Nueva pestaña", "Ctrl+Mayús+T"),
                Item::Sub { icon: '\u{E756}', text: "Nueva pestaña SSH".into(), items: self.ssh_items() },
                c(13, '\u{E8AC}', "Cambiar nombre de la pestaña", "Doble clic"),
                c(2, '\u{E711}', "Cerrar pestaña", "Ctrl+Mayús+W"),
                Item::Sep,
                c(3, '\u{E721}', "Buscar", "Ctrl+Mayús+F"),
                c(4, '\u{E8C8}', "Copiar", "Ctrl+Mayús+C"),
                c(5, '\u{E77F}', "Pegar", "Ctrl+V"),
                Item::Sep,
                c(6, '\u{E8A3}', "Letra más grande", "Ctrl++"),
                c(7, '\u{E71F}', "Letra más pequeña", "Ctrl+-"),
                c(8, '\u{E8D2}', "Tamaño normal", "Ctrl+0"),
                Item::Sep,
                Item::Opts { icon: '\u{E713}', keys: "Ctrl+," },
            ]
        };
        self.menu = Some(menu::Menu::new(items, self.dpi, &self.menu_area(), x, y, tab, of_tab));
        self.invalidate();
    }

    /// Los servidores de ~/.ssh/config (leído ahora: lo último que se guardó) y su edición.
    fn ssh_items(&mut self) -> Vec<menu::Item> {
        use menu::Item;
        self.ssh_hosts = ssh::config_hosts();
        let mut v: Vec<Item> = self.ssh_hosts.iter().enumerate().map(|(i, h)| Item::cmd(SSH_BASE + i, '\u{E774}', h, "")).collect();
        if v.is_empty() {
            v.push(Item::Off("No hay servidores en ~/.ssh/config".into()));
        }
        v.push(Item::Sep);
        v.push(Item::cmd(11, '\u{E70F}', "Editar ~/.ssh/config", ""));
        v
    }

    /// Pestaña nueva conectada a un servidor: la shell lo ejecuta como su primera orden,
    /// así al desconectar se sigue en ella (y ↑ o la reconexión vuelven a entrar).
    fn ssh_tab(&mut self, host: &str) {
        let run = format!("ssh {host}");
        if self.cmd.to_lowercase().contains("lucqa") {
            env::set_var("LUCQA_RUN", &run);
            self.new_tab();
            env::remove_var("LUCQA_RUN");
        } else {
            let shell = std::mem::replace(&mut self.cmd, run); // otra shell (pwsh, cmd…): ssh directo
            self.new_tab();
            self.cmd = shell;
        }
    }

    /// Abre ~/.ssh/config en el Bloc de notas (lo crea vacío si aún no existe).
    fn edit_ssh_config(&self) {
        let (dir, file) = (ssh::dir(), ssh::dir().join("config"));
        if !file.exists() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&file, "");
        }
        let arg = format!("\"{}\"", file.display());
        unsafe { ShellExecuteW(self.hwnd, wide("open").as_ptr(), wide("notepad.exe").as_ptr(), wide(&arg).as_ptr(), null(), 1) };
    }

    fn menu_command(&mut self, id: usize, tab: usize) {
        match id {
            11 => self.edit_ssh_config(),
            13 => self.start_rename(tab),
            15 => {
                if let Some(t) = self.tabs.get(tab) {
                    let st = agents::stats(t.sh.pty.job, None);
                    let pids: Vec<u32> = st.others(agents::pid_of(t.sh.pty.process)).iter().map(|p| p.pid).collect();
                    agents::kill(&pids);
                }
            }
            14 => {
                if let Some(t) = self.tabs.get_mut(tab) {
                    t.name = None;
                }
                self.sync_title();
            }
            n if n >= SSH_BASE => {
                if let Some(h) = self.ssh_hosts.get(n - SSH_BASE).cloned() {
                    self.ssh_tab(&h);
                }
            }
            1 => {
                self.new_tab();
            }
            2 => self.close_tab(self.active),
            3 => self.toggle_find(),
            4 => self.copy(),
            5 => self.paste(),
            6 => self.zoom(1),
            7 => self.zoom(-1),
            8 => self.zoom(0),
            9 => self.close_tab(tab),
            10 if tab < self.tabs.len() => {
                for i in 0..self.tabs.len() {
                    if i != tab {
                        self.close_tab(i);
                    }
                }
            }
            _ => {}
        }
        self.invalidate();
    }

    // ------------------------------------------------------------ avisos de la shell

    fn on_dirty(&mut self, id: usize) {
        let Some(i) = self.tabs.iter().position(|t| t.sh.id == id) else { return };
        let (hwnd, focused, active) = (self.hwnd, self.focused, self.active);
        let tab = &mut self.tabs[i];
        tab.sh.dirty.store(false, Ordering::Release);
        let (title, cwd, progress, bell, notify) = {
            let mut t = tab.sh.term();
            (t.title.take(), t.cwd.take(), t.progress.take(), std::mem::take(&mut t.bell), t.notify.take())
        };
        let mut bar_changed = title.as_ref().is_some_and(|t| *t != tab.title) || progress.is_some();
        let looking = focused && i == active;
        let mut tell: Option<(&str, String)> = None; // aviso de Windows: (qué pasó, texto)
        if let Some(t) = title {
            // Título vacío (OSC 0 sin texto, como al salir de Claude Code) = el de siempre.
            tab.title = if t.trim().is_empty() { "lucqa".into() } else { t };
            // El símbolo de estado: si cambia una y otra vez, el agente está trabajando.
            let g = status_of(tab_label(&tab.title)).unwrap_or("").to_string();
            if g.is_empty() {
                if tab.agent != agents::Agent::No {
                    tab.agent = agents::Agent::No; // el agente salió
                    tab.unseen = false;
                    tab.left_check = Some(Instant::now());
                    unsafe { SetTimer(hwnd, TIMER_AGENT, 500, null()) };
                }
            } else if !tab.glyph.is_empty() && g != tab.glyph {
                tab.flips = if tab.anim_at.elapsed() < agents::IDLE_AFTER { tab.flips.saturating_add(1) } else { 1 };
                tab.anim_at = Instant::now();
                if tab.flips >= 2 && tab.agent != agents::Agent::Working {
                    tab.agent = agents::Agent::Working;
                    tab.since = Instant::now();
                    tab.unseen = false;
                    bar_changed = true;
                    unsafe { SetTimer(hwnd, TIMER_AGENT, 500, null()) };
                }
            }
            tab.glyph = g;
        }
        // Campanita o notificación de un agente: pide algo.
        if (bell || notify.is_some()) && (tab.agent != agents::Agent::No || !tab.glyph.is_empty()) {
            tab.agent = agents::Agent::Waiting;
            tab.since = Instant::now();
            tab.unseen = !looking;
            bar_changed = true;
            if !looking {
                tell = Some(("te necesita", notify.clone().unwrap_or_else(|| "Pide permiso o una respuesta.".into())));
            }
        }
        if cwd.is_some() {
            tab.cwd = cwd;
        }
        if let Some(p) = progress {
            if p.0 == 3 && tab.progress.0 != 3 {
                tab.busy_since = Instant::now();
                // Las órdenes rápidas no llegan a mostrar nada: se mira dentro de un rato.
                unsafe { SetTimer(hwnd, TIMER_BUSY, BUSY_DELAY.as_millis() as u32 + 50, null()) };
            }
            // Un "falló" con la ventana delante no hace falta: ya se está viendo.
            tab.progress = if p.0 == 2 && focused && i == active { (0, 0) } else { p };
        }
        if bell && !focused {
            let fi = FLASHWINFO {
                cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                hwnd,
                dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                uCount: 0,
                dwTimeout: 0,
            };
            unsafe { FlashWindowEx(&fi) };
        }
        if progress.is_some() || bar_changed {
            self.update_taskbar();
        }
        if let Some((what, body)) = tell {
            self.agent_notify(i, what, &body);
        }
        if i == self.active {
            self.sync_title();
            if self.find.is_some() {
                self.refresh_find(false);
            }
            if self.tab().sh.term().sync {
                // El programa está a mitad de un fotograma (2026): se pinta al terminar,
                // o dentro de 100 ms si no termina nunca.
                unsafe { SetTimer(hwnd, TIMER_SYNC, 100, null()) };
                return;
            }
            self.invalidate();
        } else if bar_changed {
            self.invalidate();
        }
    }

    /// Estado del botón de la barra de tareas según la pestaña activa.
    fn update_taskbar(&mut self) {
        let t = self.tab();
        let want = match (t.agent, t.progress) {
            (_, (2, p)) => (taskbar::ERROR, p.max(100)),
            (agents::Agent::Working, _) => (taskbar::BUSY, 0),
            (agents::Agent::Waiting, _) => (taskbar::PAUSED, 100), // amarillo: te necesita
            (agents::Agent::Done, _) => (taskbar::NONE, 0),
            (agents::Agent::No, p) => match p {
            (1, p) => (taskbar::NORMAL, p),
            (2, p) => (taskbar::ERROR, p.max(100)),
            (4, p) => (taskbar::PAUSED, p),
            (3, _) if t.busy_shown() => (taskbar::BUSY, 0),
            _ => (taskbar::NONE, 0),
            },
        };
        if want == self.tb_state {
            return;
        }
        if self.taskbar.is_none() && want.0 != taskbar::NONE {
            self.taskbar = taskbar::Taskbar::new();
        }
        if let Some(tb) = &self.taskbar {
            tb.set(self.hwnd, want.0, want.1);
        }
        self.tb_state = want;
    }

    fn sync_title(&mut self) {
        let tab = self.tab();
        let t = if tab.name.is_some() { tab.label() } else { tab.title.clone() };
        unsafe { SetWindowTextW(self.hwnd, wide(&t).as_ptr()) };
    }

    // ------------------------------------------------------------ teclado

    fn send(&mut self, data: &[u8]) {
        let tab = &mut self.tabs[self.active];
        if tab.agent == agents::Agent::Waiting {
            tab.agent = agents::Agent::Done; // ya se le está contestando
            tab.unseen = false;
        }
        if tab.scroll != 0 || tab.sel.is_some() {
            tab.scroll = 0;
            tab.sel = None;
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
        }
        tab.sh.pty.write(data);
    }

    fn on_char(&mut self, u: u16) {
        if let Some(f) = &mut self.find {
            match u {
                0x08 => {
                    f.query.pop();
                }
                0x20.. if u != 0x7F => {
                    if let Some(c) = char::from_u32(u as u32) {
                        f.query.push(c);
                    }
                }
                _ => return,
            }
            self.refresh_find(true);
            return;
        }
        let s = match u {
            0xD800..=0xDBFF => {
                self.high = u;
                return;
            }
            0xDC00..=0xDFFF => String::from_utf16_lossy(&[self.high, u]),
            0x08 => "\x7f".into(), // Retroceso
            0x7F => "\x08".into(), // Ctrl+Retroceso
            _ => char::from_u32(u as u32).map(String::from).unwrap_or_default(),
        };
        self.send(s.as_bytes());
    }

    /// Descarta el WM_CHAR que TranslateMessage ya generó para un atajo de la terminal.
    fn eat_char(&self) {
        let mut msg = MSG::default();
        unsafe {
            PeekMessageW(&mut msg, self.hwnd, WM_CHAR, WM_CHAR, PM_REMOVE);
            PeekMessageW(&mut msg, self.hwnd, WM_SYSCHAR, WM_SYSCHAR, PM_REMOVE);
        }
    }

    fn on_key(&mut self, vk: usize) -> Option<isize> {
        let (ctrl, shift, alt) = (key(VK_CONTROL), key(VK_SHIFT), key(VK_MENU));
        if alt && vk == VK_F4 {
            return None; // Alt+F4 cierra
        }
        if self.rename.is_some() {
            self.rename_key(vk, ctrl);
            return Some(0);
        }
        // Ctrl+, abre y cierra las opciones (como en Windows Terminal y VS Code).
        if ctrl && !shift && !alt && vk == VK_OEM_COMMA {
            self.eat_char();
            self.toggle_opts();
            return Some(0);
        }
        if self.menu.is_some() {
            self.menu_key(vk, shift);
            return Some(0);
        }
        // Atajos propios de la terminal: Ctrl+Mayús+C/V/T/W/F
        if ctrl && shift && matches!(vk as u8, b'C' | b'V' | b'T' | b'W' | b'F') {
            self.eat_char();
            match vk as u8 {
                b'C' => self.copy(),
                b'V' => self.paste(),
                b'T' => {
                    self.new_tab();
                }
                b'W' => self.close_tab(self.active),
                _ => self.toggle_find(),
            }
            return Some(0);
        }
        // Ctrl+V pega, como en Windows Terminal (también capturas: ver paste). En vim y
        // demás programas de pantalla completa, Ctrl+V sigue siendo suyo.
        if ctrl && !shift && !alt && vk == b'V' as usize && !self.tab().sh.term().in_alt() {
            self.eat_char();
            self.paste();
            return Some(0);
        }
        if ctrl && vk == VK_TAB && self.tabs.len() > 1 {
            self.eat_char();
            let n = self.tabs.len();
            self.switch_to(if shift { (self.active + n - 1) % n } else { (self.active + 1) % n });
            return Some(0);
        }
        if self.find.is_some() {
            match vk {
                VK_ESCAPE => {
                    self.eat_char();
                    self.find = None;
                    self.invalidate();
                    return Some(0);
                }
                VK_RETURN | VK_F3 | VK_UP | VK_DOWN => {
                    self.eat_char();
                    let older = vk == VK_UP || (vk != VK_DOWN && !shift);
                    self.find_step(older);
                    return Some(0);
                }
                _ => {}
            }
        }
        // Ctrl+Mayús+↑/↓: saltar al prompt anterior/siguiente (marcas OSC 133 de la shell).
        if ctrl && shift && (vk == VK_UP || vk == VK_DOWN) {
            self.eat_char();
            self.jump_prompt(vk == VK_UP);
            return Some(0);
        }
        if shift && (vk == VK_PRIOR || vk == VK_NEXT) {
            let page = self.tab().sh.term().rows as i32 - 1;
            self.scroll_by(if vk == VK_PRIOR { page } else { -page });
            return Some(0);
        }
        if ctrl && matches!(vk, VK_OEM_PLUS | VK_OEM_MINUS | 0x30) {
            self.eat_char();
            self.zoom(match vk {
                VK_OEM_PLUS => 1,
                VK_OEM_MINUS => -1,
                _ => 0,
            });
            return Some(0);
        }

        let mods = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
        let app_cursor = self.tab().sh.term().app_cursor;
        let tilde = |n: u8| if mods > 1 { format!("\x1b[{n};{mods}~") } else { format!("\x1b[{n}~") };
        let seq = match vk {
            VK_UP | VK_DOWN | VK_RIGHT | VK_LEFT | VK_HOME | VK_END => {
                let c = match vk {
                    VK_UP => 'A',
                    VK_DOWN => 'B',
                    VK_RIGHT => 'C',
                    VK_LEFT => 'D',
                    VK_HOME => 'H',
                    _ => 'F',
                };
                Some(if mods > 1 {
                    format!("\x1b[1;{mods}{c}")
                } else if app_cursor {
                    format!("\x1bO{c}")
                } else {
                    format!("\x1b[{c}")
                })
            }
            VK_INSERT => Some(tilde(2)),
            VK_DELETE => Some(tilde(3)),
            VK_PRIOR => Some(tilde(5)),
            VK_NEXT => Some(tilde(6)),
            0x70..=0x73 => {
                let c = b"PQRS"[vk - VK_F1] as char;
                Some(if mods > 1 { format!("\x1b[1;{mods}{c}") } else { format!("\x1bO{c}") })
            }
            0x74..=VK_F12 => Some(tilde([15, 17, 18, 19, 20, 21, 23, 24][vk - 0x74])),
            VK_TAB if shift => {
                self.eat_char();
                Some("\x1b[Z".into())
            }
            _ => None,
        };
        let seq = seq?;
        self.send(seq.as_bytes());
        Some(0)
    }

    fn scroll_by(&mut self, lines: i32) {
        let max = self.tab().sh.term().scrollback.len() as i32;
        let tab = self.tab_mut();
        tab.scroll = (tab.scroll as i32 + lines).clamp(0, max) as usize;
        self.invalidate();
    }

    /// Desplaza la vista para que el prompt anterior (o siguiente) quede arriba.
    fn jump_prompt(&mut self, up: bool) {
        let target = {
            let t = self.tab().sh.term();
            let sb = t.scrollback.len() as u64;
            let top = t.sb_base + sb - self.tab().scroll as u64; // línea absoluta arriba de la vista
            let p = if up {
                t.prompts.iter().rev().find(|&&p| p < top).copied()
            } else {
                t.prompts.iter().find(|&&p| p > top).copied()
            };
            // scroll = cuántas líneas del historial quedan por debajo del borde superior
            p.map(|p| (t.sb_base + sb).saturating_sub(p).min(sb) as usize)
        };
        match target {
            Some(s) => {
                self.tab_mut().scroll = s;
                self.invalidate();
            }
            None if !up => {
                self.tab_mut().scroll = 0;
                self.invalidate();
            }
            None => {}
        }
    }

    fn zoom(&mut self, step: i32) {
        self.pt = if step == 0 { font_pt() } else { (self.pt + step).clamp(6, 40) };
        self.fonts = Fonts::new(self.dpi, self.pt);
        self.on_size();
    }

    // ------------------------------------------------------------ menú y opciones (Ctrl+,)

    /// Ctrl+,: la ▾ con Opciones ya abierto (o lo cierra si había un menú).
    fn toggle_opts(&mut self) {
        if self.menu.take().is_some() {
            self.invalidate();
            return;
        }
        let (x, y) = if self.bar_h() > 0 {
            let r = self.bar().menu;
            (r.left, r.bottom + self.s(4))
        } else {
            (self.pad(), self.pad())
        };
        self.open_menu(x, y, self.active, false);
        let area = self.menu_area();
        if let Some(m) = &mut self.menu {
            m.open_options(&area);
        }
    }

    /// Donde caben los menús: toda la ventana.
    fn menu_area(&self) -> RECT {
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        rc
    }

    fn menu_key(&mut self, vk: usize, shift: bool) {
        self.eat_char();
        let area = self.menu_area();
        let Some(m) = &mut self.menu else { return };
        let act = m.key(&area, vk, shift);
        self.menu_act(act);
    }

    /// Ratón con un menú abierto: todo es suyo (un clic fuera lo cierra, como en Windows).
    /// None: el mensaje sigue su camino normal.
    fn menu_mouse(&mut self, m: u32, _w: usize, l: isize) -> Option<Option<isize>> {
        let area = self.menu_area();
        let (x, y) = xy(l);
        let menu = self.menu.as_mut()?;
        let act = match m {
            WM_MOUSEMOVE => {
                if menu.hover(&area, x, y) {
                    menu::Act::Redraw
                } else {
                    menu::Act::None
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_MBUTTONDOWN => menu.click(&area, x, y),
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_MOUSEWHEEL => menu::Act::None,
            // Arrastrar la ventana por la barra (o sus bordes) cierra el menú.
            WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                self.menu = None;
                self.invalidate();
                return None;
            }
            _ => return None,
        };
        self.menu_act(act);
        Some(Some(0))
    }

    fn menu_act(&mut self, act: menu::Act) {
        match act {
            menu::Act::None => return,
            menu::Act::Redraw => {}
            menu::Act::Close => self.menu = None,
            menu::Act::Run(id) => {
                let tab = self.menu.take().map_or(self.active, |m| m.tab);
                self.menu_command(id, tab);
            }
            menu::Act::Changed(key) => self.opt_changed(key),
        }
        self.invalidate();
    }

    /// Aplica al momento lo que se puede aplicar (lo de la shell espera a la pestaña nueva).
    fn opt_changed(&mut self, key: &str) {
        match key {
            "LUCQA_FONT" | "LUCQA_FONT_SIZE" => {
                self.pt = font_pt();
                self.fonts = Fonts::new(self.dpi, self.pt);
                self.on_size();
            }
            "LUCQA_QUAKE_HEIGHT" if self.quake && self.slide.is_none() && unsafe { IsWindowVisible(self.hwnd) } != 0 => {
                let r = Self::quake_rect();
                unsafe {
                    SetWindowPos(self.hwnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE)
                };
            }
            "LUCQA_QUAKE_KEY" if self.quake => {
                if let Err(spec) = register_quake_key(self.hwnd) {
                    if let Some(p) = &mut self.menu {
                        p.msg = Some(format!("No se pudo registrar «{spec}»: otro programa lo usa. Elige otro."));
                    }
                }
            }
            _ => {}
        }
        self.invalidate();
    }

    // ------------------------------------------------------------ agentes y procesos

    /// Cada medio segundo mientras algún agente trabaja (o acaba de salir).
    fn agent_tick(&mut self) {
        let (focused, active) = (self.focused, self.active);
        let (mut busy, mut changed) = (false, false);
        let mut tell = Vec::new();
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if t.agent == agents::Agent::Working {
                if t.anim_at.elapsed() >= agents::IDLE_AFTER {
                    t.agent = agents::Agent::Done;
                    t.since = Instant::now();
                    t.flips = 0;
                    t.unseen = !(focused && i == active);
                    changed = true;
                    if t.unseen {
                        tell.push((i, "terminó", String::new()));
                    }
                } else {
                    busy = true;
                }
            }
            // El agente salió: ¿dejó procesos vivos? (con la shell ya esperando órdenes)
            if let Some(at) = t.left_check {
                if at.elapsed() < Duration::from_secs(3) {
                    busy = true;
                } else {
                    t.left_check = None;
                    if t.progress.0 != 3 {
                        let st = agents::stats(t.sh.pty.job, None);
                        let left = st.others(agents::pid_of(t.sh.pty.process));
                        if !left.is_empty() {
                            let mem: u64 = left.iter().map(|p| p.mem).sum();
                            let names = left.iter().take(3).map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
                            let n = left.len();
                            tell.push((i, "dejó procesos vivos", format!("{n} {} ({}): {names}. Clic derecho en la pestaña para terminarlos.", if n == 1 { "proceso" } else { "procesos" }, agents::mb(mem))));
                        }
                    }
                }
            }
        }
        if !busy {
            unsafe { KillTimer(self.hwnd, TIMER_AGENT) };
        }
        for (i, what, body) in tell {
            self.agent_notify(i, what, &body);
        }
        if changed {
            self.update_taskbar();
            self.invalidate();
        }
    }

    /// Aviso de Windows sobre la pestaña `i` (si no se ha desactivado en Opciones).
    fn agent_notify(&mut self, i: usize, what: &str, body: &str) {
        if env::var("LUCQA_AGENT_NOTIFY").is_ok_and(|v| v.trim() == "0") || self.quake && self.tabs.len() == 1 && self.focused {
            return;
        }
        let Some(t) = self.tabs.get(i) else { return };
        let who = t.name.clone().unwrap_or_else(|| strip_status(tab_label(&t.title)).to_string());
        let body = if body.is_empty() { t.cwd.clone().unwrap_or_default() } else { body.to_string() };
        let id = t.sh.id;
        let tray = self.tray.get_or_insert_with(|| agents::Tray::new(self.hwnd, WM_APP_TRAY));
        tray.notify(id, &format!("{who} {what}"), &body);
        if !self.focused {
            let fi = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: self.hwnd, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
            unsafe { FlashWindowEx(&fi) };
        }
    }

    /// Se pulsó el aviso: a la ventana y a esa pestaña.
    fn tray_click(&mut self) {
        let id = self.tray.as_mut().and_then(|t| {
            t.remove();
            t.tab.take()
        });
        unsafe {
            if self.quake {
                if IsWindowVisible(self.hwnd) == 0 {
                    self.toggle();
                }
            } else if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
        }
        if let Some(i) = id.and_then(|id| self.tabs.iter().position(|t| t.sh.id == id)) {
            self.switch_to(i);
            self.tabs[i].unseen = false;
        }
        self.invalidate();
    }

    fn refresh_stats(&mut self, i: usize) {
        if let Some(t) = self.tabs.get_mut(i) {
            let prev = t.stats.take();
            t.stats = Some(agents::stats(t.sh.pty.job, prev.as_ref()));
        }
    }

    fn hide_tip(&mut self) {
        unsafe {
            KillTimer(self.hwnd, TIMER_TIP);
            KillTimer(self.hwnd, TIMER_STATS);
        }
        if self.tip.take().is_some() {
            self.invalidate();
        }
    }

    /// Lo que va en el menú de una pestaña sobre sus procesos.
    fn proc_items(&mut self, tab: usize) -> Vec<menu::Item> {
        use menu::Item;
        let Some(t) = self.tabs.get(tab) else { return Vec::new() };
        let st = agents::stats(t.sh.pty.job, None);
        let shell = agents::pid_of(t.sh.pty.process);
        let list: Vec<Item> = st.procs.iter().map(|p| Item::Off(format!("{}  ·  {}", p.name, agents::mb(p.mem)))).collect();
        let mut v = vec![Item::Sub { icon: '\u{E9D9}', text: format!("Procesos: {}", st.summary()), items: list }];
        let left = st.others(shell);
        if t.progress.0 != 3 && t.agent == agents::Agent::No && !left.is_empty() {
            let mem: u64 = left.iter().map(|p| p.mem).sum();
            v.push(Item::Cmd { id: 15, icon: '\u{E711}', text: format!("Terminar los que quedaron vivos ({}, {})", left.len(), agents::mb(mem)), keys: "" });
        }
        v
    }

    /// Ficha de una pestaña: su título entero, en qué está su agente, memoria, CPU y procesos.
    fn draw_tip(&self, dc: isize, i: usize) {
        let s = |v: i32| self.s(v);
        let t = &self.tabs[i];
        let b = self.bar();
        let mut lines: Vec<(String, u32)> = vec![(t.label(), FG)];
        let state = match t.agent {
            agents::Agent::Working => Some((format!("● Trabajando · {}", agents::ago(t.since)), ANSI[4])),
            agents::Agent::Waiting => Some((format!("● Te necesita · desde hace {}", agents::ago(t.since)), ANSI[3])),
            agents::Agent::Done => Some((format!("● Terminó hace {}", agents::ago(t.since)), ANSI[2])),
            agents::Agent::No => None,
        };
        lines.extend(state);
        if let Some(st) = &t.stats {
            lines.push((st.summary(), 0xA9B1D6));
            let left = st.others(agents::pid_of(t.sh.pty.process));
            if t.progress.0 != 3 && t.agent == agents::Agent::No && !left.is_empty() {
                let mem: u64 = left.iter().map(|p| p.mem).sum();
                lines.push((format!("⚠ {} siguen vivos tras la última orden ({})", left.len(), agents::mb(mem)), ANSI[3]));
            }
        }
        if let Some(c) = &t.cwd {
            lines.push((c.clone(), TAB_DIM));
        }
        let lh = s(20);
        let mut w = s(240);
        unsafe {
            SelectObject(dc, self.fonts.ui);
            for (l, _) in &lines {
                let u = wide_n(l);
                let mut sz = SIZE::default();
                GetTextExtentPoint32W(dc, u.as_ptr(), u.len() as i32 - 1, &mut sz);
                w = w.max(sz.cx + s(28));
            }
        }
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) };
        w = w.min(s(460)).min(rc.right - s(16));
        let left = b.tab(i).left.min(rc.right - s(8) - w).max(s(8));
        let top = b.h + s(4);
        let r = RECT { left, top, right: left + w, bottom: top + s(16) + lh * lines.len() as i32 };
        round_fill(dc, &RECT { left: r.left + s(2), top: r.top + s(4), right: r.right + s(3), bottom: r.bottom + s(5) }, s(10), rgb(BAR_BG));
        round_fill(dc, &RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 }, s(8), rgb(TAB_HOVER));
        round_fill(dc, &r, s(8), rgb(TAB_BG));
        unsafe { SetBkMode(dc, 1) };
        for (k, (l, color)) in lines.iter().enumerate() {
            let mut lr = RECT { left: r.left + s(14), top: r.top + s(8) + lh * k as i32, right: r.right - s(14), bottom: r.top + s(8) + lh * (k as i32 + 1) };
            let u = wide_n(l);
            unsafe {
                SetTextColor(dc, rgb(*color));
                DrawTextW(dc, u.as_ptr(), u.len() as i32 - 1, &mut lr, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
            }
        }
        unsafe { SetBkMode(dc, 2) };
    }

    // ------------------------------------------------------------ sesión

    /// Al cerrar la ventana: sus pestañas, para abrirlas igual la próxima vez.
    fn save_session(&mut self) {
        if self.quake || !self.cmd.to_lowercase().contains("lucqa") {
            return;
        }
        let info: Vec<(String, String, Option<agents::Kind>)> = self
            .tabs
            .iter()
            .map(|t| {
                let st = agents::stats(t.sh.pty.job, None);
                (t.cwd.clone().unwrap_or_default(), strip_status(tab_label(&t.title)).to_string(), agents::agent_kind(&st.procs))
            })
            .collect();
        let runs = agents::resume_commands(&info);
        let saved: Vec<agents::Saved> = self
            .tabs
            .iter()
            .zip(info.into_iter().zip(runs))
            .map(|(t, ((cwd, _, _), run))| agents::Saved { cwd, name: t.name.clone(), run })
            .collect();
        agents::save(&saved, self.active);
    }

    /// Al abrir: las pestañas de la última vez (Opciones → «Al abrir, restaurar»).
    fn restore_session(&mut self) -> bool {
        let mode = env::var("LUCQA_RESTORE").unwrap_or_default();
        if mode.trim() == "0" {
            return false;
        }
        let Some((saved, active)) = agents::load() else { return false };
        for s in saved {
            let cwd = (!s.cwd.is_empty() && std::path::Path::new(&s.cwd).is_dir()).then_some(s.cwd);
            let run = if mode.trim().is_empty() { s.run.as_deref() } else { None };
            if self.new_tab_in(cwd, run) {
                if let Some(t) = self.tabs.last_mut() {
                    t.name = s.name;
                }
            }
        }
        if self.tabs.is_empty() {
            return false;
        }
        self.switch_to(active.min(self.tabs.len() - 1));
        self.sync_title();
        true
    }

    // ------------------------------------------------------------ nombre de las pestañas

    fn rename_index(&self) -> Option<usize> {
        let id = self.rename.as_ref()?.id;
        self.tabs.iter().position(|t| t.sh.id == id)
    }

    /// Doble clic en una pestaña o «Cambiar nombre»: se escribe en la propia pestaña.
    fn start_rename(&mut self, i: usize) {
        self.end_rename(true);
        self.menu = None;
        let Some(t) = self.tabs.get(i) else { return };
        let text = t.name.clone().unwrap_or_else(|| strip_status(tab_label(&t.title)).to_string());
        self.rename = Some(Rename { id: t.sh.id, text, all: true, high: 0 });
        self.invalidate();
    }

    /// Termina la edición: `keep` guarda el nombre (vacío = el automático, el del programa).
    fn end_rename(&mut self, keep: bool) {
        let Some(r) = self.rename.take() else { return };
        if keep {
            if let Some(t) = self.tabs.iter_mut().find(|t| t.sh.id == r.id) {
                let n = r.text.trim();
                t.name = (!n.is_empty()).then(|| n.to_string());
            }
            self.sync_title();
        }
        self.invalidate();
    }

    fn rename_key(&mut self, vk: usize, ctrl: bool) {
        let (ctrl_a, ctrl_v) = (ctrl && vk == b'A' as usize, ctrl && vk == b'V' as usize);
        if matches!(vk, VK_RETURN | VK_ESCAPE | VK_BACK) || ctrl_a || ctrl_v {
            self.eat_char();
        }
        match vk {
            VK_RETURN => return self.end_rename(true),
            VK_ESCAPE => return self.end_rename(false),
            _ => {}
        }
        let clip = if ctrl_v { clipboard_get(self.hwnd) } else { None };
        let Some(r) = &mut self.rename else { return };
        match vk {
            VK_BACK => {
                if r.all || ctrl {
                    r.text.clear();
                } else {
                    r.text.pop();
                }
                r.all = false;
            }
            VK_DELETE if r.all => {
                r.text.clear();
                r.all = false;
            }
            VK_HOME | VK_END | VK_LEFT | VK_RIGHT => r.all = false,
            _ if ctrl_a => r.all = true,
            _ if ctrl_v => {
                if r.all {
                    r.text.clear();
                    r.all = false;
                }
                r.text.push_str(clip.as_deref().and_then(|c| c.lines().next()).unwrap_or("").trim());
                r.text = r.text.chars().take(RENAME_MAX).collect();
            }
            _ => return, // las letras llegan con WM_CHAR
        }
        self.invalidate();
    }

    fn rename_char(&mut self, u: u16) {
        let Some(r) = &mut self.rename else { return };
        let c = match u {
            0xD800..=0xDBFF => {
                r.high = u;
                return;
            }
            0xDC00..=0xDFFF => String::from_utf16_lossy(&[r.high, u]),
            0x20.. if u != 0x7F => String::from_utf16_lossy(&[u]),
            _ => return, // Enter, Esc, Retroceso…: ya los vio rename_key
        };
        if r.all {
            r.text.clear();
            r.all = false;
        }
        if r.text.chars().count() < RENAME_MAX {
            r.text.push_str(&c);
        }
        self.invalidate();
    }

    /// El recuadro de edición, sobre el título de la pestaña `i` (más ancho si es estrecha).
    fn rename_field(&self, b: &Bar, i: usize) -> RECT {
        let s = |v| self.s(v);
        let r = b.tab(i);
        let mid = (r.top + r.bottom) / 2;
        let left = r.left + s(34);
        RECT { left, top: mid - s(12), right: (r.right - s(8)).max(left + s(160)), bottom: mid + s(12) }
    }

    fn draw_rename(&self, dc: isize, f: &RECT, rn: &Rename) {
        let s = |v| self.s(v);
        round_fill(dc, &RECT { left: f.left - 1, top: f.top - 1, right: f.right + 1, bottom: f.bottom + 1 }, s(6), rgb(LINK));
        round_fill(dc, f, s(6), rgb(BAR_BG));
        let inner = RECT { left: f.left + s(7), right: f.right - s(7), ..*f };
        let mid = (f.top + f.bottom) / 2;
        let empty = rn.text.is_empty();
        let shown = if empty { "Nombre automático" } else { rn.text.as_str() };
        let u = wide_n(shown);
        let mut sz = SIZE::default();
        unsafe {
            SelectObject(dc, self.fonts.ui);
            GetTextExtentPoint32W(dc, u.as_ptr(), u.len() as i32 - 1, &mut sz);
        }
        let iw = inner.right - inner.left;
        let w = if empty { 0 } else { sz.cx.min(iw) };
        if rn.all && !empty {
            fill(dc, &RECT { left: inner.left - s(1), top: mid - s(9), right: inner.left + w + s(1), bottom: mid + s(9) }, rgb(SEL_BG));
        }
        let mut tr = inner;
        // Si no cabe, se ve el final (donde se escribe).
        let align = if sz.cx > iw && !empty { 2 /* DT_RIGHT */ } else { 0 };
        unsafe {
            SetTextColor(dc, rgb(if empty { TAB_DIM } else { FG }));
            DrawTextW(dc, u.as_ptr(), u.len() as i32 - 1, &mut tr, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | align);
        }
        if !rn.all || empty {
            fill(dc, &RECT { left: inner.left + w, top: mid - s(8), right: inner.left + w + s(1).max(1), bottom: mid + s(8) }, rgb(CURSOR));
        }
    }

    // ------------------------------------------------------------ búsqueda (Ctrl+Mayús+F)

    fn toggle_find(&mut self) {
        self.find = match self.find.take() {
            Some(_) => None,
            None => Some(Find { query: String::new(), hits: Vec::new(), cur: 0 }),
        };
        self.invalidate();
    }

    /// Recalcula los resultados; `jump`: ir al más reciente.
    fn refresh_find(&mut self, jump: bool) {
        let Some(f) = &mut self.find else { return };
        let q: Vec<char> = f.query.chars().flat_map(char::to_lowercase).collect();
        let old = f.hits.get(f.cur).copied();
        f.hits.clear();
        if !q.is_empty() {
            let t = self.tabs[self.active].sh.term();
            for li in 0..t.scrollback.len() + t.rows {
                let Some(row) = t.line(li) else { continue };
                // Texto de la fila sin las mitades de los anchos, y la columna de cada carácter.
                let (mut text, mut cols) = (Vec::with_capacity(row.len()), Vec::with_capacity(row.len()));
                for (x, c) in row.iter().enumerate() {
                    if c.wide != 2 {
                        text.push(c.ch.to_lowercase().next().unwrap_or(c.ch));
                        cols.push(x);
                    }
                }
                let mut i = 0;
                while i + q.len() <= text.len() {
                    if text[i..i + q.len()] == q[..] {
                        let end = cols.get(i + q.len()).copied().unwrap_or(row.len());
                        f.hits.push((t.sb_base + li as u64, cols[i], end));
                        i += q.len();
                    } else {
                        i += 1;
                    }
                }
            }
        }
        f.cur = match (jump, old) {
            (false, Some(o)) => f.hits.iter().position(|h| *h == o).unwrap_or(f.hits.len().saturating_sub(1)),
            _ => f.hits.len().saturating_sub(1),
        };
        if jump {
            self.show_hit();
        }
        self.invalidate();
    }

    fn find_step(&mut self, older: bool) {
        let Some(f) = &mut self.find else { return };
        let n = f.hits.len();
        if n == 0 {
            return;
        }
        f.cur = if older { (f.cur + n - 1) % n } else { (f.cur + 1) % n };
        self.show_hit();
        self.invalidate();
    }

    /// Desplaza la vista para que se vea el resultado actual.
    fn show_hit(&mut self) {
        let Some(&(abs, _, _)) = self.find.as_ref().and_then(|f| f.hits.get(f.cur)) else { return };
        let (sb, base, rows) = {
            let t = self.tab().sh.term();
            (t.scrollback.len(), t.sb_base, t.rows)
        };
        let Some(li) = abs.checked_sub(base).map(|v| v as usize) else { return };
        let tab = self.tab_mut();
        let first = sb - tab.scroll.min(sb);
        if li < first || li >= first + rows {
            tab.scroll = sb - li.saturating_sub(rows / 2).min(sb);
        }
    }

    // ------------------------------------------------------------ ratón

    fn cell_at(&self, l: isize) -> Pos {
        let (x, y) = xy(l);
        let t = self.tab().sh.term();
        let row = ((y - self.top()) / self.fonts.ch).clamp(0, t.rows as i32 - 1) as usize;
        let col = ((x - self.pad() + self.fonts.cw / 2) / self.fonts.cw).clamp(0, t.cols as i32) as usize;
        let first = t.scrollback.len() - self.tab().scroll.min(t.scrollback.len());
        (t.sb_base + (first + row) as u64, col)
    }

    /// Palabra bajo una celda, como selección. Cuentan como parte de la palabra los
    /// caracteres de las rutas y direcciones (\\ / . : - _ ~ @ % + =).
    fn word_at(&self, p: Pos) -> Option<(Pos, Pos)> {
        let t = self.tab().sh.term();
        let row = t.line(p.0.checked_sub(t.sb_base)? as usize)?;
        let is_word = |i: usize| row.get(i).is_some_and(|c| c.ch.is_alphanumeric() || "\\/.:-_~@%+=#".contains(c.ch));
        let mut a = p.1.min(row.len().saturating_sub(1));
        if !is_word(a) {
            return None;
        }
        let mut b = a;
        while a > 0 && is_word(a - 1) {
            a -= 1;
        }
        while is_word(b + 1) {
            b += 1;
        }
        // un punto o dos puntos al final suelen ser puntuación, no parte de la ruta
        while b > a && matches!(row[b].ch, '.' | ':' | ',') {
            b -= 1;
        }
        Some(((p.0, a), (p.0, b + 1)))
    }

    /// Si la selección del ratón (o un clic) cae en la orden que se está escribiendo,
    /// pasa al editor de la shell: allí se borra, se reemplaza o se corta como en un editor
    /// de texto. Un clic solo coloca el cursor.
    fn sel_to_editor(&mut self) {
        let Some((a, b)) = self.tab().sel else { return };
        let Some(keys) = self.tab().sh.term().edit_keys(a, b) else { return };
        self.send(keys.as_bytes()); // también quita la selección de la terminal
        self.invalidate();
    }

    /// Archivos soltados sobre la ventana: se escriben sus rutas (entre comillas si
    /// llevan espacios), como si se hubieran tecleado.
    fn drop_files(&mut self, drop: usize) {
        let mut text = String::new();
        unsafe {
            let n = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            for i in 0..n {
                let len = DragQueryFileW(drop, i, null_mut(), 0) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
                let path = String::from_utf16_lossy(&buf[..len]);
                if !text.is_empty() {
                    text.push(' ');
                }
                if path.contains(' ') {
                    text.push_str(&format!("\"{path}\""));
                } else {
                    text.push_str(&path);
                }
            }
            DragFinish(drop);
        }
        if !text.is_empty() {
            self.tab_mut().scroll = 0;
            self.tab().sh.pty.write(text.as_bytes());
            unsafe { SetForegroundWindow(self.hwnd) };
        }
    }

    /// Enlace bajo el punto: (línea absoluta, (col0, col1), enlace).
    fn link_at(&self, l: isize) -> Option<(u64, (usize, usize), links::Link)> {
        let (x, y) = xy(l);
        if y < self.top() || x < self.pad() {
            return None;
        }
        let tab = self.tab();
        let t = tab.sh.term();
        let row = ((y - self.top()) / self.fonts.ch) as usize;
        let col = ((x - self.pad()) / self.fonts.cw) as usize;
        if row >= t.rows {
            return None;
        }
        let li = t.scrollback.len() - tab.scroll.min(t.scrollback.len()) + row;
        let cells = t.line(li)?;
        // Enlace OSC 8 (el programa dice adónde lleva el texto): manda sobre lo que parezca.
        if let Some(id) = cells.get(col).map(|c| c.link).filter(|&id| id != 0) {
            let a = (0..col).rev().take_while(|&i| cells[i].link == id).last().unwrap_or(col);
            let b = (col..cells.len()).take_while(|&i| cells[i].link == id).last().unwrap_or(col) + 1;
            let uri = t.links.get(id as usize - 1)?.clone();
            return Some((t.sb_base + li as u64, (a, b), links::Link::Url(uri)));
        }
        let chars = row_chars(cells);
        let here = env::current_dir().ok().map(|p| p.display().to_string());
        let cwd = tab.cwd.as_deref().or(here.as_deref());
        let (a, b, link) = links::find(&chars, col, cwd)?;
        Some((t.sb_base + li as u64, (a, b), link))
    }

    fn ordered(sel: (Pos, Pos)) -> (Pos, Pos) {
        if sel.0 <= sel.1 {
            sel
        } else {
            (sel.1, sel.0)
        }
    }

    fn copy(&mut self) {
        let Some(sel) = self.tab_mut().sel.take() else { return };
        let (a, b) = Self::ordered(sel);
        let text = {
            let t = self.tab().sh.term();
            let idx = |p: Pos| (p.0.saturating_sub(t.sb_base) as usize, p.1);
            t.text_range(idx(a), idx(b))
        };
        clipboard_set(self.hwnd, &text);
        self.invalidate();
    }

    /// Pega el portapapeles. Texto: tal cual. Archivos copiados en el Explorador: sus
    /// rutas. Una imagen (una captura con Win+Mayús+S o Impr Pant): se guarda como PNG en
    /// %TEMP%\lucqa-capturas y se pega su ruta, para dársela a Claude Code, a `open`…
    fn paste(&mut self) {
        let s = match clipboard_read(self.hwnd) {
            Some(Clip::Text(s)) => s,
            Some(Clip::Files(f)) => quote_paths(&f),
            Some(Clip::Png(png)) => match capture_path() {
                Some(p) if fs::write(&p, png).is_ok() => quote_paths(&[p.display().to_string()]),
                _ => return,
            },
            Some(Clip::Dib(dib)) => match capture_path() {
                Some(p) if self.gfx.dib_to_png(&dib, &p) => quote_paths(&[p.display().to_string()]),
                _ => return,
            },
            None => return,
        };
        let mut s = s.replace("\r\n", "\r").replace('\n', "\r");
        if self.tab().sh.term().bracketed_paste {
            s = format!("\x1b[200~{s}\x1b[201~");
        }
        self.send(s.as_bytes());
    }

    // ------------------------------------------------------------ ratón para programas

    /// Si el programa pidió el ratón (vim, htop, lazygit, Claude Code...), se le envían los
    /// clics, el arrastre y la rueda. Con Mayús pulsada se selecciona como siempre.
    fn mouse_report(&mut self, m: u32, w: usize, l: isize) -> bool {
        let (mode, sgr) = {
            let t = self.tab().sh.term();
            (t.mouse, t.mouse_sgr)
        };
        if mode == 0 || w & MK_SHIFT != 0 || self.tab().scroll != 0 && m != WM_MOUSEWHEEL {
            return false;
        }
        let (mut x, mut y) = xy(l);
        if m == WM_MOUSEWHEEL {
            let mut pt = POINT { x, y };
            unsafe { ScreenToClient(self.hwnd, &mut pt) };
            (x, y) = (pt.x, pt.y);
        }
        if y < self.bar_h() && self.mouse_btn.is_none() {
            return false;
        }
        let (cols, rows) = {
            let t = self.tab().sh.term();
            (t.cols as i32, t.rows as i32)
        };
        let col = ((x - self.pad()) / self.fonts.cw).clamp(0, cols - 1) + 1;
        let row = ((y - self.top()) / self.fonts.ch).clamp(0, rows - 1) + 1;
        let mods = if key(VK_SHIFT) { 4 } else { 0 } | if key(VK_MENU) { 8 } else { 0 } | if w & MK_CONTROL != 0 { 16 } else { 0 };
        let (code, release) = match m {
            WM_LBUTTONDOWN => (0, false),
            WM_MBUTTONDOWN => (1, false),
            WM_RBUTTONDOWN => (2, false),
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => (self.mouse_btn.unwrap_or(0), true),
            WM_MOUSEWHEEL => {
                let delta = ((w >> 16) & 0xFFFF) as i16;
                if delta == 0 {
                    return true;
                }
                (if delta > 0 { 64 } else { 65 }, false)
            }
            _ => {
                // movimiento: con botón (1002 y 1003) o sin él (solo 1003)
                match self.mouse_btn {
                    Some(b) if mode >= 1002 => (b + 32, false),
                    None if mode == 1003 => (35, false),
                    _ => return true,
                }
            }
        };
        match m {
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
                self.mouse_btn = Some(code);
                unsafe { SetCapture(self.hwnd) };
            }
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
                self.mouse_btn = None;
                unsafe { ReleaseCapture() };
            }
            _ => {}
        }
        let b = code | mods;
        let seq = if sgr {
            format!("\x1b[<{b};{col};{row}{}", if release { 'm' } else { 'M' })
        } else {
            // formato clásico: un byte por valor (+32), coordenadas hasta 223
            let b = if release { 3 | mods } else { b };
            let enc = |v: i32| char::from_u32((v + 32).min(255) as u32).unwrap_or(' ');
            format!("\x1b[M{}{}{}", enc(b as i32), enc(col), enc(row))
        };
        if sgr {
            self.tab().sh.pty.write(seq.as_bytes());
        } else {
            // bytes tal cual (no UTF-8) para valores > 127
            let bytes: Vec<u8> = seq.chars().map(|c| c as u32 as u8).collect();
            self.tab().sh.pty.write(&bytes);
        }
        true
    }

    /// Minimizada u oculta: Windows puede bajar la frecuencia de la CPU para este proceso
    /// (EcoQoS) y se devuelve la memoria de trabajo que no se usa.
    fn set_eco(&mut self, on: bool) {
        if on == self.eco {
            return;
        }
        self.eco = on;
        unsafe {
            let st = PowerThrottling { version: 1, control_mask: 1, state_mask: on as u32 };
            SetProcessInformation(GetCurrentProcess(), 4, &st as *const _ as *const c_void, std::mem::size_of::<PowerThrottling>() as u32);
            if on {
                K32EmptyWorkingSet(GetCurrentProcess());
            }
        }
    }

    // ------------------------------------------------------------ modo Quake

    /// Mostrar u ocultar deslizando desde el borde de arriba del monitor del ratón.
    fn toggle(&mut self) {
        if !self.quake {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOW);
                SetForegroundWindow(self.hwnd);
            }
            return;
        }
        let visible = unsafe { IsWindowVisible(self.hwnd) } != 0;
        let front = unsafe { GetForegroundWindow() } == self.hwnd;
        if visible && !front {
            unsafe { SetForegroundWindow(self.hwnd) }; // detrás de otra ventana: solo traerla
            return;
        }
        self.slide = Some((!visible, 0));
        unsafe { SetTimer(self.hwnd, TIMER_SLIDE, 10, null()) };
        self.slide_step();
    }

    fn quake_rect() -> RECT {
        let mut pt = POINT::default();
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            GetCursorPos(&mut pt);
            GetMonitorInfoW(MonitorFromPoint(pt, 2), &mut mi);
        }
        let w = mi.rcWork;
        let pct = env::var("LUCQA_QUAKE_HEIGHT").ok().and_then(|v| v.trim_end_matches('%').parse::<i32>().ok()).unwrap_or(45);
        let h = (w.bottom - w.top) * pct.clamp(15, 100) / 100;
        RECT { left: w.left, top: w.top, right: w.right, bottom: w.top + h }
    }

    fn slide_step(&mut self) {
        const FRAMES: u8 = 8;
        let Some((show, frame)) = self.slide else {
            unsafe { KillTimer(self.hwnd, TIMER_SLIDE) };
            return;
        };
        let r = Self::quake_rect();
        let h = r.bottom - r.top;
        let t = (frame + 1) as f32 / FRAMES as f32;
        let ease = 1.0 - (1.0 - t) * (1.0 - t);
        let shown = if show { ease } else { 1.0 - ease };
        let y = r.top - h + (h as f32 * shown) as i32;
        unsafe {
            SetWindowPos(self.hwnd, HWND_TOPMOST, r.left, y, r.right - r.left, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
            if frame == 0 && show {
                SetForegroundWindow(self.hwnd);
            }
        }
        if frame + 1 >= FRAMES {
            self.slide = None;
            unsafe {
                KillTimer(self.hwnd, TIMER_SLIDE);
                if !show {
                    ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            self.set_eco(!show);
        } else {
            self.slide = Some((show, frame + 1));
        }
    }

    // ------------------------------------------------------------ dibujo

    fn style(&self, c: &Cell, selected: bool, mark: u8) -> Style {
        let a = c.attr;
        let mut fg = match a.fg {
            Color::Default => rgb(FG),
            Color::Idx(i) => palette(if a.flags & BOLD != 0 && i < 8 { i + 8 } else { i }),
            Color::Rgb(r, g, b) => r as u32 | (g as u32) << 8 | (b as u32) << 16,
        };
        let mut bg = match a.bg {
            Color::Default => rgb(BG),
            Color::Idx(i) => palette(i),
            Color::Rgb(r, g, b) => r as u32 | (g as u32) << 8 | (b as u32) << 16,
        };
        if a.flags & INVERSE != 0 {
            std::mem::swap(&mut fg, &mut bg);
        }
        if a.flags & DIM != 0 {
            fg = blend(fg, bg);
        }
        let mut under = a.flags & UNDER != 0;
        match mark {
            MARK_HIT => bg = rgb(HIT_BG),
            MARK_CUR => {
                bg = rgb(HIT_CUR);
                fg = rgb(BG);
            }
            MARK_LINK => {
                fg = rgb(LINK);
                under = true;
            }
            _ => {}
        }
        if selected {
            bg = rgb(SEL_BG);
        }
        Style { fg, bg, bold: a.flags & BOLD != 0, under }
    }

    fn paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc);
            let (w, h) = (rc.right.max(1), rc.bottom.max(1));
            if self.back.0 == 0 || self.back.2 != w || self.back.3 != h {
                if self.back.0 != 0 {
                    DeleteDC(self.back.0);
                    DeleteObject(self.back.1);
                }
                let dc = CreateCompatibleDC(hdc);
                let bmp = CreateCompatibleBitmap(hdc, w, h);
                SelectObject(dc, bmp);
                self.back = (dc, bmp, w, h);
            }
            let dc = self.back.0;
            // Repintado parcial: el búfer se conserva entre fotogramas y solo se vuelven a
            // dibujar las filas cuya huella cambió (texto, colores, selección, cursor...).
            // Con salida continua (cargo build) casi todo el coste de GDI es dibujar texto.
            // (con un menú abierto se redibuja todo; al cerrarlo cambia la clave y también)
            let overlay = self.find.is_some() as i32 + 2 * self.menu.is_some() as i32 + 4 * self.tip.is_some() as i32;
            let key = (w, h, self.fonts.cw, self.fonts.ch, self.bar_h() * 8 + overlay, self.tab().sh.id);
            let full = key != self.frame_key || self.find.is_some() || self.menu.is_some() || self.tip.is_some();
            if full {
                fill(dc, &rc, rgb(BG));
                self.frame_key = key;
                self.row_cache.clear();
            }
            if self.bar_h() > 0 {
                self.draw_bar(dc, w);
            }

            let sh = self.tab().sh.clone();
            let mut t = sh.term();
            let added = std::mem::take(&mut t.sb_added);
            let tab = &mut self.tabs[self.active];
            if tab.scroll > 0 {
                tab.scroll += added;
            }
            tab.scroll = tab.scroll.min(t.scrollback.len());
            let scroll = tab.scroll;
            let first = t.scrollback.len() - scroll;
            let sel = tab.sel.map(Self::ordered);
            // Marcas visibles: resultados de búsqueda y enlace bajo el ratón.
            let (v0, v1) = (t.sb_base + first as u64, t.sb_base + (first + t.rows) as u64);
            let mut marks: Vec<(u64, usize, usize, u8)> = Vec::new();
            if let Some(f) = &self.find {
                for (k, &(abs, a, b)) in f.hits.iter().enumerate() {
                    if abs >= v0 && abs < v1 {
                        marks.push((abs, a, b, if k == f.cur { MARK_CUR } else { MARK_HIT }));
                    }
                }
            }
            if let Some((abs, a, b)) = self.hover {
                marks.push((abs, a, b, MARK_LINK));
            }
            let mut specials = Vec::new();
            let vis_row = t.cy + scroll;
            let show_cursor = t.cursor_visible && vis_row < t.rows && self.find.is_none();
            self.row_cache.resize(t.rows, 0);
            for r in 0..t.rows {
                let Some(row) = t.line(first + r) else { continue };
                let abs = t.sb_base + (first + r) as u64;
                let row_marks: Vec<(usize, usize, u8)> = marks.iter().filter(|m| m.0 == abs).map(|m| (m.1, m.2, m.3)).collect();
                let cursor = (show_cursor && r == vis_row).then_some((t.cx, self.focused));
                let hash = row_hash(row, sel.filter(|(a, b)| a.0 <= abs && abs <= b.0), &row_marks, cursor);
                if !full && self.row_cache[r] == hash {
                    continue;
                }
                self.row_cache[r] = hash;
                if !full {
                    let y = self.top() + r as i32 * self.fonts.ch;
                    fill(dc, &RECT { left: 0, top: y, right: w, bottom: y + self.fonts.ch }, rgb(BG));
                }
                specials.clear();
                self.draw_row(dc, row, r, abs, sel, t.cols, &row_marks, &mut specials);
                // Logos y separadores encima del texto (un logo invade la celda siguiente).
                self.gfx.draw(dc, &specials, self.fonts.cw, self.fonts.ch);
            }
            // Cursor: bloque relleno con foco, contorno sin foco.
            if show_cursor {
                let (p, cw, ch) = (self.pad(), self.fonts.cw, self.fonts.ch);
                let cell = t.grid[t.cy][t.cx];
                let wide_c = if cell.wide == 1 { 2 } else { 1 };
                let x = p + t.cx as i32 * cw;
                let y = self.top() + vis_row as i32 * ch;
                let r = RECT { left: x, top: y, right: x + cw * wide_c, bottom: y + ch };
                // Forma pedida por el programa (DECSCUSR): 3-4 subrayado, 5-6 barra.
                let thin = match t.cursor_style {
                    3 | 4 => Some(RECT { top: y + ch - 2.max(ch / 8), ..r }),
                    5 | 6 => Some(RECT { right: x + 2.max(cw / 6), ..r }),
                    _ => None,
                };
                if let (Some(thin), true) = (thin, self.focused) {
                    fill(dc, &thin, rgb(CURSOR));
                } else if self.focused {
                    let mut u = [0u16; 2];
                    let units = cell.ch.encode_utf16(&mut u);
                    let dx = [cw * wide_c, 0];
                    SelectObject(dc, self.fonts.normal);
                    SetBkColor(dc, rgb(CURSOR));
                    SetTextColor(dc, rgb(BG));
                    ExtTextOutW(dc, x, y, ETO_OPAQUE | ETO_CLIPPED, &r, units.as_ptr(), units.len() as u32, dx.as_ptr());
                } else {
                    let b = CreateSolidBrush(rgb(CURSOR));
                    FrameRect(dc, &r, b);
                    DeleteObject(b);
                }
            }
            drop(t);
            if self.find.is_some() {
                self.draw_find(dc, w);
            }
            if let Some(i) = self.tip.and_then(|id| self.tabs.iter().position(|t| t.sh.id == id)) {
                self.draw_tip(dc, i);
            }
            if let Some(m) = &self.menu {
                m.draw(dc);
            }
            if self.quake {
                // Línea de acento abajo: separa la terminal de lo que hay detrás.
                fill(dc, &RECT { left: 0, top: h - 2, right: w, bottom: h }, rgb(LINK));
            }
            BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
            EndPaint(self.hwnd, &ps);
        }
    }

    /// Texto en una línea con colores COLORREF, recortado a `clip`.
    #[allow(clippy::too_many_arguments)]
    fn text(&self, dc: isize, x: i32, y: i32, s: &str, fg: u32, bg: u32, clip: &RECT) {
        let u = wide_n(s);
        unsafe {
            SelectObject(dc, self.fonts.normal);
            SetTextColor(dc, fg);
            SetBkColor(dc, bg);
            ExtTextOutW(dc, x, y, ETO_OPAQUE | ETO_CLIPPED, clip, u.as_ptr(), u.len() as u32 - 1, null());
        }
    }

    /// La barra, al estilo de Windows Terminal: pestañas con el gatito, su título y su ×
    /// (en la activa y al pasar el ratón), + y ▾, y los botones de la ventana.
    fn draw_bar(&self, dc: isize, w: i32) {
        let b = self.bar();
        let s = |v: i32| self.s(v);
        fill(dc, &RECT { left: 0, top: 0, right: w, bottom: b.h }, rgb(BAR_BG));
        unsafe { SetBkMode(dc, 1) }; // texto sin fondo
        let hover = self.bar_hover;
        let dim = |c: u32| if self.focused { c } else { TAB_DIM };
        let renaming = self.rename_index();
        for (i, t) in self.tabs.iter().enumerate() {
            let editing = renaming == Some(i);
            let r = b.tab(i);
            let active = i == self.active;
            let hov = matches!(hover, Some(BarHit::Tab(j) | BarHit::Close(j)) if j == i);
            let mid = (r.top + r.bottom) / 2;
            if active {
                // Unida al fondo de la terminal, con las esquinas de arriba redondeadas.
                round_fill(dc, &RECT { left: r.left, top: r.top, right: r.right, bottom: b.h }, s(8), rgb(BG));
                fill(dc, &RECT { left: r.left, top: r.top + s(8), right: r.right, bottom: b.h }, rgb(BG));
            } else if hov {
                round_fill(dc, &RECT { left: r.left + s(2), top: r.top + s(2), right: r.right - s(2), bottom: b.h - s(3) }, s(6), rgb(TAB_HOVER));
            } else if i + 1 < b.n && i + 1 != self.active && !matches!(hover, Some(BarHit::Tab(j) | BarHit::Close(j)) if j == i + 1) {
                fill(dc, &RECT { left: r.right - 1, top: mid - s(8), right: r.right, bottom: mid + s(8) }, rgb(TAB_HOVER));
            }
            let close = b.close(i, s);
            let show_close = (active || hov) && b.tab_w >= s(90) && !editing;
            // Ícono (el gatito) y, encima, un punto si la pestaña tiene algo que decir.
            let (isz, ix) = (s(16), r.left + s(12));
            let narrow = b.tab_w < s(90);
            let ix = if narrow { (r.left + r.right - isz) / 2 } else { ix };
            unsafe { DrawIconEx(dc, ix, mid - isz / 2, self.fonts.icon, isz, isz, 0, 0, 3) };
            let dot = agent_dot(t);
            if let Some(c) = dot {
                let (x, y) = (ix + isz - s(4), mid + isz / 2 - s(4));
                let bg = if active { BG } else { BAR_BG };
                dot_at(dc, x - s(5), y - s(5), x + s(5), y + s(5), rgb(bg));
                dot_at(dc, x - s(4), y - s(4), x + s(4), y + s(4), rgb(c));
            }
            if !narrow && !editing {
                let fg = if active { dim(FG) } else if hov { FG } else { TAB_DIM };
                let right = if show_close { close.left - s(2) } else { r.right - s(10) };
                let mut tr = RECT { left: ix + isz + s(8), top: r.top, right, bottom: b.h };
                let title = wide_n(&t.label());
                unsafe {
                    SelectObject(dc, self.fonts.ui);
                    SetTextColor(dc, rgb(fg));
                    DrawTextW(dc, title.as_ptr(), title.len() as i32 - 1, &mut tr, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
                }
            }
            if show_close {
                if hover == Some(BarHit::Close(i)) {
                    round_fill(dc, &close, s(4), rgb(if active { TAB_HOVER } else { BAR_BG }));
                }
                self.glyph(dc, &close, '\u{E8BB}', rgb(if hover == Some(BarHit::Close(i)) { FG } else { TAB_DIM }), true);
            }
        }
        if let (Some(i), Some(rn)) = (renaming, &self.rename) {
            self.draw_rename(dc, &self.rename_field(&b, i), rn);
        }
        for (r, hit, g) in [(&b.plus, BarHit::New, '\u{E710}'), (&b.menu, BarHit::Menu, '\u{E70D}')] {
            let open = hit == BarHit::Menu && self.menu.as_ref().is_some_and(|m| !m.of_tab);
            if hover == Some(hit) || open {
                round_fill(dc, r, s(6), rgb(TAB_HOVER));
            }
            self.glyph(dc, r, g, rgb(dim(FG)), hit == BarHit::Menu);
        }
        if let Some([min, max, quit]) = &b.caption {
            let zoomed = unsafe { IsZoomed(self.hwnd) } != 0;
            for (r, hit, g) in [(min, BarHit::Min, '\u{E921}'), (max, BarHit::Max, if zoomed { '\u{E923}' } else { '\u{E922}' }), (quit, BarHit::Quit, '\u{E8BB}')] {
                let on = hover == Some(hit) || self.bar_press == Some(hit);
                if on {
                    fill(dc, r, rgb(if hit == BarHit::Quit { CLOSE_RED } else { TAB_HOVER }));
                }
                let color = if on && hit == BarHit::Quit { rgb(0xFFFFFF) } else { rgb(dim(FG)) };
                self.glyph(dc, r, g, color, false);
            }
        }
        unsafe { SetBkMode(dc, 2) };
    }

    /// Un ícono de la fuente de Windows centrado en `r` (con letras si no está la fuente).
    fn glyph(&self, dc: isize, r: &RECT, g: char, color: u32, small: bool) {
        let (font, text) = if self.fonts.glyphs != 0 {
            (self.fonts.glyphs, g.to_string())
        } else {
            let alt = match g {
                '\u{E921}' => "–",
                '\u{E922}' => "□",
                '\u{E923}' => "❐",
                '\u{E710}' => "+",
                '\u{E70D}' => "▾",
                _ => "×",
            };
            (self.fonts.ui, alt.to_string())
        };
        let mut rr = RECT { ..*r };
        if small {
            // la × de la pestaña y la ▾, un poco más pequeñas: se encoge el recuadro
            let k = self.s(1);
            rr = RECT { left: r.left + k, top: r.top + k, right: r.right - k, bottom: r.bottom - k };
        }
        let u = wide_n(&text);
        unsafe {
            SelectObject(dc, font);
            SetTextColor(dc, color);
            DrawTextW(dc, u.as_ptr(), u.len() as i32 - 1, &mut rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }
    }

    /// Recuadro de búsqueda arriba a la derecha.
    fn draw_find(&self, dc: isize, w: i32) {
        let Some(f) = &self.find else { return };
        let status = if f.query.is_empty() {
            "Enter: más antiguo · Mayús+Enter: más nuevo · Esc".to_string()
        } else if f.hits.is_empty() {
            "sin resultados".to_string()
        } else {
            format!("{}/{}", f.cur + 1, f.hits.len())
        };
        let s = format!(" buscar: {}▏  {status} ", f.query);
        let (cw, ch) = (self.fonts.cw, self.fonts.ch);
        let bw = (s.chars().count() as i32 + 1) * cw;
        let x = (w - bw - self.pad()).max(0);
        let y = self.top();
        let r = RECT { left: x, top: y, right: x + bw, bottom: y + ch + 6 };
        fill(dc, &r, rgb(TAB_BG));
        let fg = if !f.query.is_empty() && f.hits.is_empty() { ANSI[1] } else { FG };
        self.text(dc, x + cw / 2, y + 3, &s, rgb(fg), rgb(TAB_BG), &r);
        unsafe {
            let b = CreateSolidBrush(rgb(CURSOR));
            FrameRect(dc, &r, b);
            DeleteObject(b);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &self,
        dc: isize,
        row: &[Cell],
        r: usize,
        abs: u64,
        sel: Option<(Pos, Pos)>,
        cols: usize,
        marks: &[(usize, usize, u8)],
        specials: &mut Vec<gdip::Special>,
    ) {
        let (p, cw, ch) = (self.pad(), self.fonts.cw, self.fonts.ch);
        let y = self.top() + r as i32 * ch;
        let n = row.len().min(cols);
        let is_sel = |x: usize| sel.is_some_and(|(a, b)| (abs, x) >= a && (abs, x) < b);
        let mark = |x: usize| marks.iter().rev().find(|m| x >= m.0 && x < m.1).map_or(0, |m| m.2);
        let mut text: Vec<u16> = Vec::with_capacity(n * 2);
        let mut dx: Vec<i32> = Vec::with_capacity(n * 2);
        // Símbolos que la fuente no tiene (☃, ✔, ★…): Windows los toma de otra fuente, que
        // puede ser más ancha que la celda y pisar el carácter siguiente. Se dibujan aparte,
        // cada uno en su celda (reducidos si no caben).
        let mut odd: Vec<(char, i32, i32, u32)> = Vec::new();
        let mut i = 0;
        while i < n {
            let style = self.style(&row[i], is_sel(i), mark(i));
            let start = i;
            text.clear();
            dx.clear();
            while i < n {
                let c = &row[i];
                if c.wide == 2 {
                    i += 1; // segunda mitad de un carácter ancho: ya la cubre la primera
                    continue;
                }
                if self.style(c, is_sel(i), mark(i)) != style {
                    break;
                }
                let mut ch = c.ch;
                if gdip::is_special(ch) {
                    specials.push(gdip::Special { ch, x: p + i as i32 * cw, y, fg: style.fg });
                    ch = ' '; // aquí solo el fondo; el dibujo va después
                } else if ch as u32 >= 0x2000 {
                    odd.push((ch, p + i as i32 * cw, if c.wide == 1 { 2 } else { 1 }, style.fg));
                    ch = ' ';
                }
                let mut u = [0u16; 2];
                let units = ch.encode_utf16(&mut u);
                text.push(units[0]);
                dx.push(cw * if c.wide == 1 { 2 } else { 1 });
                if units.len() == 2 {
                    text.push(units[1]);
                    dx.push(0);
                }
                i += 1;
            }
            let (x0, x1) = (p + start as i32 * cw, p + i as i32 * cw);
            let rect = RECT { left: x0, top: y, right: x1, bottom: y + ch };
            unsafe {
                SelectObject(dc, if style.bold { self.fonts.bold } else { self.fonts.normal });
                SetTextColor(dc, style.fg);
                SetBkColor(dc, style.bg);
                ExtTextOutW(dc, x0, y, ETO_OPAQUE | ETO_CLIPPED, &rect, text.as_ptr(), text.len() as u32, dx.as_ptr());
                let font = if style.bold { self.fonts.bold } else { self.fonts.normal };
                for (c, x, cells, fg) in odd.drain(..) {
                    let mut u = [0u16; 2];
                    let s = c.encode_utf16(&mut u);
                    let (n, avail) = (s.len() as i32, cw * cells);
                    let cell = RECT { left: x, top: y, right: x + avail, bottom: y + ch };
                    SetTextColor(dc, fg);
                    // ¿La tiene la fuente? Entonces va tal cual.
                    let mut gi = [0u16; 2];
                    if n == 1 && GetGlyphIndicesW(dc, s.as_ptr(), 1, gi.as_mut_ptr(), 1) == 1 && gi[0] != 0xFFFF {
                        ExtTextOutW(dc, x, y, ETO_CLIPPED, &cell, s.as_ptr(), n as u32, null());
                        continue;
                    }
                    // Si no, con la de símbolos: la mayor que quepa, centrada en su celda.
                    let mut sz = SIZE::default();
                    for f in self.fonts.sym {
                        SelectObject(dc, f);
                        GetTextExtentPoint32W(dc, s.as_ptr(), n, &mut sz);
                        if sz.cx <= avail + cw / 6 {
                            break;
                        }
                    }
                    ExtTextOutW(dc, x + (avail - sz.cx) / 2, y + (ch - sz.cy) / 2, ETO_CLIPPED, &cell, s.as_ptr(), n as u32, null());
                    SelectObject(dc, font);
                }
                if style.under {
                    let b = CreateSolidBrush(style.fg);
                    let line = RECT { left: x0, top: y + ch - 2, right: x1, bottom: y + ch - 1 };
                    FillRect(dc, &line, b);
                    DeleteObject(b);
                }
            }
        }
    }
}

/// Rectángulo de esquinas redondeadas relleno.
fn round_fill(dc: isize, r: &RECT, radius: i32, color: u32) {
    unsafe {
        let rgn = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
        let b = CreateSolidBrush(color);
        FillRgn(dc, rgn, b);
        DeleteObject(b);
        DeleteObject(rgn);
    }
}

/// Círculo relleno, sin borde.
fn dot_at(dc: isize, l: i32, t: i32, r: i32, b: i32, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let old_b = SelectObject(dc, brush);
        let old_p = SelectObject(dc, GetStockObject(8)); // NULL_PEN
        Ellipse(dc, l, t, r + 1, b + 1);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(brush);
    }
}

/// Texto en UTF-16 con el 0 final, para DrawTextW/ExtTextOutW con largo `len() - 1`.
/// El 0 no es adorno: con un texto vacío, un Vec vacío tiene un puntero inválido (0x2) y
/// DrawTextW lo lee aunque el largo sea 0, y la terminal entera se cae (pasaba al salir de
/// Claude Code, que deja el título vacío).
fn wide_n(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// El puntito del ícono de una pestaña: error (rojo); si hay un agente, trabajando (azul),
/// te necesita (ámbar) o terminó sin que lo vieras (verde); si no, el progreso de la orden.
fn agent_dot(t: &Tab) -> Option<u32> {
    use agents::Agent;
    match (t.agent, t.progress.0) {
        (_, 2) => Some(ANSI[1]),
        (Agent::Working, _) => Some(ANSI[4]),
        (Agent::Waiting, _) => Some(ANSI[3]),
        (Agent::Done, _) => t.unseen.then_some(ANSI[2]),
        (Agent::No, 1 | 4) => Some(ANSI[4]),
        (Agent::No, 3) if t.busy_shown() => Some(ANSI[3]),
        _ => None,
    }
}

/// Largo máximo del nombre de una pestaña.
const RENAME_MAX: usize = 60;

/// El indicador de estado con el que empieza un título, si lo hay: la ruedita de Claude Code
/// (◐ ◓ ◑ ◒, ⠂ ⠐… mientras trabaja; ✳ al terminar) o lo que use otro agente: una primera
/// palabra de uno o dos símbolos que no son letras ni ASCII.
fn status_of(title: &str) -> Option<&str> {
    let tok = title.trim_start().split(' ').next()?;
    let n = tok.chars().count();
    (n > 0 && n <= 2 && tok.chars().all(|c| !c.is_ascii() && !c.is_alphanumeric())).then_some(tok)
}

/// El título sin su indicador de estado.
fn strip_status(title: &str) -> &str {
    match status_of(title) {
        Some(g) => title.trim_start()[g.len()..].trim_start(),
        None => title,
    }
}

/// Lo que se ve en la pestaña: el título sin el "lucqa" del principio (ya está el gatito).
fn tab_label(title: &str) -> &str {
    let t = title.trim();
    t.strip_prefix("lucqa").map(str::trim).filter(|r| !r.is_empty()).unwrap_or(t)
}

/// Rellena con un COLORREF.
fn fill(dc: isize, r: &RECT, color: u32) {
    unsafe {
        let b = CreateSolidBrush(color);
        FillRect(dc, r, b);
        DeleteObject(b);
    }
}

// ---------------------------------------------------------------- portapapeles

enum Clip {
    Text(String),
    Files(Vec<String>),
    Png(Vec<u8>),
    Dib(Vec<u8>),
}

/// Lo que hay en el portapapeles, por orden de preferencia: archivos, texto, PNG, DIB.
fn clipboard_read(hwnd: HWND) -> Option<Clip> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let bytes = |fmt: u32| -> Option<Vec<u8>> {
            let h = GetClipboardData(fmt);
            if h == 0 {
                return None;
            }
            let p = GlobalLock(h) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
            GlobalUnlock(h);
            Some(v)
        };
        let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let out = if IsClipboardFormatAvailable(CF_HDROP) != 0 {
            let h = GetClipboardData(CF_HDROP) as usize;
            let n = if h == 0 { 0 } else { DragQueryFileW(h, u32::MAX, null_mut(), 0) };
            let files: Vec<String> = (0..n)
                .map(|i| {
                    let len = DragQueryFileW(h, i, null_mut(), 0) as usize;
                    let mut buf = vec![0u16; len + 1];
                    DragQueryFileW(h, i, buf.as_mut_ptr(), buf.len() as u32);
                    String::from_utf16_lossy(&buf[..len])
                })
                .collect();
            (!files.is_empty()).then_some(Clip::Files(files))
        } else if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
            None // se lee abajo, con clipboard_get
        } else if png != 0 && IsClipboardFormatAvailable(png) != 0 {
            bytes(png).map(Clip::Png)
        } else if IsClipboardFormatAvailable(CF_DIB) != 0 {
            bytes(CF_DIB).map(Clip::Dib)
        } else {
            None
        };
        let text = out.is_none() && IsClipboardFormatAvailable(CF_UNICODETEXT) != 0;
        CloseClipboard();
        if text {
            return clipboard_get(hwnd).map(Clip::Text);
        }
        out
    }
}

/// Rutas separadas por espacios, entre comillas si llevan espacios.
fn quote_paths(paths: &[String]) -> String {
    paths.iter().map(|p| if p.contains(' ') { format!("\"{p}\"") } else { p.clone() }).collect::<Vec<_>>().join(" ")
}

/// Archivo nuevo para una captura pegada: %TEMP%\lucqa-capturas\captura-AAAAMMDD-HHMMSS.png.
/// De paso borra las de hace más de 7 días, para que la carpeta no crezca.
fn capture_path() -> Option<PathBuf> {
    let dir = env::temp_dir().join("lucqa-capturas");
    fs::create_dir_all(&dir).ok()?;
    if let Ok(rd) = fs::read_dir(&dir) {
        let week = Duration::from_secs(7 * 24 * 3600);
        for e in rd.flatten() {
            if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > week)) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    let mut t = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut t) };
    let base = format!("captura-{:04}{:02}{:02}-{:02}{:02}{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second);
    let mut path = dir.join(format!("{base}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base}-{n}.png"));
        n += 1;
    }
    Some(path)
}

fn clipboard_get(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if h != 0 {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut len = 0;
                while *p.add(len) != 0 {
                    len += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

fn clipboard_set(hwnd: HWND, s: &str) {
    let w = wide(s);
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        if h == 0 {
            return;
        }
        let p = GlobalLock(h) as *mut u16;
        std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
        GlobalUnlock(h);
        if OpenClipboard(hwnd) != 0 {
            EmptyClipboard();
            SetClipboardData(CF_UNICODETEXT, h);
            CloseClipboard();
        }
    }
}

// ---------------------------------------------------------------- atajo del modo Quake

/// "win+º", "ctrl+alt+t", "win+f12"... -> (modificadores, tecla virtual).
/// "º" (o ` ~) es la tecla de debajo de Esc en cualquier distribución de teclado.
fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut vk) = (0, 0);
    for part in s.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "win" | "windows" | "super" => mods |= MOD_WIN,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" | "mayus" | "mayús" => mods |= MOD_SHIFT,
            "º" | "ª" | "`" | "~" | "°" | "quake" => vk = unsafe { MapVirtualKeyW(0x29, 1) },
            "space" | "espacio" => vk = 0x20,
            "enter" => vk = 0x0D,
            "tab" => vk = 0x09,
            f if f.len() > 1 && f.starts_with('f') && f[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => {
                vk = 0x6F + f[1..].parse::<u32>().ok()?;
            }
            k if k.chars().count() == 1 => {
                let c = k.chars().next()?;
                vk = if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase() as u32
                } else {
                    let r = unsafe { VkKeyScanW(c as u16) };
                    if r == -1 {
                        return None;
                    }
                    (r & 0xFF) as u32
                };
            }
            _ => return None,
        }
    }
    (vk != 0).then_some((mods, vk))
}

// ---------------------------------------------------------------- arranque

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    // La shell lo hereda: así sabe que puede usar logos en color y separadores powerline.
    env::set_var("LUCQA_TERM", env!("CARGO_PKG_VERSION"));
    if args.first().is_some_and(|a| a == "--test") {
        return test_mode(&args[1..]);
    }
    // Las opciones guardadas (~/.lucqa_opciones) pasan al entorno: fuente, tamaño, tema…
    opts::load();
    let quake = args.first().is_some_and(|a| a == "--quake");
    if quake {
        args.remove(0);
    }
    let class = wide(if quake { "lucqa-quake" } else { "lucqa-term" });
    if quake {
        // Ya hay una en marcha: que se muestre (o se esconda) y listo.
        let other = unsafe { FindWindowW(class.as_ptr(), null()) };
        if other != 0 {
            unsafe { PostMessageW(other, WM_APP_TOGGLE, 0, 0) };
            return;
        }
    }
    let cmd = shell_command(&args);

    // Abierto desde el Explorador (carpeta del .exe): empezar en la carpeta de usuario.
    let exe_dir = env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
    if env::current_dir().ok() == exe_dir {
        if let Ok(home) = env::var("USERPROFILE") {
            let _ = env::set_current_dir(home);
        }
    }

    unsafe {
        SetProcessDpiAwarenessContext(-4); // por monitor v2: texto nítido en pantallas HiDPI
        let inst = GetModuleHandleW(null());
        // El gatito: recurso 1 del .exe (lo mete build.rs).
        let icon = |w: i32| LoadImageW(inst, std::ptr::without_provenance(1), IMAGE_ICON, w, w, if w == 0 { LR_DEFAULTSIZE } else { 0 });
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: wndproc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: icon(0),
            hCursor: LoadCursorW(0, IDC_IBEAM),
            hbrBackground: 0,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
        };
        RegisterClassExW(&wc);
        let (style, ex) = if quake { (WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST) } else { (WS_OVERLAPPEDWINDOW, 0) };
        CUSTOM_FRAME.store(!quake, Ordering::Relaxed);
        dark_menus();
        let hwnd = CreateWindowExW(ex, class.as_ptr(), wide("lucqa").as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, 900, 600, 0, 0, inst, null());
        DragAcceptFiles(hwnd, 1); // soltar archivos escribe sus rutas
        let dark: i32 = 1;
        DwmSetWindowAttribute(hwnd, 20, (&dark as *const i32).cast(), 4); // barra de título oscura

        let dpi = GetDpiForWindow(hwnd).max(96);
        let fonts = Fonts::new(dpi, font_pt());
        if quake {
            // Fuera de la pantalla, encima: de ahí baja.
            let r = App::quake_rect();
            let h = r.bottom - r.top;
            SetWindowPos(hwnd, HWND_TOPMOST, r.left, r.top - h, r.right - r.left, h, SWP_NOACTIVATE);
        } else {
            // Tamaño inicial: 110 x 30 celdas.
            let pad = PAD * dpi as i32 / 96;
            // La barra de pestañas ocupa el sitio de la de título: arriba no hay marco.
            let bar = 36 * dpi as i32 / 96;
            let mut r = RECT { left: 0, top: 0, right: 110 * fonts.cw + 2 * pad, bottom: 30 * fonts.ch + 2 * pad + bar };
            AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
            SetWindowPos(hwnd, 0, 0, 0, r.right - r.left, r.bottom, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }

        let mut app = App {
            hwnd,
            cmd,
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            fonts,
            dpi,
            pt: font_pt(),
            back: (0, 0, 0, 0),
            gfx: gdip::Gfx::default(),
            focused: false, // hasta que llegue WM_SETFOCUS: cursor hueco
            selecting: false,
            last_dbl: None,
            high: 0,
            find: None,
            hover: None,
            taskbar: None,
            tb_state: (taskbar::NONE, 0),
            quake,
            slide: None,
            mouse_btn: None,
            row_cache: Vec::new(),
            frame_key: (0, 0, 0, 0, 0, 0),
            eco: false,
            bar_hover: None,
            bar_press: None,
            drag_tab: None,
            tracking: false,
            menu: None,
            rename: None,
            tray: None,
            tip: None,
            ssh_hosts: Vec::new(),
        };
        // Sin una orden en la línea de comandos, las pestañas de la última vez.
        let restored = !quake && args.is_empty() && app.restore_session();
        if !restored && !app.new_tab() {
            return;
        }
        if quake {
            if let Err(spec) = register_quake_key(hwnd) {
                let msg = format!(
                    "No se pudo registrar el atajo «{spec}» (otro programa lo usa o no se entiende).\n\n\
                     Elige otro con la variable LUCQA_QUAKE_KEY, por ejemplo: ctrl+alt+t o win+f12."
                );
                MessageBoxW(hwnd, wide(&msg).as_ptr(), wide("lucqa-term --quake").as_ptr(), 0x30);
            }
        }
        APP.with(|a| *a.borrow_mut() = Some(app));
        if !quake {
            // Recalcular el marco ya con la barra propia.
            SetWindowPos(hwnd, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        if quake {
            PostMessageW(hwnd, WM_APP_TOGGLE, 0, 0); // baja la primera vez
        } else {
            ShowWindow(hwnd, 10); // SW_SHOWDEFAULT: respeta «Ejecutar: maximizada» de los accesos directos
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(app) = APP.with(|a| a.borrow_mut().take()) {
            for t in &app.tabs {
                t.sh.pty.kill();
            }
        }
    }
    process::exit(0);
}

/// Registra el atajo global del modo Quake (LUCQA_QUAKE_KEY, o Win+º); si no se puede,
/// devuelve el atajo pedido.
fn register_quake_key(hwnd: HWND) -> Result<(), String> {
    let spec = env::var("LUCQA_QUAKE_KEY").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "win+º".into());
    unsafe { UnregisterHotKey(hwnd, 1) };
    let ok = parse_hotkey(&spec).is_some_and(|(m, vk)| unsafe { RegisterHotKey(hwnd, 1, m | MOD_NOREPEAT, vk) } != 0);
    if ok {
        Ok(())
    } else {
        Err(spec)
    }
}

/// Modo de prueba sin ventana: `lucqa-term --test teclas.txt salida.txt [comando]`.
/// Envía cada línea del archivo como pulsaciones (con <TAB>, <ENTER>, <UP>...) y vuelca
/// la pantalla resultante, tal como la vería el usuario.
fn test_mode(args: &[String]) {
    let (Some(keys), Some(out)) = (args.first(), args.get(1)) else { return };
    let keys = fs::read_to_string(keys).unwrap_or_default();
    let cmd = shell_command(&args[2..]);
    let pty = match Pty::spawn(&cmd, 80, 24, None) {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::write(out, format!("ERROR: {e}"));
            return;
        }
    };
    let sh = Arc::new(Shared { id: 0, term: Mutex::new(Term::new(80, 24)), pty, dirty: AtomicBool::new(false) });
    spawn_reader(sh.clone(), 0);
    thread::sleep(Duration::from_millis(1200));
    let mut events = Vec::new();
    let mut collect = |t: &mut Term| {
        if let Some(p) = t.progress.take() {
            events.push(format!("progreso={}:{}", p.0, p.1));
        }
        if std::mem::take(&mut t.bell) {
            events.push("bell".into());
        }
        if let Some(n) = t.notify.take() {
            events.push(format!("aviso={n}"));
        }
    };
    for line in keys.lines() {
        if line.trim() == "<WAIT>" {
            thread::sleep(Duration::from_millis(1500));
            continue;
        }
        // Cada tecla especial va aparte, con una pausa, como al teclear (el editor trata
        // como pegado lo que llega todo junto). <P> es un salto de línea dentro de un pegado
        // y <PASTE> manda la línea entera de golpe.
        if let Some(p) = line.strip_prefix("<PASTE>") {
            sh.pty.write(p.replace("<P>", "\r").as_bytes());
            thread::sleep(Duration::from_millis(500));
            collect(&mut sh.term());
            continue;
        }
        let mut parts: Vec<String> = Vec::new();
        let mut rest = line;
        while let Some(i) = rest.find('<') {
            match rest[i..].find('>') {
                Some(j) if !rest[i + 1..i + j].contains(' ') && j > 1 => {
                    if i > 0 {
                        parts.push(rest[..i].to_string());
                    }
                    parts.push(rest[i..=i + j].to_string());
                    rest = &rest[i + j + 1..];
                }
                _ => {
                    parts.push(rest[..=i].to_string());
                    rest = &rest[i + 1..];
                }
            }
        }
        if !rest.is_empty() {
            parts.push(rest.to_string());
        }
        for part in parts {
        let s = part
            .replace("<ALT-E>", "\x1be")
            .replace("<ALT-.>", "\x1b.")
            .replace("<S-LEFT>", "\x1b[1;2D")
            .replace("<S-RIGHT>", "\x1b[1;2C")
            .replace("<S-HOME>", "\x1b[1;2H")
            .replace("<CS-LEFT>", "\x1b[1;6D")
            .replace("<CTRL-A>", "\x01")
            .replace("<CTRL-X>", "\x18")
            .replace("<CTRL-Z>", "\x1a")
            .replace("<P>", "\r")
            .replace("<TAB>", "\t")
            .replace("<ENTER>", "\r")
            .replace("<UP>", "\x1b[A")
            .replace("<DOWN>", "\x1b[B")
            .replace("<LEFT>", "\x1b[D")
            .replace("<RIGHT>", "\x1b[C")
            .replace("<HOME>", "\x1b[H")
            .replace("<END>", "\x1b[F")
            .replace("<DEL>", "\x1b[3~")
            .replace("<CTRL-LEFT>", "\x1b[1;5D")
            .replace("<CTRL-RIGHT>", "\x1b[1;5C")
            .replace("<CTRL-R>", "\x12")
            .replace("<CTRL-W>", "\x17")
            .replace("<CTRL-U>", "\x15")
            .replace("<ESC>", "\x1b")
            .replace("<BS>", "\x7f")
            .replace("<CTRL-C>", "\x03")
            .replace("<CTRL-L>", "\x0c")
            .replace("<CTRL-D>", "\x04");
        sh.pty.write(s.as_bytes());
        thread::sleep(Duration::from_millis(60));
        }
        thread::sleep(Duration::from_millis(450));
        collect(&mut sh.term());
    }
    thread::sleep(Duration::from_millis(800));
    collect(&mut sh.term());
    let dump = {
        let t = sh.term();
        let sb = t.scrollback.len();
        let history = if sb > 0 { t.text_range((0, 0), (sb - 1, t.cols)) + "\r\n" } else { String::new() };
        let screen = t.text_range((sb, 0), (sb + t.rows - 1, t.cols));
        let alive = unsafe { WaitForSingleObject(sh.pty.process, 0) } != 0;
        format!(
            "{history}=== pantalla ===\r\n{}\r\n--- shell_viva={alive} cursor=({},{}) visible={} titulo={:?} cwd={:?} edicion={:?} eventos={:?}\r\n",
            screen.trim_end(),
            t.cx,
            t.cy,
            t.cursor_visible,
            t.title,
            t.cwd,
            t.edit,
            events
        )
    };
    let _ = fs::write(out, dump);
    sh.pty.kill();
    process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_to_png() {
        // DIB de 2x2 a 32 bits, como el que deja una captura en el portapapeles.
        let mut dib = vec![0u8; 40];
        dib[0] = 40; // biSize
        dib[4] = 2; // ancho
        dib[8] = 2; // alto
        dib[12] = 1; // planos
        dib[14] = 32; // bits por píxel
        dib.extend([0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);
        let path = capture_path().unwrap();
        assert!(path.to_string_lossy().contains("lucqa-capturas"));
        assert!(gdip::Gfx::default().dib_to_png(&dib, &path));
        let png = fs::read(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(&png[..4], b"\x89PNG");
        assert_eq!(quote_paths(&["C:\\a b\\x.png".into(), "C:\\y.png".into()]), "\"C:\\a b\\x.png\" C:\\y.png");
    }

    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("ctrl+alt+t"), Some((MOD_CONTROL | MOD_ALT, 'T' as u32)));
        assert_eq!(parse_hotkey("Win+F12"), Some((MOD_WIN, 0x7B)));
        assert_eq!(parse_hotkey("win+space"), Some((MOD_WIN, 0x20)));
        assert!(parse_hotkey("win+º").is_some_and(|(m, vk)| m == MOD_WIN && vk != 0));
        assert_eq!(parse_hotkey("ctrl+nada"), None);
    }
}
