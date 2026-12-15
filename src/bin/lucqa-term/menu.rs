//! Los menús de la terminal: el de la ▾ (todas las acciones, con Opciones como submenú) y el
//! del clic derecho en una pestaña.
//!
//! Los dibuja la propia terminal, encima de todo, con el aspecto del resto: fondo de pestaña,
//! esquinas redondeadas, la fila elegida con la barrita del color del cursor y los atajos en
//! pastillas. Las filas de Opciones cambian su valor sin cerrar el menú (← → o los ‹ ›).

use crate::opts::{self, Opt};
use crate::win::*;
use crate::app::{fill, round_fill, wide_n, ANSI, BAR_BG, BG, CURSOR, FG, LINK, TAB_BG, TAB_DIM, TAB_HOVER};

/// Sin ícono.
pub const NO: char = '\0';
/// Texto de las filas no elegidas (entre FG y TAB_DIM).
const SOFT: u32 = 0xA9B1D6;

// Medidas a 96 ppp.
const ROW: i32 = 32;
const SEP: i32 = 9;
const HEAD: i32 = 28;
const PAD: i32 = 6;
const FOOT: i32 = 68;
const PILL: i32 = 210;

/// Una entrada de un menú.
pub enum Item {
    Cmd { id: usize, icon: char, text: String, keys: &'static str },
    Sub { icon: char, text: String, items: Vec<Item> },
    /// El submenú de Opciones: sus filas se crean al abrirlo (leer las fuentes instaladas cuesta).
    Opts { icon: char, keys: &'static str },
    Off(String), // texto gris, sin orden
    Sep,
    Head(&'static str), // título de sección
    Opt(usize),         // una opción (índice en `Menu::opts`)
}

impl Item {
    pub fn cmd(id: usize, icon: char, text: &str, keys: &'static str) -> Item {
        Item::Cmd { id, icon, text: text.into(), keys }
    }

    fn selectable(&self) -> bool {
        matches!(self, Item::Cmd { .. } | Item::Sub { .. } | Item::Opts { .. } | Item::Opt(_))
    }

    fn opens(&self) -> bool {
        matches!(self, Item::Sub { .. } | Item::Opts { .. })
    }

    fn icon(&self) -> char {
        match self {
            Item::Cmd { icon, .. } | Item::Sub { icon, .. } | Item::Opts { icon, .. } => *icon,
            _ => NO,
        }
    }
}

/// Lo que la terminal tiene que hacer tras un evento del menú.
pub enum Act {
    None,
    Redraw,
    Close,
    Run(usize),              // orden elegida (el menú se cierra)
    Changed(&'static str),   // opción cambiada: su variable, para aplicarla
}

/// Lo que hace una fila al elegirla.
#[derive(Clone, Copy)]
enum Does {
    Run(usize),
    Open,
    Opt(usize),
    Nothing,
}

/// Un menú abierto (el principal o un submenú) con su fila elegida.
struct Level {
    sel: Option<usize>,
    rect: RECT,
    rh: i32, // alto de fila (menos si no cabe)
}

pub struct Menu {
    root: Vec<Item>,
    opt_items: Vec<Item>,
    opts: Vec<Opt>,
    levels: Vec<Level>,
    pub tab: usize,     // pestaña de la que es el menú
    pub of_tab: bool,   // clic derecho en una pestaña (si no, la ▾)
    pub msg: Option<String>, // aviso en rojo (p. ej. un atajo que no se pudo registrar)
    shortcut: bool,     // abierto con Ctrl+,: Esc en Opciones lo cierra entero
    dpi: u32,
    font: isize,
    small: isize,
    icons: isize, // Segoe Fluent Icons (o MDL2) a tamaño de menú; 0 si no hay
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
            DeleteObject(self.small);
            if self.icons != 0 {
                DeleteObject(self.icons);
            }
        }
    }
}

fn inside(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

impl Menu {
    /// Abre `items` con la esquina de arriba a la izquierda en (x, y), dentro de `area`.
    pub fn new(items: Vec<Item>, dpi: u32, area: &RECT, x: i32, y: i32, tab: usize, of_tab: bool) -> Menu {
        let px = |v: i32| -(v * dpi as i32 / 96);
        let mk = |size: i32, face: &str| unsafe { CreateFontW(px(size), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr()) };
        let mut icons = 0;
        unsafe {
            let dc = GetDC(0);
            for f in ["Segoe Fluent Icons", "Segoe MDL2 Assets"] {
                let font = mk(15, f);
                let old = SelectObject(dc, font);
                let mut buf = [0u16; 64];
                let n = GetTextFaceW(dc, 64, buf.as_mut_ptr()).max(0) as usize;
                SelectObject(dc, old);
                if String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').eq_ignore_ascii_case(f) {
                    icons = font;
                    break;
                }
                DeleteObject(font);
            }
            ReleaseDC(0, dc);
        }
        let mut m = Menu {
            root: items,
            opt_items: Vec::new(),
            opts: Vec::new(),
            levels: Vec::new(),
            tab,
            of_tab,
            msg: None,
            shortcut: false,
            dpi,
            font: mk(14, "Segoe UI"),
            small: mk(12, "Segoe UI"),
            icons,
        };
        m.push_level(area, Some((x, y)), false);
        m
    }

    /// Abre también el submenú de Opciones, con su primera fila elegida (Ctrl+,).
    pub fn open_options(&mut self, area: &RECT) {
        if let Some(i) = self.root.iter().position(|it| matches!(it, Item::Opts { .. })) {
            self.levels.truncate(1);
            self.levels[0].sel = Some(i);
            self.push_level(area, None, true);
            self.shortcut = true;
        }
    }

    fn s(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }

    /// Las filas del nivel `k` (siguiendo la fila elegida de cada nivel anterior).
    fn items(&self, k: usize) -> &[Item] {
        let mut cur: &[Item] = &self.root;
        for lv in &self.levels[..k] {
            match lv.sel.and_then(|i| cur.get(i)) {
                Some(Item::Sub { items, .. }) => cur = items,
                Some(Item::Opts { .. }) => cur = &self.opt_items,
                _ => return &[],
            }
        }
        cur
    }

    fn does(&self, k: usize, i: usize) -> Does {
        match self.items(k).get(i) {
            Some(Item::Cmd { id, .. }) => Does::Run(*id),
            Some(Item::Opt(j)) => Does::Opt(*j),
            Some(it) if it.opens() => Does::Open,
            _ => Does::Nothing,
        }
    }

    fn load_opts(&mut self) {
        let (opts, n_term) = opts::all();
        let mut v = vec![Item::Head("TERMINAL")];
        v.extend((0..n_term).map(Item::Opt));
        v.push(Item::Head("SHELL · pestañas nuevas"));
        v.extend((n_term..opts.len()).map(Item::Opt));
        self.opts = opts;
        self.opt_items = v;
    }

    fn text_w(&self, dc: isize, font: isize, t: &str) -> i32 {
        let u = wide_n(t);
        let mut sz = SIZE::default();
        unsafe {
            SelectObject(dc, font);
            GetTextExtentPoint32W(dc, u.as_ptr(), u.len() as i32 - 1, &mut sz);
        }
        sz.cx
    }

    /// Ancho, filas normales y alto de lo demás (separadores, títulos, pie) del nivel `k`.
    fn measure(&self, k: usize) -> (i32, i32, i32) {
        let s = |v| self.s(v);
        let items = self.items(k);
        let tl = if items.iter().any(|i| i.icon() != NO) { s(42) } else { s(16) };
        let (mut w, mut rows, mut fixed, mut has_opt) = (s(220), 0, 2 * s(PAD), false);
        unsafe {
            let dc = GetDC(0);
            let pill = |t: &str| if t.is_empty() { s(16) } else { s(28) + self.text_w(dc, self.small, t) + s(16) };
            for it in items {
                let need = match it {
                    Item::Cmd { text, keys, .. } => tl + self.text_w(dc, self.font, text) + pill(keys),
                    Item::Sub { text, .. } => tl + self.text_w(dc, self.font, text) + s(48),
                    Item::Opts { keys, .. } => tl + self.text_w(dc, self.font, "Opciones") + pill(keys) + s(32),
                    Item::Off(t) => tl + self.text_w(dc, self.font, t) + s(48),
                    Item::Head(t) => s(32) + self.text_w(dc, self.small, t),
                    Item::Opt(j) => {
                        has_opt = true;
                        s(16) + self.text_w(dc, self.font, self.opts[*j].label) + s(24) + s(PILL) + s(6)
                    }
                    Item::Sep => 0,
                };
                w = w.max(need + 2 * s(PAD));
                match it {
                    Item::Sep => fixed += s(SEP),
                    Item::Head(_) => fixed += s(HEAD),
                    _ => rows += 1,
                }
            }
            ReleaseDC(0, dc);
        }
        if has_opt {
            fixed += s(FOOT);
            w = w.max(s(470));
        }
        (w, rows, fixed)
    }

    /// Abre un nivel más: el principal en `at`, o el submenú de la fila elegida del último.
    fn push_level(&mut self, area: &RECT, at: Option<(i32, i32)>, sel_first: bool) {
        let k = self.levels.len();
        let opens_opts = k > 0 && matches!(self.levels[k - 1].sel.and_then(|i| self.items(k - 1).get(i)), Some(Item::Opts { .. }));
        if opens_opts && self.opt_items.is_empty() {
            self.load_opts();
        }
        let s = |v| self.s(v);
        let (w, rows, fixed) = self.measure(k);
        // Si no cabe (modo Quake bajo), filas más apretadas.
        let avail = area.bottom - area.top - s(8);
        let rh = if fixed + rows * s(ROW) > avail && rows > 0 { ((avail - fixed) / rows).clamp(s(22), s(ROW)) } else { s(ROW) };
        let h = fixed + rows * rh;
        let (mut x, mut y) = match at {
            Some(p) => p,
            None => {
                let p = &self.levels[k - 1];
                let row = self.rows(k - 1)[p.sel.unwrap_or(0)];
                // A la derecha del padre; si no cabe, a su izquierda; si tampoco, pegado al
                // borde derecho (tapa un poco del padre, no casi todo).
                let (right, left) = (p.rect.right - s(2), p.rect.left - w + s(2));
                let x = if right + w <= area.right - s(4) || left < area.left + s(4) { right } else { left };
                (x, row.top - s(PAD))
            }
        };
        x = x.min(area.right - s(4) - w).max(area.left + s(4));
        y = y.min(area.bottom - s(4) - h).max(area.top + s(4));
        let sel = if sel_first { self.items(k).iter().position(Item::selectable) } else { None };
        self.levels.push(Level { sel, rect: RECT { left: x, top: y, right: x + w, bottom: y + h }, rh });
    }

    /// El rectángulo de cada fila del nivel `k`.
    fn rows(&self, k: usize) -> Vec<RECT> {
        let lv = &self.levels[k];
        let (l, r) = (lv.rect.left + self.s(PAD), lv.rect.right - self.s(PAD));
        let mut y = lv.rect.top + self.s(PAD);
        self.items(k)
            .iter()
            .map(|it| {
                let h = match it {
                    Item::Sep => self.s(SEP),
                    Item::Head(_) => self.s(HEAD),
                    _ => lv.rh,
                };
                y += h;
                RECT { left: l, top: y - h, right: r, bottom: y }
            })
            .collect()
    }

    /// Partes de una fila de opción: (pastilla, ‹, valor, ›).
    fn opt_parts(&self, row: &RECT) -> (RECT, RECT, RECT, RECT) {
        let s = |v| self.s(v);
        let pad = (row.bottom - row.top - s(26)).max(0) / 2;
        let pill = RECT { left: row.right - s(6) - s(PILL), top: row.top + pad, right: row.right - s(6), bottom: row.bottom - pad };
        let prev = RECT { right: pill.left + s(28), ..pill };
        let next = RECT { left: pill.right - s(28), ..pill };
        let value = RECT { left: prev.right, right: next.left, ..pill };
        (pill, prev, value, next)
    }

    /// El nivel y la fila bajo el punto (los submenús, que están encima, primero).
    fn hit(&self, x: i32, y: i32) -> Option<(usize, Option<usize>)> {
        (0..self.levels.len())
            .rev()
            .find(|&k| inside(&self.levels[k].rect, x, y))
            .map(|k| (k, self.rows(k).iter().position(|r| inside(r, x, y))))
    }

    /// Ratón encima: elige la fila y abre su submenú (o cierra el de otra). true: hay que redibujar.
    pub fn hover(&mut self, area: &RECT, x: i32, y: i32) -> bool {
        let Some((k, Some(i))) = self.hit(x, y) else { return false };
        let it = &self.items(k)[i];
        if !it.selectable() {
            return false;
        }
        let opens = it.opens();
        if self.levels[k].sel == Some(i) && (self.levels.len() > k + 1 || !opens) {
            return false;
        }
        self.levels.truncate(k + 1);
        self.levels[k].sel = Some(i);
        self.msg = None;
        if opens {
            self.push_level(area, None, false);
        }
        true
    }

    pub fn click(&mut self, area: &RECT, x: i32, y: i32) -> Act {
        let Some((k, row)) = self.hit(x, y) else { return Act::Close };
        let Some(i) = row else { return Act::None };
        match self.does(k, i) {
            Does::Run(id) => Act::Run(id),
            Does::Open => {
                if self.levels[k].sel != Some(i) || self.levels.len() == k + 1 {
                    self.levels.truncate(k + 1);
                    self.levels[k].sel = Some(i);
                    self.push_level(area, None, false);
                }
                Act::Redraw
            }
            Does::Opt(j) => {
                self.levels.truncate(k + 1);
                self.levels[k].sel = Some(i);
                self.msg = None;
                let (_, prev, value, next) = self.opt_parts(&self.rows(k)[i]);
                if inside(&prev, x, y) {
                    self.change(j, -1)
                } else if inside(&value, x, y) || inside(&next, x, y) {
                    self.change(j, 1)
                } else {
                    Act::Redraw
                }
            }
            Does::Nothing => Act::None,
        }
    }

    /// Teclas: van al submenú más profundo.
    pub fn key(&mut self, area: &RECT, vk: usize, shift: bool) -> Act {
        let k = self.levels.len() - 1;
        let cur = self.levels[k].sel.map_or(Does::Nothing, |i| self.does(k, i));
        match vk {
            VK_ESCAPE if k == 0 || (self.shortcut && k == 1) => Act::Close,
            VK_ESCAPE => {
                self.levels.pop();
                Act::Redraw
            }
            VK_UP => self.step(k, -1),
            VK_DOWN => self.step(k, 1),
            VK_TAB => self.step(k, if shift { -1 } else { 1 }),
            VK_HOME => {
                self.levels[k].sel = None;
                self.step(k, 1)
            }
            VK_END => {
                self.levels[k].sel = None;
                self.step(k, -1)
            }
            VK_RIGHT => match cur {
                Does::Open => {
                    self.push_level(area, None, true);
                    Act::Redraw
                }
                Does::Opt(j) => self.change(j, 1),
                _ => Act::None,
            },
            VK_LEFT => match cur {
                Does::Opt(j) => self.change(j, -1),
                _ if k > 0 => {
                    self.levels.pop();
                    Act::Redraw
                }
                _ => Act::None,
            },
            VK_RETURN | VK_SPACE => match cur {
                Does::Run(id) => Act::Run(id),
                Does::Open => {
                    self.push_level(area, None, true);
                    Act::Redraw
                }
                Does::Opt(j) if vk == VK_SPACE => self.change(j, 1),
                Does::Opt(_) => Act::Close,
                Does::Nothing => Act::None,
            },
            VK_DELETE | VK_BACK => match cur {
                Does::Opt(j) => {
                    self.msg = None;
                    Act::Changed(opts::reset(&self.opts[j]))
                }
                _ => Act::None,
            },
            _ => Act::None,
        }
    }

    /// Elige la fila `d` pasos más allá en el nivel `k` (da la vuelta, como los de Windows).
    fn step(&mut self, k: usize, d: i32) -> Act {
        let pick: Vec<usize> = self.items(k).iter().enumerate().filter(|(_, it)| it.selectable()).map(|(i, _)| i).collect();
        if pick.is_empty() {
            return Act::None;
        }
        let n = pick.len() as i32;
        let next = match self.levels[k].sel.and_then(|s| pick.iter().position(|&i| i == s)) {
            Some(p) => (p as i32 + d).rem_euclid(n),
            None if d > 0 => 0,
            None => n - 1,
        };
        self.levels[k].sel = Some(pick[next as usize]);
        self.msg = None;
        Act::Redraw
    }

    fn change(&mut self, j: usize, d: i32) -> Act {
        self.msg = None;
        Act::Changed(opts::change(&self.opts[j], d))
    }

    // ------------------------------------------------------------ dibujo

    fn put(&self, dc: isize, r: &RECT, t: &str, font: isize, color: u32, fmt: u32) {
        let u = wide_n(t);
        let mut rr = *r;
        unsafe {
            SelectObject(dc, font);
            SetTextColor(dc, rgb(color));
            DrawTextW(dc, u.as_ptr(), u.len() as i32 - 1, &mut rr, fmt | DT_NOPREFIX);
        }
    }

    /// Un ícono de la fuente de Windows (o `alt` si no está).
    fn icon(&self, dc: isize, r: &RECT, g: char, alt: &str, color: u32) {
        let line = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
        if self.icons != 0 {
            self.put(dc, r, &g.to_string(), self.icons, color, line);
        } else if !alt.is_empty() {
            self.put(dc, r, alt, self.font, color, line);
        }
    }

    /// Un atajo en su pastilla, pegado a `right`; devuelve dónde empieza.
    fn keys(&self, dc: isize, row: &RECT, right: i32, keys: &str, on: bool) -> i32 {
        if keys.is_empty() {
            return right;
        }
        let s = |v| self.s(v);
        let w = self.text_w(dc, self.small, keys) + s(16);
        let mid = (row.top + row.bottom) / 2;
        let pill = RECT { left: right - w, top: mid - s(11), right, bottom: mid + s(11) };
        round_fill(dc, &pill, s(6), rgb(if on { BG } else { BAR_BG }));
        self.put(dc, &pill, keys, self.small, if on { SOFT } else { TAB_DIM }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        pill.left
    }

    pub fn draw(&self, dc: isize) {
        let s = |v| self.s(v);
        let line = DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
        unsafe { SetBkMode(dc, 1) };
        for (k, lv) in self.levels.iter().enumerate() {
            let r = lv.rect;
            // Sombra, borde de 1 px y fondo, con esquinas redondeadas.
            round_fill(dc, &RECT { left: r.left + s(2), top: r.top + s(4), right: r.right + s(3), bottom: r.bottom + s(5) }, s(12), rgb(BAR_BG));
            round_fill(dc, &RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 }, s(10), rgb(TAB_HOVER));
            round_fill(dc, &r, s(10), rgb(TAB_BG));
            let items = self.items(k);
            let rows = self.rows(k);
            let tl = if items.iter().any(|i| i.icon() != NO) { s(42) } else { s(16) };
            for (i, (it, row)) in items.iter().zip(&rows).enumerate() {
                let on = lv.sel == Some(i) && it.selectable();
                if on {
                    round_fill(dc, row, s(6), rgb(TAB_HOVER));
                    fill(dc, &RECT { left: row.left, top: row.top + s(8), right: row.left + s(3), bottom: row.bottom - s(8) }, rgb(CURSOR));
                }
                let color = if on { FG } else { SOFT };
                if it.icon() != NO {
                    let ir = RECT { left: row.left + s(10), right: row.left + s(36), ..*row };
                    self.icon(dc, &ir, it.icon(), "", if on { LINK } else { TAB_DIM });
                }
                let text_r = |right: i32| RECT { left: row.left + tl, right: right - s(8), ..*row };
                match it {
                    Item::Cmd { text, keys, .. } => {
                        let x = self.keys(dc, row, row.right - s(8), keys, on);
                        self.put(dc, &text_r(x), text, self.font, color, line);
                    }
                    Item::Sub { text, .. } | Item::Off(text) => {
                        let chev = RECT { left: row.right - s(32), right: row.right - s(6), ..*row };
                        if matches!(it, Item::Sub { .. }) {
                            self.icon(dc, &chev, '\u{E76C}', "›", if on { FG } else { TAB_DIM });
                        }
                        let c = if matches!(it, Item::Off(_)) { TAB_DIM } else { color };
                        self.put(dc, &text_r(chev.left), text, self.font, c, line);
                    }
                    Item::Opts { keys, .. } => {
                        let chev = RECT { left: row.right - s(32), right: row.right - s(6), ..*row };
                        self.icon(dc, &chev, '\u{E76C}', "›", if on { FG } else { TAB_DIM });
                        let x = self.keys(dc, row, chev.left, keys, on);
                        self.put(dc, &text_r(x), "Opciones", self.font, color, line);
                    }
                    Item::Sep => {
                        let mid = (row.top + row.bottom) / 2;
                        fill(dc, &RECT { left: row.left + s(8), top: mid, right: row.right - s(8), bottom: mid + 1 }, rgb(TAB_HOVER));
                    }
                    Item::Head(t) => {
                        let hr = RECT { left: row.left + s(14), top: row.top + s(6), ..*row };
                        self.put(dc, &hr, t, self.small, LINK, line);
                    }
                    Item::Opt(j) => {
                        let o = &self.opts[*j];
                        let (pill, prev, value, next) = self.opt_parts(row);
                        self.put(dc, &RECT { left: row.left + s(14), right: pill.left - s(8), ..*row }, o.label, self.font, color, line);
                        round_fill(dc, &pill, s(6), rgb(if on { BG } else { BAR_BG }));
                        let arrows = if on { FG } else { TAB_DIM };
                        self.icon(dc, &prev, '\u{E76B}', "‹", arrows);
                        self.icon(dc, &next, '\u{E76C}', "›", arrows);
                        let def = o.value().is_empty();
                        self.put(dc, &value, &o.shown(), self.font, if def { TAB_DIM } else { FG }, line | DT_CENTER);
                    }
                }
            }
            // Pie de Opciones: qué hace la opción elegida y las teclas.
            if items.iter().any(|i| matches!(i, Item::Opt(_))) {
                let top = rows.last().map_or(r.top, |l| l.bottom);
                let (x0, x1) = (r.left + s(PAD + 12), r.right - s(PAD + 12));
                fill(dc, &RECT { left: r.left + s(PAD + 8), top: top + s(4), right: r.right - s(PAD + 8), bottom: top + s(4) + 1 }, rgb(TAB_HOVER));
                let hint = RECT { left: x0, top: top + s(12), right: x1, bottom: r.bottom - s(PAD + 20) };
                let sel = lv.sel.and_then(|i| match items.get(i) {
                    Some(Item::Opt(j)) => Some(*j),
                    _ => None,
                });
                let wrap = 0x10 /* DT_WORDBREAK */ | DT_END_ELLIPSIS;
                match (&self.msg, sel) {
                    (Some(m), _) => self.put(dc, &hint, m, self.small, ANSI[1], wrap),
                    (None, Some(j)) => self.put(dc, &hint, self.opts[j].hint, self.small, SOFT, wrap),
                    _ => {}
                }
                let back = if self.shortcut { "Esc: cerrar" } else { "Esc: volver" };
                let keys = RECT { left: x0, top: r.bottom - s(PAD + 20), right: x1, bottom: r.bottom - s(PAD) };
                self.put(dc, &keys, &format!("←→ cambiar   Supr: valor por defecto   {back}"), self.small, TAB_DIM, line);
            }
        }
        unsafe { SetBkMode(dc, 2) };
    }
}
