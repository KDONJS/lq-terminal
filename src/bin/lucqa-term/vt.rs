//! Emulador VT: interpreta la salida de ConPTY (UTF-8 + secuencias de escape)
//! sobre una rejilla de celdas con historial de desplazamiento.

use crate::width::char_width;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Color {
    Default,
    Idx(u8),
    Rgb(u8, u8, u8),
}

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const UNDER: u8 = 4;
pub const INVERSE: u8 = 8;
pub const ITALIC: u8 = 16;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Attr {
    pub fg: Color,
    pub bg: Color,
    pub flags: u8,
}

impl Attr {
    pub const DEFAULT: Attr = Attr { fg: Color::Default, bg: Color::Default, flags: 0 };
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub ch: char,
    pub attr: Attr,
    pub wide: u8, // 0 normal, 1 primera mitad de un carácter ancho, 2 segunda mitad
    pub link: u16, // enlace OSC 8 (índice en Term::links + 1); cabe en el relleno: la celda sigue en 16 bytes
}

impl Cell {
    fn blank(attr: Attr) -> Cell {
        Cell { ch: ' ', attr: Attr { fg: Color::Default, bg: attr.bg, flags: 0 }, wide: 0, link: 0 }
    }

    fn is_plain_blank(&self) -> bool {
        self.ch == ' ' && self.wide == 0 && self.link == 0 && self.attr == Attr::DEFAULT
    }
}

/// Las filas que van al historial pierden los espacios del final (la mayoría de las líneas
/// son cortas): el historial ocupa varias veces menos memoria. Quien las dibuja ya admite
/// filas más cortas que la pantalla.
fn compact(mut row: Row) -> Row {
    while row.last().is_some_and(Cell::is_plain_blank) {
        row.pop();
    }
    row.shrink_to_fit();
    row
}

pub type Row = Vec<Cell>;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ground,
    Esc,
    Csi,
    Osc,
    Str,     // DCS/APC/PM/SOS: se ignoran hasta ST
    Charset, // ESC ( X: se ignora el siguiente byte
}

pub struct Term {
    pub cols: usize,
    pub rows: usize,
    pub grid: Vec<Row>,
    alt_saved: Option<(Vec<Row>, usize, usize)>,
    pub scrollback: VecDeque<Row>,
    pub sb_base: u64,   // líneas descartadas del historial (para coordenadas absolutas)
    pub sb_added: usize, // líneas nuevas en el historial desde la última vez que se miró
    max_sb: usize,
    pub cx: usize,
    pub cy: usize,
    wrap_pending: bool,
    attr: Attr,
    saved: (usize, usize, Attr),
    top: usize,
    bottom: usize,
    pub cursor_visible: bool,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub mouse: u16,         // seguimiento del ratón pedido por el programa: 0, 1000, 1002 o 1003
    pub mouse_sgr: bool,    // 1006: coordenadas en formato SGR
    pub focus_events: bool, // 1004: avisar al programa al ganar/perder el foco
    pub sync: bool,         // 2026: el programa está dibujando; no pintar hasta que termine
    pub links: Vec<String>, // enlaces OSC 8 (las celdas guardan su índice + 1)
    cur_link: u16,
    pub prompts: VecDeque<u64>, // líneas absolutas donde empieza cada prompt (OSC 133;A)
    cmd_start: Option<u64>,     // OSC 133;C: dónde empezó la salida de la orden en marcha
    last_fail: Option<(u64, u64)>, // salida (desde, hasta) de la última orden que falló
    pub cursor_style: u8,       // DECSCUSR: 0 = el de la configuración, 1-2 bloque, 3-4 subrayado, 5-6 barra
    /// Línea que se está editando en la shell (OSC 133;L): (cursor, largo, inicio de la
    /// selección), en caracteres. Con eso el ratón puede seleccionar y colocar el cursor.
    pub edit: Option<(usize, usize, Option<usize>)>,
    /// El editor de línea de lucqa está leyendo (OSC 133;L hasta 133;C): los saltos de
    /// línea de un pegado se le mandan como \n, para que no los tome por Enter.
    pub line_editor: bool,
    inter: u8,
    pub title: Option<String>,
    pub replies: Vec<u8>,
    pub cwd: Option<String>,     // carpeta de la shell (OSC 9;9 u OSC 7)
    pub progress: Option<(u8, u8)>, // OSC 9;4: (estado, %) pendiente de aplicar
    pub bell: bool,
    pub notify: Option<String>, // notificación del programa (OSC 9;texto u OSC 777;notify)
    /// Informes OSC 7501 de su estado que el programa mandó y aún no se han aplicado.
    pub reports: Vec<Report>,
    reported: bool, // algún programa mandó un 7501 desde el último prompt
    // analizador
    state: State,
    params: Vec<u16>,
    subs: Vec<bool>, // el parámetro del mismo índice va tras ':' (subparámetro del anterior)
    colon: bool,     // el último separador fue ':'
    cur: Option<u32>,
    private: u8,
    osc: Vec<u8>,
    utf8: [u8; 4],
    utf8_len: usize,
    utf8_need: usize,
}

impl Term {
    pub fn new(cols: usize, rows: usize) -> Term {
        Term {
            cols,
            rows,
            grid: vec![vec![Cell::blank(Attr::DEFAULT); cols]; rows],
            alt_saved: None,
            scrollback: VecDeque::new(),
            sb_base: 0,
            sb_added: 0,
            max_sb: 10_000,
            cx: 0,
            cy: 0,
            wrap_pending: false,
            attr: Attr::DEFAULT,
            saved: (0, 0, Attr::DEFAULT),
            top: 0,
            bottom: rows - 1,
            cursor_visible: true,
            app_cursor: false,
            bracketed_paste: false,
            mouse: 0,
            mouse_sgr: false,
            focus_events: false,
            sync: false,
            links: Vec::new(),
            cur_link: 0,
            prompts: VecDeque::new(),
            cmd_start: None,
            last_fail: None,
            cursor_style: 0,
            edit: None,
            line_editor: false,
            inter: 0,
            title: None,
            replies: Vec::new(),
            cwd: None,
            progress: None,
            bell: false,
            notify: None,
            reports: Vec::new(),
            reported: false,
            state: State::Ground,
            params: Vec::new(),
            subs: Vec::new(),
            colon: false,
            cur: None,
            private: 0,
            osc: Vec::new(),
            utf8: [0; 4],
            utf8_len: 0,
            utf8_need: 0,
        }
    }

    pub fn in_alt(&self) -> bool {
        self.alt_saved.is_some()
    }

    pub fn feed(&mut self, data: &[u8]) {
        for &b in data {
            self.byte(b);
        }
    }

    fn byte(&mut self, b: u8) {
        match self.state {
            State::Ground => self.ground(b),
            State::Esc => self.esc(b),
            State::Csi => match b {
                b'0'..=b'9' => {
                    let v = self.cur.unwrap_or(0) * 10 + (b - b'0') as u32;
                    self.cur = Some(v.min(65535));
                }
                b';' | b':' => {
                    self.push_param();
                    self.colon = b == b':';
                }
                b'<'..=b'?' => self.private = b,
                b' '..=b'/' => self.inter = b,
                0x40..=0x7E => {
                    if self.cur.is_some() || self.colon {
                        self.push_param();
                    }
                    self.state = State::Ground;
                    self.csi(b);
                }
                0x1B => self.state = State::Esc,
                0x18 | 0x1A => self.state = State::Ground,
                _ => self.control(b),
            },
            State::Osc => match b {
                0x07 => {
                    self.osc_done();
                    self.state = State::Ground;
                }
                0x1B => {
                    self.osc_done();
                    self.state = State::Esc; // ESC \ (ST): el '\' se ignora en Esc
                }
                _ if self.osc.len() < 4096 => self.osc.push(b),
                _ => {}
            },
            State::Str => match b {
                0x07 => self.state = State::Ground,
                0x1B => self.state = State::Esc,
                _ => {}
            },
            State::Charset => self.state = State::Ground,
        }
    }

    /// Cierra el parámetro que se estaba leyendo (vacío = 0).
    fn push_param(&mut self) {
        self.params.push(self.cur.take().unwrap_or(0) as u16);
        self.subs.push(self.colon);
    }

    fn ground(&mut self, b: u8) {
        if self.utf8_need > 0 {
            if b & 0xC0 == 0x80 {
                self.utf8[self.utf8_len] = b;
                self.utf8_len += 1;
                if self.utf8_len == self.utf8_need {
                    self.utf8_need = 0;
                    let c = std::str::from_utf8(&self.utf8[..self.utf8_len])
                        .ok()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('\u{FFFD}');
                    self.print(c);
                }
                return;
            }
            self.utf8_need = 0;
            self.print('\u{FFFD}');
        }
        match b {
            0x1B => self.state = State::Esc,
            0x00..=0x1F => self.control(b),
            0x20..=0x7E => self.print(b as char),
            0x7F => {}
            0xC2..=0xF4 => {
                self.utf8[0] = b;
                self.utf8_len = 1;
                self.utf8_need = if b >= 0xF0 { 4 } else if b >= 0xE0 { 3 } else { 2 };
            }
            _ => self.print('\u{FFFD}'),
        }
    }

    fn esc(&mut self, b: u8) {
        self.state = State::Ground;
        match b {
            b'[' => {
                self.state = State::Csi;
                self.params.clear();
                self.subs.clear();
                self.colon = false;
                self.cur = None;
                self.private = 0;
                self.inter = 0;
            }
            b']' => {
                self.state = State::Osc;
                self.osc.clear();
            }
            b'P' | b'X' | b'^' | b'_' => self.state = State::Str,
            b'(' | b')' | b'*' | b'+' => self.state = State::Charset,
            b'7' => self.save_cursor(),
            b'8' => self.restore_cursor(),
            b'D' => self.linefeed(),
            b'E' => {
                self.cx = 0;
                self.linefeed();
            }
            b'M' => self.reverse_index(),
            b'c' => self.reset(),
            _ => {}
        }
    }

    fn control(&mut self, b: u8) {
        match b {
            0x08 => {
                self.cx = self.cx.saturating_sub(1);
                self.wrap_pending = false;
            }
            0x09 => self.cx = ((self.cx / 8 + 1) * 8).min(self.cols - 1),
            0x0A..=0x0C => self.linefeed(),
            0x0D => {
                self.cx = 0;
                self.wrap_pending = false;
            }
            0x07 => self.bell = true,
            _ => {}
        }
    }

    fn print(&mut self, c: char) {
        let w = char_width(c);
        if w == 0 {
            return;
        }
        if self.wrap_pending {
            self.cx = 0;
            self.linefeed();
        }
        if w == 2 && self.cx + 1 >= self.cols {
            // no cabe en esta línea: pasa a la siguiente
            self.grid[self.cy][self.cx] = Cell::blank(self.attr);
            self.cx = 0;
            self.linefeed();
        }
        self.unwide(self.cx);
        let (cy, cx, attr) = (self.cy, self.cx, self.attr);
        let link = self.cur_link;
        self.grid[cy][cx] = Cell { ch: c, attr, wide: if w == 2 { 1 } else { 0 }, link };
        if w == 2 {
            self.unwide(cx + 1);
            self.grid[cy][cx + 1] = Cell { ch: ' ', attr, wide: 2, link };
        }
        self.cx += w;
        if self.cx >= self.cols {
            self.cx = self.cols - 1;
            self.wrap_pending = true;
        }
    }

    /// Si se sobrescribe media celda de un carácter ancho, se borra la otra mitad.
    fn unwide(&mut self, x: usize) {
        let row = &mut self.grid[self.cy];
        match row.get(x).map(|c| c.wide) {
            Some(2) if x > 0 => row[x - 1] = Cell::blank(row[x - 1].attr),
            Some(1) if x + 1 < row.len() => row[x + 1] = Cell::blank(row[x + 1].attr),
            _ => {}
        }
    }

    fn blank_row(&self) -> Row {
        vec![Cell::blank(self.attr); self.cols]
    }

    fn linefeed(&mut self) {
        self.wrap_pending = false;
        if self.cy == self.bottom {
            self.scroll_up(1);
        } else if self.cy + 1 < self.rows {
            self.cy += 1;
        }
    }

    fn reverse_index(&mut self) {
        if self.cy == self.top {
            self.scroll_down(1);
        } else {
            self.cy = self.cy.saturating_sub(1);
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            let row = self.grid.remove(self.top);
            let blank = self.blank_row();
            self.grid.insert(self.bottom, blank);
            if self.top == 0 && !self.in_alt() {
                self.push_history(row);
            }
        }
    }

    fn push_history(&mut self, row: Row) {
        self.scrollback.push_back(compact(row));
        self.sb_added += 1;
        if self.scrollback.len() > self.max_sb {
            self.scrollback.pop_front();
            self.sb_base += 1;
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            self.grid.remove(self.bottom);
            let blank = self.blank_row();
            self.grid.insert(self.top, blank);
        }
    }

    fn save_cursor(&mut self) {
        self.saved = (self.cx, self.cy, self.attr);
    }

    fn restore_cursor(&mut self) {
        let (x, y, a) = self.saved;
        self.cx = x.min(self.cols - 1);
        self.cy = y.min(self.rows - 1);
        self.attr = a;
        self.wrap_pending = false;
    }

    fn reset(&mut self) {
        let (c, r) = (self.cols, self.rows);
        let sb = std::mem::take(&mut self.scrollback);
        let base = self.sb_base;
        let links = std::mem::take(&mut self.links); // el historial aún los usa
        let prompts = std::mem::take(&mut self.prompts);
        *self = Term::new(c, r);
        self.links = links;
        self.prompts = prompts;
        self.scrollback = sb;
        self.sb_base = base;
    }

    fn p(&self, i: usize, def: usize) -> usize {
        match self.params.get(i) {
            Some(&v) if v != 0 => v as usize,
            _ => def,
        }
    }

    fn erase(&mut self, y: usize, from: usize, to: usize) {
        let blank = Cell::blank(self.attr);
        let row = &mut self.grid[y];
        for c in row.iter_mut().take(to.min(self.cols)).skip(from) {
            *c = blank;
        }
    }

    fn csi(&mut self, f: u8) {
        let n = self.p(0, 1);
        if f != b'm' {
            self.wrap_pending = false;
        }
        if self.inter == b' ' && f == b'q' {
            // DECSCUSR: forma del cursor (vim la cambia al escribir)
            self.cursor_style = self.params.first().copied().unwrap_or(0).min(6) as u8;
            return;
        }
        if self.inter != 0 {
            return;
        }
        if self.private == b'?' {
            if f == b'h' || f == b'l' {
                let on = f == b'h';
                for i in 0..self.params.len() {
                    match self.params[i] {
                        1 => self.app_cursor = on,
                        25 => self.cursor_visible = on,
                        47 | 1047 | 1049 => self.alt_screen(on),
                        2004 => self.bracketed_paste = on,
                        1000 | 1002 | 1003 => self.mouse = if on { self.params[i] } else { 0 },
                        1006 => self.mouse_sgr = on,
                        1004 => self.focus_events = on,
                        2026 => self.sync = on,
                        _ => {}
                    }
                }
            }
            return;
        }
        if self.private != 0 {
            return; // CSI > c, etc.
        }
        let (rows, cols) = (self.rows, self.cols);
        match f {
            b'A' => self.cy = self.cy.saturating_sub(n),
            b'B' | b'e' => self.cy = (self.cy + n).min(rows - 1),
            b'C' | b'a' => self.cx = (self.cx + n).min(cols - 1),
            b'D' => self.cx = self.cx.saturating_sub(n),
            b'E' => {
                self.cx = 0;
                self.cy = (self.cy + n).min(rows - 1);
            }
            b'F' => {
                self.cx = 0;
                self.cy = self.cy.saturating_sub(n);
            }
            b'G' | b'`' => self.cx = (n - 1).min(cols - 1),
            b'd' => self.cy = (n - 1).min(rows - 1),
            b'H' | b'f' => {
                self.cy = (self.p(0, 1) - 1).min(rows - 1);
                self.cx = (self.p(1, 1) - 1).min(cols - 1);
            }
            b'J' => match self.params.first().copied().unwrap_or(0) {
                0 => {
                    self.erase(self.cy, self.cx, cols);
                    for y in self.cy + 1..rows {
                        self.erase(y, 0, cols);
                    }
                }
                1 => {
                    for y in 0..self.cy {
                        self.erase(y, 0, cols);
                    }
                    self.erase(self.cy, 0, self.cx + 1);
                }
                2 => (0..rows).for_each(|y| self.erase(y, 0, cols)),
                3 => {
                    self.sb_base += self.scrollback.len() as u64;
                    self.scrollback.clear();
                }
                _ => {}
            },
            b'K' => match self.params.first().copied().unwrap_or(0) {
                0 => self.erase(self.cy, self.cx, cols),
                1 => self.erase(self.cy, 0, self.cx + 1),
                2 => self.erase(self.cy, 0, cols),
                _ => {}
            },
            b'L' if (self.top..=self.bottom).contains(&self.cy) => {
                for _ in 0..n.min(self.bottom - self.cy + 1) {
                    self.grid.remove(self.bottom);
                    let blank = self.blank_row();
                    self.grid.insert(self.cy, blank);
                }
            }
            b'M' if (self.top..=self.bottom).contains(&self.cy) => {
                for _ in 0..n.min(self.bottom - self.cy + 1) {
                    self.grid.remove(self.cy);
                    let blank = self.blank_row();
                    self.grid.insert(self.bottom, blank);
                }
            }
            b'@' => {
                let blank = Cell::blank(self.attr);
                let row = &mut self.grid[self.cy];
                for _ in 0..n.min(cols - self.cx) {
                    row.insert(self.cx, blank);
                }
                row.truncate(cols);
            }
            b'P' => {
                let blank = Cell::blank(self.attr);
                let row = &mut self.grid[self.cy];
                for _ in 0..n.min(cols - self.cx) {
                    row.remove(self.cx);
                    row.push(blank);
                }
            }
            b'X' => self.erase(self.cy, self.cx, self.cx + n),
            b'S' => self.scroll_up(n),
            b'T' => self.scroll_down(n),
            b'm' => self.sgr(),
            b'r' => {
                let top = self.p(0, 1) - 1;
                let bottom = (self.p(1, rows) - 1).min(rows - 1);
                if top < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    self.cx = 0;
                    self.cy = 0;
                }
            }
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            b'n' => match self.params.first() {
                Some(6) => {
                    let r = format!("\x1b[{};{}R", self.cy + 1, self.cx + 1);
                    self.replies.extend_from_slice(r.as_bytes());
                }
                Some(5) => self.replies.extend_from_slice(b"\x1b[0n"),
                _ => {}
            },
            b'c' => self.replies.extend_from_slice(b"\x1b[?1;0c"),
            _ => {}
        }
    }

    fn sgr(&mut self) {
        if self.params.is_empty() {
            self.attr = Attr::DEFAULT;
            return;
        }
        let (p, subs) = (self.params.clone(), self.subs.clone());
        let mut i = 0;
        while i < p.len() {
            // Un grupo: el parámetro y sus subparámetros (`38:2::r:g:b`, `4:3`).
            let mut j = i + 1;
            while j < p.len() && subs[j] {
                j += 1;
            }
            let sub = &p[i + 1..j];
            let mut next = j;
            match p[i] {
                0 => self.attr = Attr::DEFAULT,
                1 => self.attr.flags |= BOLD,
                2 => self.attr.flags |= DIM,
                3 => self.attr.flags |= ITALIC,
                // 4:0 quita el subrayado; 4:1..4:5 son sus estilos (recto, doble, ondulado…)
                4 if sub.first() == Some(&0) => self.attr.flags &= !UNDER,
                4 | 21 => self.attr.flags |= UNDER,
                7 => self.attr.flags |= INVERSE,
                22 => self.attr.flags &= !(BOLD | DIM),
                23 => self.attr.flags &= !ITALIC,
                24 => self.attr.flags &= !UNDER,
                27 => self.attr.flags &= !INVERSE,
                v @ 30..=37 => self.attr.fg = Color::Idx((v - 30) as u8),
                v @ 40..=47 => self.attr.bg = Color::Idx((v - 40) as u8),
                v @ 90..=97 => self.attr.fg = Color::Idx((v - 90 + 8) as u8),
                v @ 100..=107 => self.attr.bg = Color::Idx((v - 100 + 8) as u8),
                39 => self.attr.fg = Color::Default,
                49 => self.attr.bg = Color::Default,
                // 38 letra, 48 fondo, 58 color del subrayado (se lee y se ignora):
                // 38;5;n y 38;2;r;g;b, o con ':' 38:5:n, 38:2:r:g:b y 38:2::r:g:b
                which @ (38 | 48 | 58) => {
                    let c = if !sub.is_empty() {
                        match sub {
                            [5, n, ..] => Some(Color::Idx(*n as u8)),
                            [2, _, r, g, b, ..] | [2, r, g, b] => Some(Color::Rgb(*r as u8, *g as u8, *b as u8)),
                            _ => None,
                        }
                    } else {
                        match p.get(i + 1) {
                            Some(5) => {
                                next = (i + 3).min(p.len());
                                p.get(i + 2).map(|&v| Color::Idx(v as u8))
                            }
                            Some(2) => {
                                next = (i + 5).min(p.len());
                                match (p.get(i + 2), p.get(i + 3), p.get(i + 4)) {
                                    (Some(&r), Some(&g), Some(&b)) => Some(Color::Rgb(r as u8, g as u8, b as u8)),
                                    _ => None,
                                }
                            }
                            _ => None,
                        }
                    };
                    match (which, c) {
                        (38, Some(c)) => self.attr.fg = c,
                        (48, Some(c)) => self.attr.bg = c,
                        _ => {}
                    }
                }
                _ => {}
            }
            i = next;
        }
    }

    fn alt_screen(&mut self, on: bool) {
        if on && self.alt_saved.is_none() {
            let blank = vec![vec![Cell::blank(Attr::DEFAULT); self.cols]; self.rows];
            let main = std::mem::replace(&mut self.grid, blank);
            self.alt_saved = Some((main, self.cx, self.cy));
        } else if !on {
            if let Some((main, x, y)) = self.alt_saved.take() {
                self.grid = main;
                self.cx = x.min(self.cols - 1);
                self.cy = y.min(self.rows - 1);
            }
        }
    }

    fn osc_done(&mut self) {
        let s = String::from_utf8_lossy(&self.osc).into_owned();
        let Some((code, text)) = s.split_once(';') else { return };
        if let Some(n) = notification(code, text) {
            self.notify = Some(n);
        }
        match code {
            "0" | "2" => self.title = Some(text.to_string()),
            // Integración con la shell: A = empieza un prompt, C = empieza la salida de una
            // orden, D;código = terminó; X;archivo = (lucqa) escribir ahí la salida de la
            // última orden que falló, para `??`.
            "133" => {
                let here = self.sb_base + (self.scrollback.len() + self.cy) as u64;
                let mut it = text.splitn(2, ';');
                match it.next() {
                    Some("L") => {
                        self.line_editor = true;
                        let n: Vec<Option<usize>> = it.next().unwrap_or("").split(';').map(|x| x.parse().ok()).collect();
                        self.edit = match n.as_slice() {
                            [Some(pos), Some(len)] => Some((*pos, *len, None)),
                            [Some(pos), Some(len), mark] => Some((*pos, *len, *mark)),
                            _ => None,
                        };
                        // Cualquier programa puede mandarlo: con números absurdos, clic
                        // en la línea reservaría memoria sin fin y la terminal se caería.
                        if self.edit.is_some_and(|(p, l, m)| p > l || l > 100_000 || m.is_some_and(|m| m > l)) {
                            self.edit = None;
                        }
                    }
                    Some("A") if !self.in_alt() => {
                        self.edit = None;
                        self.line_editor = false;
                        // Vuelve el prompt: el programa que informaba de su estado ya salió
                        // (aunque no lo dijera), y la pestaña vuelve a lo que se ve en el título.
                        if std::mem::take(&mut self.reported) {
                            self.push_report(Report { state: "clear", ..Report::default() });
                        }
                        if self.prompts.back() != Some(&here) {
                            self.prompts.push_back(here);
                        }
                        while self.prompts.len() > 2000 || self.prompts.front().is_some_and(|&p| p < self.sb_base) {
                            self.prompts.pop_front();
                        }
                    }
                    Some("C") => {
                        self.edit = None;
                        self.line_editor = false;
                        self.cmd_start = Some(here);
                    }
                    Some("D") => {
                        let code = it.next().and_then(|c| c.parse::<i64>().ok()).unwrap_or(0);
                        if let Some(start) = self.cmd_start.take() {
                            if code != 0 {
                                self.last_fail = Some((start, here));
                            }
                        }
                    }
                    Some("X") => {
                        // Lo puede mandar cualquier texto que se muestre (un `cat`, un
                        // servidor SSH): solo se escribe el temporal que pide la shell, y
                        // nuevo, nunca encima de otro archivo.
                        // Se escribe aparte y se renombra: la shell nunca lo lee a medias.
                        if let Some(path) = it.next().filter(|p| fail_file_ok(p)) {
                            use std::io::Write;
                            let part = format!("{path}.part");
                            let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&part);
                            if let Ok(mut f) = file {
                                let ok = f.write_all(self.fail_text().as_bytes()).is_ok();
                                drop(f);
                                if !(ok && !std::path::Path::new(path).exists() && std::fs::rename(&part, path).is_ok()) {
                                    let _ = std::fs::remove_file(&part);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            // OSC 8 ; parámetros ; URI  — enlace en el texto que sigue (URI vacía: fin)
            "8" => {
                let uri = text.split_once(';').map_or("", |(_, u)| u);
                self.cur_link = if uri.is_empty() || uri.len() > 2048 {
                    0
                } else if let Some(i) = self.links.iter().rposition(|l| l == uri) {
                    (i + 1) as u16
                } else if self.links.len() < 4000 {
                    self.links.push(uri.to_string());
                    self.links.len() as u16
                } else {
                    0
                };
            }
            // El estado que el propio programa dice (Program Status Protocol de herdr).
            "7501" => {
                if let Some(r) = status_report(text) {
                    self.reported = true;
                    self.push_report(r);
                }
            }
            // ConEmu / Windows Terminal: 9;9;"carpeta"  y  9;4;estado;progreso
            "9" => {
                if let Some(dir) = text.strip_prefix("9;") {
                    self.cwd = Some(dir.trim_matches('"').to_string());
                } else if let Some(p) = text.strip_prefix("4;") {
                    let mut it = p.split(';').map(|x| x.parse::<u8>().unwrap_or(0));
                    let st = it.next().unwrap_or(0);
                    self.progress = Some((st, it.next().unwrap_or(0).min(100)));
                }
            }
            // OSC 7: file://equipo/C:/carpeta
            "7" => {
                if let Some(rest) = text.strip_prefix("file://") {
                    let path = rest.find('/').map_or("", |i| &rest[i..]);
                    let path = path.trim_start_matches('/').replace("%20", " ").replace('/', "\\");
                    if !path.is_empty() {
                        self.cwd = Some(path);
                    }
                }
            }
            _ => {}
        }
    }

    /// Unos pocos pendientes bastan (se aplican en cuanto la ventana se entera); un programa
    /// que mande miles entre dos lecturas no hace crecer la memoria.
    fn push_report(&mut self, r: Report) {
        if self.reports.len() >= 32 {
            self.reports.remove(0);
        }
        self.reports.push(r);
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        if cols == self.cols && rows == self.rows {
            return;
        }
        let fit = |g: &mut Vec<Row>| {
            for r in g.iter_mut() {
                r.resize(cols, Cell::blank(Attr::DEFAULT));
            }
        };
        fit(&mut self.grid);
        let mut to_history = Vec::new();
        if rows < self.rows {
            let mut cy = self.cy;
            let top = shrink(&mut self.grid, &mut cy, rows);
            self.cy = cy;
            if !self.in_alt() {
                to_history = top;
            }
        } else {
            for _ in self.rows..rows {
                self.grid.push(vec![Cell::blank(Attr::DEFAULT); cols]);
            }
        }
        // Con vim o similar abiertos, la pantalla de la shell espera guardada: se encoge
        // igual (lo de arriba al historial), sin perder el prompt de abajo.
        if let Some((g, _, y)) = &mut self.alt_saved {
            fit(g);
            if rows < g.len() {
                to_history = shrink(g, y, rows);
            } else {
                g.resize(rows, vec![Cell::blank(Attr::DEFAULT); cols]);
            }
        }
        for row in to_history {
            self.push_history(row);
        }
        self.cols = cols;
        self.rows = rows;
        self.top = 0;
        self.bottom = rows - 1;
        self.cx = self.cx.min(cols - 1);
        self.cy = self.cy.min(rows - 1);
        self.wrap_pending = false;
    }

    /// Teclas que llevan el cursor de la línea en edición a la selección del ratón [a, b)
    /// (posiciones absolutas) y la seleccionan allí; con a == b solo mueven el cursor.
    /// None si no se está editando o si la selección no cae en la línea de la orden.
    #[cfg_attr(not(windows), allow(dead_code))] // clic para mover el cursor: aún solo en Windows
    pub fn edit_keys(&self, a: (u64, usize), b: (u64, usize)) -> Option<String> {
        let (pos, len, mark) = self.edit?;
        if self.in_alt() || self.cols < 2 {
            return None;
        }
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let wide = |r: usize, c: usize| self.line(r).and_then(|row| row.get(c)).map_or(0, |cell| cell.wide);
        // Inicio de la línea: desde el cursor, `pos` caracteres hacia atrás.
        let (mut r, mut c) = (self.scrollback.len() + self.cy, self.cx);
        for _ in 0..pos {
            if c == 0 {
                r = r.checked_sub(1)?;
                c = self.cols - 1;
            } else {
                c -= 1;
            }
            if c > 0 && wide(r, c) == 2 {
                c -= 1;
            }
        }
        // Celda de cada carácter (y la del final).
        let mut cells = Vec::with_capacity(len + 1);
        for _ in 0..len {
            cells.push((self.sb_base + r as u64, c));
            c += if wide(r, c) == 1 { 2 } else { 1 };
            if c >= self.cols {
                (r, c) = (r + 1, 0);
            }
        }
        cells.push((self.sb_base + r as u64, c));
        let (first, last) = (cells[0], cells[len]);
        if a < first || a.0 > last.0 || b.0 > last.0 {
            return None;
        }
        let index = |p: (u64, usize)| cells.iter().position(|&x| x >= p).unwrap_or(len);
        let (s, e) = (index(a), index(b));
        let mut keys = String::new();
        let mut cur = pos;
        if let Some(m) = mark {
            keys.push_str("\x1b[D"); // con selección, ← la quita y deja el cursor a su inicio
            cur = cur.min(m);
        }
        let step = if s < cur { "\x1b[D" } else { "\x1b[C" };
        keys.push_str(&step.repeat(s.abs_diff(cur)));
        keys.push_str(&"\x1b[1;2C".repeat(e - s)); // Mayús+→
        Some(keys)
    }

    /// Texto de la salida de la última orden que falló (hasta 300 líneas, las últimas).
    fn fail_text(&self) -> String {
        let Some((a, b)) = self.last_fail else { return String::new() };
        let total = self.scrollback.len() + self.rows;
        let to = (b.saturating_sub(self.sb_base) as usize).min(total);
        let from = (a.max(self.sb_base) - self.sb_base) as usize;
        let from = from.max(to.saturating_sub(300));
        if from >= to {
            return String::new();
        }
        self.text_range((from, 0), (to - 1, self.cols))
    }

    /// Fila absoluta (historial + pantalla) por índice.
    pub fn line(&self, abs: usize) -> Option<&Row> {
        let sb = self.scrollback.len();
        if abs < sb {
            self.scrollback.get(abs)
        } else {
            self.grid.get(abs - sb)
        }
    }

    /// Texto de la pantalla y el historial (para el modo de prueba y para copiar).
    pub fn text_range(&self, from: (usize, usize), to: (usize, usize)) -> String {
        let mut out = String::new();
        for y in from.0..=to.0 {
            let Some(row) = self.line(y) else { break };
            let a = if y == from.0 { from.1 } else { 0 };
            let b = if y == to.0 { to.1.min(row.len()) } else { row.len() };
            let s: String = row.iter().take(b).skip(a).filter(|c| c.wide != 2).map(|c| c.ch).collect();
            out.push_str(s.trim_end());
            if y != to.0 {
                out.push_str("\r\n");
            }
        }
        out
    }
}

/// Encoge una pantalla a `rows` filas: primero se quitan las de debajo del cursor; si no
/// basta, las de arriba, que se devuelven (para el historial).
fn shrink(g: &mut Vec<Row>, cy: &mut usize, rows: usize) -> Vec<Row> {
    let mut excess = g.len().saturating_sub(rows);
    while excess > 0 && g.len() - 1 > *cy {
        g.pop();
        excess -= 1;
    }
    *cy = cy.saturating_sub(excess);
    g.drain(..excess).collect()
}

/// ¿Es el archivo en el que la shell pide la salida de la orden que falló (OSC 133;X)?
/// Solo `lucqa-salida-<número>.txt` en la carpeta temporal.
fn fail_file_ok(path: &str) -> bool {
    let p = std::path::Path::new(path);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let num = name.strip_prefix("lucqa-salida-").and_then(|r| r.strip_suffix(".txt")).unwrap_or("");
    let tmp = std::env::temp_dir();
    let same_dir = |a: &std::path::Path, b: &std::path::Path| {
        let norm = |x: &std::path::Path| x.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
        norm(a) == norm(b)
    };
    !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) && p.parent().is_some_and(|d| same_dir(d, &tmp)) && !path.contains("..")
}

/// Texto pegado sin caracteres de control (salvo tabulador y saltos de línea): uno que
/// lleve `ESC [201~` podría cerrar el pegado antes de tiempo y ejecutar lo que sigue.
pub fn clean_paste(s: &str) -> String {
    s.chars().filter(|&c| matches!(c, '\t' | '\r' | '\n') || !c.is_control()).collect()
}

/// Un informe OSC 7501 (el «Program Status Protocol» de herdr: https://herdr.dev/core/):
/// `ESC ] 7501 ; state=…:id=…:kind=…:progress=N:app=…:title=<base64>:msg=<base64> ESC \`.
/// Solo `state` es obligatorio; `id` vacío es el registro principal del programa (los demás
/// son registros hijos: un diálogo de confianza al arrancar, un subagente…).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// idle, working, done, blocked, error o clear (olvidar el registro).
    pub state: &'static str,
    pub id: String,
    /// permission, question o auth: qué pide, si está bloqueado y lo dijo.
    pub kind: &'static str,
    pub progress: Option<u8>,
    pub app: String,
    pub title: String,
    pub msg: String,
}

/// Lee un informe 7501. Lo escribe cualquier programa: palabras fuera de la lista, valores
/// absurdos o base64 roto se descartan, y los textos salen sin caracteres de control.
pub fn status_report(text: &str) -> Option<Report> {
    const STATES: [&str; 6] = ["idle", "working", "done", "blocked", "error", "clear"];
    const KINDS: [&str; 3] = ["permission", "question", "auth"];
    let mut r = Report::default();
    for field in text.split(':') {
        let (k, v) = field.split_once('=').unwrap_or((field, ""));
        match k {
            "state" => r.state = STATES.into_iter().find(|s| *s == v)?,
            "kind" => r.kind = KINDS.into_iter().find(|s| *s == v).unwrap_or(""),
            "progress" => r.progress = v.parse::<u8>().ok().filter(|p| *p <= 100),
            "id" => r.id = clean_field(v, 64),
            "app" => r.app = clean_field(v, 64),
            "title" => r.title = clean_field(&base64(v).unwrap_or_default(), 200),
            "msg" => r.msg = clean_field(&base64(v).unwrap_or_default(), 500),
            _ => {}
        }
    }
    (!r.state.is_empty()).then_some(r)
}

fn clean_field(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

/// Base64 estándar (con o sin `=` al final) a texto; `None` si no lo es.
fn base64(s: &str) -> Option<String> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (bits < 6).then(|| String::from_utf8_lossy(&out).into_owned())
}

/// Qué dice una notificación de un programa: OSC 9;texto (la de iTerm2; las de ConEmu,
/// 9;número;…, no lo son) u OSC 777;notify;título;texto.
pub fn notification(code: &str, text: &str) -> Option<String> {
    match code {
        "9" => {
            let first = text.split(';').next().unwrap_or("");
            (!text.is_empty() && first.parse::<u32>().is_err()).then(|| text.to_string())
        }
        "777" => {
            let mut it = text.splitn(3, ';');
            (it.next() == Some("notify")).then(|| {
                let (title, body) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                if body.is_empty() { title.to_string() } else { body.to_string() }
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc_7501_status() {
        let mut t = Term::new(20, 3);
        // El ejemplo de https://herdr.dev/core/, con ST y con BEL.
        t.feed(b"\x1b]7501;state=blocked:app=my-agent\x1b\\");
        t.feed(b"\x1b]7501;state=working:progress=40:msg=bGVlIG1haW4ucnM=\x07");
        let r = std::mem::take(&mut t.reports);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].state, r[0].app.as_str(), r[0].id.as_str()), ("blocked", "my-agent", ""));
        assert_eq!((r[1].state, r[1].progress, r[1].msg.as_str()), ("working", Some(40), "lee main.rs"));
        // Lo de un programa cualquiera: estados inventados, base64 roto, controles, de más.
        assert_eq!(status_report("state=sleeping"), None);
        assert_eq!(status_report("app=x"), None);
        let r = status_report("state=blocked:kind=nope:progress=900:msg=@@:id=a\x07b:title=Gw==").unwrap();
        assert_eq!((r.kind, r.progress, r.msg.as_str(), r.id.as_str(), r.title.as_str()), ("", None, "", "ab", ""));
        assert_eq!(base64("aGk"), Some("hi".into()));
        assert_eq!(base64("a"), None);
        for _ in 0..100 {
            t.feed(b"\x1b]7501;state=working\x1b\\");
        }
        assert_eq!(t.reports.len(), 32);
        t.reports.clear();
        // Al volver el prompt, el programa salió: se olvida su estado (una vez).
        t.feed(b"\x1b]133;A\x07");
        assert_eq!(t.reports, [Report { state: "clear", ..Report::default() }]);
        t.reports.clear();
        t.feed(b"\x1b]133;A\x07");
        assert!(t.reports.is_empty());
    }

    #[test]
    fn osc8_modes_and_compact_history() {
        let mut t = Term::new(20, 3);
        t.feed(b"ver \x1b]8;;https://x.dev\x1b\\enlace\x1b]8;;\x1b\\ fin\r\n");
        let row = &t.grid[0];
        assert_eq!(row[3].link, 0);
        assert_eq!(row[4].link, 1);
        assert_eq!(row[9].link, 1);
        assert_eq!(row[10].link, 0);
        assert_eq!(t.links, vec!["https://x.dev".to_string()]);
        t.feed(b"\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?2026h");
        assert_eq!((t.mouse, t.mouse_sgr, t.focus_events, t.sync), (1002, true, true, true));
        t.feed(b"\x1b[?2026l\x1b[?1002l");
        assert_eq!((t.mouse, t.sync), (0, false));
        // al historial: sin los espacios del final
        t.feed(b"a\r\nb\r\nc\r\nd\r\n");
        assert!(!t.scrollback.is_empty());
        assert!(t.scrollback.iter().all(|r| r.len() < 20));
        assert_eq!(std::mem::size_of::<Cell>(), 16);
        // marcas de la shell y forma del cursor
        let mut t = Term::new(20, 4);
        t.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07mal\r\n\x1b]133;C\x07uno\r\ndos\r\n\x1b]133;D;1\x07\x1b]133;A\x07$ ");
        assert_eq!(t.prompts.len(), 2);
        assert_eq!(t.fail_text(), "uno\r\ndos");
        // Selección con el ratón sobre la línea en edición: "$ " + "hola mundo", cursor al final.
        let mut t = Term::new(20, 4);
        t.feed(b"$ hola mundo\x1b]133;L;10;10\x07");
        let row = t.sb_base + t.scrollback.len() as u64 + t.cy as u64;
        // "mundo" (columnas 7..12): 5 a la izquierda hasta la 'm' y 5 Mayús+→
        assert_eq!(t.edit_keys((row, 7), (row, 12)).unwrap(), format!("{}{}", "\x1b[D".repeat(5), "\x1b[1;2C".repeat(5)));
        // un clic en la 'h' lleva el cursor al principio
        assert_eq!(t.edit_keys((row, 2), (row, 2)).unwrap(), "\x1b[D".repeat(10));
        // el prompt no es parte de la línea
        assert!(t.edit_keys((row, 0), (row, 4)).is_none());
        // con una selección hecha (desde 4), ← primero la quita
        t.feed(b"\x1b]133;L;10;10;4\x07");
        assert_eq!(t.edit_keys((row, 12), (row, 12)).unwrap(), format!("\x1b[D{}", "\x1b[C".repeat(6)));
        t.feed(b"\x1b]133;C\x07");
        assert!(t.edit_keys((row, 7), (row, 12)).is_none());
        t.feed(b"\x1b[5 q");
        assert_eq!(t.cursor_style, 5);
        t.feed(b"\x1b[0 q");
        assert_eq!(t.cursor_style, 0);
    }

    #[test]
    fn sgr_subparams() {
        let mut t = Term::new(10, 2);
        t.feed(b"\x1b[38:2::255:100:0mA\x1b[0m\x1b[4:3mB\x1b[0m\x1b[1;31m\x1b[4:0mC\x1b[0m\x1b[58;2;1;7;3mD\x1b[48:5:9mE");
        let g = &t.grid[0];
        assert_eq!(g[0].attr.fg, Color::Rgb(255, 100, 0));
        assert_eq!(g[1].attr.flags, UNDER);
        assert_eq!((g[2].attr.flags, g[2].attr.fg), (BOLD, Color::Idx(1)));
        assert_eq!(g[3].attr.flags, 0);
        assert_eq!(g[4].attr.bg, Color::Idx(9));
        t.feed(b"\x1b[0;38;2;1;2;3;4mF");
        assert_eq!((g_at(&t, 5).fg, g_at(&t, 5).flags), (Color::Rgb(1, 2, 3), UNDER));
    }

    fn g_at(t: &Term, x: usize) -> Attr {
        t.grid[0][x].attr
    }

    #[test]
    fn line_editor_flag() {
        let mut t = Term::new(20, 3);
        assert!(!t.line_editor);
        t.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07\x1b]133;L;0;0;\x07");
        assert!(t.line_editor);
        t.feed(b"\x1b]133;L\x07"); // repasando un pegado: sin posiciones, pero sigue editando
        assert!(t.line_editor && t.edit.is_none());
        t.feed(b"\x1b]133;C\x07");
        assert!(!t.line_editor);
    }

    #[test]
    fn hostile_sequences() {
        // OSC 133;X solo escribe el temporal de la shell, y nunca encima de otro archivo.
        let tmp = std::env::temp_dir();
        assert!(fail_file_ok(&tmp.join("lucqa-salida-123.txt").display().to_string()));
        assert!(!fail_file_ok(&tmp.join("lucqa-salida-x.txt").display().to_string()));
        assert!(!fail_file_ok(&tmp.join("otro.txt").display().to_string()));
        assert!(!fail_file_ok("C:\\Users\\x\\.lucqarc"));
        assert!(!fail_file_ok(&tmp.join("..").join("lucqa-salida-1.txt").display().to_string()));
        let victim = tmp.join(format!("lucqa-prueba-{}.txt", std::process::id()));
        let mut t = Term::new(20, 3);
        t.feed(format!("\x1b]133;X;{}\x07", victim.display()).as_bytes());
        assert!(!victim.exists());
        // OSC 133;L con números enormes: se descarta (antes, un clic agotaba la memoria).
        t.feed(b"$ \x1b]133;L;0;99999999999999999\x07");
        assert!(t.edit.is_none());
        assert_eq!(clean_paste("ls\x1b[201~\rrm x\u{9b}"), "ls[201~\rrm x");
    }

    #[test]
    fn resize_keeps_main_screen_under_alt() {
        let mut t = Term::new(40, 6);
        for i in 0..6 {
            t.feed(format!("linea{i}\r\n").as_bytes());
        }
        t.feed(b"PROMPT> \x1b[?1049h");
        t.resize(40, 3);
        t.feed(b"\x1b[?1049l");
        let all = t.text_range((0, 0), (t.scrollback.len() + t.rows - 1, 40));
        assert!(all.contains("linea5") && all.ends_with("PROMPT>"), "{all:?}");
        assert_eq!(t.cy, 2);
    }
}
