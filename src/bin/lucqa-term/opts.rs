//! Opciones: lo que hay en ▾ → Opciones (Ctrl+, / ⌘,) y el archivo ~/.lucqa_opciones.
//!
//! Cada opción es una variable LUCQA_… de las de siempre. El archivo guarda solo las que no
//! están en su valor por defecto; al arrancar, la terminal las pone en su entorno, así que
//! también las hereda la shell de cada pestaña nueva (tema, íconos…) sin tocar lucqa.exe.

#[cfg(windows)]
use crate::win::*;
use std::env;
#[cfg(windows)]
use std::ffi::c_void;
use std::path::PathBuf;

/// Tamaño de letra por defecto (puntos).
#[cfg(windows)]
pub const FONT_PT: i32 = crate::app::FONT_PT;
#[cfg(not(windows))]
pub const FONT_PT: i32 = 13;

pub enum Kind {
    /// (valor guardado, texto que se ve); "" es el valor por defecto.
    Choice(Vec<(String, String)>),
    Num { min: i32, max: i32, step: i32, def: i32, unit: &'static str },
}

pub struct Opt {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub kind: Kind,
}

fn choices(list: &[(&str, &str)]) -> Kind {
    Kind::Choice(list.iter().map(|(v, t)| (v.to_string(), t.to_string())).collect())
}

impl Opt {
    pub fn value(&self) -> String {
        env::var(self.key).unwrap_or_default()
    }

    /// Lo que se ve a la derecha de la fila.
    pub fn shown(&self) -> String {
        let v = self.value();
        match &self.kind {
            Kind::Choice(list) => list.iter().find(|(k, _)| k.eq_ignore_ascii_case(&v)).map_or(v, |(_, t)| t.clone()),
            Kind::Num { def, unit, .. } => format!("{}{unit}", self.num(*def)),
        }
    }

    fn num(&self, def: i32) -> i32 {
        self.value().trim().trim_end_matches('%').trim().parse().unwrap_or(def)
    }

    /// El valor que queda al moverse `d` pasos (las listas dan la vuelta, los números no).
    #[cfg_attr(not(windows), allow(dead_code))] // el menú dibujado de Windows (flechas ← →)
    fn stepped(&self, d: i32) -> String {
        match &self.kind {
            Kind::Choice(list) => {
                let v = self.value();
                let i = list.iter().position(|(k, _)| k.eq_ignore_ascii_case(&v)).unwrap_or(0) as i32;
                list[(i + d).rem_euclid(list.len() as i32) as usize].0.clone()
            }
            &Kind::Num { min, max, step, def, .. } => {
                let n = (self.num(def) + d * step).clamp(min, max);
                if n == def { String::new() } else { n.to_string() }
            }
        }
    }
}

/// Las opciones, en el orden del menú. `n_term`: cuántas son de la terminal (el resto, de la shell).
pub fn all() -> (Vec<Opt>, usize) {
    let mut fonts = vec![("".to_string(), "Automática".to_string())];
    fonts.extend(mono_fonts().into_iter().map(|f| (f.clone(), f)));
    let font = env::var("LUCQA_FONT").unwrap_or_default();
    if !font.is_empty() && !fonts.iter().any(|(k, _)| k.eq_ignore_ascii_case(&font)) {
        fonts.push((font.clone(), font.clone())); // elegida a mano (o una variante de grosor)
    }
    let term = vec![
        Opt {
            key: "LUCQA_FONT",
            label: "Fuente",
            hint: if cfg!(windows) {
                "Las de ancho fijo instaladas (Automática: Cascadia Mono o Consolas). Se aplica al momento."
            } else {
                "Las de ancho fijo instaladas (Automática: Menlo). Se aplica al momento."
            },
            kind: Kind::Choice(fonts),
        },
        Opt {
            key: "LUCQA_FONT_SIZE",
            label: "Tamaño de letra",
            hint: if cfg!(windows) {
                "Ctrl++ y Ctrl+- lo cambian solo hasta cerrar; Ctrl+0 vuelve a este."
            } else {
                "⌘+ y ⌘- lo cambian solo hasta cerrar; ⌘0 vuelve a este."
            },
            kind: Kind::Num { min: 6, max: 40, step: 1, def: FONT_PT, unit: " pt" },
        },
        Opt {
            key: "LUCQA_QUAKE_HEIGHT",
            label: "Altura en modo Quake",
            hint: "Parte de la pantalla que ocupa lucqa-term --quake al bajar.",
            kind: Kind::Num { min: 15, max: 100, step: 5, def: 45, unit: " %" },
        },
        Opt {
            key: "LUCQA_QUAKE_KEY",
            label: "Atajo del modo Quake",
            hint: "Atajo global que baja y sube lucqa-term --quake.",
            kind: if cfg!(windows) {
                choices(&[("", "Win+º"), ("ctrl+º", "Ctrl+º"), ("ctrl+alt+t", "Ctrl+Alt+T"), ("win+f12", "Win+F12"), ("f12", "F12")])
            } else {
                choices(&[("", "Ctrl+º"), ("ctrl+alt+t", "Ctrl+⌥+T"), ("ctrl+space", "Ctrl+Espacio"), ("cmd+f12", "⌘+F12"), ("f12", "F12")])
            },
        },
        Opt {
            key: "LUCQA_PASSTHROUGH",
            label: "Salida directa (experimental)",
            hint: "Conhost deja pasar la salida sin redibujarla (Windows 11 reciente). Pestañas nuevas.",
            kind: choices(&[("", "No"), ("1", "Sí")]),
        },
        Opt {
            key: "LUCQA_RESTORE",
            label: "Al abrir, restaurar",
            hint: "Las pestañas de la última vez: carpeta, nombre y su agente (Claude Code, OpenCode) en su conversación.",
            kind: choices(&[("", "Pestañas y agentes"), ("tabs", "Solo pestañas"), ("0", "Nada")]),
        },
        Opt {
            key: "LUCQA_AGENT_LIST",
            label: "Lista de agentes",
            hint: if cfg!(windows) {
                "Una columna a la izquierda con los agentes de todas las pestañas, los que te necesitan primero (Ctrl+Mayús+B)."
            } else {
                "Una columna a la izquierda con los agentes de todas las pestañas, los que te necesitan primero (⌘⇧B)."
            },
            kind: choices(&[("", "No"), ("1", "Sí")]),
        },
        Opt {
            key: "LUCQA_AGENT_NOTIFY",
            label: "Avisar cuando un agente termina",
            hint: if cfg!(windows) {
                "Aviso de Windows si un agente de otra pestaña termina o te pide algo. Al pulsarlo, vas a esa pestaña."
            } else {
                "Aviso de macOS si un agente de otra pestaña termina o te pide algo. Al volver a lucqa-term, vas a esa pestaña."
            },
            kind: choices(&[("", "Sí"), ("0", "No")]),
        },
    ];
    // Fuera de Windows no hay conhost: la salida directa no tiene sentido.
    #[cfg(not(windows))]
    let term: Vec<Opt> = term.into_iter().filter(|o| o.key != "LUCQA_PASSTHROUGH").collect();
    let n_term = term.len();
    let shell = [
        Opt {
            key: "LUCQA_THEME",
            label: "Tema del prompt",
            hint: "Se aplica en las pestañas nuevas.",
            kind: choices(&[("", "Estelar"), ("tundra", "Tundra (powerline)"), ("clasico", "Clásico")]),
        },
        Opt {
            key: "LUCQA_ICONS",
            label: "Íconos",
            hint: "Logos junto a la carpeta y el lenguaje. Se aplica en las pestañas nuevas.",
            kind: choices(&[("", "Automático"), ("color", "En color"), ("nerd", "Nerd Font"), ("emoji", "Emoji"), ("none", "Ninguno")]),
        },
        Opt {
            key: "LUCQA_POWERLINE",
            label: "Separadores powerline",
            hint: "Las flechas entre tramos del prompt. Se aplica en las pestañas nuevas.",
            kind: choices(&[("", "Automático"), ("1", "Sí"), ("0", "No")]),
        },
        Opt {
            key: "LUCQA_NOTIFY",
            label: "Avisar si una orden tarda más de",
            hint: "Aviso al terminar las órdenes largas. Se aplica en las pestañas nuevas.",
            kind: choices(&[("3", "3 s"), ("5", "5 s"), ("", "10 s"), ("30", "30 s"), ("60", "1 min"), ("300", "5 min")]),
        },
    ];
    (term.into_iter().chain(shell).collect(), n_term)
}

// ---------------------------------------------------------------- archivo

pub fn path() -> PathBuf {
    let (var, fallback) = if cfg!(windows) { ("USERPROFILE", "C:\\") } else { ("HOME", "/") };
    PathBuf::from(env::var(var).unwrap_or_else(|_| fallback.into())).join(".lucqa_opciones")
}

/// Al arrancar: las opciones guardadas pasan al entorno (y mandan sobre las del sistema).
pub fn load() {
    let Ok(text) = std::fs::read_to_string(path()) else { return };
    for line in text.lines() {
        if let Some((k, v)) = line.trim().split_once('=') {
            let k = k.trim();
            if k.starts_with("LUCQA_") && !k.contains(char::is_whitespace) {
                env::set_var(k, v.trim());
            }
        }
    }
}

/// Guarda una opción: cambia su línea, la quita si vuelve al valor por defecto o la añade.
/// El resto del archivo (comentarios, otras variables) se respeta.
fn save(key: &str, value: &str) {
    let p = path();
    let old = std::fs::read_to_string(&p).unwrap_or_else(|_| if cfg!(windows) {
        "# Opciones de lucqa-term: las cambia ▾ → Opciones (Ctrl+, en la terminal).\n"
    } else {
        "# Opciones de lucqa-term: las cambia ▾ → Opciones (⌘, en la terminal).\n"
    }
    .into());
    let mut out = String::new();
    let mut done = false;
    for line in old.lines() {
        if line.trim().split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            if !done && !value.is_empty() {
                out.push_str(&format!("{key}={value}\n"));
            }
            done = true;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    if !done && !value.is_empty() {
        out.push_str(&format!("{key}={value}\n"));
    }
    let _ = std::fs::write(p, out);
}

/// Mueve la opción `d` pasos; devuelve su variable para aplicarla.
#[cfg_attr(not(windows), allow(dead_code))] // el menú dibujado de Windows (flechas ← →)
pub fn change(o: &Opt, d: i32) -> &'static str {
    set(o.key, &o.stepped(d));
    o.key
}

/// Vuelve la opción a su valor por defecto.
#[cfg_attr(not(windows), allow(dead_code))] // el menú dibujado de Windows (flechas ← →)
pub fn reset(o: &Opt) -> &'static str {
    set(o.key, "");
    o.key
}

/// Cambia la opción en el entorno de la terminal (lo heredan las pestañas nuevas) y en el archivo.
pub fn set(key: &str, value: &str) {
    if value.is_empty() {
        env::remove_var(key);
    } else {
        env::set_var(key, value);
    }
    save(key, value);
}

// ---------------------------------------------------------------- fuentes instaladas

/// (fuentes de ancho fijo, familias con juego de caracteres chino, japonés o coreano)
#[cfg(windows)]
type FontLists = (Vec<String>, Vec<String>);

#[cfg(windows)]
unsafe extern "system" fn on_font(lf: *const LOGFONTW, _tm: *const c_void, kind: u32, l: isize) -> i32 {
    let (mono, cjk) = &mut *(l as *mut FontLists);
    let lf = &*lf;
    let n = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(32);
    let name = String::from_utf16_lossy(&lf.lfFaceName[..n]);
    if matches!(lf.lfCharSet, 128 | 129 | 134 | 136) {
        cjk.push(name.clone());
    }
    // Sin las de mapa de bits (kind 1: se ven mal a otros tamaños), las de símbolos ni las verticales (@).
    if kind & 1 == 0 && lf.lfPitchAndFamily & 3 == 1 && lf.lfCharSet != 2 && !name.starts_with('@') && !mono.contains(&name) {
        mono.push(name);
    }
    1
}

/// Fuentes de ancho fijo instaladas, por orden alfabético. Sin las variantes de grosor
/// («Cascadia Code Light» ya es «Cascadia Code») ni las de Asia oriental (MS Gothic, SimSun…),
/// que son de ancho fijo pero no están hechas para código.
#[cfg(windows)]
pub fn mono_fonts() -> Vec<String> {
    let mut lists: FontLists = (Vec::new(), Vec::new());
    unsafe {
        let dc = GetDC(0);
        let lf = LOGFONTW { lfCharSet: 1, ..Default::default() }; // DEFAULT_CHARSET: todas
        EnumFontFamiliesExW(dc, &lf, on_font, &mut lists as *mut FontLists as isize, 0);
        ReleaseDC(0, dc);
    }
    let (mono, cjk) = lists;
    const WEIGHTS: [&str; 11] = ["Thin", "ExtraLight", "Light", "SemiLight", "Regular", "Medium", "SemiBold", "Bold", "ExtraBold", "Black", "Retina"];
    let variant = |f: &String| {
        mono.iter().any(|base| f.strip_prefix(base.as_str()).and_then(|r| r.strip_prefix(' ')).is_some_and(|w| WEIGHTS.contains(&w)))
    };
    let mut out: Vec<String> = mono.iter().filter(|f| !variant(f) && !cjk.contains(f) && !f.starts_with("SimSun")).cloned().collect();
    out.sort_by_key(|f| f.to_lowercase());
    out
}

/// macOS: las familias instaladas cuya fuente es de ancho fijo (CoreText).
#[cfg(target_os = "macos")]
pub fn mono_fonts() -> Vec<String> {
    use std::ffi::{c_void, CStr};
    type Id = *mut c_void;
    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        fn CTFontManagerCopyAvailableFontFamilyNames() -> Id;
        fn CTFontCreateWithName(name: Id, size: f64, m: *const c_void) -> Id;
        fn CTFontGetSymbolicTraits(f: Id) -> u32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFArrayGetCount(a: Id) -> isize;
        fn CFArrayGetValueAtIndex(a: Id, i: isize) -> Id;
        fn CFStringGetCString(s: Id, buf: *mut i8, len: isize, enc: u32) -> bool;
        fn CFRelease(p: Id);
    }
    let mut out = Vec::new();
    unsafe {
        let names = CTFontManagerCopyAvailableFontFamilyNames();
        for i in 0..CFArrayGetCount(names) {
            let n = CFArrayGetValueAtIndex(names, i);
            let mut buf = [0i8; 256];
            if !CFStringGetCString(n, buf.as_mut_ptr(), 256, 0x0800_0100 /* UTF-8 */) {
                continue;
            }
            let name = CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue; // las ocultas del sistema
            }
            let f = CTFontCreateWithName(n, 12.0, std::ptr::null());
            if !f.is_null() {
                if CTFontGetSymbolicTraits(f) & (1 << 10) != 0 {
                    out.push(name); // kCTFontMonoSpaceTrait
                }
                CFRelease(f);
            }
        }
        CFRelease(names);
    }
    out.sort_by_key(|f| f.to_lowercase());
    out.dedup();
    out
}
