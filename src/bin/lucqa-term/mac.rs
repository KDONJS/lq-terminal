//! macOS: ventana con AppKit y texto con CoreText, hablando con el runtime de Objective-C
//! a mano (`objc_msgSend`), sin crates. Pestañas nativas de macOS (cada una, una ventana con
//! su shell), la rejilla de `vt.rs`, teclado, rueda, selección con el ratón, copiar y pegar,
//! y `--test` como en Windows.
// ponytail: sin menús de opciones, Quake, enlaces ni ficha de agentes todavía; se portan
// desde `app.rs` cuando esta base esté probada.

use crate::glyphs::{icon_index, is_powerline};
use crate::pty::Pty;
use crate::vt::{Color, Term, BOLD, DIM, INVERSE, ITALIC, UNDER};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use std::{env, fs, process, thread};

// ---------------------------------------------------------------- tema (el de Windows)

const BG: u32 = 0x16161E;
const FG: u32 = 0xC8D0F0;
const CURSOR: u32 = 0xE8B86C;
const SEL_BG: u32 = 0x33467C;
// ponytail: copia de la tabla de app.rs; moverla a un módulo común cuando haya un tercer uso.
const ANSI: [u32; 16] = [
    0x1F2030, 0xF7768E, 0x9ECE6A, 0xE0AF68, 0x7AA2F7, 0xBB9AF7, 0x7DCFFF, 0xA9B1D6, //
    0x545C7E, 0xFF8FA3, 0xB5E07F, 0xF0C27F, 0x91B4FF, 0xCBB0FF, 0x9EDBFF, 0xE0E6FF,
];
const PAD: f64 = 6.0;

/// Color 0xRRGGBB de un índice de la paleta de 256.
fn palette(i: u8) -> u32 {
    match i {
        0..=15 => ANSI[i as usize],
        16..=231 => {
            let i = i as u32 - 16;
            let lv = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            lv(i / 36) << 16 | lv((i / 6) % 6) << 8 | lv(i % 6)
        }
        _ => {
            let g = 8 + (i as u32 - 232) * 10;
            g << 16 | g << 8 | g
        }
    }
}

fn resolve(c: Color, def: u32) -> u32 {
    match c {
        Color::Default => def,
        Color::Idx(i) => palette(i),
        Color::Rgb(r, g, b) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
    }
}

fn blend(a: u32, b: u32) -> u32 {
    let ch = |s: u32| ((((a >> s) & 0xFF) + ((b >> s) & 0xFF)) / 2) << s;
    ch(0) | ch(8) | ch(16)
}

// ---------------------------------------------------------------- Objective-C y frameworks

type Id = *mut c_void;
type Sel = *const c_void;
const NIL: Id = std::ptr::null_mut();

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Size {
    w: f64,
    h: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    o: Point,
    s: Size,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { o: Point { x, y }, s: Size { w, h } }
}

#[repr(C)]
struct Affine {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

#[repr(C)]
struct CFRange {
    loc: isize,
    len: isize,
}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const u8) -> Id;
    fn sel_registerName(name: *const u8) -> Sel;
    fn objc_msgSend();
    fn objc_allocateClassPair(sup: Id, name: *const u8, extra: usize) -> Id;
    fn objc_registerClassPair(c: Id);
    fn class_addMethod(c: Id, sel: Sel, imp: *const c_void, types: *const u8) -> bool;
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    static NSPasteboardTypeString: Id;
}

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    fn CTFontCreateWithName(name: Id, size: f64, m: *const Affine) -> Id;
    fn CTFontCreateCopyWithSymbolicTraits(f: Id, size: f64, m: *const Affine, value: u32, mask: u32) -> Id;
    fn CTFontCreateForString(f: Id, s: Id, r: CFRange) -> Id;
    fn CTFontGetGlyphsForCharacters(f: Id, ch: *const u16, g: *mut u16, n: isize) -> bool;
    fn CTFontGetAdvancesForGlyphs(f: Id, orientation: u32, g: *const u16, adv: *mut Size, n: isize) -> f64;
    fn CTFontGetAscent(f: Id) -> f64;
    fn CTFontGetDescent(f: Id) -> f64;
    fn CTFontGetLeading(f: Id) -> f64;
    fn CTFontDrawGlyphs(f: Id, g: *const u16, p: *const Point, n: usize, ctx: Id);
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGContextSetRGBFillColor(c: Id, r: f64, g: f64, b: f64, a: f64);
    fn CGContextSetRGBStrokeColor(c: Id, r: f64, g: f64, b: f64, a: f64);
    fn CGContextFillRect(c: Id, r: Rect);
    fn CGContextSetTextMatrix(c: Id, t: Affine);
    fn CGContextSaveGState(c: Id);
    fn CGContextRestoreGState(c: Id);
    fn CGContextTranslateCTM(c: Id, x: f64, y: f64);
    fn CGContextScaleCTM(c: Id, x: f64, y: f64);
    fn CGContextSetInterpolationQuality(c: Id, q: i32);
    fn CGContextDrawImage(c: Id, r: Rect, img: Id);
    fn CGContextBeginPath(c: Id);
    fn CGContextMoveToPoint(c: Id, x: f64, y: f64);
    fn CGContextAddLineToPoint(c: Id, x: f64, y: f64);
    fn CGContextAddArc(c: Id, x: f64, y: f64, r: f64, start: f64, end: f64, clockwise: i32);
    fn CGContextClosePath(c: Id);
    fn CGContextFillPath(c: Id);
    fn CGContextStrokePath(c: Id);
    fn CGContextSetLineWidth(c: Id, w: f64);
    fn CGDataProviderCreateWithData(info: *mut c_void, data: *const u8, size: usize, release: *const c_void) -> Id;
    fn CGImageCreateWithPNGDataProvider(p: Id, decode: *const f64, interpolate: bool, intent: i32) -> Id;
}

// Íconos del prompt: los mismos PNG que dibuja la versión de Windows (build.rs los incluye).
include!(concat!(env!("OUT_DIR"), "/icon_pngs.rs"));

fn rgbf(c: u32) -> (f64, f64, f64) {
    ((c >> 16 & 0xFF) as f64 / 255.0, (c >> 8 & 0xFF) as f64 / 255.0, (c & 0xFF) as f64 / 255.0)
}

/// Imagen de un ícono (decodificada una vez; se queda en memoria).
fn icon_image(cache: &mut HashMap<usize, Id>, i: usize) -> Id {
    *cache.entry(i).or_insert_with(|| unsafe {
        let Some(png) = ICON_PNGS.get(i) else { return NIL };
        let p = CGDataProviderCreateWithData(NIL, png.as_ptr(), png.len(), std::ptr::null());
        let img = CGImageCreateWithPNGDataProvider(p, std::ptr::null(), true, 0);
        CFRelease(p);
        img
    })
}

/// Logo de svgl en su celda y la siguiente (la shell deja esa en blanco): un cuadrado centrado.
unsafe fn draw_icon(ctx: Id, img: Id, x: f64, y: f64, cw: f64, ch: f64) {
    if img.is_null() {
        return;
    }
    let side = (2.0 * cw).min(ch) * 0.94;
    let (x, y) = (x + (2.0 * cw - side) / 2.0, y + (ch - side) / 2.0);
    // La vista tiene el origen arriba: la imagen se dibuja volteando la y.
    CGContextSaveGState(ctx);
    CGContextSetInterpolationQuality(ctx, 3 /* alta */);
    CGContextTranslateCTM(ctx, x, y + side);
    CGContextScaleCTM(ctx, 1.0, -1.0);
    CGContextDrawImage(ctx, rect(0.0, 0.0, side, side), img);
    CGContextRestoreGState(ctx);
}

/// Separadores powerline a la medida exacta de la celda (sin depender de la fuente).
unsafe fn powerline(ctx: Id, c: char, x: f64, y: f64, w: f64, h: f64, color: u32) {
    let (r, g, b) = rgbf(color);
    CGContextSetRGBFillColor(ctx, r, g, b, 1.0);
    CGContextSetRGBStrokeColor(ctx, r, g, b, 1.0);
    CGContextSetLineWidth(ctx, (w / 8.0).max(1.0));
    CGContextBeginPath(ctx);
    let tri = |pts: [(f64, f64); 3], close: bool| {
        CGContextMoveToPoint(ctx, pts[0].0, pts[0].1);
        CGContextAddLineToPoint(ctx, pts[1].0, pts[1].1);
        CGContextAddLineToPoint(ctx, pts[2].0, pts[2].1);
        if close {
            CGContextClosePath(ctx);
        }
    };
    let mid = y + h / 2.0;
    match c as u32 {
        // medio punto de más hacia el segmento de origen: sin costuras
        0xE0B0 => tri([(x - 0.5, y), (x + w, mid), (x - 0.5, y + h)], true),
        0xE0B2 => tri([(x + w + 0.5, y), (x, mid), (x + w + 0.5, y + h)], true),
        0xE0B1 => tri([(x, y), (x + w, mid), (x, y + h)], false),
        0xE0B3 => tri([(x + w, y), (x, mid), (x + w, y + h)], false),
        _ => {
            // Semicírculos (E0B4..E0B7): un arco de radio 1 escalado a la celda.
            let right = matches!(c as u32, 0xE0B4 | 0xE0B5);
            CGContextSaveGState(ctx);
            CGContextTranslateCTM(ctx, if right { x - 0.5 } else { x + w + 0.5 }, mid);
            CGContextScaleCTM(ctx, w + 0.5, h / 2.0);
            let half = std::f64::consts::FRAC_PI_2;
            if right {
                CGContextAddArc(ctx, 0.0, 0.0, 1.0, -half, half, 0);
            } else {
                CGContextAddArc(ctx, 0.0, 0.0, 1.0, half, 3.0 * half, 0);
            }
            CGContextRestoreGState(ctx);
        }
    }
    if matches!(c as u32, 0xE0B1 | 0xE0B3 | 0xE0B5 | 0xE0B7) {
        CGContextStrokePath(ctx);
    } else {
        CGContextFillPath(ctx);
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(p: Id);
}

/// Mensaje de Objective-C con tipos exactos: `msg![Ret; obj, "sel:", arg; Tipo, ...]`.
/// En arm64 objc_msgSend se llama con el prototipo real del método (no es variádica).
macro_rules! msg {
    ($r:ty; $obj:expr, $sel:literal $(, $a:expr ; $t:ty)*) => {{
        #[allow(clippy::missing_transmute_annotations)]
        let f: unsafe extern "C" fn(Id, Sel $(, $t)*) -> $r = std::mem::transmute(objc_msgSend as *const c_void);
        f($obj as Id, sel(concat!($sel, "\0")) $(, $a)*)
    }};
}

fn sel(name: &str) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}

fn cls(name: &str) -> Id {
    let c = CString::new(name).unwrap();
    unsafe { objc_getClass(c.as_ptr() as *const u8) }
}

/// NSString nuevo (+1: quien lo usa lo libera con `release`).
fn ns(s: &str) -> Id {
    unsafe {
        let o = msg![Id; cls("NSString"), "alloc"];
        msg![Id; o, "initWithBytes:length:encoding:", s.as_ptr(); *const u8, s.len(); usize, 4usize; usize /* UTF-8 */]
    }
}

fn release(o: Id) {
    if !o.is_null() {
        unsafe { msg![(); o, "release"] };
    }
}

fn string(o: Id) -> String {
    if o.is_null() {
        return String::new();
    }
    let p = unsafe { msg![*const i8; o, "UTF8String"] };
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

fn add_method(c: Id, name: &str, imp: *const c_void, types: &str) {
    let n = CString::new(name).unwrap();
    let t = CString::new(types).unwrap();
    unsafe { class_addMethod(c, sel_registerName(n.as_ptr() as *const u8), imp, t.as_ptr() as *const u8) };
}

// ---------------------------------------------------------------- shell y lector

struct Shared {
    term: Mutex<Term>,
    pty: Pty,
    dirty: AtomicBool,
    view: usize, // vista a avisar (retenida; 0 en el modo de prueba)
}

// La vista se suelta en el hilo principal, después de los avisos que el lector dejó en cola.
impl Drop for Shared {
    fn drop(&mut self) {
        if self.view != 0 {
            unsafe { msg![(); self.view as Id, "performSelectorOnMainThread:withObject:waitUntilDone:", sel("release\0"); Sel, NIL; Id, false; bool] };
        }
    }
}

impl Shared {
    fn term(&self) -> MutexGuard<'_, Term> {
        self.term.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Qué ejecutar: los argumentos, o `lucqa` junto a este ejecutable, o la shell del usuario.
fn shell_argv(args: &[String]) -> Vec<String> {
    if !args.is_empty() {
        return args.to_vec();
    }
    let lucqa = env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("lucqa")));
    match lucqa {
        Some(p) if p.is_file() => vec![p.display().to_string()],
        _ => vec![env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()), "-l".into()],
    }
}

/// Entorno de la shell: se fija aquí, antes de crear hilos, y el hijo lo hereda.
fn prepare_env() {
    env::set_var("TERM", "xterm-256color");
    env::set_var("COLORTERM", "truecolor");
    env::set_var("TERM_PROGRAM", "lucqa-term");
    env::set_var("LUCQA_TERM", env!("CARGO_PKG_VERSION"));
    // Abierta desde el Finder no hay idioma: sin él, las tildes salen mal en muchos programas.
    if env::var_os("LANG").is_none() && env::var_os("LC_ALL").is_none() && env::var_os("LC_CTYPE").is_none() {
        env::set_var("LC_CTYPE", "UTF-8");
    }
}

/// Hilo lector: salida de la shell → emulador → aviso a la ventana (como mucho uno pendiente).
fn spawn_reader(sh: Arc<Shared>) {
    let view = sh.view;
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
            if view != 0 && !sh.dirty.swap(true, Ordering::AcqRel) {
                unsafe { msg![(); view as Id, "performSelectorOnMainThread:withObject:waitUntilDone:", sel("lucqaDirty\0"); Sel, NIL; Id, false; bool] };
            }
        }
        if view != 0 {
            sh.pty.wait_exit();
            unsafe { msg![(); view as Id, "performSelectorOnMainThread:withObject:waitUntilDone:", sel("lucqaExit\0"); Sel, NIL; Id, false; bool] };
        }
    });
}

// ---------------------------------------------------------------- fuentes

struct Fonts {
    faces: [Id; 4], // normal, negrita, cursiva, negrita cursiva
    cache: HashMap<(char, u8), (Id, u16)>,
    cw: f64,
    ch: f64,
    ascent: f64,
}

impl Fonts {
    fn new() -> Fonts {
        let name = env::var("LUCQA_FONT").unwrap_or_else(|_| "Menlo".into());
        let size = env::var("LUCQA_FONT_SIZE").ok().and_then(|s| s.trim().parse::<f64>().ok()).map_or(13.0, |p| p.clamp(6.0, 40.0));
        unsafe {
            let n = ns(&name);
            let mut base = CTFontCreateWithName(n, size, std::ptr::null());
            release(n);
            if base.is_null() {
                let m = ns("Menlo");
                base = CTFontCreateWithName(m, size, std::ptr::null());
                release(m);
            }
            let traits = |t: u32| {
                let f = CTFontCreateCopyWithSymbolicTraits(base, 0.0, std::ptr::null(), t, t);
                if f.is_null() {
                    base
                } else {
                    f
                }
            };
            let faces = [base, traits(2 /* negrita */), traits(1 /* cursiva */), traits(3)];
            let g = [b'M' as u16];
            let mut glyph = [0u16];
            CTFontGetGlyphsForCharacters(base, g.as_ptr(), glyph.as_mut_ptr(), 1);
            let mut adv = Size::default();
            CTFontGetAdvancesForGlyphs(base, 0, glyph.as_ptr(), &mut adv, 1);
            let (asc, desc, lead) = (CTFontGetAscent(base), CTFontGetDescent(base), CTFontGetLeading(base));
            Fonts { faces, cache: HashMap::new(), cw: adv.w, ch: (asc + desc + lead).ceil(), ascent: asc.round() }
        }
    }

    /// Fuente y glifo para un carácter; si la fuente no lo tiene, CoreText busca otra.
    fn glyph(&mut self, c: char, style: u8) -> (Id, u16) {
        let face = self.faces[style as usize & 3];
        *self.cache.entry((c, style)).or_insert_with(|| unsafe {
            let mut u = [0u16; 2];
            let units = c.encode_utf16(&mut u).len();
            let mut g = [0u16; 2];
            if CTFontGetGlyphsForCharacters(face, u.as_ptr(), g.as_mut_ptr(), units as isize) {
                return (face, g[0]);
            }
            let s = ns(&c.to_string());
            let fb = CTFontCreateForString(face, s, CFRange { loc: 0, len: units as isize });
            release(s);
            if !fb.is_null() && CTFontGetGlyphsForCharacters(fb, u.as_ptr(), g.as_mut_ptr(), units as isize) {
                return (fb, g[0]); // se queda en la caché: no se libera
            }
            if !fb.is_null() {
                CFRelease(fb);
            }
            (face, 0)
        })
    }
}

// ---------------------------------------------------------------- estado de la ventana

type Pos = (usize, usize); // (línea absoluta, columna)

/// Una pestaña: una ventana de macOS (las pestañas son las nativas: NSWindow tabbing) con
/// su vista y su shell.
struct Tab {
    sh: Arc<Shared>,
    win: Id,
    scroll: usize, // líneas subidas en el historial
    wheel: f64,    // desplazamiento acumulado del trackpad (en píxeles)
    sel: Option<(Pos, Pos)>,
    title: String,
}

/// Lo de toda la app: la fuente, los íconos y las pestañas (por la dirección de su vista).
struct Ui {
    fonts: Fonts,
    icons: HashMap<usize, Id>,
    tabs: HashMap<usize, Tab>,
    view_class: Id,
    delegate: Id,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|u| u.borrow_mut().as_mut().map(f))
}

/// La pestaña de una vista, con las medidas de la celda (ancho, alto).
fn with_tab<R>(view: Id, f: impl FnOnce(&mut Tab, (f64, f64)) -> R) -> Option<R> {
    with_ui(|u| {
        let cell = (u.fonts.cw, u.fonts.ch);
        u.tabs.get_mut(&(view as usize)).map(|t| f(t, cell))
    })
    .flatten()
}

impl Tab {
    /// Celda bajo un punto de la vista (coordenadas con el origen arriba).
    fn cell_at(&self, p: Point, (cw, ch): (f64, f64)) -> Pos {
        let t = self.sh.term();
        let col = ((p.x - PAD) / cw).max(0.0) as usize;
        let row = (((p.y - PAD) / ch).max(0.0) as usize).min(t.rows - 1);
        let top = t.scrollback.len() - self.scroll.min(t.scrollback.len());
        (top + row, col.min(t.cols))
    }

    fn selection(&self) -> Option<(Pos, Pos)> {
        let (a, b) = self.sel?;
        (a != b).then(|| if a <= b { (a, b) } else { (b, a) })
    }

    fn send(&mut self, bytes: &[u8]) {
        self.scroll = 0;
        self.sel = None;
        self.sh.pty.write(bytes);
    }

    fn draw(&mut self, ctx: Id, bounds: Rect, fonts: &mut Fonts, icons: &mut HashMap<usize, Id>) {
        self.sh.dirty.store(false, Ordering::Release);
        let (cw, chh, asc) = (fonts.cw, fonts.ch, fonts.ascent);
        let fill = |c: u32, r: Rect| unsafe {
            let (r_, g, b) = rgbf(c);
            CGContextSetRGBFillColor(ctx, r_, g, b, 1.0);
            CGContextFillRect(ctx, r);
        };
        fill(BG, bounds);
        unsafe { CGContextSetTextMatrix(ctx, Affine { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 }) };

        // La rejilla sigue al tamaño de la ventana.
        let cols = (((bounds.s.w - 2.0 * PAD) / cw) as usize).max(2);
        let rows = (((bounds.s.h - 2.0 * PAD) / chh) as usize).max(1);
        let sh = self.sh.clone();
        let mut t = sh.term();
        if cols != t.cols || rows != t.rows {
            t.resize(cols, rows);
            sh.pty.resize(cols as u16, rows as u16);
        }
        self.scroll = self.scroll.min(t.scrollback.len());
        let top = t.scrollback.len() - self.scroll;
        let sel = self.selection();
        let cursor = (self.scroll == 0 && t.cursor_visible).then_some((t.cx, t.cy));

        for y in 0..t.rows {
            let Some(row) = t.line(top + y) else { break };
            let py = PAD + y as f64 * chh;
            for (x, cell) in row.iter().enumerate().take(t.cols) {
                if cell.wide == 2 {
                    continue;
                }
                let a = cell.attr;
                let (mut fg, mut bg) = (resolve(a.fg, FG), resolve(a.bg, BG));
                if a.flags & INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if a.flags & DIM != 0 {
                    fg = blend(fg, bg);
                }
                let abs = (top + y, x);
                if sel.is_some_and(|(s, e)| abs >= s && abs < e) {
                    bg = SEL_BG;
                }
                if cursor == Some((x, y)) {
                    (fg, bg) = (BG, CURSOR);
                }
                let w = if cell.wide == 1 { 2.0 } else { 1.0 };
                let px = PAD + x as f64 * cw;
                if bg != BG {
                    fill(bg, rect(px.floor(), py, (cw * w).ceil(), chh));
                }
                if let Some(i) = icon_index(cell.ch) {
                    let img = icon_image(icons, i);
                    unsafe { draw_icon(ctx, img, px, py, cw, chh) };
                } else if is_powerline(cell.ch) {
                    unsafe { powerline(ctx, cell.ch, px, py, cw * w, chh, fg) };
                } else if cell.ch != ' ' {
                    let style = (a.flags & BOLD != 0) as u8 | ((a.flags & ITALIC != 0) as u8) << 1;
                    let (font, g) = fonts.glyph(cell.ch, style);
                    if g != 0 {
                        unsafe {
                            let (r, gg, b) = rgbf(fg);
                            CGContextSetRGBFillColor(ctx, r, gg, b, 1.0);
                            // Posición en el espacio de texto: la matriz (d = -1) voltea la y.
                            CTFontDrawGlyphs(font, &g, &Point { x: px, y: -(py + asc) }, 1, ctx);
                        }
                    }
                }
                if a.flags & UNDER != 0 {
                    fill(fg, rect(px, py + asc + 2.0, cw * w, 1.0));
                }
            }
            // El cursor puede estar más allá del final de una fila corta.
            if let Some((cx, cy)) = cursor {
                if cy == y && cx >= row.len().min(t.cols) {
                    fill(CURSOR, rect(PAD + cx as f64 * cw, py, cw, chh));
                }
            }
        }

        let title = t.title.clone().unwrap_or_else(|| "lucqa".into());
        drop(t);
        if title != self.title {
            let s = ns(&title);
            unsafe { msg![(); self.win, "setTitle:", s; Id] };
            release(s);
            self.title = title;
        }
    }
}

/// Abre una pestaña nueva (una ventana con su shell) en `cwd`; aún sin mostrar.
fn new_tab(argv: &[String], cwd: Option<&str>) -> Option<Id> {
    let (view_class, delegate, cw, ch) = with_ui(|u| (u.view_class, u.delegate, u.fonts.cw, u.fonts.ch))?;
    let (cols, rows) = (100usize, 30usize);
    let pty = match Pty::spawn(argv, cols as u16, rows as u16, cwd) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("lucqa-term: no se pudo iniciar «{}»: {e}", argv.join(" "));
            return None;
        }
    };
    unsafe {
        let (w, h) = (cols as f64 * cw + 2.0 * PAD, rows as f64 * ch + 2.0 * PAD);
        let win = msg![Id; cls("NSWindow"), "alloc"];
        // titulada, cerrable, minimizable, redimensionable; búfer con doble almacenamiento
        let win = msg![Id; win, "initWithContentRect:styleMask:backing:defer:", rect(0.0, 0.0, w, h); Rect, 15usize; usize, 2usize; usize, false; bool];
        let view = msg![Id; msg![Id; view_class, "alloc"], "initWithFrame:", rect(0.0, 0.0, w, h); Rect];
        msg![(); win, "setContentView:", view; Id];
        let (title, group) = (ns("lucqa"), ns("lucqa"));
        msg![(); win, "setTitle:", title; Id];
        msg![(); win, "setTabbingIdentifier:", group; Id]; // ⌘T y «Unir todas las ventanas»
        release(title);
        release(group);
        msg![(); win, "setDelegate:", delegate; Id];
        msg![bool; win, "makeFirstResponder:", view; Id];
        // El hilo lector guarda la vista: se retiene hasta que él termina (Shared::drop).
        msg![Id; view, "retain"];
        let sh = Arc::new(Shared { term: Mutex::new(Term::new(cols, rows)), pty, dirty: AtomicBool::new(false), view: view as usize });
        with_ui(|u| u.tabs.insert(view as usize, Tab { sh: sh.clone(), win, scroll: 0, wheel: 0.0, sel: None, title: String::new() }));
        spawn_reader(sh);
        Some(win)
    }
}

/// Carpeta de la pestaña activa (la que la shell anunció por OSC 7 / 9;9).
fn key_cwd() -> Option<String> {
    let key = unsafe { msg![Id; msg![Id; cls("NSApplication"), "sharedApplication"], "keyWindow"] };
    with_ui(|u| u.tabs.values().find(|t| t.win == key).and_then(|t| t.sh.term().cwd.clone())).flatten()
}

// ---------------------------------------------------------------- métodos de la vista

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn draw_rect(this: Id, _: Sel, _dirty: Rect) {
    unsafe {
        let gc = msg![Id; cls("NSGraphicsContext"), "currentContext"];
        let ctx = msg![Id; gc, "CGContext"];
        let bounds = msg![Rect; this, "bounds"];
        with_ui(|u| {
            if let Some(t) = u.tabs.get_mut(&(this as usize)) {
                t.draw(ctx, bounds, &mut u.fonts, &mut u.icons);
            }
        });
    }
}

extern "C" fn dirty(this: Id, _: Sel) {
    unsafe { msg![(); this, "setNeedsDisplay:", true; bool] };
}

/// La shell de una pestaña terminó: se cierra su pestaña (si sigue abierta).
extern "C" fn shell_exit(this: Id, _: Sel) {
    if let Some(win) = with_tab(this, |t, _| t.win) {
        unsafe { msg![(); win, "close"] };
    }
}

extern "C" fn key_down(this: Id, _: Sel, ev: Id) {
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    if flags & (1 << 20) != 0 {
        return; // Cmd: atajos del menú (ya se trataron antes de llegar aquí)
    }
    let (shift, opt, ctrl) = (flags & (1 << 17) != 0, flags & (1 << 19) != 0, flags & (1 << 18) != 0);
    let code = unsafe { msg![u16; ev, "keyCode"] };
    let app_cursor = with_tab(this, |t, _| t.sh.term().app_cursor).unwrap_or(false);
    let m = 1 + shift as u8 + 2 * opt as u8 + 4 * ctrl as u8;
    let arrow = |c: char| -> Vec<u8> {
        if m > 1 {
            format!("\x1b[1;{m}{c}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> { if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") }.into_bytes() };
    let bytes: Vec<u8> = match code {
        126 => arrow('A'),
        125 => arrow('B'),
        124 => arrow('C'),
        123 => arrow('D'),
        115 => arrow('H'),
        119 => arrow('F'),
        116 => tilde(5),
        121 => tilde(6),
        117 => tilde(3),
        51 if ctrl => vec![0x08],
        51 if opt => b"\x1b\x7f".to_vec(),
        51 => vec![0x7f],
        36 | 76 => b"\r".to_vec(),
        48 if shift => b"\x1b[Z".to_vec(),
        48 => b"\t".to_vec(),
        53 => b"\x1b".to_vec(),
        // Lo demás, el texto que da la tecla. Opción no es Meta: en teclados como el español
        // escribe @, #, |, [ … (`characters` ya trae el carácter compuesto).
        // ponytail: sin NSTextInputClient (IME de chino/japonés); las teclas muertas de
        // acentos sí llegan compuestas en `characters`.
        _ => string(unsafe { msg![Id; ev, "characters"] }).into_bytes(),
    };
    if !bytes.is_empty() {
        with_tab(this, |t, _| t.send(&bytes));
        dirty(this, std::ptr::null());
    }
}

extern "C" fn scroll_wheel(this: Id, _: Sel, ev: Id) {
    let (dy, precise) = unsafe { (msg![f64; ev, "scrollingDeltaY"], msg![bool; ev, "hasPreciseScrollingDeltas"]) };
    with_tab(this, |a, (_, ch)| {
        a.wheel += if precise { dy } else { dy * ch * 3.0 };
        let lines = (a.wheel / ch) as i64;
        if lines == 0 {
            return;
        }
        a.wheel -= lines as f64 * ch;
        // Pantalla alternativa (less, vim…): la rueda son flechas para el programa.
        if a.sh.term().in_alt() {
            let key: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
            a.sh.pty.write(&key.repeat(lines.unsigned_abs() as usize));
            return;
        }
        let max = a.sh.term().scrollback.len() as i64;
        a.scroll = (a.scroll as i64 + lines).clamp(0, max) as usize;
    });
    dirty(this, std::ptr::null());
}

fn mouse_cell(this: Id, ev: Id) -> Option<Pos> {
    let p = unsafe {
        let w = msg![Point; ev, "locationInWindow"];
        msg![Point; this, "convertPoint:fromView:", w; Point, NIL; Id]
    };
    with_tab(this, |t, cell| t.cell_at(p, cell))
}

extern "C" fn mouse_down(this: Id, _: Sel, ev: Id) {
    let c = mouse_cell(this, ev);
    with_tab(this, |t, _| t.sel = c.map(|c| (c, c)));
    dirty(this, std::ptr::null());
}

extern "C" fn mouse_dragged(this: Id, _: Sel, ev: Id) {
    let c = mouse_cell(this, ev);
    with_tab(this, |t, _| {
        if let (Some((s, _)), Some(c)) = (t.sel, c) {
            t.sel = Some((s, c));
        }
    });
    dirty(this, std::ptr::null());
}

extern "C" fn copy(this: Id, _: Sel, _sender: Id) {
    let text = with_tab(this, |t, _| t.selection().map(|(s, e)| t.sh.term().text_range(s, e).replace("\r\n", "\n"))).flatten();
    if let Some(text) = text {
        unsafe {
            let pb = msg![Id; cls("NSPasteboard"), "generalPasteboard"];
            msg![isize; pb, "clearContents"];
            let s = ns(&text);
            msg![bool; pb, "setString:forType:", s; Id, NSPasteboardTypeString; Id];
            release(s);
        }
    }
}

extern "C" fn paste(this: Id, _: Sel, _sender: Id) {
    let text = unsafe {
        let pb = msg![Id; cls("NSPasteboard"), "generalPasteboard"];
        string(msg![Id; pb, "stringForType:", NSPasteboardTypeString; Id])
    };
    if text.is_empty() {
        return;
    }
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    with_tab(this, |t, _| {
        let bracketed = t.sh.term().bracketed_paste;
        let data = if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text };
        t.send(data.as_bytes());
    });
    dirty(this, std::ptr::null());
}

fn view_class() -> Id {
    unsafe {
        let c = objc_allocateClassPair(cls("NSView"), b"LucqaView\0".as_ptr(), 0);
        add_method(c, "drawRect:", draw_rect as *const c_void, "v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
        add_method(c, "isFlipped", yes as *const c_void, "B@:");
        add_method(c, "acceptsFirstResponder", yes as *const c_void, "B@:");
        add_method(c, "keyDown:", key_down as *const c_void, "v@:@");
        add_method(c, "scrollWheel:", scroll_wheel as *const c_void, "v@:@");
        add_method(c, "mouseDown:", mouse_down as *const c_void, "v@:@");
        add_method(c, "mouseDragged:", mouse_dragged as *const c_void, "v@:@");
        add_method(c, "copy:", copy as *const c_void, "v@:@");
        add_method(c, "paste:", paste as *const c_void, "v@:@");
        add_method(c, "lucqaDirty", dirty as *const c_void, "v@:");
        add_method(c, "lucqaExit", shell_exit as *const c_void, "v@:");
        objc_registerClassPair(c);
        c
    }
}

// ---------------------------------------------------------------- delegado (app y ventanas)

/// ⌘T o el «+» de la barra de pestañas: pestaña nueva en la carpeta de la activa.
extern "C" fn new_window_for_tab(_: Id, _: Sel, _sender: Id) {
    let cwd = key_cwd();
    let Some(win) = new_tab(&shell_argv(&[]), cwd.as_deref()) else { return };
    unsafe {
        let key = msg![Id; msg![Id; cls("NSApplication"), "sharedApplication"], "keyWindow"];
        if !key.is_null() {
            msg![(); key, "addTabbedWindow:ordered:", win; Id, 1isize /* NSWindowAbove */; isize];
        } else {
            msg![(); win, "center"];
        }
        msg![(); win, "makeKeyAndOrderFront:", NIL; Id];
    }
}

/// ⌘N: ventana nueva (con sus propias pestañas).
extern "C" fn new_window(_: Id, _: Sel, _sender: Id) {
    let cwd = key_cwd();
    if let Some(win) = new_tab(&shell_argv(&[]), cwd.as_deref()) {
        unsafe {
            msg![(); win, "setTabbingMode:", 2isize /* sin pestañas al abrirla */; isize];
            msg![(); win, "center"];
            msg![(); win, "makeKeyAndOrderFront:", NIL; Id];
            msg![(); win, "setTabbingMode:", 0isize; isize];
        }
    }
}

/// Se cierra una pestaña (⌘W, el botón o su shell terminó): se olvida y muere su shell.
extern "C" fn window_will_close(_: Id, _: Sel, note: Id) {
    let win = unsafe { msg![Id; note, "object"] };
    let tab = with_ui(|u| {
        let key = u.tabs.iter().find(|(_, t)| t.win == win).map(|(k, _)| *k)?;
        u.tabs.remove(&key)
    })
    .flatten();
    if let Some(t) = tab {
        t.sh.pty.kill();
    }
}

fn delegate() -> Id {
    unsafe {
        let c = objc_allocateClassPair(cls("NSObject"), b"LucqaDelegate\0".as_ptr(), 0);
        add_method(c, "applicationShouldTerminateAfterLastWindowClosed:", yes as *const c_void, "B@:@");
        add_method(c, "newWindowForTab:", new_window_for_tab as *const c_void, "v@:@");
        add_method(c, "lucqaNewWindow:", new_window as *const c_void, "v@:@");
        add_method(c, "windowWillClose:", window_will_close as *const c_void, "v@:@");
        objc_registerClassPair(c);
        msg![Id; msg![Id; c, "alloc"], "init"]
    }
}

/// Menú: lucqa-term (Salir), Shell (pestaña, ventana, cerrar), Edición y Ventana (que
/// macOS completa: pestaña siguiente/anterior, unir ventanas, sacar pestaña…).
fn menu(app: Id) {
    unsafe {
        let item = |title: &str, action: &str, key: &str| {
            let (t, k) = (ns(title), ns(key));
            let a = CString::new(action).unwrap();
            let i = msg![Id; msg![Id; cls("NSMenuItem"), "alloc"], "initWithTitle:action:keyEquivalent:", t; Id, sel_registerName(a.as_ptr() as *const u8); Sel, k; Id];
            release(t);
            release(k);
            i
        };
        let submenu = |title: &str, items: &[Id]| {
            let t = ns(title);
            let m = msg![Id; msg![Id; cls("NSMenu"), "alloc"], "initWithTitle:", t; Id];
            release(t);
            for &i in items {
                msg![(); m, "addItem:", i; Id];
            }
            let holder = msg![Id; msg![Id; cls("NSMenuItem"), "alloc"], "init"];
            msg![(); holder, "setSubmenu:", m; Id];
            (holder, m)
        };
        let bar = msg![Id; msg![Id; cls("NSMenu"), "alloc"], "init"];
        let menus = [
            submenu("lucqa-term", &[item("Salir de lucqa-term", "terminate:", "q")]),
            submenu(
                "Shell",
                &[item("Nueva pestaña", "newWindowForTab:", "t"), item("Nueva ventana", "lucqaNewWindow:", "n"), item("Cerrar pestaña", "performClose:", "w")],
            ),
            submenu("Edición", &[item("Copiar", "copy:", "c"), item("Pegar", "paste:", "v")]),
            submenu("Ventana", &[item("Minimizar", "performMiniaturize:", "m")]),
        ];
        for (holder, _) in &menus {
            msg![(); bar, "addItem:", *holder; Id];
        }
        msg![(); app, "setMainMenu:", bar; Id];
        msg![(); app, "setWindowsMenu:", menus[3].1; Id];
    }
}

// ---------------------------------------------------------------- arranque

pub fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    prepare_env();
    if args.first().map(String::as_str) == Some("--test") {
        return test_mode(&args[1..]);
    }
    // Desde el Finder la carpeta actual es /: mejor empezar en la del usuario.
    let cwd = env::current_dir().ok().filter(|d| d.as_os_str() != "/").map(|d| d.display().to_string()).or_else(|| env::var("HOME").ok());

    unsafe {
        let app = msg![Id; cls("NSApplication"), "sharedApplication"];
        msg![bool; app, "setActivationPolicy:", 0isize; isize]; // app normal: Dock y menú
        let delegate = delegate();
        msg![(); app, "setDelegate:", delegate; Id];
        menu(app);
        UI.with(|u| *u.borrow_mut() = Some(Ui { fonts: Fonts::new(), icons: HashMap::new(), tabs: HashMap::new(), view_class: view_class(), delegate }));

        let Some(win) = new_tab(&shell_argv(&args), cwd.as_deref()) else { process::exit(1) };
        msg![(); win, "center"];
        msg![(); win, "makeKeyAndOrderFront:", NIL; Id];
        msg![(); app, "activateIgnoringOtherApps:", true; bool];
        msg![(); app, "run"];
    }
}

// ---------------------------------------------------------------- modo de prueba

/// `--test teclas.txt salida.txt [orden...]`: como en Windows (ver el README).
// ponytail: tabla de teclas copiada de app.rs::test_mode; unificar si cambia a menudo.
fn test_mode(args: &[String]) {
    let (Some(keys), Some(out)) = (args.first(), args.get(1)) else { return };
    let keys = fs::read_to_string(keys).unwrap_or_default();
    let pty = match Pty::spawn(&shell_argv(&args[2..]), 80, 24, None) {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::write(out, format!("ERROR: {e}"));
            return;
        }
    };
    let sh = Arc::new(Shared { term: Mutex::new(Term::new(80, 24)), pty, dirty: AtomicBool::new(false), view: 0 });
    spawn_reader(sh.clone());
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
            let mut s = part;
            for (k, v) in [
                ("<ALT-E>", "\x1be"), ("<ALT-.>", "\x1b."), ("<S-LEFT>", "\x1b[1;2D"), ("<S-RIGHT>", "\x1b[1;2C"),
                ("<S-HOME>", "\x1b[1;2H"), ("<CS-LEFT>", "\x1b[1;6D"), ("<CTRL-A>", "\x01"), ("<CTRL-X>", "\x18"),
                ("<CTRL-Z>", "\x1a"), ("<P>", "\r"), ("<TAB>", "\t"), ("<ENTER>", "\r"), ("<UP>", "\x1b[A"),
                ("<DOWN>", "\x1b[B"), ("<LEFT>", "\x1b[D"), ("<RIGHT>", "\x1b[C"), ("<HOME>", "\x1b[H"), ("<END>", "\x1b[F"),
                ("<DEL>", "\x1b[3~"), ("<CTRL-LEFT>", "\x1b[1;5D"), ("<CTRL-RIGHT>", "\x1b[1;5C"), ("<CTRL-R>", "\x12"),
                ("<CTRL-W>", "\x17"), ("<CTRL-U>", "\x15"), ("<ESC>", "\x1b"), ("<BS>", "\x7f"), ("<CTRL-C>", "\x03"),
                ("<CTRL-L>", "\x0c"), ("<CTRL-D>", "\x04"),
            ] {
                s = s.replace(k, v);
            }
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
        format!(
            "{history}=== pantalla ===\r\n{}\r\n--- shell_viva={} cursor=({},{}) visible={} titulo={:?} cwd={:?} edicion={:?} eventos={:?}\r\n",
            screen.trim_end(),
            sh.pty.alive(),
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

    /// Todos los íconos del prompt se decodifican con CoreGraphics (si no, salen en blanco).
    #[test]
    fn icons_decode() {
        let mut cache = HashMap::new();
        for i in 0..ICON_PNGS.len() {
            assert!(!icon_image(&mut cache, i).is_null(), "el ícono {i} no se pudo decodificar");
        }
        assert!(ICON_PNGS.len() >= 50);
    }
}
