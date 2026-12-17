//! macOS: ventana con AppKit y texto con CoreText, hablando con el runtime de Objective-C
//! a mano (`objc_msgSend`), sin crates. Una ventana con barra de pestañas propia en la barra
//! de título (como en Windows: el gatito, el punto de estado del agente, la × y el +), la
//! rejilla de `vt.rs`, teclado, rueda, selección con el ratón, copiar y pegar, y `--test`.
// ponytail: sin renombrar pestañas, menú ▾, ficha de procesos, Quake ni enlaces todavía;
// se portan desde `app.rs` cuando esta base esté probada.

use crate::glyphs::{icon_index, is_powerline};
use crate::layout::{Node, Seen};
use crate::pty::Pty;
use crate::status::{ago, mb, next_needing, status_of, strip_status, tab_label, Agent, Proc, Said, Stats, IDLE_AFTER};
use crate::vt::{Color, Term, BOLD, DIM, INVERSE, ITALIC, UNDER};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};

// ---------------------------------------------------------------- tema (el de Windows)

const BG: u32 = 0x16161E;
const FG: u32 = 0xC8D0F0;
const CURSOR: u32 = 0xE8B86C;
const SEL_BG: u32 = 0x33467C;
const BAR_BG: u32 = 0x0E0E14;
const TAB_DIM: u32 = 0x7A82A8;
const TAB_HOVER: u32 = 0x2A2D42; // fondo al pasar el ratón por la barra
const TAB_BG: u32 = 0x1F2030;
const LINK: u32 = 0x7AA2F7;
const HIT_BG: u32 = 0x5A4520; // resultados de la búsqueda
const HIT_CUR: u32 = 0xE0AF68; // el resultado actual
/// Largo máximo del nombre de una pestaña.
const RENAME_MAX: usize = 60;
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

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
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
    static NSPasteboardTypeFileURL: Id;
}

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    fn CTFontCreateWithName(name: Id, size: f64, m: *const c_void) -> Id;
    fn CTFontCreateCopyWithSymbolicTraits(f: Id, size: f64, m: *const Affine, value: u32, mask: u32) -> Id;
    fn CTFontCreateForString(f: Id, s: Id, r: CFRange) -> Id;
    fn CTFontGetGlyphsForCharacters(f: Id, ch: *const u16, g: *mut u16, n: isize) -> bool;
    fn CTFontGetAdvancesForGlyphs(f: Id, orientation: u32, g: *const u16, adv: *mut Size, n: isize) -> f64;
    fn CTFontGetAscent(f: Id) -> f64;
    fn CTFontGetDescent(f: Id) -> f64;
    fn CTFontGetLeading(f: Id) -> f64;
    fn CTFontDrawGlyphs(f: Id, g: *const u16, p: *const Point, n: usize, ctx: Id);
    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, lang: Id) -> Id;
    fn CTLineCreateWithAttributedString(s: Id) -> Id;
    fn CTLineCreateTruncatedLine(line: Id, width: f64, kind: u32, token: Id) -> Id;
    fn CTLineGetTypographicBounds(line: Id, asc: *mut f64, desc: *mut f64, lead: *mut f64) -> f64;
    fn CTLineDraw(line: Id, ctx: Id);
    static kCTFontAttributeName: Id;
    static kCTForegroundColorFromContextAttributeName: Id;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGContextSetRGBFillColor(c: Id, r: f64, g: f64, b: f64, a: f64);
    fn CGContextSetRGBStrokeColor(c: Id, r: f64, g: f64, b: f64, a: f64);
    fn CGContextFillRect(c: Id, r: Rect);
    fn CGContextFillEllipseInRect(c: Id, r: Rect);
    fn CGContextStrokeRect(c: Id, r: Rect);
    fn CGContextAddArcToPoint(c: Id, x1: f64, y1: f64, x2: f64, y2: f64, r: f64);
    fn CGContextSetTextPosition(c: Id, x: f64, y: f64);
    fn CGContextClipToRect(c: Id, r: Rect);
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

/// Una imagen cuadrada de lado `side` con la esquina de arriba a la izquierda en (x, y).
/// Los logos de svgl ocupan su celda y la siguiente (la shell deja esa en blanco).
unsafe fn draw_image(ctx: Id, img: Id, x: f64, y: f64, side: f64) {
    if img.is_null() {
        return;
    }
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
    fn CFRetain(p: Id) -> Id;
    fn CFAttributedStringCreate(alloc: Id, s: Id, attrs: Id) -> Id;
    static kCFBooleanTrue: Id;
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
    id: usize, // la pestaña (para avisar de que su shell terminó)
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
    // Abierta desde el Finder, el Dock o al iniciar sesión (su padre es launchd), el PATH es
    // el mínimo del sistema: sin Homebrew, cargo… Se toma el de la shell de inicio de sesión
    // del usuario, como hace Terminal.app (y VS Code).
    extern "C" {
        fn getppid() -> i32;
    }
    if unsafe { getppid() } == 1 {
        let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let out = std::process::Command::new(&shell).args(["-l", "-c", "printf %s \"$PATH\""]).stdin(std::process::Stdio::null()).output();
        if let Some(p) = out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|p| !p.is_empty()) {
            env::set_var("PATH", p);
        }
    }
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
            let id = unsafe { msg![Id; cls("NSNumber"), "numberWithUnsignedLongLong:", sh.id as u64; u64] };
            unsafe { msg![(); view as Id, "performSelectorOnMainThread:withObject:waitUntilDone:", sel("lucqaExit:\0"); Sel, id; Id, false; bool] };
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

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            // Las de respaldo de la caché son propias; las caras, también.
            let mut owned: Vec<Id> = self.cache.values().map(|v| v.0).filter(|f| !self.faces.contains(f)).collect();
            owned.sort();
            owned.dedup();
            for f in owned.into_iter().chain(self.faces) {
                CFRelease(f);
            }
        }
    }
}

impl Fonts {
    /// La fuente de LUCQA_FONT (Menlo si no hay) a `size` puntos.
    fn new(size: f64) -> Fonts {
        let name = env::var("LUCQA_FONT").ok().filter(|f| !f.trim().is_empty()).unwrap_or_else(|| "Menlo".into());
        unsafe {
            let n = ns(&name);
            let mut base = CTFontCreateWithName(n, size, std::ptr::null());
            release(n);
            if base.is_null() {
                let m = ns("Menlo");
                base = CTFontCreateWithName(m, size, std::ptr::null());
                release(m);
            }
            // Cada cara es propia (+1), aunque sea la base: así `drop` las suelta todas.
            let traits = |t: u32| {
                let f = CTFontCreateCopyWithSymbolicTraits(base, 0.0, std::ptr::null(), t, t);
                if f.is_null() {
                    CFRetain(base)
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

// ---------------------------------------------------------------- pestañas

type Pos = (u64, usize); // (línea absoluta, con las que ya salieron del historial; columna)

/// Una terminal de una pestaña: su shell y lo que se sabe de ella (como `Pane` en app.rs).
struct Pane {
    sh: Arc<Shared>,
    frame: Rect,   // dónde está en la vista (lo pone `Ui::layout`)
    scroll: usize, // líneas subidas en el historial
    wheel: f64,    // desplazamiento acumulado del trackpad (en puntos)
    sel: Option<(Pos, Pos)>,
    title: String,
    cwd: Option<String>,
    progress: (u8, u8), // OSC 9;4: 0 nada, 1 valor, 2 error, 3 ocupado, 4 pausa
    busy_since: Instant,
    agent: Agent,     // en qué está el agente que corre en ella
    glyph: String,    // símbolo de estado con el que empieza su título
    anim_at: Instant, // la última vez que ese símbolo cambió
    flips: u8,        // cambios seguidos del símbolo (uno solo no es una animación)
    since: Instant,   // desde cuándo está en su estado
    unseen: bool,     // terminó o pidió algo sin que se estuviera mirando
    stats: Option<Stats>, // memoria y CPU de sus procesos (mientras se ve su ficha)
    tell: Option<(&'static str, String)>, // aviso pendiente: (qué pasó, texto)
    attention: bool, // sonó la campana sin agente (una orden larga terminó)
    left_check: Option<Instant>, // el agente salió: mirar luego si quedaron procesos vivos
    said: Said, // lo que el programa dice de su estado (OSC 7501)
}

const BUSY_DELAY: Duration = Duration::from_millis(1500);

impl Pane {
    fn new(sh: Arc<Shared>) -> Pane {
        let now = Instant::now();
        Pane {
            sh,
            frame: Rect::default(),
            scroll: 0,
            wheel: 0.0,
            sel: None,
            title: "lucqa".into(),
            cwd: None,
            progress: (0, 0),
            busy_since: now,
            agent: Agent::No,
            glyph: String::new(),
            anim_at: now,
            flips: 0,
            since: now,
            unseen: false,
            stats: None,
            tell: None,
            attention: false,
            left_check: None,
            said: Said::default(),
        }
    }

    /// En qué grupo de la lista de agentes va (None: no hay agente).
    fn state(&self) -> Option<Seen> {
        Seen::of(self.agent, self.unseen)
    }

    /// Cómo se llama su agente (claude, codex…, o lo que diga por OSC 7501).
    fn app(&self) -> String {
        crate::layout::agent_app(self.said.app.as_deref(), &self.title)
    }

    /// La shell espera órdenes (no hay agente ni orden en marcha): lo demás que siga vivo
    /// quedó de antes. lucqa avisa con OSC 9;4; con otra shell, que la orden en marcha es la
    /// que tiene la terminal (su grupo de procesos en primer plano).
    fn idle(&self) -> bool {
        self.progress.0 != 3 && self.agent == Agent::No && self.sh.pty.shell_in_foreground()
    }

    fn refresh_stats(&mut self) {
        let prev = self.stats.take();
        self.stats = Some(tab_stats(self.sh.pty.pid as u32, prev.as_ref()));
    }

    /// Lo nuevo que dejó la shell (título, carpeta, progreso, campana): como `on_dirty` de
    /// app.rs. `looking`: la pestaña está a la vista. Devuelve si cambia la barra.
    // ponytail: misma lógica que app.rs::on_dirty; unificar en status.rs cuando se pueda
    // compilar y probar Windows a la vez.
    fn update(&mut self, looking: bool) -> bool {
        // Rearma el aviso del lector antes de leer: lo que escriba después avisará otra vez.
        self.sh.dirty.store(false, Ordering::Release);
        let (title, cwd, progress, bell, notify, reports) = {
            let mut t = self.sh.term();
            (t.title.take(), t.cwd.take(), t.progress.take(), std::mem::take(&mut t.bell), t.notify.take(), std::mem::take(&mut t.reports))
        };
        let mut changed = title.as_ref().is_some_and(|t| *t != self.title) || progress.is_some();
        // Lo que el programa dice de sí mismo (OSC 7501) manda sobre lo que se adivina.
        for r in &reports {
            let Some(a) = self.said.apply(r) else { continue };
            if a == Agent::Waiting && !looking {
                self.tell = Some(("te necesita", self.said.waiting_text(r)));
            }
            if a != self.agent {
                self.agent = a;
                self.since = Instant::now();
                self.unseen = matches!(a, Agent::Waiting | Agent::Done) && !looking;
                changed = true;
                if a == Agent::Done && self.unseen {
                    self.tell = Some(("terminó", r.msg.clone()));
                }
            }
        }
        if let Some(t) = title {
            // Título vacío (OSC 0 sin texto, como al salir de Claude Code) = el de siempre.
            self.title = if t.trim().is_empty() { "lucqa".into() } else { t };
            // El símbolo de estado: si cambia una y otra vez, el agente está trabajando
            // (salvo que el programa ya diga en qué está).
            let g = status_of(tab_label(&self.title)).unwrap_or("").to_string();
            if self.said.on {
                self.flips = 0;
            } else if g.is_empty() {
                if self.agent != Agent::No {
                    self.agent = Agent::No; // el agente salió
                    self.unseen = false;
                    self.left_check = Some(Instant::now());
                }
            } else if !self.glyph.is_empty() && g != self.glyph {
                self.flips = if self.anim_at.elapsed() < IDLE_AFTER { self.flips.saturating_add(1) } else { 1 };
                self.anim_at = Instant::now();
                if self.flips >= 2 && self.agent != Agent::Working {
                    self.agent = Agent::Working;
                    self.since = Instant::now();
                    self.unseen = false;
                    changed = true;
                }
            }
            self.glyph = g;
        }
        // Campanita o notificación de un agente: pide algo.
        if (bell || notify.is_some()) && !self.said.on && (self.agent != Agent::No || !self.glyph.is_empty()) {
            self.agent = Agent::Waiting;
            self.since = Instant::now();
            self.unseen = !looking;
            changed = true;
            if !looking {
                self.tell = Some(("te necesita", notify.clone().unwrap_or_else(|| "Pide permiso o una respuesta.".into())));
            }
        } else if bell {
            self.attention = true;
        }
        if cwd.is_some() {
            self.cwd = cwd;
        }
        if let Some(p) = progress {
            if p.0 == 3 && self.progress.0 != 3 {
                self.busy_since = Instant::now();
            }
            self.progress = p;
        }
        changed
    }

    /// Cada medio segundo: el agente que trabajaba y dejó de animar su símbolo, terminó.
    fn tick(&mut self, looking: bool) -> bool {
        if self.agent == Agent::Working && !self.said.on && self.anim_at.elapsed() >= IDLE_AFTER {
            self.agent = Agent::Done;
            self.since = Instant::now();
            self.flips = 0;
            self.unseen = !looking;
            if self.unseen {
                self.tell = Some(("terminó", String::new()));
            }
            return true;
        }
        // «ocupado» se enseña pasado un momento (las órdenes cortas no parpadean)
        self.progress.0 == 3 && self.busy_since.elapsed() >= BUSY_DELAY && self.busy_since.elapsed() < BUSY_DELAY + Duration::from_millis(600)
    }

    /// (urgencia, color) del punto de estado sobre el gatito (como `pane_dot` de app.rs).
    fn dot(&self) -> Option<(u8, u32)> {
        match (self.agent, self.progress.0) {
            (_, 2) => Some((0, ANSI[1])),
            (Agent::Waiting, _) => Some((1, ANSI[3])),
            (Agent::Done, _) => self.unseen.then_some((2, ANSI[2])),
            (Agent::Working, _) => Some((3, ANSI[4])),
            (Agent::No, 1 | 4) => Some((4, ANSI[4])),
            (Agent::No, 3) if self.busy_since.elapsed() >= BUSY_DELAY => Some((5, ANSI[3])),
            _ => None,
        }
    }

    fn selection(&self) -> Option<(Pos, Pos)> {
        let (a, b) = self.sel?;
        (a != b).then(|| if a <= b { (a, b) } else { (b, a) })
    }

    fn send(&mut self, bytes: &[u8]) {
        if self.agent == Agent::Waiting {
            self.agent = Agent::Done; // ya se le está contestando
            self.unseen = false;
        }
        self.scroll = 0;
        self.sel = None;
        self.sh.pty.write(bytes);
    }
}

/// Una pestaña: uno o varios paneles repartidos según `layout`. Lo que se le pregunta a la
/// pestaña (su shell, su título, su agente…) es lo de su panel activo, por `Deref`; lo que
/// vale para todos sus paneles se recorre en `panes`.
struct Tab {
    id: usize, // no cambia aunque se mueva o cambie el panel activo
    panes: Vec<Pane>,
    focus: usize,
    layout: Node,
    name: Option<String>, // nombre puesto a mano (manda sobre el título del programa)
}

impl std::ops::Deref for Tab {
    type Target = Pane;
    fn deref(&self) -> &Pane {
        &self.panes[self.focus]
    }
}

impl std::ops::DerefMut for Tab {
    fn deref_mut(&mut self) -> &mut Pane {
        &mut self.panes[self.focus]
    }
}

impl Tab {
    /// Lo que se ve en la pestaña. Con un nombre propio, el símbolo de estado que el programa
    /// pone al principio del título (la ruedita de Claude Code…) se sigue viendo delante.
    fn label(&self) -> String {
        let auto = tab_label(&self.title);
        match (&self.name, status_of(auto)) {
            (Some(n), Some(g)) => format!("{g} {n}"),
            (Some(n), None) => n.clone(),
            (None, _) => auto.to_string(),
        }
    }

    /// El panel con esa shell.
    fn pane_index(&self, sh: usize) -> Option<usize> {
        self.panes.iter().position(|p| p.sh.id == sh)
    }

    /// El punto de la pestaña: con varios paneles, el más urgente.
    fn tab_dot(&self) -> Option<u32> {
        self.panes.iter().filter_map(Pane::dot).min_by_key(|d| d.0).map(|d| d.1)
    }
}

// ---------------------------------------------------------------- la ventana

/// Alto de la barra de pestañas (es la barra de título: los botones de macOS van encima).
const BAR_H: f64 = 36.0;
/// Borde de arriba de las pestañas: su centro, (TAB_TOP + BAR_H) / 2 = 20 pt, es el de los
/// botones de la ventana en la barra de título compacta.
const TAB_TOP: f64 = 4.0;
const TAB_MID: f64 = (TAB_TOP + BAR_H) / 2.0;
/// Donde empiezan las pestañas: a la derecha de los tres botones de la ventana.
const TAB0: f64 = 80.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum BarHit {
    Tab(usize),
    Close(usize),
    New,
    Menu,
}

/// Los procesos de un panel y los que siguen vivos tras la última orden.
fn leftovers_of(t: &Pane) -> (Stats, Vec<u32>) {
    let st = tab_stats(t.sh.pty.pid as u32, None);
    let left = if t.idle() { st.others(t.sh.pty.pid as u32).iter().map(|p| p.pid).collect() } else { Vec::new() };
    (st, left)
}

/// Geometría de la barra (como `Bar` en app.rs).
struct Bar {
    tab0: f64,
    tab_w: f64,
    n: usize,
    plus: Rect,
    menu: Rect, // ▾: todas las acciones, SSH y Opciones
}

impl Bar {
    fn tab(&self, i: usize) -> Rect {
        rect(self.tab0 + i as f64 * self.tab_w, TAB_TOP, self.tab_w, BAR_H - TAB_TOP)
    }

    /// La × de una pestaña.
    fn close(&self, i: usize) -> Rect {
        let r = self.tab(i);
        let mid = r.o.y + r.s.h / 2.0;
        rect(r.o.x + r.s.w - 32.0, mid - 12.0, 24.0, 24.0)
    }

    fn hit(&self, p: Point) -> Option<BarHit> {
        let inside = |r: Rect| p.x >= r.o.x && p.x < r.o.x + r.s.w && p.y >= r.o.y && p.y < r.o.y + r.s.h;
        if inside(self.plus) {
            return Some(BarHit::New);
        }
        if inside(self.menu) {
            return Some(BarHit::Menu);
        }
        (0..self.n).find(|&i| inside(self.tab(i))).map(|i| if inside(self.close(i)) && self.tab_w >= 90.0 { BarHit::Close(i) } else { BarHit::Tab(i) })
    }
}

/// Lo de toda la app: una ventana, su vista, la fuente, los íconos y las pestañas.
struct Ui {
    fonts: Fonts,
    ui_font: Id, // la de la barra (la del sistema)
    icons: HashMap<usize, Id>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    win: Id,
    view: Id,
    hover: Option<BarHit>,
    hover_at: Instant,   // desde cuándo el ratón está sobre esa pestaña (para la ficha)
    tip: Option<usize>,  // pestaña (id) cuya ficha se ve
    rename: Option<Rename>,
    pt: f64, // tamaño de letra ahora (⌘+ y ⌘- lo cambian hasta cerrar)
    selecting: bool, // el clic empezó en el texto: arrastrar elige
    mouse_btn: Option<u8>, // botón pulsado que se está contando al programa (vim, htop…)
    drag_tab: Option<usize>, // pestaña que se está arrastrando
    link: Option<(u64, usize, usize)>, // enlace bajo el ratón con ⌘ pulsada (línea, desde, hasta)
    find: Option<Find>,
    zoom: f64, // pellizco acumulado en el trackpad
    tab0: f64, // donde empiezan las pestañas (a la derecha de los botones de la ventana)
    quake: bool,
    pending: Option<usize>, // panel (id de su shell) que avisó: se va a él al volver a la app
    badge: String,          // lo que dice ahora la insignia del Dock
    session_saved: bool,    // ya se guardó al salir: no se vuelve a tocar
    session_sig: String,    // huella de la última sesión guardada
    session_at: Instant,    // cuándo se miró por última vez
    ui_bold: Id,            // la del sistema en negrita (lista de agentes)
    ui_small: Id,           // la del sistema, pequeña
    side: bool,             // lista de agentes a la izquierda (⌘⇧B)
    side_hover: Option<(usize, usize)>, // fila de la lista bajo el ratón: (pestaña, shell)
    palette: Option<paneles::Palette>, // paleta de órdenes abierta (⌘⇧P)
    sep_drag: Option<(Vec<bool>, bool, Rect)>, // separador de paneles que se arrastra
    sep_hover: bool,        // el puntero es el de redimensionar (sobre un separador)
}

/// Búsqueda en lo que salió (⌘F).
struct Find {
    query: String,
    hits: Vec<(u64, usize, usize)>, // (línea absoluta, columna inicial, final)
    cur: usize,
}

/// El tamaño de letra de las opciones (LUCQA_FONT_SIZE) o el de siempre.
fn saved_pt() -> f64 {
    env::var("LUCQA_FONT_SIZE").ok().and_then(|s| s.trim().parse::<f64>().ok()).map_or(crate::opts::FONT_PT as f64, |p| p.clamp(6.0, 40.0))
}

/// Pestaña a la que se le está cambiando el nombre (en la propia pestaña).
struct Rename {
    id: usize, // la pestaña (los índices cambian al cerrar pestañas)
    text: String,
    all: bool, // todo el texto elegido: lo primero que se escriba lo sustituye
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// El estado de la app, si no está ya en uso. Lo que entra en un bucle propio de AppKit
/// (menús, arrastrar o ampliar la ventana, cerrarla) se hace fuera de aquí: AppKit llama
/// mientras a `drawRect:` y otros métodos. Si aun así llega una llamada así, se ignora (un
/// pánico dentro de una función llamada desde Objective-C cerraría la app).
///
/// Tampoco entra sin pestañas: entre cerrar la última y cerrarse la ventana aún pueden llegar
/// avisos (dibujar, teclas, ratón) y todo lo demás supone que hay una activa.
fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|u| u.try_borrow_mut().ok()?.as_mut().filter(|u| !u.tabs.is_empty()).map(f))
}

/// Como `with_ui` pero aunque no haya pestañas: para abrir la primera y para cerrar la ventana.
fn with_ui_raw<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|u| u.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Un menú listo para abrir (con su bucle propio): fuera de `with_ui`, con `popup`.
struct Popup {
    menu: Id,
    at: Point,
    view: Id,
}

fn popup(p: Popup) {
    unsafe {
        msg![bool; p.menu, "popUpMenuPositioningItem:atLocation:inView:", NIL; Id, p.at; Point, p.view; Id];
        release(p.menu);
    }
}

impl Ui {
    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn bounds(&self) -> Rect {
        unsafe { msg![Rect; self.view, "bounds"] }
    }

    fn bar(&self) -> Bar {
        let n = self.tabs.len().max(1);
        let w = self.bounds().s.w;
        let tab0 = self.tab0;
        let tab_w = ((w - tab0 - 76.0) / n as f64).clamp(40.0, 240.0);
        let plus = rect(tab0 + n as f64 * tab_w + 4.0, TAB_MID - 14.0, 28.0, 28.0);
        let menu = rect(plus.o.x + 32.0, plus.o.y, 28.0, 28.0);
        Bar { tab0, tab_w, n, plus, menu }
    }

    fn redraw(&self) {
        unsafe { msg![(); self.view, "setNeedsDisplay:", true; bool] };
    }

    /// El título de la ventana (no se ve, pero lo usan Mission Control y el menú Ventana).
    fn sync_title(&self) {
        let s = ns(&self.tabs[self.active].label());
        unsafe { msg![(); self.win, "setTitle:", s; Id] };
        release(s);
    }

    fn select(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.active = i;
            let t = self.tab();
            if t.agent == Agent::Done || t.agent == Agent::Waiting {
                t.unseen = false;
            }
            self.sync_title();
            self.redraw();
        }
    }

    /// Abre una pestaña con su shell en `cwd` y la deja activa.
    /// Pestaña nueva conectada a un servidor: lucqa lo ejecuta como su primera orden
    /// (LUCQA_RUN), así al desconectar se sigue en ella; con otra shell, ssh directo.
    fn ssh_tab(&mut self, host: &str) {
        let cwd = self.tab().cwd.clone();
        let argv = shell_argv(&[]);
        if argv[0].ends_with("lucqa") {
            env::set_var("LUCQA_RUN", format!("ssh {host}"));
            self.open(&argv, cwd.as_deref());
            env::remove_var("LUCQA_RUN");
        } else {
            self.open(&["ssh".to_string(), host.to_string()], cwd.as_deref());
        }
    }

    /// Cambia el tamaño de letra (o la fuente, si cambió LUCQA_FONT) de todas las pestañas.
    fn set_font(&mut self, pt: f64) {
        self.pt = pt.clamp(6.0, 40.0);
        self.fonts = Fonts::new(self.pt);
        self.redraw();
    }

    /// El menú de la ▾ (como en Windows): pestañas, SSH, edición, letra y Opciones.
    fn main_menu(&mut self) -> Popup {
        self.end_rename(true);
        self.tip = None;
        self.redraw();
        let b = self.bar();
        let v = self.view;
        unsafe {
            let m = new_menu();
            add_item(m, "Nueva pestaña", "lucqaNewTab:", "t", v, 0, None, true, false);
            let ssh = add_item(m, "Nueva pestaña SSH", "", "", v, 0, None, true, false);
            let sm = new_menu();
            let hosts = crate::ssh::config_hosts();
            if hosts.is_empty() {
                add_item(sm, "No hay servidores en ~/.ssh/config", "", "", v, 0, None, false, false);
            }
            for h in &hosts {
                add_item(sm, h, "lucqaSshHost:", "", v, 0, Some(h), true, false);
            }
            add_sep(sm);
            add_item(sm, "Editar ~/.ssh/config", "lucqaEditSsh:", "", v, 0, None, true, false);
            msg![(); ssh, "setSubmenu:", sm; Id];
            release(sm);
            add_item(m, "Cambiar nombre de la pestaña", "lucqaMenuRename:", "", v, self.tabs[self.active].id as isize, None, true, false);
            let one = self.tabs[self.active].panes.len() == 1;
            add_item(m, if one { "Cerrar pestaña" } else { "Cerrar panel" }, "lucqaCloseTab:", "w", v, 0, None, true, false);
            add_sep(m);
            add_item(m, "Ir al agente que te necesita", "lucqaNextAgent:", "A", v, 0, None, true, false);
            add_item(m, if self.side { "Ocultar la lista de agentes" } else { "Lista de agentes" }, "lucqaToggleSide:", "B", v, 0, None, true, false);
            add_item(m, "Paleta de órdenes", "lucqaPalette:", "P", v, 0, None, true, false);
            add_sep(m);
            add_item(m, "Dividir a la derecha", "lucqaSplitRight:", "d", v, 0, None, true, false);
            add_item(m, "Dividir abajo", "lucqaSplitDown:", "D", v, 0, None, true, false);
            add_sep(m);
            add_item(m, "Copiar", "copy:", "c", v, 0, None, true, false);
            add_item(m, "Pegar", "paste:", "v", v, 0, None, true, false);
            add_sep(m);
            add_item(m, "Letra más grande", "lucqaFontBigger:", "+", v, 0, None, true, false);
            add_item(m, "Letra más pequeña", "lucqaFontSmaller:", "-", v, 0, None, true, false);
            add_item(m, "Tamaño normal", "lucqaFontReset:", "0", v, 0, None, true, false);
            add_sep(m);
            let o = add_item(m, "Opciones", "", ",", v, 0, None, true, false);
            let opts = options_menu(v);
            msg![(); o, "setSubmenu:", opts; Id];
            release(opts);
            Popup { menu: m, at: Point { x: b.menu.o.x, y: b.menu.o.y + b.menu.s.h + 2.0 }, view: v }
        }
    }

    fn open(&mut self, argv: &[String], cwd: Option<&str>) -> bool {
        let t = self.tabs.get(self.active).map(|t| t.sh.term());
        let (cols, rows) = t.as_ref().map_or((100, 30), |t| (t.cols, t.rows));
        drop(t);
        let Some(pane) = self.spawn_pane(argv, cwd, cols, rows) else { return false };
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab { id, layout: Node::Leaf(pane.sh.id), panes: vec![pane], focus: 0, name: None });
        self.hover = None; // los índices de la barra cambian
        self.select(self.tabs.len() - 1);
        true
    }

    /// Una terminal nueva de `cols` x `rows` en `cwd`, con su hilo lector. Su shell lleva el
    /// id `self.next_id`.
    fn spawn_pane(&mut self, argv: &[String], cwd: Option<&str>, cols: usize, rows: usize) -> Option<Pane> {
        let pty = match Pty::spawn(argv, cols as u16, rows as u16, cwd) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("lucqa-term: no se pudo iniciar «{}»: {e}", argv.join(" "));
                return None;
            }
        };
        // El hilo lector guarda la vista: se retiene hasta que él termina (Shared::drop).
        unsafe { msg![Id; self.view, "retain"] };
        let id = self.next_id;
        self.next_id += 1;
        let sh = Arc::new(Shared { id, term: Mutex::new(Term::new(cols, rows)), pty, dirty: AtomicBool::new(false), view: self.view as usize });
        spawn_reader(sh.clone());
        Some(Pane::new(sh))
    }

    /// Cierra una pestaña y mata su shell; con la última se cierra la ventana (y la app).
    fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.end_rename(true);
        self.tip = None;
        let t = self.tabs.remove(i);
        for p in &t.panes {
            p.sh.pty.kill();
        }
        // Lo que apuntaba a una pestaña o un panel por su posición deja de valer.
        self.side_hover = None;
        self.sep_drag = None;
        self.drag_tab = None;
        self.selecting = false;
        self.mouse_btn = None;
        self.link = None;
        self.palette = None;
        if self.tabs.is_empty() {
            // En la siguiente vuelta del bucle: cerrarla avisa (windowWillClose:) y eso
            // necesita el estado, que ahora está en uso. En el modo Quake, cerrar no saca de
            // la app (ver `quit_when_closed`): se sale.
            let (target, action) = if self.quake { (unsafe { msg![Id; cls("NSApplication"), "sharedApplication"] }, "terminate:\0") } else { (self.win, "close\0") };
            unsafe { msg![(); target, "performSelector:withObject:afterDelay:", sel(action); Sel, NIL; Id, 0.0f64; f64] };
            return;
        }
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.hover = None;
        self.select(self.active);
    }

    fn index_of(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// El ratón pasa a estar sobre otra cosa de la barra: lo ilumina y, si es otra
    /// pestaña, la ficha de la anterior se va y la nueva saldrá si se queda un rato.
    fn set_hover(&mut self, hit: Option<BarHit>) {
        if hit == self.hover {
            return;
        }
        let tab_of = |h: Option<BarHit>| match h {
            Some(BarHit::Tab(i) | BarHit::Close(i)) => Some(i),
            _ => None,
        };
        if tab_of(hit) != tab_of(self.hover) {
            self.tip = None;
            self.hover_at = Instant::now();
        }
        self.hover = hit;
        self.redraw();
    }

    /// Cada medio segundo: la ficha sale tras 0,7 s sobre una pestaña y, abierta, sus
    /// números se ponen al día cada segundo.
    fn tip_tick(&mut self) {
        let Some(BarHit::Tab(i) | BarHit::Close(i)) = self.hover else { return };
        if self.rename.is_some() || i >= self.tabs.len() {
            return;
        }
        let t = &mut self.tabs[i];
        let stale = t.stats.as_ref().is_none_or(|s| s.at.elapsed() >= Duration::from_millis(900));
        if self.tip.is_none() && self.hover_at.elapsed() >= Duration::from_millis(700) {
            t.refresh_stats();
            self.tip = Some(t.id);
            self.redraw();
        } else if self.tip == Some(t.id) && stale {
            t.refresh_stats();
            self.redraw();
        }
    }

    /// Doble clic en una pestaña o «Cambiar nombre»: se escribe en la propia pestaña.
    fn start_rename(&mut self, i: usize) {
        self.end_rename(true);
        self.tip = None;
        let Some(t) = self.tabs.get(i) else { return };
        let text = t.name.clone().unwrap_or_else(|| strip_status(tab_label(&t.title)).to_string());
        self.rename = Some(Rename { id: t.id, text, all: true });
        self.redraw();
    }

    /// Termina la edición: `keep` guarda el nombre (vacío = el automático, el del programa).
    fn end_rename(&mut self, keep: bool) {
        let Some(r) = self.rename.take() else { return };
        if keep {
            if let Some(i) = self.index_of(r.id) {
                let n = r.text.trim();
                self.tabs[i].name = (!n.is_empty()).then(|| n.to_string());
            }
            self.sync_title();
        }
        self.redraw();
    }

    /// Escribe en el nombre que se está editando (lo elegido se sustituye).
    fn rename_insert(&mut self, s: &str) {
        let Some(r) = &mut self.rename else { return };
        if r.all {
            r.text.clear();
            r.all = false;
        }
        // Las flechas, Supr, F1… llegan como caracteres privados de AppKit (U+F700..U+F8FF).
        for c in s.chars().filter(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(c)) {
            if r.text.chars().count() < RENAME_MAX {
                r.text.push(c);
            }
        }
        self.redraw();
    }

    /// Teclas mientras se renombra. Devuelve false si no es para el nombre.
    fn rename_key(&mut self, code: u16, chars: &str) -> bool {
        let Some(r) = &mut self.rename else { return false };
        match code {
            36 | 76 => self.end_rename(true),
            53 => self.end_rename(false),
            51 => {
                if r.all {
                    r.text.clear();
                } else {
                    r.text.pop();
                }
                r.all = false;
                self.redraw();
            }
            117 if r.all => {
                r.text.clear();
                r.all = false;
                self.redraw();
            }
            117 => {} // Supr sin nada elegido: el cursor siempre está al final
            115 | 119 | 123 | 124 => {
                r.all = false;
                self.redraw();
            }
            _ => self.rename_insert(chars),
        }
        true
    }

    /// Los procesos de una pestaña y los que siguen vivos tras la última orden (con la
    /// shell esperando y sin agente: servidores olvidados, `npm run dev`…).
    fn leftovers(&self, i: usize) -> (Stats, Vec<u32>) {
        // Los de todos sus paneles.
        let mut all = self.tabs[i].panes.iter().map(leftovers_of);
        let (mut st, mut left) = all.next().unwrap_or_else(|| (tab_stats(0, None), Vec::new()));
        for (s, l) in all {
            st.procs.extend(s.procs);
            st.mem += s.mem;
            st.cpu_time += s.cpu_time;
            left.extend(l);
        }
        st.procs.sort_by(|a, b| b.mem.cmp(&a.mem));
        (st, left)
    }

    /// Menú de una pestaña (clic derecho), como en Windows.
    fn tab_menu(&mut self, i: usize, at: Point) -> Popup {
        self.end_rename(true);
        self.tip = None;
        self.redraw();
        let (st, left) = self.leftovers(i);
        let id = self.tabs[i].id;
        unsafe {
            let m = msg![Id; msg![Id; cls("NSMenu"), "alloc"], "init"];
            msg![(); m, "setAutoenablesItems:", false; bool];
            let add = |menu: Id, title: &str, action: &str, enabled: bool| {
                let (t, k) = (ns(title), ns(""));
                let a = CString::new(action).unwrap();
                let s = if action.is_empty() { std::ptr::null() } else { sel_registerName(a.as_ptr() as *const u8) };
                let it = msg![Id; msg![Id; cls("NSMenuItem"), "alloc"], "initWithTitle:action:keyEquivalent:", t; Id, s; Sel, k; Id];
                release(t);
                release(k);
                msg![(); it, "setTarget:", self.view; Id];
                msg![(); it, "setTag:", id as isize; isize];
                msg![(); it, "setEnabled:", enabled; bool];
                msg![(); menu, "addItem:", it; Id];
                release(it); // lo retiene el menú
                it
            };
            let sep = |menu: Id| msg![(); menu, "addItem:", msg![Id; cls("NSMenuItem"), "separatorItem"]; Id];
            add(m, "Nueva pestaña", "lucqaNewTab:", true);
            sep(m);
            add(m, "Cambiar nombre", "lucqaMenuRename:", true);
            if self.tabs[i].name.is_some() {
                add(m, "Nombre automático", "lucqaMenuAuto:", true);
            }
            sep(m);
            let procs = add(m, &format!("Procesos: {}", st.summary()), "", true);
            let sub = msg![Id; msg![Id; cls("NSMenu"), "alloc"], "init"];
            msg![(); sub, "setAutoenablesItems:", false; bool];
            for p in &st.procs {
                add(sub, &format!("{}  ·  {}", p.name, mb(p.mem)), "", false);
            }
            msg![(); procs, "setSubmenu:", sub; Id];
            release(sub);
            if !left.is_empty() {
                let mem: u64 = st.procs.iter().filter(|p| left.contains(&p.pid)).map(|p| p.mem).sum();
                add(m, &format!("Terminar los que quedaron vivos ({}, {})", left.len(), mb(mem)), "lucqaMenuKillLeft:", true);
            }
            sep(m);
            add(m, "Cerrar esta pestaña", "lucqaMenuClose:", true);
            add(m, "Cerrar las demás pestañas", "lucqaMenuCloseOthers:", self.tabs.len() > 1);
            Popup { menu: m, at, view: self.view }
        }
    }

    /// Celda bajo un punto de la vista (coordenadas con el origen arriba).
    fn cell_at(&self, p: Point) -> Pos {
        let tab = &self.tabs[self.active];
        let t = tab.sh.term();
        let (ox, oy) = self.origin();
        // Al borde más cercano (como en Windows): elegir desde la mitad de una letra la incluye.
        let col = ((p.x - ox + self.fonts.cw / 2.0) / self.fonts.cw).max(0.0) as usize;
        let row = (((p.y - oy) / self.fonts.ch).max(0.0) as usize).min(t.rows - 1);
        let top = t.scrollback.len() - tab.scroll.min(t.scrollback.len());
        (t.sb_base + (top + row) as u64, col.min(t.cols))
    }

    /// La celda bajo el punto (columna y fila de la pantalla, desde 0), o None fuera del texto.
    fn screen_cell(&self, p: Point) -> Option<(usize, usize)> {
        let t = self.tabs[self.active].sh.term();
        let (ox, oy) = self.origin();
        let (x, y) = (p.x - ox, p.y - oy);
        (x >= 0.0 && y >= 0.0 && self.in_pane(p)).then(|| (((x / self.fonts.cw) as usize).min(t.cols - 1), ((y / self.fonts.ch) as usize).min(t.rows - 1)))
    }

    /// Palabra bajo una celda, como selección. Cuentan como parte de la palabra los
    /// caracteres de las rutas y direcciones (/ \ . : - _ ~ @ % + = #), como en Windows.
    fn word_at(&self, p: Pos) -> Option<(Pos, Pos)> {
        let t = self.tabs[self.active].sh.term();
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

    /// Si la selección del ratón (o un clic) cae en la orden que se está escribiendo, pasa
    /// al editor de la shell (OSC 133;L): allí se borra, se reemplaza o se corta como en un
    /// editor de texto. Un clic solo coloca el cursor.
    fn sel_to_editor(&mut self) {
        let Some((a, b)) = self.tabs[self.active].sel else { return };
        let keys = self.tabs[self.active].sh.term().edit_keys(a, b);
        if let Some(keys) = keys {
            self.tab().send(keys.as_bytes()); // también quita la selección de la terminal
            self.redraw();
        }
    }

    /// Enlace bajo el punto: (línea absoluta, (desde, hasta), enlace). Primero el que puso
    /// el programa (OSC 8); si no, lo que parezca una URL o una ruta que existe.
    fn link_at(&self, p: Point) -> Option<(u64, (usize, usize), crate::links::Link)> {
        let (col, row) = self.screen_cell(p)?;
        let tab = &self.tabs[self.active];
        let t = tab.sh.term();
        let li = t.scrollback.len() - tab.scroll.min(t.scrollback.len()) + row;
        let cells = t.line(li)?;
        if let Some(id) = cells.get(col).map(|c| c.link).filter(|&id| id != 0) {
            let a = (0..col).rev().take_while(|&i| cells[i].link == id).last().unwrap_or(col);
            let b = (col..cells.len()).take_while(|&i| cells[i].link == id).last().unwrap_or(col) + 1;
            let uri = t.links.get(id as usize - 1)?.clone();
            return Some((t.sb_base + li as u64, (a, b), crate::links::Link::Url(uri)));
        }
        let chars: Vec<char> = cells.iter().map(|c| if c.wide == 2 { '\0' } else { c.ch }).collect();
        let here = env::current_dir().ok().map(|p| p.display().to_string());
        let cwd = tab.cwd.as_deref().or(here.as_deref());
        let (a, b, link) = crate::links::find(&chars, col, cwd)?;
        Some((t.sb_base + li as u64, (a, b), link))
    }

    /// Si el programa pidió el ratón (vim, htop, lazygit, Claude Code…), se le cuenta el
    /// clic, el arrastre o la rueda (`code`: 0-2 botones, 32+ movimiento, 64/65 rueda) en
    /// esa celda. Con Mayús pulsada no: se selecciona como siempre. Devuelve si se contó.
    fn mouse_report(&mut self, p: Point, code: u8, release: bool, flags: u64) -> bool {
        let (mode, sgr) = {
            let t = self.tabs[self.active].sh.term();
            (t.mouse, t.mouse_sgr)
        };
        let wheel = code >= 64;
        if mode == 0 || flags & (1 << 17) != 0 || (self.tabs[self.active].scroll != 0 && !wheel) {
            return false;
        }
        let Some((col, row)) = self.screen_cell(p) else { return self.mouse_btn.is_some() };
        let motion = (32..64).contains(&code);
        if motion && !(mode == 1003 || (mode >= 1002 && self.mouse_btn.is_some())) {
            return true; // el programa no pidió el movimiento (o no con este botón)
        }
        let mods = if flags & (1 << 19) != 0 { 8 } else { 0 } | if flags & (1 << 18) != 0 { 16 } else { 0 };
        let (col, row) = (col + 1, row + 1);
        let b = code | mods;
        let bytes: Vec<u8> = if sgr {
            format!("\x1b[<{b};{col};{row}{}", if release { 'm' } else { 'M' }).into_bytes()
        } else {
            // formato clásico: un byte por valor (+32), coordenadas hasta 223
            let b = if release { 3 | mods } else { b };
            let enc = |v: usize| (v + 32).min(255) as u8;
            vec![0x1b, b'[', b'M', enc(b as usize), enc(col), enc(row)]
        };
        self.tabs[self.active].sh.pty.write(&bytes);
        true
    }

    /// Con ⌘ pulsada, el enlace bajo el ratón se subraya (y el puntero pasa a ser la mano).
    fn update_link(&mut self, p: Point, flags: u64) {
        let link = if flags & (1 << 20) != 0 && self.in_pane(p) { self.link_at(p).map(|(l, (a, b), _)| (l, a, b)) } else { None };
        if link != self.link {
            self.link = link;
            unsafe {
                let c = if link.is_some() { msg![Id; cls("NSCursor"), "pointingHandCursor"] } else { msg![Id; cls("NSCursor"), "arrowCursor"] };
                msg![(); c, "set"];
            }
            self.redraw();
        }
    }

    /// Arrastrando una pestaña: pasa al hueco que hay bajo el ratón.
    fn drag_to(&mut self, x: f64) {
        let Some(i) = self.drag_tab.filter(|&i| i < self.tabs.len()) else { return };
        let b = self.bar();
        let j = (((x - b.tab0).max(0.0) / b.tab_w) as usize).min(self.tabs.len() - 1);
        if j != i {
            let t = self.tabs.remove(i);
            self.tabs.insert(j, t);
            self.active = j;
            self.drag_tab = Some(j);
            self.hover = None;
            self.redraw();
        }
    }

    /// Desplaza la vista para que el prompt anterior (o siguiente) quede arriba (OSC 133;A).
    fn jump_prompt(&mut self, up: bool) {
        let target = {
            let tab = &self.tabs[self.active];
            let t = tab.sh.term();
            let sb = t.scrollback.len() as u64;
            let top = t.sb_base + sb - tab.scroll as u64; // línea absoluta arriba de la vista
            let p = if up { t.prompts.iter().rev().find(|&&p| p < top).copied() } else { t.prompts.iter().find(|&&p| p > top).copied() };
            p.map(|p| (t.sb_base + sb).saturating_sub(p).min(sb) as usize)
        };
        match target {
            Some(s) => self.tab().scroll = s,
            None if !up => self.tab().scroll = 0,
            None => return,
        }
        self.redraw();
    }

    fn scroll_by(&mut self, lines: i64) {
        let max = self.tabs[self.active].sh.term().scrollback.len() as i64;
        let t = self.tab();
        t.scroll = (t.scroll as i64 + lines).clamp(0, max) as usize;
        self.redraw();
    }

    // ------------------------------------------------------------ búsqueda (⌘F)

    fn toggle_find(&mut self) {
        self.find = match self.find.take() {
            Some(_) => None,
            None => Some(Find { query: String::new(), hits: Vec::new(), cur: 0 }),
        };
        self.redraw();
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
        self.redraw();
    }

    fn find_step(&mut self, older: bool) {
        let Some(f) = &mut self.find else { return };
        let n = f.hits.len();
        if n == 0 {
            return;
        }
        f.cur = if older { (f.cur + n - 1) % n } else { (f.cur + 1) % n };
        self.show_hit();
        self.redraw();
    }

    /// Desplaza la vista para que se vea el resultado actual.
    fn show_hit(&mut self) {
        let Some(&(abs, _, _)) = self.find.as_ref().and_then(|f| f.hits.get(f.cur)) else { return };
        let (sb, base, rows) = {
            let t = self.tabs[self.active].sh.term();
            (t.scrollback.len(), t.sb_base, t.rows)
        };
        let Some(li) = abs.checked_sub(base).map(|v| v as usize) else { return };
        let tab = self.tab();
        let first = sb - tab.scroll.min(sb);
        if li < first || li >= first + rows {
            tab.scroll = sb - li.saturating_sub(rows / 2).min(sb);
        }
    }

    /// Teclas con la búsqueda abierta (como en Windows). Devuelve si eran para ella.
    fn find_key(&mut self, code: u16, chars: &str, shift: bool) -> bool {
        let Some(f) = &mut self.find else { return false };
        match code {
            53 => {
                self.find = None;
                self.redraw();
            }
            36 | 76 | 126 | 125 | 99 /* F3 */ => self.find_step(code == 126 || (code != 125 && !shift)),
            51 => {
                f.query.pop();
                self.refresh_find(true);
            }
            _ => {
                let add: String = chars.chars().filter(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(c)).collect();
                if add.is_empty() {
                    return true;
                }
                f.query.push_str(&add);
                self.refresh_find(true);
            }
        }
        true
    }

    fn draw(&mut self, ctx: Id) {
        let bounds = self.bounds();
        unsafe {
            fill_rect(ctx, bounds, BG);
            CGContextSetTextMatrix(ctx, Affine { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 });
        }
        // La rejilla de cada panel sigue a su trozo de la ventana (en todas las pestañas: los
        // programas de fondo también se enteran).
        self.layout();
        let (n, focus) = (self.tabs[self.active].panes.len(), self.tabs[self.active].focus);
        for pi in 0..n {
            self.draw_pane(ctx, pi, pi == focus);
        }
        if n > 1 {
            let focused = unsafe { msg![bool; self.win, "isKeyWindow"] };
            let mut seps = Vec::new();
            paneles::seps_of(&self.tabs[self.active].layout, self.area(), &mut Vec::new(), &mut seps);
            let f = self.tabs[self.active].frame;
            unsafe {
                for sp in &seps {
                    fill_rect(ctx, sp.line, TAB_HOVER);
                }
                // El panel activo, con una raya arriba.
                fill_rect(ctx, rect(f.o.x, f.o.y, f.s.w, 2.0), if focused { LINK } else { TAB_HOVER });
            }
        }
        if self.side {
            unsafe { self.draw_side(ctx, bounds.s.h) };
        }
        if let Some(f) = &self.find {
            unsafe { self.draw_find(ctx, f, bounds.s.w) };
        }
        self.draw_bar(ctx, bounds.s.w);
        if self.palette.is_some() {
            unsafe { self.draw_palette(ctx) };
        }
    }

    /// Un panel de la pestaña activa: su texto, la selección, lo encontrado y el cursor.
    fn draw_pane(&mut self, ctx: Id, pi: usize, is_focus: bool) {
        let (cw, chh, asc) = (self.fonts.cw, self.fonts.ch, self.fonts.ascent);
        let fill = |c: u32, r: Rect| unsafe {
            let (r_, g, b) = rgbf(c);
            CGContextSetRGBFillColor(ctx, r_, g, b, 1.0);
            CGContextFillRect(ctx, r);
        };
        let tab = &mut self.tabs[self.active].panes[pi];
        let frame = tab.frame;
        let (ox, oy) = (frame.o.x + PAD, frame.o.y + PAD);
        let sh = tab.sh.clone();
        let t = sh.term();
        tab.scroll = tab.scroll.min(t.scrollback.len());
        let top = t.scrollback.len() - tab.scroll;
        let sel = tab.selection();
        let cursor = (tab.scroll == 0 && t.cursor_visible).then_some((t.cx, t.cy));
        // Sin foco (la ventana o el panel), el cursor es un contorno.
        let focused = is_focus && unsafe { msg![bool; self.win, "isKeyWindow"] };
        // Forma pedida por el programa (DECSCUSR): 3-4 subrayado, 5-6 barra; si no, bloque.
        let block = focused && !matches!(t.cursor_style, 3..=6);
        let (find, cur_hit) = match &self.find {
            Some(f) if is_focus => (f.hits.as_slice(), f.hits.get(f.cur).copied()),
            _ => (&[][..], None),
        };
        unsafe {
            CGContextSaveGState(ctx);
            CGContextClipToRect(ctx, frame);
        }

        for y in 0..t.rows {
            let Some(row) = t.line(top + y) else { break };
            let py = oy + y as f64 * chh;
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
                let line = t.sb_base + (top + y) as u64;
                let abs = (line, x);
                if find.iter().any(|&(l, a, b)| l == line && x >= a && x < b) {
                    bg = if cur_hit.is_some_and(|(l, a, b)| l == line && x >= a && x < b) { HIT_CUR } else { HIT_BG };
                    if bg == HIT_CUR {
                        fg = BG;
                    }
                }
                if sel.is_some_and(|(s, e)| abs >= s && abs < e) {
                    bg = SEL_BG;
                }
                let hovered = is_focus && self.link.is_some_and(|(l, a, b)| l == line && x >= a && x < b);
                if hovered {
                    fg = LINK;
                }
                if block && cursor == Some((x, y)) {
                    (fg, bg) = (BG, CURSOR);
                }
                let w = if cell.wide == 1 { 2.0 } else { 1.0 };
                let px = ox + x as f64 * cw;
                if bg != BG {
                    fill(bg, rect(px.floor(), py, (cw * w).ceil(), chh));
                }
                if let Some(i) = icon_index(cell.ch) {
                    let img = icon_image(&mut self.icons, i);
                    let side = (2.0 * cw).min(chh) * 0.94;
                    unsafe { draw_image(ctx, img, px + (2.0 * cw - side) / 2.0, py + (chh - side) / 2.0, side) };
                } else if is_powerline(cell.ch) {
                    unsafe { powerline(ctx, cell.ch, px, py, cw * w, chh, fg) };
                } else if cell.ch != ' ' {
                    let style = (a.flags & BOLD != 0) as u8 | ((a.flags & ITALIC != 0) as u8) << 1;
                    let (font, g) = self.fonts.glyph(cell.ch, style);
                    if g != 0 {
                        unsafe {
                            let (r, gg, b) = rgbf(fg);
                            CGContextSetRGBFillColor(ctx, r, gg, b, 1.0);
                            // Posición en el espacio de texto: la matriz (d = -1) voltea la y.
                            CTFontDrawGlyphs(font, &g, &Point { x: px, y: -(py + asc) }, 1, ctx);
                        }
                    }
                }
                if a.flags & UNDER != 0 || hovered {
                    fill(fg, rect(px, py + asc + 2.0, cw * w, 1.0));
                }
            }
            if let Some((cx, _)) = cursor.filter(|&(_, cy)| cy == y) {
                let x = ox + cx as f64 * cw;
                let wide = row.get(cx).is_some_and(|c| c.wide == 1);
                let w = if wide { 2.0 * cw } else { cw };
                if !focused {
                    unsafe { stroke_rect(ctx, rect(x + 0.5, py + 0.5, w - 1.0, chh - 1.0), CURSOR) };
                } else if !block {
                    let thin = if matches!(t.cursor_style, 3 | 4) { rect(x, py + chh - 2.0, w, 2.0) } else { rect(x, py, 2.0, chh) };
                    fill(CURSOR, thin);
                } else if cx >= row.len().min(t.cols) {
                    // más allá del final de una fila corta: no hay celda que invertir
                    fill(CURSOR, rect(x, py, cw, chh));
                }
            }
        }
        drop(t);
        unsafe { CGContextRestoreGState(ctx) };
    }

    /// Recuadro de búsqueda arriba a la derecha (como `draw_find` de app.rs).
    unsafe fn draw_find(&self, ctx: Id, f: &Find, _w: f64) {
        let fr = self.tabs[self.active].frame;
        let status = if f.query.is_empty() {
            "Enter: más antiguo · ⇧Enter: más nuevo · Esc".to_string()
        } else if f.hits.is_empty() {
            "sin resultados".to_string()
        } else {
            format!("{}/{}", f.cur + 1, f.hits.len())
        };
        let s = format!("buscar: {}▏  {status}", f.query);
        let bw = text_width(self.ui_font, &s) + 28.0;
        let r = rect((fr.o.x + fr.s.w - bw - PAD - 8.0).max(fr.o.x + 4.0), fr.o.y + 6.0, bw, 28.0);
        round_fill(ctx, rect(r.o.x - 1.0, r.o.y - 1.0, r.s.w + 2.0, r.s.h + 2.0), 7.0, CURSOR, false);
        round_fill(ctx, r, 6.0, TAB_BG, false);
        let fg = if !f.query.is_empty() && f.hits.is_empty() { ANSI[1] } else { FG };
        draw_text(ctx, self.ui_font, &s, r.o.x + 14.0, r.o.y + r.s.h / 2.0, r.s.w - 20.0, fg);
    }

    /// La barra de pestañas, como `draw_bar` de app.rs.
    fn draw_bar(&mut self, ctx: Id, w: f64) {
        let b = self.bar();
        let focused = unsafe { msg![bool; self.win, "isKeyWindow"] };
        unsafe {
            fill_rect(ctx, rect(0.0, 0.0, w, BAR_H), BAR_BG);
            let lucqa = crate::glyphs::icon("lucqa").and_then(icon_index).map(|i| icon_image(&mut self.icons, i)).unwrap_or(NIL);
            for (i, t) in self.tabs.iter().enumerate() {
                let r = b.tab(i);
                let (right, mid) = (r.o.x + r.s.w, r.o.y + r.s.h / 2.0);
                let active = i == self.active;
                let hov = matches!(self.hover, Some(BarHit::Tab(j) | BarHit::Close(j)) if j == i);
                if active {
                    // Unida al fondo de la terminal, con las esquinas de arriba redondeadas.
                    round_fill(ctx, rect(r.o.x, r.o.y, r.s.w, BAR_H - r.o.y + 1.0), 8.0, BG, true);
                } else if hov {
                    round_fill(ctx, rect(r.o.x + 2.0, r.o.y + 2.0, r.s.w - 4.0, BAR_H - r.o.y - 5.0), 6.0, TAB_HOVER, false);
                } else if i + 1 < b.n && i + 1 != self.active && !matches!(self.hover, Some(BarHit::Tab(j) | BarHit::Close(j)) if j == i + 1) {
                    fill_rect(ctx, rect(right - 1.0, mid - 8.0, 1.0, 16.0), TAB_HOVER);
                }
                let close = b.close(i);
                let narrow = b.tab_w < 90.0;
                let show_close = (active || hov) && !narrow;
                // El gatito y, encima, un punto si la pestaña tiene algo que decir.
                let isz = 16.0;
                let ix = if narrow { r.o.x + (r.s.w - isz) / 2.0 } else { r.o.x + 12.0 };
                draw_image(ctx, lucqa, ix, mid - isz / 2.0, isz);
                if let Some(c) = t.tab_dot() {
                    let (x, y) = (ix + isz - 4.0, mid + isz / 2.0 - 4.0);
                    fill_oval(ctx, rect(x - 5.0, y - 5.0, 10.0, 10.0), if active { BG } else { BAR_BG });
                    fill_oval(ctx, rect(x - 4.0, y - 4.0, 8.0, 8.0), c);
                }
                let editing = self.rename.as_ref().is_some_and(|r| r.id == t.id);
                if !narrow && !editing {
                    let fg = if active { if focused { FG } else { TAB_DIM } } else if hov { FG } else { TAB_DIM };
                    let x = ix + isz + 8.0;
                    let end = if show_close { close.o.x - 2.0 } else { right - 10.0 };
                    draw_text(ctx, self.ui_font, &t.label(), x, mid, end - x, fg);
                }
                if show_close && !editing {
                    if self.hover == Some(BarHit::Close(i)) {
                        round_fill(ctx, close, 4.0, if active { TAB_HOVER } else { BAR_BG }, false);
                    }
                    let c = if self.hover == Some(BarHit::Close(i)) { FG } else { TAB_DIM };
                    cross(ctx, close, 4.5, c, true);
                }
            }
            if self.hover == Some(BarHit::New) {
                round_fill(ctx, b.plus, 6.0, TAB_HOVER, false);
            }
            cross(ctx, b.plus, 8.0, if focused { FG } else { TAB_DIM }, false);
            if self.hover == Some(BarHit::Menu) {
                round_fill(ctx, b.menu, 6.0, TAB_HOVER, false);
            }
            chevron(ctx, b.menu, if focused { FG } else { TAB_DIM });
            if let Some(rn) = &self.rename {
                if let Some(i) = self.index_of(rn.id) {
                    self.draw_rename(ctx, rename_field(&b, i), rn);
                }
            }
            if let Some(i) = self.tip.and_then(|id| self.index_of(id)) {
                self.draw_tip(ctx, &b, i, w);
            }
        }
    }

    /// El recuadro donde se escribe el nombre, como `draw_rename` de app.rs.
    unsafe fn draw_rename(&self, ctx: Id, f: Rect, rn: &Rename) {
        round_fill(ctx, rect(f.o.x - 1.0, f.o.y - 1.0, f.s.w + 2.0, f.s.h + 2.0), 6.0, LINK, false);
        round_fill(ctx, f, 6.0, BAR_BG, false);
        let (x, iw, mid) = (f.o.x + 7.0, f.s.w - 14.0, f.o.y + f.s.h / 2.0);
        let empty = rn.text.is_empty();
        let shown = if empty { "Nombre automático" } else { rn.text.as_str() };
        let tw = text_width(self.ui_font, shown);
        let w = if empty { 0.0 } else { tw.min(iw) };
        if rn.all && !empty {
            fill_rect(ctx, rect(x - 1.0, mid - 9.0, w + 2.0, 18.0), SEL_BG);
        }
        // Si no cabe, se ve el final (donde se escribe).
        let tx = if tw > iw && !empty { x + iw - tw } else { x };
        CGContextSaveGState(ctx);
        CGContextClipToRect(ctx, rect(x, f.o.y, iw, f.s.h));
        draw_text(ctx, self.ui_font, shown, tx, mid, f64::MAX, if empty { TAB_DIM } else { FG });
        CGContextRestoreGState(ctx);
        if !rn.all || empty {
            fill_rect(ctx, rect(x + w, mid - 8.0, 1.0, 16.0), CURSOR);
        }
    }

    /// Ficha de una pestaña: su título entero, en qué está su agente, memoria, CPU,
    /// procesos y carpeta (como `draw_tip` de app.rs).
    unsafe fn draw_tip(&self, ctx: Id, b: &Bar, i: usize, view_w: f64) {
        let t = &self.tabs[i];
        let mut lines: Vec<(String, u32)> = vec![(t.label(), FG)];
        let state = match t.agent {
            Agent::Working => Some((format!("● Trabajando · {}", ago(t.since)), ANSI[4])),
            Agent::Waiting => Some((format!("● Te necesita · desde hace {}", ago(t.since)), ANSI[3])),
            Agent::Done => Some((format!("● Terminó hace {}", ago(t.since)), ANSI[2])),
            Agent::No => None,
        };
        lines.extend(state);
        if let Some(st) = &t.stats {
            lines.push((st.summary(), 0xA9B1D6));
            let left = st.others(t.sh.pty.pid as u32);
            if t.idle() && !left.is_empty() {
                let mem: u64 = left.iter().map(|p| p.mem).sum();
                lines.push((format!("⚠ {} siguen vivos tras la última orden ({})", left.len(), mb(mem)), ANSI[3]));
            }
        }
        if let Some(c) = &t.cwd {
            let home = env::var("HOME").unwrap_or_default();
            let c = match c.strip_prefix(&home) {
                Some(rest) if !home.is_empty() => format!("~{rest}"),
                _ => c.clone(),
            };
            lines.push((c, TAB_DIM));
        }
        let lh = 20.0;
        let w = lines.iter().map(|(l, _)| text_width(self.ui_font, l) + 28.0).fold(240.0, f64::max).min(460.0).min(view_w - 16.0);
        let left = b.tab(i).o.x.min(view_w - 8.0 - w).max(8.0);
        let top = BAR_H + 4.0;
        let r = rect(left, top, w, 16.0 + lh * lines.len() as f64);
        round_fill(ctx, rect(r.o.x + 2.0, r.o.y + 4.0, r.s.w + 1.0, r.s.h + 1.0), 10.0, BAR_BG, false);
        round_fill(ctx, rect(r.o.x - 1.0, r.o.y - 1.0, r.s.w + 2.0, r.s.h + 2.0), 8.0, TAB_HOVER, false);
        round_fill(ctx, r, 8.0, TAB_BG, false);
        for (k, (l, color)) in lines.iter().enumerate() {
            let mid = r.o.y + 8.0 + lh * k as f64 + lh / 2.0;
            draw_text(ctx, self.ui_font, l, r.o.x + 14.0, mid, r.s.w - 28.0, *color);
        }
    }
}

/// El recuadro de edición, sobre el título de la pestaña `i` (más ancho si es estrecha).
fn rename_field(b: &Bar, i: usize) -> Rect {
    let r = b.tab(i);
    let mid = r.o.y + r.s.h / 2.0;
    let left = r.o.x + 34.0;
    let right = (r.o.x + r.s.w - 8.0).max(left + 160.0);
    rect(left, mid - 12.0, right - left, 24.0)
}

// ---------------------------------------------------------------- menús

fn new_menu() -> Id {
    unsafe {
        let m = msg![Id; msg![Id; cls("NSMenu"), "alloc"], "init"];
        msg![(); m, "setAutoenablesItems:", false; bool];
        m
    }
}

fn add_sep(m: Id) {
    unsafe { msg![(); m, "addItem:", msg![Id; cls("NSMenuItem"), "separatorItem"]; Id] };
}

/// Un elemento de menú: acción (o "" si solo abre un submenú), atajo con ⌘, destino, `tag`,
/// texto asociado (`representedObject`), habilitado y con ✓.
#[allow(clippy::too_many_arguments)]
fn add_item(m: Id, title: &str, action: &str, key: &str, target: Id, tag: isize, data: Option<&str>, enabled: bool, checked: bool) -> Id {
    unsafe {
        let (t, k) = (ns(title), ns(key));
        let a = CString::new(action).unwrap();
        let s = if action.is_empty() { std::ptr::null() } else { sel_registerName(a.as_ptr() as *const u8) };
        let it = msg![Id; msg![Id; cls("NSMenuItem"), "alloc"], "initWithTitle:action:keyEquivalent:", t; Id, s; Sel, k; Id];
        release(t);
        release(k);
        if !action.is_empty() && !action.ends_with("copy:") && !action.ends_with("paste:") {
            msg![(); it, "setTarget:", target; Id];
        }
        msg![(); it, "setTag:", tag; isize];
        if let Some(d) = data {
            let d = ns(d);
            msg![(); it, "setRepresentedObject:", d; Id];
            release(d);
        }
        msg![(); it, "setEnabled:", enabled; bool];
        if checked {
            msg![(); it, "setState:", 1isize; isize];
        }
        msg![(); m, "addItem:", it; Id];
        release(it);
        it
    }
}

/// Opciones (las mismas que en Windows, de `opts.rs`): un submenú por opción con sus
/// valores y ✓ en el actual. Cada elemento lleva «CLAVE=valor».
fn options_menu(target: Id) -> Id {
    let (all, n_term) = crate::opts::all();
    let m = new_menu();
    for (i, o) in all.iter().enumerate() {
        if i == n_term {
            add_sep(m);
        }
        let it = add_item(m, &format!("{}: {}", o.label, o.shown()), "", "", target, 0, None, true, false);
        let sm = new_menu();
        let cur = o.value();
        let values: Vec<(String, String)> = match &o.kind {
            crate::opts::Kind::Choice(list) => list.clone(),
            &crate::opts::Kind::Num { min, max, step, def, unit } => (min..=max)
                .step_by(step as usize)
                .map(|n| (if n == def { String::new() } else { n.to_string() }, format!("{n}{unit}")))
                .collect(),
        };
        for (v, label) in values {
            let on = v.eq_ignore_ascii_case(cur.trim()) || (v.is_empty() && cur.trim().is_empty());
            add_item(sm, &label, "lucqaOption:", "", target, 0, Some(&format!("{}={v}", o.key)), true, on);
        }
        add_sep(sm);
        add_item(sm, o.hint, "", "", target, 0, None, false, false);
        unsafe { msg![(); it, "setSubmenu:", sm; Id] };
        release(sm);
    }
    m
}

// ---------------------------------------------------------------- procesos de una pestaña

/// Los procesos de una pestaña (la shell y sus descendientes), su memoria y, con una foto
/// anterior, su CPU. Windows lo saca del Job Object; aquí, de `ps` (POSIX: macOS y Linux).
// ponytail: un `ps` por foto (cada segundo con la ficha abierta); libproc si se nota.
fn tab_stats(shell: u32, prev: Option<&Stats>) -> Stats {
    let out = std::process::Command::new("ps").args(["-axo", "pid=,ppid=,rss=,time=,comm="]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    // (pid, padre, memoria en bytes, CPU en unidades de 100 ns, nombre)
    let rows: Vec<(u32, u32, u64, i64, String)> = text
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let rss: u64 = it.next()?.parse().ok()?;
            let cpu = it.next().map_or(0, cpu_time);
            let comm = it.collect::<Vec<_>>().join(" ");
            let name = comm.rsplit('/').next().unwrap_or(&comm).to_string();
            Some((pid, ppid, rss * 1024, cpu, name))
        })
        .collect();
    let mut keep = vec![shell];
    loop {
        let more: Vec<u32> = rows.iter().filter(|r| keep.contains(&r.1) && !keep.contains(&r.0)).map(|r| r.0).collect();
        if more.is_empty() {
            break;
        }
        keep.extend(more);
    }
    let mine: Vec<_> = rows.iter().filter(|r| keep.contains(&r.0)).collect();
    let mut procs: Vec<Proc> = mine.iter().map(|r| Proc { pid: r.0, name: r.4.clone(), mem: r.2 }).collect();
    procs.sort_by(|a, b| b.mem.cmp(&a.mem));
    let mem = procs.iter().map(|p| p.mem).sum();
    let cpu_time: i64 = mine.iter().map(|r| r.3).sum();
    let at = Instant::now();
    let cpu = prev.and_then(|p| {
        let dt = at.duration_since(p.at).as_nanos() as f64 / 100.0;
        let n = thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        (dt > 2_000_000.0).then(|| ((cpu_time - p.cpu_time).max(0) as f64 / (dt * n) * 100.0) as f32)
    });
    Stats { procs, mem, cpu, cpu_time, at }
}

/// Tiempo de CPU de `ps` («1:02.35», «1:02:03.00» o «1-02:03:04») en unidades de 100 ns.
fn cpu_time(s: &str) -> i64 {
    let (days, rest) = s.split_once('-').map_or((0.0, s), |(d, r)| (d.parse().unwrap_or(0.0), r));
    let secs = rest.split(':').fold(0.0, |acc, part| acc * 60.0 + part.parse::<f64>().unwrap_or(0.0));
    ((days * 86400.0 + secs) * 10_000_000.0) as i64
}

// ---------------------------------------------------------------- dibujo de la barra

unsafe fn fill_rect(ctx: Id, r: Rect, c: u32) {
    let (r_, g, b) = rgbf(c);
    CGContextSetRGBFillColor(ctx, r_, g, b, 1.0);
    CGContextFillRect(ctx, r);
}

unsafe fn stroke_rect(ctx: Id, r: Rect, c: u32) {
    let (r_, g, b) = rgbf(c);
    CGContextSetRGBStrokeColor(ctx, r_, g, b, 1.0);
    CGContextSetLineWidth(ctx, 1.0);
    CGContextStrokeRect(ctx, r);
}

unsafe fn fill_oval(ctx: Id, r: Rect, c: u32) {
    let (r_, g, b) = rgbf(c);
    CGContextSetRGBFillColor(ctx, r_, g, b, 1.0);
    CGContextFillEllipseInRect(ctx, r);
}

/// Rectángulo con esquinas redondeadas (`top_only`: solo las de arriba).
unsafe fn round_fill(ctx: Id, r: Rect, radius: f64, c: u32, top_only: bool) {
    let (x0, y0, x1, y1) = (r.o.x, r.o.y, r.o.x + r.s.w, r.o.y + r.s.h);
    let rb = if top_only { 0.0 } else { radius };
    let (r_, g, b) = rgbf(c);
    CGContextSetRGBFillColor(ctx, r_, g, b, 1.0);
    CGContextBeginPath(ctx);
    CGContextMoveToPoint(ctx, x0, y0 + radius);
    CGContextAddArcToPoint(ctx, x0, y0, x0 + radius, y0, radius);
    CGContextAddArcToPoint(ctx, x1, y0, x1, y0 + radius, radius);
    CGContextAddArcToPoint(ctx, x1, y1, x1 - rb, y1, rb);
    CGContextAddArcToPoint(ctx, x0, y1, x0, y1 - rb, rb);
    CGContextClosePath(ctx);
    CGContextFillPath(ctx);
}

/// × (`diagonal`) o + centrados en `r`, de brazo `arm`, con trazo fino.
unsafe fn cross(ctx: Id, r: Rect, arm: f64, c: u32, diagonal: bool) {
    let (cx, cy) = (r.o.x + r.s.w / 2.0, r.o.y + r.s.h / 2.0);
    let (r_, g, b) = rgbf(c);
    CGContextSetRGBStrokeColor(ctx, r_, g, b, 1.0);
    CGContextSetLineWidth(ctx, 1.3);
    CGContextBeginPath(ctx);
    if diagonal {
        CGContextMoveToPoint(ctx, cx - arm, cy - arm);
        CGContextAddLineToPoint(ctx, cx + arm, cy + arm);
        CGContextMoveToPoint(ctx, cx + arm, cy - arm);
        CGContextAddLineToPoint(ctx, cx - arm, cy + arm);
    } else {
        CGContextMoveToPoint(ctx, cx - arm, cy);
        CGContextAddLineToPoint(ctx, cx + arm, cy);
        CGContextMoveToPoint(ctx, cx, cy - arm);
        CGContextAddLineToPoint(ctx, cx, cy + arm);
    }
    CGContextStrokePath(ctx);
}

/// Una línea de texto de CoreText (+1: se libera con CFRelease) con el color del contexto.
unsafe fn ct_line(font: Id, s: &str) -> Id {
    let keys = [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName];
    let vals = [font, kCFBooleanTrue];
    let attrs = msg![Id; cls("NSDictionary"), "dictionaryWithObjects:forKeys:count:", vals.as_ptr(); *const Id, keys.as_ptr(); *const Id, 2usize; usize];
    let text = ns(s);
    let a = CFAttributedStringCreate(NIL, text, attrs);
    release(text);
    let l = CTLineCreateWithAttributedString(a);
    CFRelease(a);
    l
}

unsafe fn text_width(font: Id, s: &str) -> f64 {
    let l = ct_line(font, s);
    let w = CTLineGetTypographicBounds(l, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    CFRelease(l);
    w
}

/// La ▾ del menú: una V fina centrada en `r`.
unsafe fn chevron(ctx: Id, r: Rect, c: u32) {
    let (cx, cy) = (r.o.x + r.s.w / 2.0, r.o.y + r.s.h / 2.0);
    let (r_, g, b) = rgbf(c);
    CGContextSetRGBStrokeColor(ctx, r_, g, b, 1.0);
    CGContextSetLineWidth(ctx, 1.3);
    CGContextBeginPath(ctx);
    CGContextMoveToPoint(ctx, cx - 5.0, cy - 2.5);
    CGContextAddLineToPoint(ctx, cx, cy + 2.5);
    CGContextAddLineToPoint(ctx, cx + 5.0, cy - 2.5);
    CGContextStrokePath(ctx);
}

/// Texto de una línea centrado en vertical en `mid`, recortado con «…» si no cabe en `max_w`.
unsafe fn draw_text(ctx: Id, font: Id, s: &str, x: f64, mid: f64, max_w: f64, c: u32) {
    if max_w <= 4.0 {
        return;
    }
    let line = |s: &str| ct_line(font, s);
    let full = line(s);
    let (mut asc, mut desc, mut lead) = (0.0, 0.0, 0.0);
    let width = CTLineGetTypographicBounds(full, &mut asc, &mut desc, &mut lead);
    let shown = if width > max_w {
        let dots = line("…");
        let cut = CTLineCreateTruncatedLine(full, max_w, 1 /* al final */, dots);
        CFRelease(dots);
        cut
    } else {
        NIL
    };
    let (r, g, b) = rgbf(c);
    CGContextSetRGBFillColor(ctx, r, g, b, 1.0);
    CGContextSetTextPosition(ctx, x, (mid + (asc - desc) / 2.0).round());
    CTLineDraw(if shown.is_null() { full } else { shown }, ctx);
    if !shown.is_null() {
        CFRelease(shown);
    }
    CFRelease(full);
}

// ---------------------------------------------------------------- métodos de la vista

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn draw_rect(_: Id, _: Sel, _dirty: Rect) {
    unsafe {
        let gc = msg![Id; cls("NSGraphicsContext"), "currentContext"];
        let ctx = msg![Id; gc, "CGContext"];
        with_ui(|u| u.draw(ctx));
    }
}

/// Alguna shell escribió: se recoge lo nuevo de cada pestaña y se redibuja.
extern "C" fn dirty(this: Id, _: Sel) {
    let done = with_ui(|u| {
        let looking = unsafe { msg![bool; u.win, "isKeyWindow"] };
        let active = u.active;
        let mut title = false;
        for (i, t) in u.tabs.iter_mut().enumerate() {
            let focus = t.focus;
            for (pi, p) in t.panes.iter_mut().enumerate() {
                title |= p.update(looking && i == active && pi == focus) && i == active;
            }
        }
        if title {
            u.sync_title();
        }
        if u.tabs[u.active].sh.term().sync {
            // El programa está a mitad de un fotograma (2026): se pinta al terminar, o dentro
            // de 100 ms si no termina nunca.
            unsafe { msg![(); u.view, "performSelector:withObject:afterDelay:", sel("lucqaRedraw\0"); Sel, NIL; Id, 0.1f64; f64] };
            return;
        }
        if u.find.is_some() {
            u.refresh_find(false);
        }
        sistema::after_update(u);
        u.redraw();
    });
    // Estado ocupado (o sin pestañas aún): el lector no avisa otra vez hasta que se lea lo
    // suyo, así que se vuelve a intentar enseguida.
    if done.is_none() && with_ui_raw(|u| !u.tabs.is_empty()).unwrap_or(true) {
        unsafe { msg![(); this, "performSelector:withObject:afterDelay:", sel("lucqaDirty\0"); Sel, NIL; Id, 0.05f64; f64] };
    }
}

/// Cada medio segundo: los agentes que dejan de trabajar y los «ocupado» que ya se ven.
extern "C" fn tick(_: Id, _: Sel, _timer: Id) {
    with_ui(|u| {
        let looking = unsafe { msg![bool; u.win, "isKeyWindow"] };
        let active = u.active;
        let mut changed = false;
        for (i, t) in u.tabs.iter_mut().enumerate() {
            let focus = t.focus;
            for (pi, p) in t.panes.iter_mut().enumerate() {
                changed |= p.tick(looking && i == active && pi == focus);
            }
        }
        // «hace 2 min» de la lista de agentes, al día (solo la lista, cada pocos segundos).
        if u.side && u.tabs.iter().any(|t| t.panes.iter().any(|p| p.agent != Agent::No)) && paneles::side_due() {
            let h = u.bounds().s.h;
            unsafe { msg![(); u.view, "setNeedsDisplayInRect:", rect(0.0, BAR_H, u.side_w(), h - BAR_H); Rect] };
        }
        if changed {
            u.redraw();
        }
        sistema::after_update(u);
        sistema::autosave(u);
        u.tip_tick();
    });
}

/// La shell de un panel terminó (`n`: su id): se cierra el panel (o la pestaña, si era el
/// único).
extern "C" fn shell_exit(_: Id, _: Sel, n: Id) {
    let id = unsafe { msg![u64; n, "unsignedLongLongValue"] } as usize;
    with_ui(|u| u.pane_exited(id));
}

extern "C" fn key_down(_: Id, _: Sel, ev: Id) {
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    let (shift, opt, ctrl) = (flags & (1 << 17) != 0, flags & (1 << 19) != 0, flags & (1 << 18) != 0);
    let code = unsafe { msg![u16; ev, "keyCode"] };
    // ⌘⌥ + flechas: al panel de ese lado (como en iTerm2).
    if flags & (1 << 20) != 0 && opt && (123..=126).contains(&code) && !with_ui(|u| u.palette.is_some()).unwrap_or(true) {
        with_ui(|u| u.focus_dir(code));
        return;
    }
    if flags & (1 << 20) != 0 {
        // ⌘↑ / ⌘↓: al prompt anterior / siguiente (marcas OSC 133 de la shell). Lo demás
        // con ⌘ son atajos del menú (ya se trataron antes de llegar aquí).
        if code == 126 || code == 125 {
            with_ui(|u| u.jump_prompt(code == 126));
        }
        return;
    }
    // La paleta abierta, renombrando una pestaña o buscando: las teclas son para eso.
    let chars = string(unsafe { msg![Id; ev, "characters"] });
    if with_ui(|u| u.palette_key(code, &chars) || u.rename_key(code, &chars) || u.find_key(code, &chars, shift)).unwrap_or(false) {
        return;
    }
    // Mayús+RePág / Mayús+AvPág: una pantalla del historial.
    if shift && (code == 116 || code == 121) {
        with_ui(|u| {
            let page = u.tabs[u.active].sh.term().rows as i64 - 1;
            u.scroll_by(if code == 116 { page } else { -page });
        });
        return;
    }
    if ctrl && code == 48 {
        // Ctrl+Tab / Ctrl+Mayús+Tab: pestaña siguiente / anterior
        with_ui(|u| {
            let n = u.tabs.len();
            u.select(if shift { (u.active + n - 1) % n } else { (u.active + 1) % n });
        });
        return;
    }
    let app_cursor = with_ui(|u| u.tab().sh.term().app_cursor).unwrap_or(false);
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
        with_ui(|u| {
            u.tab().send(&bytes);
            u.redraw();
        });
    }
}

/// ⌘1…⌘9: ir a esa pestaña (⌘9, a la última), como en los navegadores.
extern "C" fn key_equivalent(_: Id, _: Sel, ev: Id) -> bool {
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    let chars = string(unsafe { msg![Id; ev, "charactersIgnoringModifiers"] });
    // ⌘F: buscar en lo que salió; ⌘G / ⌘⇧G: el resultado siguiente o anterior.
    if flags & (1 << 20) != 0 && chars == "f" {
        with_ui(|u| u.toggle_find());
        return true;
    }
    if flags & (1 << 20) != 0 && chars == "g" && with_ui(|u| u.find.is_some()).unwrap_or(false) {
        with_ui(|u| u.find_step(flags & (1 << 17) != 0));
        return true;
    }
    // ⌘A renombrando: elegir todo el nombre.
    if flags & (1 << 20) != 0 && chars == "a" && with_ui(|u| u.rename.as_mut().map(|r| r.all = true).is_some()).unwrap_or(false) {
        with_ui(|u| u.redraw());
        return true;
    }
    if flags & (1 << 20) != 0 && chars == "=" {
        with_ui(|u| u.set_font(u.pt + 1.0));
        return true;
    }
    let digit = chars.parse::<usize>().ok().filter(|d| (1..=9).contains(d));
    let (Some(d), true) = (digit, flags & (1 << 20) != 0 && flags & ((1 << 17) | (1 << 18) | (1 << 19)) == 0) else { return false };
    with_ui(|u| u.select(if d == 9 { u.tabs.len() - 1 } else { d - 1 }));
    true
}

extern "C" fn scroll_wheel(this: Id, _: Sel, ev: Id) {
    let (dy, precise, flags) = unsafe { (msg![f64; ev, "scrollingDeltaY"], msg![bool; ev, "hasPreciseScrollingDeltas"], msg![u64; ev, "modifierFlags"]) };
    let p = mouse_point(this, ev);
    with_ui(|u| {
        // Con la paleta abierta, la rueda mueve su lista.
        if u.palette.is_some() {
            u.palette_wheel(dy);
            return;
        }
        let ch = u.fonts.ch;
        let a = u.tab();
        a.wheel += if precise { dy } else { dy * ch * 3.0 };
        let lines = (a.wheel / ch) as i64;
        if lines == 0 {
            return;
        }
        a.wheel -= lines as f64 * ch;
        // ⌘ + rueda: tamaño de letra (como Ctrl + rueda en Windows).
        if flags & (1 << 20) != 0 {
            u.set_font(u.pt + lines.signum() as f64);
            return;
        }
        // El programa pidió el ratón: la rueda es suya (64 arriba, 65 abajo).
        if u.mouse_report(p, if lines > 0 { 64 } else { 65 }, false, flags) {
            for _ in 1..lines.unsigned_abs() {
                u.mouse_report(p, if lines > 0 { 64 } else { 65 }, false, flags);
            }
            return;
        }
        // Pantalla alternativa (less, vim…): la rueda son flechas para el programa.
        if u.tabs[u.active].sh.term().in_alt() {
            let key: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
            u.tabs[u.active].sh.pty.write(&key.repeat(lines.unsigned_abs() as usize));
            return;
        }
        u.scroll_by(lines);
    });
}

/// Pellizco en el trackpad: tamaño de letra.
extern "C" fn magnify(_: Id, _: Sel, ev: Id) {
    let m = unsafe { msg![f64; ev, "magnification"] };
    with_ui(|u| {
        u.zoom += m;
        if u.zoom.abs() >= 0.12 {
            u.set_font(u.pt + u.zoom.signum());
            u.zoom = 0.0;
        }
    });
}

fn mouse_point(this: Id, ev: Id) -> Point {
    unsafe {
        let w = msg![Point; ev, "locationInWindow"];
        msg![Point; this, "convertPoint:fromView:", w; Point, NIL; Id]
    }
}

/// Lo que un clic deja para después de soltar el estado (abre un bucle de AppKit).
enum After {
    Nothing,
    Menu(Popup),
    Zoom(Id),
    Drag(Id),
    Open(crate::links::Link),
}

extern "C" fn mouse_down(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    let (clicks, flags) = unsafe { (msg![isize; ev, "clickCount"], msg![u64; ev, "modifierFlags"]) };
    let after = with_ui(|u| {
        // La paleta abierta: un clic en una orden la ejecuta y uno fuera la cierra.
        if u.palette.is_some() {
            u.palette_click(p);
            return After::Nothing;
        }
        if p.y >= BAR_H && u.side_click(p, flags) {
            return After::Nothing;
        }
        // Una raya entre paneles: arrastrarla los redimensiona. Un clic en otro panel lo
        // deja activo.
        if p.y >= BAR_H {
            if let Some(sp) = u.sep_at(p) {
                u.sep_drag = Some((sp.path, sp.down, sp.area));
                return After::Nothing;
            }
            // Un clic en otro panel lo deja activo, y el clic sigue contando allí.
            u.focus_pane_at(p);
        }
        // Un clic fuera del recuadro del nombre lo guarda.
        if let Some(i) = u.rename.as_ref().and_then(|r| u.index_of(r.id)) {
            let f = rename_field(&u.bar(), i);
            if !(p.x >= f.o.x && p.x < f.o.x + f.s.w && p.y >= f.o.y && p.y < f.o.y + f.s.h) {
                u.end_rename(true);
            }
        }
        u.tip = None;
        u.selecting = false;
        if p.y >= BAR_H {
            if u.mouse_report(p, 0, false, flags) {
                u.mouse_btn = Some(0);
                return After::Nothing;
            }
            // ⌘+clic: abrir el enlace (URL o ruta con su línea).
            if flags & (1 << 20) != 0 {
                if let Some((_, _, link)) = u.link_at(p) {
                    return After::Open(link);
                }
            }
            let c = u.cell_at(p);
            let sel = match clicks {
                // Doble clic: la palabra (o ruta) bajo el ratón; triple: la línea entera.
                2 => {
                    // la letra que hay debajo (no el borde más cercano, como para arrastrar)
                    let under = u.screen_cell(p).map_or(c.1, |(x, _)| x);
                    u.word_at((c.0, under))
                }
                3 => Some(((c.0, 0), (c.0, u.tabs[u.active].sh.term().cols))),
                _ => Some((c, c)),
            };
            u.tab().sel = sel;
            if clicks >= 2 {
                u.sel_to_editor();
            } else {
                u.selecting = true;
            }
            u.redraw();
            return After::Nothing;
        }
        let double = clicks == 2;
        match u.bar().hit(p) {
            Some(BarHit::Tab(i)) if double => u.start_rename(i),
            Some(BarHit::Tab(i)) => {
                u.select(i);
                u.drag_tab = Some(i); // arrastrarla la mueve
            }
            Some(BarHit::Close(i)) => u.close(i),
            Some(BarHit::New) => {
                let cwd = u.tab().cwd.clone();
                u.open(&shell_argv(&[]), cwd.as_deref());
            }
            Some(BarHit::Menu) => return After::Menu(u.main_menu()),
            // Barra vacía: doble clic amplía; arrastrar mueve la ventana (es la de título).
            None if double => return After::Zoom(u.win),
            None => return After::Drag(u.win),
        }
        After::Nothing
    });
    match after {
        Some(After::Menu(m)) => popup(m),
        Some(After::Zoom(win)) => unsafe { msg![(); win, "performZoom:", NIL; Id] },
        Some(After::Drag(win)) => unsafe { msg![(); win, "performWindowDragWithEvent:", ev; Id] },
        Some(After::Open(link)) => crate::links::open(&link),
        _ => {}
    }
}

extern "C" fn mouse_dragged(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    with_ui(|u| {
        if u.sep_drag.is_some() {
            u.sep_drag_to(p);
            return;
        }
        if u.drag_tab.is_some() {
            u.drag_to(p.x);
            return;
        }
        if let Some(b) = u.mouse_btn {
            u.mouse_report(p, 32 + b, false, flags);
            return;
        }
        if !u.selecting {
            return;
        }
        let c = u.cell_at(p);
        let t = u.tab();
        if let Some((s, _)) = t.sel {
            t.sel = Some((s, c));
            u.redraw();
        }
    });
}

extern "C" fn mouse_up(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    with_ui(|u| {
        u.drag_tab = None;
        if u.sep_drag.take().is_some() {
            return;
        }
        if let Some(b) = u.mouse_btn {
            u.mouse_report(p, b, true, flags);
            u.mouse_btn = None;
            return;
        }
        if std::mem::take(&mut u.selecting) {
            u.sel_to_editor();
            let t = u.tab();
            if matches!(t.sel, Some((a, b)) if a == b) {
                t.sel = None;
            }
            u.redraw();
        }
    });
}

/// El ratón se mueve: lo de la barra se ilumina; con ⌘, el enlace de debajo; y el
/// programa que pidió todo el movimiento (1003) lo recibe.
extern "C" fn mouse_moved(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    with_ui(|u| {
        let hit = if p.y < BAR_H { u.bar().hit(p) } else { None };
        u.set_hover(hit);
        u.side_move(p);
        if p.y >= BAR_H && u.mouse_btn.is_none() {
            u.mouse_report(p, 35, false, flags);
        }
        u.update_link(p, flags);
    });
}

extern "C" fn mouse_exited(_: Id, _: Sel, _ev: Id) {
    with_ui(|u| {
        u.set_hover(None);
        if u.side_hover.take().is_some() {
            u.redraw();
        }
        if u.link.take().is_some() {
            u.redraw();
        }
    });
}

/// ⌘ se pulsa o se suelta: el enlace bajo el ratón se ilumina o se apaga.
extern "C" fn flags_changed(this: Id, _: Sel, ev: Id) {
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    let p = unsafe {
        let w = msg![Point; msg![Id; this, "window"], "mouseLocationOutsideOfEventStream"];
        msg![Point; this, "convertPoint:fromView:", w; Point, NIL; Id]
    };
    with_ui(|u| u.update_link(p, flags));
}

/// Clic central: en la barra cierra la pestaña; en el texto, para el programa que lo pida.
extern "C" fn other_mouse_down(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    with_ui(|u| {
        if p.y < BAR_H {
            if let Some(BarHit::Tab(i) | BarHit::Close(i)) = u.bar().hit(p) {
                u.close(i);
            }
            return;
        }
        u.focus_pane_at(p);
        if u.mouse_report(p, 1, false, flags) {
            u.mouse_btn = Some(1);
        }
    });
}

extern "C" fn other_mouse_up(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    with_ui(|u| {
        if u.mouse_btn == Some(1) {
            u.mouse_report(p, 1, true, flags);
            u.mouse_btn = None;
        }
    });
}

extern "C" fn right_mouse_up(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    let flags = unsafe { msg![u64; ev, "modifierFlags"] };
    with_ui(|u| {
        if u.mouse_btn == Some(2) {
            u.mouse_report(p, 2, true, flags);
            u.mouse_btn = None;
        }
    });
}

/// El texto asociado a un elemento de menú.
fn menu_data(sender: Id) -> String {
    string(unsafe { msg![Id; sender, "representedObject"] })
}

extern "C" fn ssh_host(_: Id, _: Sel, sender: Id) {
    let host = menu_data(sender);
    with_ui(|u| u.ssh_tab(&host));
}

/// Abre ~/.ssh/config en el editor de texto (lo crea vacío si aún no existe).
extern "C" fn edit_ssh(_: Id, _: Sel, _sender: Id) {
    let (dir, file) = (crate::ssh::dir(), crate::ssh::dir().join("config"));
    if !file.exists() {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(&file, "# Servidores para ▾ → Nueva pestaña SSH. Ejemplo:\n#\n# Host web\n#     HostName 203.0.113.10\n#     User ana\n");
    }
    let _ = std::process::Command::new("open").arg("-t").arg(&file).spawn();
}

extern "C" fn font_bigger(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.set_font(u.pt + 1.0));
}

extern "C" fn font_smaller(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.set_font(u.pt - 1.0));
}

extern "C" fn font_reset(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.set_font(saved_pt()));
}

/// Una opción elegida en ▾ → Opciones: se guarda y, si es de la letra, se aplica ya
/// (las de la shell valen para las pestañas nuevas, que heredan el entorno).
extern "C" fn option(_: Id, _: Sel, sender: Id) {
    let data = menu_data(sender);
    let Some((key, value)) = data.split_once('=') else { return };
    crate::opts::set(key, value);
    if key == "LUCQA_FONT" || key == "LUCQA_FONT_SIZE" {
        with_ui(|u| u.set_font(saved_pt()));
    }
    if key == "LUCQA_AGENT_LIST" {
        with_ui(|u| {
            u.side = value.trim() == "1";
            u.side_hover = None;
            u.redraw();
        });
    }
}

/// ⌘, : el menú de la ▾ (con Opciones al final), como Ctrl+, en Windows.
extern "C" fn show_menu(_: Id, _: Sel, _sender: Id) {
    if let Some(m) = with_ui(|u| u.main_menu()) {
        popup(m);
    }
}

/// Arrastrar archivos del Finder a la ventana: se aceptan (copiar).
extern "C" fn dragging_entered(_: Id, _: Sel, _info: Id) -> usize {
    1 // NSDragOperationCopy
}

/// Archivos soltados: se escriben sus rutas (entre comillas si llevan espacios), como si se
/// hubieran tecleado.
extern "C" fn perform_drag(_: Id, _: Sel, info: Id) -> bool {
    let paths = file_paths(unsafe { msg![Id; info, "draggingPasteboard"] });
    if paths.is_empty() {
        return false;
    }
    let text = quote_paths(&paths);
    with_ui(|u| {
        u.tab().send(text.as_bytes());
        u.redraw();
    });
    true
}

/// Clic derecho en una pestaña: su menú.
extern "C" fn right_mouse_down(this: Id, _: Sel, ev: Id) {
    let p = mouse_point(this, ev);
    if with_ui(|u| u.palette.is_some() || (u.side && p.x < u.side_w() && p.y >= BAR_H)).unwrap_or(true) {
        return; // la paleta o la lista de agentes: sin menú
    }
    if p.y >= BAR_H {
        // El clic derecho es del panel donde cae (copia o pega allí).
        with_ui(|u| u.focus_pane_at(p));
        let flags = unsafe { msg![u64; ev, "modifierFlags"] };
        let reported = with_ui(|u| {
            let r = u.mouse_report(p, 2, false, flags);
            if r {
                u.mouse_btn = Some(2);
            }
            r
        });
        if reported == Some(false) {
            // Como en Windows: con selección copia, sin selección pega.
            if with_ui(|u| u.tabs[u.active].sel.is_some()).unwrap_or(false) {
                copy(this, std::ptr::null(), NIL);
                with_ui(|u| u.tab().sel = None);
            } else {
                paste(this, std::ptr::null(), NIL);
            }
        }
        return;
    }
    let hit = with_ui(|u| u.bar().hit(p)).flatten();
    if let Some(BarHit::Tab(i) | BarHit::Close(i)) = hit {
        if let Some(m) = with_ui(|u| u.tab_menu(i, p)) {
            popup(m);
        }
    }
}

/// La pestaña del menú: el `tag` guarda su id (los índices cambian si mientras tanto se
/// cierra otra); su índice de ahora, si sigue abierta.
fn menu_tab(u: &Ui, sender: Id) -> Option<usize> {
    u.index_of(unsafe { msg![isize; sender, "tag"] }.max(0) as usize)
}

extern "C" fn menu_rename(_: Id, _: Sel, sender: Id) {
    with_ui(|u| {
        if let Some(i) = menu_tab(u, sender) {
            u.start_rename(i);
        }
    });
}

extern "C" fn menu_auto(_: Id, _: Sel, sender: Id) {
    with_ui(|u| {
        if let Some(i) = menu_tab(u, sender) {
            u.tabs[i].name = None;
        }
        u.sync_title();
        u.redraw();
    });
}

extern "C" fn menu_close(_: Id, _: Sel, sender: Id) {
    with_ui(|u| {
        if let Some(i) = menu_tab(u, sender) {
            u.close(i);
        }
    });
}

extern "C" fn menu_close_others(_: Id, _: Sel, sender: Id) {
    with_ui(|u| {
        let Some(keep) = menu_tab(u, sender).map(|i| u.tabs[i].id) else { return };
        while let Some(i) = u.tabs.iter().position(|t| t.id != keep) {
            u.close(i);
        }
    });
}

/// Terminar lo que quedó vivo en una pestaña (SIGTERM, como `kill` sin opciones).
extern "C" fn menu_kill_left(_: Id, _: Sel, sender: Id) {
    let left = with_ui(|u| menu_tab(u, sender).map(|i| u.leftovers(i).1).unwrap_or_default()).unwrap_or_default();
    for pid in left {
        unsafe { kill(pid as i32, 15) };
    }
}

extern "C" fn copy(_: Id, _: Sel, _sender: Id) {
    let text = with_ui(|u| {
        let t = u.tab();
        t.selection().map(|(s, e)| {
            let term = t.sh.term();
            let idx = |p: Pos| (p.0.saturating_sub(term.sb_base) as usize, p.1);
            term.text_range(idx(s), idx(e)).replace("\r\n", "\n")
        })
    })
    .flatten();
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

/// Rutas separadas por espacios, entre comillas si llevan espacios.
fn quote_paths(paths: &[String]) -> String {
    paths.iter().map(|p| if p.contains(' ') { format!("\"{p}\"") } else { p.clone() }).collect::<Vec<_>>().join(" ")
}

/// Las rutas de los archivos de un portapapeles o de lo que se suelta (Finder).
fn file_paths(pb: Id) -> Vec<String> {
    unsafe {
        let classes = msg![Id; cls("NSArray"), "arrayWithObject:", cls("NSURL"); Id];
        let key = ns("NSPasteboardURLReadingFileURLsOnlyKey");
        let yes = msg![Id; cls("NSNumber"), "numberWithBool:", true; bool];
        let opts = msg![Id; cls("NSDictionary"), "dictionaryWithObject:forKey:", yes; Id, key; Id];
        release(key);
        let urls = msg![Id; pb, "readObjectsForClasses:options:", classes; Id, opts; Id];
        if urls.is_null() {
            return Vec::new();
        }
        (0..msg![usize; urls, "count"]).map(|i| string(msg![Id; msg![Id; urls, "objectAtIndex:", i; usize], "path"])).filter(|p| !p.is_empty()).collect()
    }
}

/// Archivo nuevo para una imagen pegada: $TMPDIR/lucqa-capturas/captura-AAAAMMDD-HHMMSS.png.
/// De paso borra las de hace más de 7 días, para que la carpeta no crezca.
fn capture_path() -> Option<std::path::PathBuf> {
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
    let t = local_now();
    let base = format!("captura-{:04}{:02}{:02}-{:02}{:02}{:02}", t.year + 1900, t.mon + 1, t.mday, t.hour, t.min, t.sec);
    let mut path = dir.join(format!("{base}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base}-{n}.png"));
        n += 1;
    }
    Some(path)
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

fn local_now() -> Tm {
    extern "C" {
        fn time(t: *mut i64) -> i64;
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    unsafe {
        let now = time(std::ptr::null_mut());
        let mut tm: Tm = std::mem::zeroed();
        localtime_r(&now, &mut tm);
        tm
    }
}

/// Una imagen del portapapeles (una captura con ⌘⇧⌃4, «Copiar imagen» del navegador…)
/// guardada como PNG; devuelve su ruta.
fn paste_image(pb: Id) -> Option<String> {
    unsafe {
        let png_type = ns("public.png");
        let mut data = msg![Id; pb, "dataForType:", png_type; Id];
        release(png_type);
        if data.is_null() {
            // TIFF (lo que dejan las capturas de macOS): se convierte a PNG.
            let tiff_type = ns("public.tiff");
            let tiff = msg![Id; pb, "dataForType:", tiff_type; Id];
            release(tiff_type);
            if tiff.is_null() {
                return None;
            }
            let rep = msg![Id; cls("NSBitmapImageRep"), "imageRepWithData:", tiff; Id];
            if rep.is_null() {
                return None;
            }
            let props = msg![Id; cls("NSDictionary"), "dictionary"];
            data = msg![Id; rep, "representationUsingType:properties:", 4usize /* PNG */; usize, props; Id];
            if data.is_null() {
                return None;
            }
        }
        let bytes = std::slice::from_raw_parts(msg![*const u8; data, "bytes"], msg![usize; data, "length"]);
        let path = capture_path()?;
        fs::write(&path, bytes).ok()?;
        Some(path.display().to_string())
    }
}

/// Pega el portapapeles. Archivos copiados en el Finder: sus rutas. Texto: tal cual. Una
/// imagen: se guarda como PNG en $TMPDIR/lucqa-capturas y se pega su ruta, para dársela a
/// Claude Code, a `open`… (como en Windows).
extern "C" fn paste(_: Id, _: Sel, _sender: Id) {
    let pb = unsafe { msg![Id; cls("NSPasteboard"), "generalPasteboard"] };
    let files = file_paths(pb);
    let text = if !files.is_empty() {
        quote_paths(&files)
    } else {
        let t = string(unsafe { msg![Id; pb, "stringForType:", NSPasteboardTypeString; Id] });
        if t.is_empty() { paste_image(pb).map(|p| quote_paths(&[p])).unwrap_or_default() } else { t }
    };
    if text.is_empty() {
        return;
    }
    // Con la paleta abierta, a lo que se busca.
    if with_ui(|u| u.palette.is_some()).unwrap_or(false) {
        with_ui(|u| u.palette_insert(text.lines().next().unwrap_or("").trim()));
        return;
    }
    // Renombrando: la primera línea va al nombre.
    if with_ui(|u| u.rename.is_some()).unwrap_or(false) {
        with_ui(|u| u.rename_insert(text.lines().next().unwrap_or("").trim()));
        return;
    }
    let text = crate::vt::clean_paste(&text).replace("\r\n", "\n").replace('\r', "\n");
    with_ui(|u| {
        let t = u.tab();
        let (bracketed, editor) = {
            let term = t.sh.term();
            (term.bracketed_paste, term.line_editor)
        };
        // Al editor de lucqa, los saltos como \n: así no los toma por Enter.
        let text = if editor && !bracketed { text } else { text.replace('\n', "\r") };
        let data = if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text };
        t.send(data.as_bytes());
        u.redraw();
    });
}

extern "C" fn find(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.toggle_find());
}

extern "C" fn new_tab(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| {
        let cwd = u.tab().cwd.clone();
        u.open(&shell_argv(&[]), cwd.as_deref());
    });
}

/// ⌘W: cierra el panel activo (o la pestaña, si es el único).
extern "C" fn close_tab(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.close_pane());
}

extern "C" fn next_tab(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.select((u.active + 1) % u.tabs.len()));
}

/// ⌘⇧A: a la siguiente pestaña cuyo agente pide algo (ver `status::next_needing`).
extern "C" fn next_agent(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| {
        // Todos los paneles, por orden; el de ahora va el último.
        let all = u.all_panes();
        let states: Vec<_> = all.iter().map(|&(i, p)| (u.tabs[i].panes[p].agent, u.tabs[i].panes[p].unseen)).collect();
        let cur = all.iter().position(|&(i, p)| i == u.active && p == u.tabs[i].focus).unwrap_or(0);
        if let Some(k) = next_needing(&states, cur) {
            u.go_pane(all[k].0, all[k].1);
        }
    });
}

extern "C" fn prev_tab(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.select((u.active + u.tabs.len() - 1) % u.tabs.len()));
}

fn view_class() -> Id {
    unsafe {
        let c = objc_allocateClassPair(cls("NSView"), b"LucqaView\0".as_ptr(), 0);
        add_method(c, "drawRect:", draw_rect as *const c_void, "v@:{CGRect={CGPoint=dd}{CGSize=dd}}");
        add_method(c, "isFlipped", yes as *const c_void, "B@:");
        add_method(c, "acceptsFirstResponder", yes as *const c_void, "B@:");
        add_method(c, "acceptsFirstMouse:", yes as *const c_void, "B@:@");
        add_method(c, "keyDown:", key_down as *const c_void, "v@:@");
        add_method(c, "performKeyEquivalent:", key_equivalent as *const c_void, "B@:@");
        add_method(c, "scrollWheel:", scroll_wheel as *const c_void, "v@:@");
        add_method(c, "mouseDown:", mouse_down as *const c_void, "v@:@");
        add_method(c, "mouseDragged:", mouse_dragged as *const c_void, "v@:@");
        add_method(c, "mouseMoved:", mouse_moved as *const c_void, "v@:@");
        add_method(c, "mouseExited:", mouse_exited as *const c_void, "v@:@");
        add_method(c, "rightMouseDown:", right_mouse_down as *const c_void, "v@:@");
        add_method(c, "rightMouseUp:", right_mouse_up as *const c_void, "v@:@");
        add_method(c, "otherMouseDown:", other_mouse_down as *const c_void, "v@:@");
        add_method(c, "otherMouseUp:", other_mouse_up as *const c_void, "v@:@");
        add_method(c, "mouseUp:", mouse_up as *const c_void, "v@:@");
        add_method(c, "flagsChanged:", flags_changed as *const c_void, "v@:@");
        add_method(c, "magnifyWithEvent:", magnify as *const c_void, "v@:@");
        add_method(c, "draggingEntered:", dragging_entered as *const c_void, "Q@:@");
        add_method(c, "performDragOperation:", perform_drag as *const c_void, "B@:@");
        add_method(c, "lucqaRedraw", redraw_now as *const c_void, "v@:");
        add_method(c, "lucqaFind:", find as *const c_void, "v@:@");
        add_method(c, "lucqaSshHost:", ssh_host as *const c_void, "v@:@");
        add_method(c, "lucqaEditSsh:", edit_ssh as *const c_void, "v@:@");
        add_method(c, "lucqaFontBigger:", font_bigger as *const c_void, "v@:@");
        add_method(c, "lucqaFontSmaller:", font_smaller as *const c_void, "v@:@");
        add_method(c, "lucqaFontReset:", font_reset as *const c_void, "v@:@");
        add_method(c, "lucqaOption:", option as *const c_void, "v@:@");
        add_method(c, "lucqaShowMenu:", show_menu as *const c_void, "v@:@");
        add_method(c, "lucqaMenuRename:", menu_rename as *const c_void, "v@:@");
        add_method(c, "lucqaMenuAuto:", menu_auto as *const c_void, "v@:@");
        add_method(c, "lucqaMenuClose:", menu_close as *const c_void, "v@:@");
        add_method(c, "lucqaMenuCloseOthers:", menu_close_others as *const c_void, "v@:@");
        add_method(c, "lucqaMenuKillLeft:", menu_kill_left as *const c_void, "v@:@");
        add_method(c, "copy:", copy as *const c_void, "v@:@");
        add_method(c, "paste:", paste as *const c_void, "v@:@");
        add_method(c, "lucqaNewTab:", new_tab as *const c_void, "v@:@");
        add_method(c, "lucqaCloseTab:", close_tab as *const c_void, "v@:@");
        add_method(c, "lucqaNextTab:", next_tab as *const c_void, "v@:@");
        add_method(c, "lucqaNextAgent:", next_agent as *const c_void, "v@:@");
        add_method(c, "lucqaPrevTab:", prev_tab as *const c_void, "v@:@");
        add_method(c, "lucqaDirty", dirty as *const c_void, "v@:");
        add_method(c, "lucqaToggleSide:", paneles::toggle_side as *const c_void, "v@:@");
        add_method(c, "lucqaPalette:", paneles::toggle_palette as *const c_void, "v@:@");
        add_method(c, "lucqaSplitRight:", paneles::split_right as *const c_void, "v@:@");
        add_method(c, "lucqaSplitDown:", paneles::split_down as *const c_void, "v@:@");
        add_method(c, "lucqaRenameActive:", paneles::rename_active as *const c_void, "v@:@");
        add_method(c, "lucqaExit:", shell_exit as *const c_void, "v@:@");
        add_method(c, "lucqaTick:", tick as *const c_void, "v@:@");
        objc_registerClassPair(c);
        c
    }
}

// ---------------------------------------------------------------- delegado (app y ventana)

/// Se cierra la ventana (botón rojo o la última pestaña): mueren todas las shells.
extern "C" fn window_will_close(_: Id, _: Sel, _note: Id) {
    let tabs = with_ui_raw(|u| {
        sistema::save_session(u);
        std::mem::take(&mut u.tabs)
    })
    .unwrap_or_default();
    for p in tabs.iter().flat_map(|t| t.panes.iter()) {
        p.sh.pty.kill();
    }
}

/// Al cerrarse la ventana, se sale. En el modo Quake no: la ventana solo se esconde (y
/// AppKit lo cuenta como cerrar la última).
extern "C" fn quit_when_closed(_: Id, _: Sel, _app: Id) -> bool {
    !with_ui_raw(|u| u.quake).unwrap_or(false)
}

/// ⌘Q: se guarda la sesión antes de salir (la ventana puede no llegar a cerrarse).
extern "C" fn app_will_terminate(_: Id, _: Sel, _note: Id) {
    with_ui_raw(sistema::save_session);
}

/// La ventana gana o pierde el foco: el texto de la pestaña activa se atenúa sin foco.
extern "C" fn window_focus(_: Id, _: Sel, _note: Id) {
    with_ui(|u| {
        let focused = unsafe { msg![bool; u.win, "isKeyWindow"] };
        let t = &mut u.tabs[u.active];
        // 1004: el programa (vim, Claude Code…) quiere saber si tiene el foco.
        if t.sh.term().focus_events {
            t.sh.pty.write(if focused { b"\x1b[I" } else { b"\x1b[O" });
        }
        if focused {
            t.unseen = false;
            if t.progress.0 == 2 {
                t.progress = (0, 0); // el «falló» ya se vio
            }
        }
        u.redraw();
    });
}

/// Repintar (lo pide la salida sincronizada si el programa tarda en terminar su fotograma).
extern "C" fn redraw_now(this: Id, _: Sel) {
    unsafe { msg![(); this, "setNeedsDisplay:", true; bool] };
}

fn delegate() -> Id {
    unsafe {
        let c = objc_allocateClassPair(cls("NSObject"), b"LucqaDelegate\0".as_ptr(), 0);
        add_method(c, "applicationShouldTerminateAfterLastWindowClosed:", quit_when_closed as *const c_void, "B@:@");
        add_method(c, "windowWillClose:", window_will_close as *const c_void, "v@:@");
        add_method(c, "windowDidBecomeKey:", window_focus as *const c_void, "v@:@");
        add_method(c, "windowDidResignKey:", window_focus as *const c_void, "v@:@");
        add_method(c, "applicationDidBecomeActive:", sistema::app_active as *const c_void, "v@:@");
        add_method(c, "applicationWillTerminate:", app_will_terminate as *const c_void, "v@:@");
        objc_registerClassPair(c);
        msg![Id; msg![Id; c, "alloc"], "init"]
    }
}

/// Menú: lucqa-term (Salir), Shell (pestañas), Edición y Ventana.
fn menu(app: Id) {
    unsafe {
        let item = |title: &str, action: &str, key: &str, mods: u64| {
            let (t, k) = (ns(title), ns(key));
            let a = CString::new(action).unwrap();
            let i = msg![Id; msg![Id; cls("NSMenuItem"), "alloc"], "initWithTitle:action:keyEquivalent:", t; Id, sel_registerName(a.as_ptr() as *const u8); Sel, k; Id];
            msg![(); i, "setKeyEquivalentModifierMask:", mods; u64];
            release(t);
            release(k);
            i
        };
        const CMD: u64 = 1 << 20;
        const SHIFT: u64 = 1 << 17;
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
        let sep = || msg![Id; cls("NSMenuItem"), "separatorItem"];
        let bar = msg![Id; msg![Id; cls("NSMenu"), "alloc"], "init"];
        let menus = [
            submenu("lucqa-term", &[item("Opciones…", "lucqaShowMenu:", ",", CMD), sep(), item("Salir de lucqa-term", "terminate:", "q", CMD)]),
            submenu(
                "Shell",
                &[
                    item("Nueva pestaña", "lucqaNewTab:", "t", CMD),
                    item("Cerrar pestaña", "lucqaCloseTab:", "w", CMD),
                    sep(),
                    item("Pestaña siguiente", "lucqaNextTab:", "]", CMD | SHIFT),
                    item("Pestaña anterior", "lucqaPrevTab:", "[", CMD | SHIFT),
                    item("Ir al agente que te necesita", "lucqaNextAgent:", "a", CMD | SHIFT),
                    item("Lista de agentes", "lucqaToggleSide:", "b", CMD | SHIFT),
                    item("Paleta de órdenes", "lucqaPalette:", "p", CMD | SHIFT),
                    sep(),
                    item("Dividir a la derecha", "lucqaSplitRight:", "d", CMD),
                    item("Dividir abajo", "lucqaSplitDown:", "d", CMD | SHIFT),
                ],
            ),
            submenu("Edición", &[item("Copiar", "copy:", "c", CMD), item("Pegar", "paste:", "v", CMD), sep(), item("Buscar", "lucqaFind:", "f", CMD)]),
            submenu(
                "Visualización",
                &[
                    item("Letra más grande", "lucqaFontBigger:", "+", CMD),
                    item("Letra más pequeña", "lucqaFontSmaller:", "-", CMD),
                    item("Tamaño normal", "lucqaFontReset:", "0", CMD),
                ],
            ),
            submenu("Ventana", &[item("Minimizar", "performMiniaturize:", "m", CMD), item("Ampliar", "performZoom:", "", 0)]),
        ];
        for (holder, _) in &menus {
            msg![(); bar, "addItem:", *holder; Id];
        }
        msg![(); app, "setMainMenu:", bar; Id];
        msg![(); app, "setWindowsMenu:", menus[4].1; Id];
    }
}

// ---------------------------------------------------------------- arranque

/// El gatito de lucqa (el mismo .ico que usa Windows, con su versión de 256 px).
static APP_ICON: &[u8] = include_bytes!("../../../assets/lucqa.ico");

/// Ícono del Dock: sin paquete .app, macOS pondría el genérico «exec». Se centra con el
/// margen de los íconos de macOS (824 de 1024) para que no se vea más grande que los demás.
// ponytail: al empaquetar lucqa-term.app, un .icns en el paquete hace esto innecesario.
fn set_dock_icon(app: Id) {
    unsafe {
        let data = msg![Id; cls("NSData"), "dataWithBytes:length:", APP_ICON.as_ptr(); *const u8, APP_ICON.len(); usize];
        let src = msg![Id; msg![Id; cls("NSImage"), "alloc"], "initWithData:", data; Id];
        if src.is_null() {
            return;
        }
        let icon = msg![Id; msg![Id; cls("NSImage"), "alloc"], "initWithSize:", Size { w: 1024.0, h: 1024.0 }; Size];
        msg![(); icon, "lockFocus"];
        msg![(); src, "drawInRect:fromRect:operation:fraction:", rect(100.0, 100.0, 824.0, 824.0); Rect, Rect::default(); Rect, 2usize /* encima */; usize, 1.0f64; f64];
        msg![(); icon, "unlockFocus"];
        msg![(); app, "setApplicationIconImage:", icon; Id];
        release(icon);
        release(src);
    }
}

pub fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    prepare_env();
    // --quake: baja desde arriba con un atajo global (LUCQA_QUAKE_KEY, Ctrl+º por defecto).
    // ponytail: volver a ejecutar `lucqa-term --quake` abre otra; en Windows avisa a la primera.
    let quake = args.first().map(String::as_str) == Some("--quake");
    if quake {
        args.remove(0);
    }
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
        set_dock_icon(app);
        // Las pestañas son las nuestras: sin las de macOS (ni «Mostrar barra de pestañas»).
        msg![(); cls("NSWindow"), "setAllowsAutomaticWindowTabbing:", false; bool];

        crate::opts::load(); // ~/.lucqa_opciones al entorno (lo heredan también las shells)
        let pt = saved_pt();
        let fonts = Fonts::new(pt);
        let ui_font = CTFontCreateUIFontForLanguage(2 /* la del sistema */, 12.5, NIL);
        let ui_bold = CTFontCreateUIFontForLanguage(3 /* la del sistema, en negrita */, 12.5, NIL);
        let ui_small = CTFontCreateUIFontForLanguage(2, 11.0, NIL);
        let (w, h) = (100.0 * fonts.cw + 2.0 * PAD, 30.0 * fonts.ch + 2.0 * PAD + BAR_H);
        // titulada, cerrable, minimizable, redimensionable y con el contenido bajo la barra
        // de título: la barra de pestañas la dibujamos nosotros, con los botones encima.
        let (win_class, style, frame) = if quake {
            (sistema::quake_window_class(), 0usize /* sin borde */, sistema::quake_frame())
        } else {
            (cls("NSWindow"), 15usize | 1 << 15, rect(0.0, 0.0, w, h))
        };
        let win = msg![Id; msg![Id; win_class, "alloc"], "initWithContentRect:styleMask:backing:defer:", frame; Rect, style; usize, 2usize; usize, false; bool];
        let (w, h) = (frame.s.w, frame.s.h);
        if quake {
            msg![(); win, "setLevel:", 3isize /* flotante: encima de las demás */; isize];
            msg![(); win, "setCollectionBehavior:", 1usize | 256 /* en todos los escritorios y sobre pantalla completa */; usize];
            if let Err(e) = sistema::register_quake_key() {
                eprintln!("lucqa-term: {e}");
            }
        }
        msg![(); win, "setTitlebarAppearsTransparent:", true; bool];
        // Una barra de herramientas vacía y compacta hace la de título más alta (40 pt) con los
        // botones centrados en ella (a 20 pt), como en Safari: ahí van nuestras pestañas.
        let id = ns("lucqa");
        let tb = msg![Id; msg![Id; cls("NSToolbar"), "alloc"], "initWithIdentifier:", id; Id];
        release(id);
        if !quake {
            msg![(); win, "setToolbar:", tb; Id];
            msg![(); win, "setToolbarStyle:", 4isize /* unificada compacta */; isize];
        }
        msg![(); win, "setTitleVisibility:", 1isize /* oculto */; isize];
        msg![(); win, "setAcceptsMouseMovedEvents:", true; bool];
        let bg = msg![Id; cls("NSColor"), "colorWithSRGBRed:green:blue:alpha:", rgbf(BAR_BG).0; f64, rgbf(BAR_BG).1; f64, rgbf(BAR_BG).2; f64, 1.0f64; f64];
        msg![(); win, "setBackgroundColor:", bg; Id];
        let view = msg![Id; msg![Id; view_class(), "alloc"], "initWithFrame:", rect(0.0, 0.0, w, h); Rect];
        msg![(); win, "setContentView:", view; Id];
        let types = msg![Id; cls("NSArray"), "arrayWithObject:", NSPasteboardTypeFileURL; Id];
        msg![(); view, "registerForDraggedTypes:", types; Id];
        msg![(); win, "setDelegate:", delegate; Id];
        msg![bool; win, "makeFirstResponder:", view; Id];
        // Para saber cuándo el ratón sale de la ventana (y apagar lo iluminado de la barra).
        let opts = 0x01usize /* entra y sale */ | 0x80 /* siempre */ | 0x200 /* sigue a la vista */;
        let area = msg![Id; msg![Id; cls("NSTrackingArea"), "alloc"], "initWithRect:options:owner:userInfo:", rect(0.0, 0.0, 0.0, 0.0); Rect, opts; usize, view; Id, NIL; Id];
        msg![(); view, "addTrackingArea:", area; Id];

        UI.with(|u| {
            *u.borrow_mut() =
                Some(Ui { fonts, ui_font, icons: HashMap::new(), tabs: Vec::new(), active: 0, next_id: 0, win, view, hover: None, hover_at: Instant::now(), tip: None, rename: None, pt, selecting: false, mouse_btn: None, drag_tab: None, link: None, find: None, zoom: 0.0, tab0: if quake { 12.0 } else { TAB0 }, quake, pending: None, badge: String::new(), session_saved: false, session_sig: String::new(), session_at: Instant::now(), ui_bold, ui_small, side: env::var("LUCQA_AGENT_LIST").is_ok_and(|v| v.trim() == "1"), side_hover: None, palette: None, sep_drag: None, sep_hover: false })
        });
        // Las pestañas de la última vez (si se abre sin orden y fuera del modo Quake) o una nueva.
        let restored = !quake && args.is_empty() && with_ui_raw(sistema::restore_session).unwrap_or(false);
        if !restored && !with_ui_raw(|u| u.open(&shell_argv(&args), cwd.as_deref())).unwrap_or(false) {
            process::exit(1);
        }
        msg![Id; cls("NSTimer"), "scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:", 0.5f64; f64, view; Id, sel("lucqaTick:\0"); Sel, NIL; Id, true; bool];
        if !quake {
            msg![(); win, "center"];
        }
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
    let sh = Arc::new(Shared { id: 0, term: Mutex::new(Term::new(80, 24)), pty, dirty: AtomicBool::new(false), view: 0 });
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
            sh.pty.write(p.replace("<P>", "\n").as_bytes());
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
                ("<CTRL-Z>", "\x1a"), ("<P>", "\n"), ("<TAB>", "\t"), ("<ENTER>", "\r"), ("<UP>", "\x1b[A"),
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

    /// El tiempo de CPU de `ps` en sus tres formas, en unidades de 100 ns.
    #[test]
    fn ps_cpu_time() {
        assert_eq!(cpu_time("0:01.50"), 15_000_000);
        assert_eq!(cpu_time("1:02:03.00"), 37_230_000_000);
        assert_eq!(cpu_time("1-00:00:01"), 864_010_000_000);
    }

    /// Los procesos de esta prueba: al menos ella misma, con memoria.
    #[test]
    fn stats_of_self() {
        let st = tab_stats(std::process::id(), None);
        assert!(st.procs.iter().any(|p| p.pid == std::process::id() && p.mem > 0), "{:?}", st.summary());
    }
}

// Al final: usan las macros (`msg!`) y todo lo de arriba.
mod paneles;
mod sistema;
