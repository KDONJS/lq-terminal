//! Editor de línea propio, en modo crudo (sin crates, solo la API de consola):
//!
//! - resaltado mientras se escribe: la orden en verde si existe y en rojo si no,
//!   cadenas, variables, operadores y rutas que existen;
//! - sugerencia en gris con la orden más reciente del historial que empieza igual
//!   (→ o Fin la acepta, Ctrl+→ acepta una palabra), como en fish;
//! - ↑/↓ recorren el historial filtrando por lo ya escrito;
//! - Ctrl+R busca en el historial; Tab completa; Ctrl+L limpia; Ctrl+D sale;
//! - texto pegado con saltos de línea: no se ejecuta solo, se muestra y se confirma con
//!   Enter (protege de órdenes escondidas en lo que se copia de una web);
//! - Alt+E pide a la IA que explique la última orden que falló (`??`).
//!
//! Se dibuja con posiciones absolutas del búfer de la consola (lo que conhost sabe con
//! certeza) y se corrige si la consola se desplazó al escribir: así funciona igual en la
//! consola clásica y detrás de ConPTY (lucqa-term, Windows Terminal).

use crate::complete;
use crate::exec;
use crate::shell::Shell;
use crate::term::{self, Key, Line};
use crate::width::char_width;
use std::io;
use std::path::Path;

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

const SUGGEST: &str = "38;5;243";

struct Search {
    query: String,
    hit: Option<usize>, // índice en el historial
    saved: String,
}

struct Ed<'a> {
    sh: &'a Shell,
    prompt: &'a str,
    color: bool,
    buf: String,
    pos: usize,            // en bytes
    anchor: (i64, i64),    // dónde empieza la entrada en el búfer de la consola
    nav: Option<usize>,    // posición al recorrer el historial con ↑/↓
    nav_prefix: String,
    nav_saved: String,
    search: Option<Search>,
    high: u16, // primera mitad de un par sustituto
    pasted: Vec<String>, // líneas pegadas que esperan confirmación
    queued: bool,        // quedaban teclas en cola al terminar la anterior (pegado)
    finishing: bool,
    cwd: String, // carpeta actual en minúsculas, para preferir lo que se usó aquí
    plain: bool, // respuesta a una pregunta: sin resaltado ni sugerencias
    mark: Option<usize>, // otro extremo de la selección (Mayús+flechas, Ctrl+A, el ratón)
    marks: bool,         // dentro de lucqa-term: avisarle dónde está el cursor (OSC 133;L)
    undo: Vec<(String, usize)>,
    typing: bool,                        // la última edición fue escribir (se agrupa al deshacer)
    yank: Option<(usize, usize, usize)>, // Alt+.: (entrada del historial, inicio, longitud)
}

/// Lee una línea. `init`: texto inicial (una orden propuesta para revisar).
/// Varias líneas pegadas y confirmadas llegan juntas, separadas por '\n'.
pub fn read_line(prompt: &str, sh: &Shell, init: String) -> io::Result<Line> {
    read(prompt, sh, init, false)
}

/// Para preguntas (¿seguro?): sin colores de órdenes ni sugerencias del historial.
pub fn ask(prompt: &str, sh: &Shell) -> io::Result<Line> {
    read(prompt, sh, String::new(), true)
}

fn read(prompt: &str, sh: &Shell, init: String, plain: bool) -> io::Result<Line> {
    let Some(old) = term::raw_input() else {
        return Err(io::Error::other("sin consola"));
    };
    let (_, cur) = term::screen();
    let mut ed = Ed {
        sh,
        prompt,
        color: term::color(),
        pos: init.len(),
        buf: init,
        anchor: cur,
        nav: None,
        nav_prefix: String::new(),
        nav_saved: String::new(),
        search: None,
        high: 0,
        pasted: Vec::new(),
        queued: false,
        finishing: false,
        cwd: std::env::current_dir().map(|d| d.display().to_string().to_lowercase()).unwrap_or_default(),
        plain,
        mark: None,
        marks: std::env::var_os("LUCQA_TERM").is_some(),
        undo: Vec::new(),
        typing: false,
        yank: None,
    };
    ed.render(true);
    let r = ed.run();
    term::set_input_mode(old);
    r
}

impl Ed<'_> {
    fn run(&mut self) -> io::Result<Line> {
        loop {
            let k = term::read_key()?;
            // Una tecla que ya estaba en cola mientras se procesaba la anterior viene de
            // un pegado (nadie teclea tan rápido).
            let burst = self.queued;
            let t0 = std::time::Instant::now();
            for _ in 0..k.repeat {
                let before = (self.buf.clone(), self.pos);
                let yank = self.yank;
                if let Some(done) = self.key(k, burst) {
                    return Ok(done);
                }
                if self.yank == yank && !(k.alt && k.ch == '.' as u16) {
                    self.yank = None;
                }
                // Ctrl+Z deshace: se guarda el estado anterior a cada cambio (lo escrito
                // seguido cuenta como un solo cambio, como en los editores).
                let typed = !k.ctrl && !k.alt && k.ch >= 0x20 && k.ch != 0x7F && k.ch != ' ' as u16;
                if k.ch != 0x1A && self.buf != before.0 {
                    if !(typed && self.typing) {
                        self.undo.push(before);
                        if self.undo.len() > 200 {
                            self.undo.remove(0);
                        }
                    }
                    self.typing = typed;
                }
            }
            // Al pegar llegan muchas teclas juntas: se dibuja una vez al final.
            self.queued = term::key_waiting();
            if !self.queued {
                // Una sola línea pegada (con su salto final): se deja para revisar y ya.
                if self.pasted.len() == 1 && self.buf.is_empty() {
                    self.buf = self.pasted.pop().unwrap_or_default();
                    self.pos = self.buf.len();
                }
                self.render(true);
            }
            // Una tecla que tarda (resaltado, sugerencias, dibujo): se anota para saber dónde
            // se atasca la escritura. Sin el texto de la línea, que puede llevar claves.
            let d = t0.elapsed();
            if d >= std::time::Duration::from_secs(1) {
                log_wait(&format!("shell: procesar y dibujar una tecla tardó {:.1} s (línea de {} caracteres)", d.as_secs_f64(), self.buf.chars().count()));
            }
        }
    }

    fn history(&self) -> &[String] {
        &self.sh.history
    }

    /// Procesa una tecla; devuelve Some cuando la línea termina.
    fn key(&mut self, k: Key, burst: bool) -> Option<Line> {
        let ch = k.ch;
        if self.search.is_some() {
            return self.search_key(k);
        }
        // Pares sustitutos (emoji y demás fuera del plano básico).
        if (0xD800..0xDC00).contains(&ch) {
            self.high = ch;
            return None;
        }
        if (0xDC00..0xE000).contains(&ch) {
            if let Some(c) = char::decode_utf16([self.high, ch]).next().and_then(Result::ok) {
                self.insert(c);
            }
            return None;
        }
        let ctrl_only = k.ctrl && !k.alt;
        // Selección, como en un editor de texto: Mayús con flechas, Inicio o Fin.
        if k.shift && !k.alt && matches!(k.vk, VK_LEFT | VK_RIGHT | VK_HOME | VK_END) && self.pasted.is_empty() {
            let from = self.mark.unwrap_or(self.pos);
            self.pos = match k.vk {
                VK_LEFT if k.ctrl => self.word_left(self.pos),
                VK_LEFT => self.prev(self.pos).unwrap_or(0),
                VK_RIGHT if k.ctrl => self.word_right(self.pos),
                VK_RIGHT => self.next(self.pos).unwrap_or(self.buf.len()),
                VK_HOME => 0,
                _ => self.buf.len(),
            };
            self.mark = (from != self.pos).then_some(from);
            self.nav = None;
            return None;
        }
        if let Some((a, b)) = self.selection() {
            let printable = ch >= 0x20 && ch != 0x7F && !k.alt && !(ctrl_only && ch < 0x80 && k.vk != 0);
            match (k.vk, ch) {
                (VK_BACK | VK_DELETE, _) | (_, 0x08) => return self.cut(a, b, false),
                (_, 0x18) => return self.cut(a, b, true), // Ctrl+X corta
                (_, 0x03) => {
                    // Ctrl+C con selección copia (sin ella, cancela la línea)
                    term::clipboard_set(&self.buf[a..b]);
                    self.mark = None;
                    return None;
                }
                (VK_ESCAPE, _) => {
                    self.mark = None;
                    return None;
                }
                (VK_LEFT, _) if !k.ctrl => {
                    self.pos = a;
                    self.mark = None;
                    return None;
                }
                (VK_RIGHT, _) if !k.ctrl => {
                    self.pos = b;
                    self.mark = None;
                    return None;
                }
                _ if printable => {
                    self.cut(a, b, false); // lo que se escribe reemplaza la selección
                }
                // Mayús, Ctrl, Alt, Win o Bloq Mayús solos llegan como teclas: no la quitan.
                (0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0xA0..=0xA5, _) => return None,
                _ => self.mark = None,
            }
        }
        match (k.vk, ch) {
            // \n (Ctrl+Enter): un salto de línea dentro de un pegado (lucqa-term los manda
            // así). Se guarda la línea para revisarla, nunca se ejecuta.
            (_, 0x0A) => {
                self.pasted.push(std::mem::take(&mut self.buf));
                self.pos = 0;
                self.nav = None;
                self.mark = None;
                return None;
            }
            (VK_RETURN, _) | (_, 0x0D) if !ctrl_only || ch == 0x0D => {
                // En lucqa-term los pegados llegan con \n: un Enter es siempre de verdad,
                // aunque venga junto a otras teclas (al teclear mientras corría una orden o
                // con el equipo lento). En otras terminales se adivina: lo que llega de golpe
                // es un pegado.
                if !self.marks && (burst || term::key_waiting()) {
                    // Salto de línea dentro de un pegado: se guarda, no se ejecuta.
                    self.pasted.push(std::mem::take(&mut self.buf));
                    self.pos = 0;
                    self.nav = None;
                    return None;
                }
                let mut lines = self.pasted.clone();
                if !self.buf.trim().is_empty() || lines.is_empty() {
                    lines.push(self.buf.clone());
                }
                return Some(self.finish(Line::Text(lines.join("\n")), ""));
            }
            (_, 0x03) => return Some(self.finish(Line::Interrupted, "^C")),
            (_, 0x1A) => {
                // Ctrl+Z
                if let Some((b, p)) = self.undo.pop() {
                    self.mark = None;
                    self.buf = b;
                    self.pos = p.min(self.buf.len());
                    self.typing = false;
                }
            }
            (_, c) if k.alt && !k.ctrl && c == '.' as u16 => self.last_arg(),
            (0x45, _) if k.alt && !k.ctrl && self.pasted.is_empty() && !self.plain => {
                // Alt+E: explicar la última orden que falló
                self.set_buf("??".into());
                return Some(self.finish(Line::Text("??".into()), ""));
            }
            (_, 0x04) if self.buf.is_empty() => return Some(self.finish(Line::Eof, "")),
            (_, 0x04) => self.delete_right(),
            (_, 0x0C) => self.clear_screen(),
            (_, 0x12) => self.start_search(),
            (VK_TAB, _) if !k.shift => self.complete(),
            (VK_ESCAPE, _) => {
                self.pasted.clear();
                self.set_buf(String::new());
            }
            (VK_BACK, _) if self.pos == 0 && !self.pasted.is_empty() => {
                // une con la línea pegada anterior
                let prev = self.pasted.pop().unwrap_or_default();
                self.pos = prev.len();
                self.buf = prev + &self.buf;
            }
            (VK_BACK, _) if k.ctrl || ch == 0x7F => self.delete_word_left(false),
            (VK_BACK, _) | (_, 0x08) => {
                if let Some(p) = self.prev(self.pos) {
                    self.buf.drain(p..self.pos);
                    self.pos = p;
                }
                self.nav = None;
            }
            (_, 0x17) => self.delete_word_left(true), // Ctrl+W
            (_, 0x15) => {
                // Ctrl+U
                self.buf.drain(..self.pos);
                self.pos = 0;
            }
            (_, 0x0B) => self.buf.truncate(self.pos), // Ctrl+K
            (_, 0x01) => {
                // Ctrl+A: seleccionar todo (Inicio va al principio)
                self.mark = Some(0);
                self.pos = self.buf.len();
            }
            (_, 0x05) => self.end(),                  // Ctrl+E
            (VK_DELETE, _) if k.ctrl => {
                let e = self.word_right(self.pos);
                self.buf.drain(self.pos..e);
            }
            (VK_DELETE, _) => self.delete_right(),
            (VK_LEFT, _) if k.ctrl => self.pos = self.word_left(self.pos),
            (VK_LEFT, _) => self.pos = self.prev(self.pos).unwrap_or(0),
            (VK_RIGHT, _) if k.ctrl => {
                if self.pos == self.buf.len() {
                    self.accept_suggestion(true);
                } else {
                    self.pos = self.word_right(self.pos);
                }
            }
            (VK_RIGHT, _) => match self.next(self.pos) {
                Some(n) => self.pos = n,
                None => self.accept_suggestion(false),
            },
            (VK_HOME, _) => self.pos = 0,
            (VK_END, _) => self.end(),
            (VK_UP, _) => self.history_step(true),
            (VK_DOWN, _) => self.history_step(false),
            _ if ch >= 0x20 && ch != 0x7F && !(ctrl_only && ch < 0x80 && k.vk != 0) => {
                if let Some(c) = char::from_u32(ch as u32) {
                    self.insert(c);
                }
            }
            _ => {}
        }
        None
    }

    /// Selección actual (inicio, fin) en bytes, si hay.
    fn selection(&self) -> Option<(usize, usize)> {
        let m = self.mark.filter(|&m| m != self.pos && m <= self.buf.len() && self.buf.is_char_boundary(m))?;
        Some((m.min(self.pos), m.max(self.pos)))
    }

    /// Borra la selección (y la copia al portapapeles si es cortar).
    fn cut(&mut self, a: usize, b: usize, copy: bool) -> Option<Line> {
        if copy {
            term::clipboard_set(&self.buf[a..b]);
        }
        self.buf.drain(a..b);
        self.pos = a;
        self.mark = None;
        self.nav = None;
        None
    }

    fn insert(&mut self, c: char) {
        self.buf.insert(self.pos, c);
        self.pos += c.len_utf8();
        self.nav = None;
    }

    fn set_buf(&mut self, s: String) {
        self.mark = None;
        self.pos = s.len();
        self.buf = s;
        self.nav = None;
    }

    fn end(&mut self) {
        if self.pos == self.buf.len() {
            self.accept_suggestion(false);
        }
        self.pos = self.buf.len();
    }

    fn delete_right(&mut self) {
        if let Some(n) = self.next(self.pos) {
            self.buf.drain(self.pos..n);
        }
    }

    fn delete_word_left(&mut self, spaces_only: bool) {
        let p = if spaces_only {
            let t = self.buf[..self.pos].trim_end();
            t.rfind(char::is_whitespace).map_or(0, |i| i + 1)
        } else {
            self.word_left(self.pos)
        };
        self.buf.drain(p..self.pos);
        self.pos = p;
        self.nav = None;
    }

    fn prev(&self, p: usize) -> Option<usize> {
        self.buf[..p].char_indices().next_back().map(|(i, _)| i)
    }

    fn next(&self, p: usize) -> Option<usize> {
        self.buf[p..].chars().next().map(|c| p + c.len_utf8())
    }

    fn word_left(&self, p: usize) -> usize {
        let s = &self.buf[..p];
        let t = s.trim_end_matches(is_sep);
        t.rfind(is_sep).map_or(0, |i| i + 1)
    }

    fn word_right(&self, p: usize) -> usize {
        let s = &self.buf[p..];
        let skip = s.len() - s.trim_start_matches(is_sep).len();
        let rest = &s[skip..];
        p + skip + rest.find(is_sep).unwrap_or(rest.len())
    }

    // ------------------------------------------------------------ historial

    /// La orden del historial que empieza por lo escrito: primero la corrección de un
    /// error de tecleo (`gti` -> `git`), luego lo que funcionó en esta carpeta, luego lo
    /// que funcionó en cualquier sitio y por último lo más reciente. Nunca órdenes que
    /// no existían (código 127).
    /// Alt+.: inserta el último argumento de la orden anterior; repetido, de las de antes.
    fn last_arg(&mut self) {
        let n = self.history().len();
        let from = match self.yank {
            Some((i, start, len)) => {
                self.buf.drain(start..start + len);
                self.pos = start;
                i
            }
            None => n,
        };
        let found = (0..from).rev().find_map(|i| last_word(&self.history()[i]).map(|w| (i, w.to_string())));
        if let Some((i, w)) = found {
            let start = self.pos;
            self.buf.insert_str(start, &w);
            self.pos += w.len();
            self.yank = Some((i, start, w.len()));
        } else {
            self.yank = None;
        }
    }

    fn suggestion(&self) -> Option<&str> {
        if self.plain || self.mark.is_some() || self.pos != self.buf.len() || self.nav.is_some() || !self.pasted.is_empty() {
            return None;
        }
        if let Some(f) = &self.sh.fix {
            if f.len() > self.buf.len() && starts_with_ci(f, &self.buf) {
                return Some(&f[self.buf.len()..]);
            }
        }
        if self.buf.trim().is_empty() {
            return None;
        }
        let h = self.history();
        let mut best: Option<(u8, usize)> = None;
        for i in (0..h.len()).rev() {
            if !(h[i].len() > self.buf.len() && starts_with_ci(&h[i], &self.buf)) {
                continue;
            }
            let ctx = self.sh.hist_ctx.get(i);
            let code = ctx.and_then(|c| c.code);
            if code == Some(127) {
                continue;
            }
            let here = ctx.is_some_and(|c| c.dir == self.cwd);
            let rank = match (here, code) {
                (true, Some(0)) => 3,
                (_, Some(0) | None) => 2,
                (true, _) => 1,
                _ => 0,
            };
            if best.is_none_or(|(r, _)| rank > r) {
                best = Some((rank, i));
                if rank == 3 {
                    break;
                }
            }
        }
        best.map(|(_, i)| &h[i][self.buf.len()..])
    }

    fn accept_suggestion(&mut self, one_word: bool) {
        let Some(rest) = self.suggestion().map(str::to_string) else { return };
        let take = if one_word {
            let skip = rest.len() - rest.trim_start_matches(is_sep).len();
            skip + rest[skip..].find(is_sep).unwrap_or(rest.len() - skip)
        } else {
            rest.len()
        };
        self.buf.push_str(&rest[..take]);
        self.pos = self.buf.len();
    }

    fn history_step(&mut self, back: bool) {
        let n = self.history().len();
        if self.nav.is_none() {
            if !back {
                return;
            }
            self.nav_prefix = self.buf.clone();
            self.nav_saved = self.buf.clone();
        }
        let cur = self.nav.unwrap_or(n);
        let ok = |h: &String| starts_with_ci(h, &self.nav_prefix) && *h != self.buf;
        let found = if back {
            (0..cur).rev().find(|&i| ok(&self.history()[i]))
        } else {
            (cur + 1..n).find(|&i| ok(&self.history()[i]))
        };
        match found {
            Some(i) => {
                self.nav = Some(i);
                self.buf = self.history()[i].clone();
            }
            None if !back => {
                self.nav = None;
                self.buf = std::mem::take(&mut self.nav_saved);
            }
            None => {}
        }
        self.pos = self.buf.len();
    }

    // ------------------------------------------------------------ Ctrl+R

    fn start_search(&mut self) {
        let mut s = Search { query: String::new(), hit: None, saved: self.buf.clone() };
        if !self.buf.is_empty() {
            s.query = self.buf.clone();
            s.hit = find(self.history(), &s.query, self.history().len());
        }
        self.search = Some(s);
    }

    fn search_key(&mut self, k: Key) -> Option<Line> {
        let mut s = self.search.take()?;
        let n = self.history().len();
        let hit_text = |s: &Search| s.hit.map(|i| self.history()[i].clone());
        match (k.vk, k.ch) {
            (_, 0x12) => {
                // otra vez Ctrl+R: la siguiente más antigua
                if let Some(i) = s.hit {
                    if let Some(j) = find(self.history(), &s.query, i) {
                        s.hit = Some(j);
                    }
                }
            }
            (VK_RETURN, _) | (_, 0x0D) => {
                self.buf = hit_text(&s).unwrap_or(s.saved);
                self.pos = self.buf.len();
                return Some(self.finish(Line::Text(self.buf.clone()), ""));
            }
            (VK_ESCAPE, _) | (_, 0x07) | (_, 0x03) => {
                self.buf = s.saved;
                self.pos = self.buf.len();
                return None;
            }
            (VK_BACK, _) | (_, 0x08) => {
                s.query.pop();
                s.hit = if s.query.is_empty() { None } else { find(self.history(), &s.query, n) };
            }
            (VK_TAB | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_UP | VK_DOWN | VK_DELETE, _) => {
                self.buf = hit_text(&s).unwrap_or(s.saved);
                self.pos = if k.vk == VK_HOME { 0 } else { self.buf.len() };
                return None;
            }
            (_, c) if c >= 0x20 && c != 0x7F && (k.alt || !k.ctrl) => {
                if let Some(c) = char::from_u32(c as u32) {
                    s.query.push(c);
                    s.hit = find(self.history(), &s.query, n);
                }
            }
            _ => {}
        }
        self.search = Some(s);
        None
    }

    // ------------------------------------------------------------ Tab, Ctrl+L

    fn complete(&mut self) {
        let (new_before, list) = complete::complete(self.sh, &self.buf[..self.pos]);
        let after = self.buf[self.pos..].to_string();
        if !list.is_empty() {
            // Lista debajo de la entrada y prompt de nuevo, como bash.
            self.render(false);
            self.below();
            let ((w, _), _) = term::screen();
            term::out(&term::columns(&list, w as usize));
            term::out(self.prompt);
            self.anchor = term::screen().1;
        }
        self.pos = new_before.len();
        self.buf = format!("{new_before}{after}");
        self.nav = None;
    }

    fn clear_screen(&mut self) {
        let ((w, _), _) = term::screen();
        let (above, last) = term::prompt_shape(self.prompt, w);
        // El prompt empieza `last / w` filas por encima del inicio de la entrada (si es
        // más ancho que la ventana) más las líneas que lleva encima.
        let wrapped = if last > 0 && self.anchor.0 == last % w { last / w } else { 0 };
        term::clear_keep_scrollback(self.anchor.1 - wrapped - above);
        // Pantalla recién limpiada: sin la línea en blanco que separa órdenes.
        term::out(self.prompt.trim_start_matches('\n'));
        self.anchor = term::screen().1;
    }

    // ------------------------------------------------------------ dibujo

    /// Termina la línea: se dibuja sin sugerencia, se añade `tail` y se baja de línea.
    fn finish(&mut self, r: Line, tail: &str) -> Line {
        self.search = None;
        self.finishing = true;
        self.render(false);
        if !tail.is_empty() {
            let shown = self.shown().0;
            let (_, end) = self.layout(&shown, shown.len());
            term::goto(end.0, self.anchor.1 + end.1);
            term::out(&term::sgr("2", tail, self.color));
        }
        self.below();
        r
    }

    /// Cursor a la línea siguiente a la última de la entrada.
    fn below(&mut self) {
        let shown = self.shown().0;
        let (_, end) = self.layout(&shown, shown.len());
        // Fila del último carácter (si quedó justo al borde, sigue en esa fila).
        let row = if end.0 == 0 && end.1 > 0 { end.1 - 1 } else { end.1 };
        term::goto(0, self.anchor.1 + row);
        term::out("\r\n");
    }

    /// Texto visible (plano) y su versión con colores, y la posición del cursor (bytes).
    fn shown(&self) -> (String, String, usize) {
        if let Some(s) = &self.search {
            let hit = s.hit.map(|i| self.history()[i].as_str());
            let text = hit.unwrap_or(&s.saved);
            let mut colored = String::new();
            let mut cur = text.len();
            match hit.and_then(|h| find_ci(h, &s.query).map(|i| (h, i))) {
                Some((h, i)) => {
                    let j = i + s.query.len();
                    colored.push_str(&h[..i]);
                    colored.push_str(&term::sgr("1;4;33", &h[i..j], self.color));
                    colored.push_str(&h[j..]);
                    cur = j;
                }
                None => colored.push_str(text),
            }
            let status = if s.query.is_empty() || hit.is_some() {
                format!("  (buscar: {})", s.query)
            } else {
                format!("  (buscar: {} · sin resultados)", s.query)
            };
            let code = if hit.is_none() && !s.query.is_empty() { "31" } else { "2" };
            colored.push_str(&term::sgr(code, &status, self.color));
            return (format!("{text}{status}"), colored, cur);
        }
        let hl = |s: &str| if self.color && !self.plain { highlight(self.sh, s) } else { s.to_string() };
        if !self.pasted.is_empty() {
            // Texto pegado: todas las líneas, cada una resaltada, y un aviso debajo.
            let (mut plain, mut colored) = (String::new(), String::new());
            for (i, l) in self.pasted.iter().enumerate() {
                if i > 0 {
                    plain.push('\n');
                    colored.push_str("\r\n");
                }
                plain.push_str(l);
                colored.push_str(&hl(l));
            }
            // Si lo pegado acababa en salto de línea, la línea en edición está vacía: no se
            // dibuja (el cursor espera al final de la última línea pegada).
            let cur = if self.buf.is_empty() && !self.finishing {
                plain.len()
            } else {
                plain.push('\n');
                colored.push_str("\r\n");
                let c = plain.len() + self.pos;
                plain.push_str(&self.buf);
                colored.push_str(&hl(&self.buf));
                c
            };
            if !self.finishing {
                let n = self.pasted.len() + usize::from(!self.buf.trim().is_empty());
                let note = format!("⚠ {n} líneas pegadas · Enter las ejecuta · Esc cancela");
                plain.push('\n');
                plain.push_str(&note);
                colored.push_str("\r\n");
                colored.push_str(&term::sgr("33", &note, self.color));
            }
            return (plain, colored, cur);
        }
        let colored = match self.selection() {
            // La selección en vídeo inverso, encima de los colores de siempre.
            Some((a, b)) => {
                let (ca, cb) = (self.buf[..a].chars().count(), self.buf[..b].chars().count());
                if self.color && !self.plain {
                    highlight_sel(self.sh, &self.buf, Some((ca, cb)))
                } else {
                    format!("{}\x1b[7m{}\x1b[27m{}", &self.buf[..a], &self.buf[a..b], &self.buf[b..])
                }
            }
            None => hl(&self.buf),
        };
        (self.buf.clone(), colored, self.pos)
    }

    /// Posición (columna, fila relativa a la entrada) de cada punto del texto.
    /// Devuelve la del byte `at` y la del final. Columna == ancho significa "borde".
    fn layout(&self, text: &str, at: usize) -> ((i64, i64), (i64, i64)) {
        let ((w, _), _) = term::screen();
        let (mut x, mut y) = (self.anchor.0, 0i64);
        let mut cur = (x, y);
        let norm = |x: i64, y: i64| if x >= w { (0, y + 1) } else { (x, y) };
        for (i, c) in text.char_indices() {
            if i == at {
                cur = norm(x, y);
            }
            if c == '\n' {
                x = 0;
                y += 1;
                continue;
            }
            let cw = char_width(c) as i64;
            if x + cw > w {
                x = 0;
                y += 1;
            }
            x += cw;
        }
        if at >= text.len() {
            cur = norm(x, y);
        }
        (cur, norm(x, y))
    }

    fn render(&mut self, with_suggestion: bool) {
        let (plain, mut colored, cur) = self.shown();
        let mut plain_all = plain.clone();
        if with_suggestion && self.search.is_none() {
            if let Some(s) = self.suggestion() {
                colored.push_str(&term::sgr(SUGGEST, s, true));
                plain_all.push_str(s);
            }
        }
        // Borrar primero y escribir después: así no se pierde el último carácter si
        // la consola deja el cursor "pendiente de salto" en el borde.
        term::goto(self.anchor.0, self.anchor.1);
        term::out(&format!("\x1b[J{colored}"));

        // ¿Se desplazó la consola? Comparamos dónde debería estar el cursor y dónde está.
        let ((w, h), (ax, ay)) = term::screen();
        let (_, end) = self.layout(&plain_all, plain_all.len());
        let expect = if end.0 == 0 && end.1 > 0 && ax == w - 1 { end.1 - 1 } else { end.1 };
        let shift = self.anchor.1 + expect - ay;
        if shift > 0 {
            self.anchor.1 -= shift;
        }
        let (c, _) = self.layout(&plain, cur);
        let mut ty = self.anchor.1 + c.1;
        if ty >= h {
            // El cursor va a una fila que aún no existe (texto justo hasta el borde).
            term::goto(w - 1, h - 1);
            term::out("\n");
            self.anchor.1 -= ty - h + 1;
            ty = h - 1;
        }
        term::goto(c.0, ty);
        // A lucqa-term: dónde está el cursor dentro de la línea, su largo y la selección
        // (en caracteres), para que el ratón pueda seleccionar y colocar el cursor.
        if self.marks {
            if self.search.is_none() && self.pasted.is_empty() {
                let chars = |i: usize| self.buf[..i].chars().count();
                let mark = self.selection().map(|_| chars(self.mark.unwrap_or(0)).to_string()).unwrap_or_default();
                term::out(&format!("\x1b]133;L;{};{};{mark}\x07", chars(self.pos), self.buf.chars().count()));
            } else {
                term::out("\x1b]133;L\x07");
            }
        }
    }
}

/// Último argumento de una orden (lo que va tras el último espacio, sin contar comillas).
fn last_word(line: &str) -> Option<&str> {
    let (mut q, mut start) = (None, 0);
    let mut last = None;
    for (i, c) in line.char_indices() {
        match (q, c) {
            (Some(qc), _) if c == qc => q = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => q = Some(c),
            (None, c) if c.is_whitespace() => {
                if i > start {
                    last = Some(&line[start..i]);
                }
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    if start < line.len() {
        last = Some(&line[start..]);
    }
    // con una sola palabra (la orden) no hay argumento
    last.filter(|w| line.trim_start().len() > w.len())
}

fn is_sep(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\\' | '/')
}

fn starts_with_ci(h: &str, p: &str) -> bool {
    h.len() >= p.len() && h.is_char_boundary(p.len()) && h[..p.len()].eq_ignore_ascii_case(p)
}

fn find_ci(h: &str, q: &str) -> Option<usize> {
    if q.is_empty() {
        return None;
    }
    let (hl, ql) = (h.to_ascii_lowercase(), q.to_ascii_lowercase());
    hl.find(&ql)
}

/// Entrada más reciente (antes de `before`) que contiene `q`, sin repetir textos.
fn find(hist: &[String], q: &str, before: usize) -> Option<usize> {
    if q.is_empty() {
        return None;
    }
    let current = hist.get(before).map(|s| s.as_str());
    (0..before.min(hist.len())).rev().find(|&i| find_ci(&hist[i], q).is_some() && Some(hist[i].as_str()) != current)
}

// ---------------------------------------------------------------- resaltado

const OPS: &str = "|&;<>";

/// Colorea una línea de órdenes. Solo mira el sistema de archivos para saber si una
/// orden o una ruta existen (sin lanzar nada).
pub fn highlight(sh: &Shell, s: &str) -> String {
    highlight_sel(sh, s, None)
}

/// Como `highlight`, con los caracteres [a, b) seleccionados (vídeo inverso).
fn highlight_sel(sh: &Shell, s: &str, sel: Option<(usize, usize)>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut style: Vec<&'static str> = vec![""; n];
    let (mut i, mut at_cmd) = (0, true);
    while i < n {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let redirect_fd = c.is_ascii_digit() && chars.get(i + 1) == Some(&'>');
        if OPS.contains(c) || redirect_fd {
            let start = i;
            i += 1;
            while i < n && (OPS.contains(chars[i]) || (chars[i].is_ascii_digit() && chars[i - 1] == '&')) {
                i += 1;
            }
            style[start..i].fill("35");
            at_cmd = chars[start..i].iter().any(|c| "|&;".contains(*c)) && !chars[start..i].contains(&'>');
            continue;
        }
        // Una palabra (las comillas pueden llevar espacios dentro).
        let start = i;
        let mut q = None;
        while i < n {
            let c = chars[i];
            match q {
                Some(qc) if c == qc => q = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => q = Some(c),
                None if c.is_whitespace() || OPS.contains(c) => break,
                None => {}
            }
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        let bare = word.replace(['"', '\''], "");
        let assignment = at_cmd && bare.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_'));
        let base = if assignment {
            "36"
        } else if at_cmd && term::is_remote(&bare) {
            "" // en la red: comprobarla tarda segundos en cada tecla
        } else if at_cmd {
            if is_known(sh, bare.trim_start_matches('@')) {
                "32"
            } else if crate::shell::autocd_dir(&word).is_some() {
                "34" // una carpeta: entrar en ella
            } else {
                "31"
            }
        } else if (bare.starts_with('-') && bare.len() > 1) || exec::is_switch(&bare) {
            "38;5;245"
        } else if !term::is_remote(&bare) && path_exists(&bare) {
            "4"
        } else {
            ""
        };
        style[start..i].fill(base);
        // Comillas y variables dentro de la palabra.
        let mut j = start;
        while j < i {
            match chars[j] {
                '"' | '\'' => {
                    let qc = chars[j];
                    let e = (j + 1..i).find(|&k| chars[k] == qc).map_or(i, |k| k + 1);
                    style[j..e].fill("33");
                    j = e;
                }
                '$' if j + 1 < i && (chars[j + 1].is_alphanumeric() || "_{?".contains(chars[j + 1])) => {
                    let e = if chars[j + 1] == '{' {
                        (j + 2..i).find(|&k| chars[k] == '}').map_or(i, |k| k + 1)
                    } else if chars[j + 1] == '?' {
                        j + 2
                    } else {
                        (j + 1..i).find(|&k| !(chars[k].is_alphanumeric() || chars[k] == '_')).unwrap_or(i)
                    };
                    style[j..e].fill("36");
                    j = e;
                }
                '%' => match (j + 1..i).find(|&k| chars[k] == '%') {
                    Some(e) if e > j + 1 => {
                        style[j..=e].fill("36");
                        j = e + 1;
                    }
                    _ => j += 1,
                },
                _ => j += 1,
            }
        }
        if !assignment {
            at_cmd = false;
        }
    }
    // Agrupar en tramos del mismo estilo.
    let mut out = String::new();
    let mut cur = ("", false);
    for (k, c) in chars.iter().enumerate() {
        let now = (style[k], sel.is_some_and(|(a, b)| k >= a && k < b));
        if now != cur {
            out.push_str("\x1b[0m");
            if !now.0.is_empty() {
                out.push_str(&format!("\x1b[{}m", now.0));
            }
            if now.1 {
                out.push_str("\x1b[7m");
            }
            cur = now;
        }
        out.push(*c);
    }
    if cur != ("", false) {
        out.push_str("\x1b[0m");
    }
    out
}

/// Anota en ~/.lucqa_esperas.log algo que tardó (el mismo archivo que usa lucqa-term).
pub fn log_wait(msg: &str) {
    use std::io::Write;
    let path = Path::new(&crate::parse::home()).join(".lucqa_esperas.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let t = term::now();
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  lucqa  {msg}", t.year, t.month, t.day, t.hour, t.minute, t.second);
    }
}

/// ¿Existe esta orden? Internos, alias, comandos de cmd, ejecutables del PATH o rutas.
pub fn is_known(sh: &Shell, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let lower = name.to_lowercase();
    if crate::builtins::is_builtin(name)
        || sh.aliases.contains_key(&lower)
        || exec::CMD_INTERNALS.contains(&lower.as_str())
        || matches!(lower.as_str(), "time" | "rem" | "::")
    {
        return true;
    }
    if name.contains(['\\', '/', ':']) {
        return exec::resolve(name).is_some();
    }
    complete::is_command(name)
}

fn path_exists(p: &str) -> bool {
    if p.is_empty() || p.contains(['*', '?', '$', '%']) || p.len() > 260 {
        return false;
    }
    match p.strip_prefix('~') {
        Some(rest) => Path::new(&format!("{}{rest}", crate::parse::home())).exists(),
        None => Path::new(p).exists(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(s: &str) -> String {
        term::strip_ansi(s)
    }

    #[test]
    fn highlight_keeps_text() {
        let sh = Shell::default();
        for s in ["echo \"hola mundo\" | grep -i $USER > %TEMP%\\x", "a && b || c ; d 2>&1", "set X=1"] {
            assert_eq!(strip(&highlight(&sh, s)), s);
        }
    }

    #[test]
    fn highlight_roles() {
        let sh = Shell::default();
        let h = highlight(&sh, "echo 'x' | nada_que_exista_zz");
        assert!(h.contains("\x1b[32mecho"));
        assert!(h.contains("\x1b[33m'x'"));
        assert!(h.contains("\x1b[35m|"));
        assert!(h.contains("\x1b[31mnada_que_exista_zz"));
    }

    #[test]
    fn last_words() {
        assert_eq!(last_word("cp a.txt \"mi carpeta\""), Some("\"mi carpeta\""));
        assert_eq!(last_word("ls -l src "), Some("src"));
        assert_eq!(last_word("ls"), None);
    }

    #[test]
    fn search_history() {
        let h: Vec<String> = ["cargo build", "ls", "cargo test", "cargo test"].iter().map(|s| s.to_string()).collect();
        assert_eq!(find(&h, "carg", h.len()), Some(3));
        assert_eq!(find(&h, "carg", 3), Some(0)); // salta el repetido
        assert_eq!(find(&h, "zz", h.len()), None);
        assert!(starts_with_ci("Cargo build", "carg"));
    }
}
