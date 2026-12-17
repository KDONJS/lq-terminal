//! Paneles, lista de agentes y paleta de órdenes en macOS (como en `app.rs` de Windows):
//! una pestaña se divide en varias terminales (⌘D a la derecha, ⌘⇧D abajo), la lista de la
//! izquierda (⌘⇧B) junta los agentes de todas por urgencia y la paleta (⌘⇧P) busca órdenes
//! y pestañas escribiendo. Lo que no depende del sistema está en `layout.rs`.

use super::*;

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    fn NSBeep();
}

/// Lo que separa dos paneles (una raya de 1 pt).
const GAP: f64 = 1.0;
/// Ancho de la lista de agentes.
const SIDE_W: f64 = 264.0;

/// Un separador entre paneles: su raya, si es horizontal, el trozo que reparte y el camino
/// hasta su nodo (false: parte a, true: parte b).
pub(super) struct Sep {
    pub(super) line: Rect,
    pub(super) down: bool,
    pub(super) area: Rect,
    pub(super) path: Vec<bool>,
}

/// Las dos partes de `r` y la raya entre ellas.
fn cut(r: Rect, down: bool, at: f32) -> (Rect, Rect, Rect) {
    if down {
        let (y0, h0, y1, h1) = Node::cut_span(r.o.y, r.s.h, at, GAP);
        (rect(r.o.x, y0, r.s.w, h0), rect(r.o.x, y1, r.s.w, h1), rect(r.o.x, y0 + h0, r.s.w, GAP))
    } else {
        let (x0, w0, x1, w1) = Node::cut_span(r.o.x, r.s.w, at, GAP);
        (rect(x0, r.o.y, w0, r.s.h), rect(x1, r.o.y, w1, r.s.h), rect(x0 + w0, r.o.y, GAP, r.s.h))
    }
}

/// Dónde va cada panel: (id de su shell, su trozo).
pub(super) fn frames_of(n: &Node, r: Rect, out: &mut Vec<(usize, Rect)>) {
    match n {
        Node::Leaf(id) => out.push((*id, r)),
        Node::Split { down, at, a, b } => {
            let (ra, rb, _) = cut(r, *down, *at);
            frames_of(a, ra, out);
            frames_of(b, rb, out);
        }
    }
}

pub(super) fn seps_of(n: &Node, r: Rect, path: &mut Vec<bool>, out: &mut Vec<Sep>) {
    if let Node::Split { down, at, a, b } = n {
        let (ra, rb, line) = cut(r, *down, *at);
        out.push(Sep { line, down: *down, area: r, path: path.clone() });
        path.push(false);
        seps_of(a, ra, path, out);
        path.pop();
        path.push(true);
        seps_of(b, rb, path, out);
        path.pop();
    }
}

fn inside(r: Rect, p: Point) -> bool {
    p.x >= r.o.x && p.x < r.o.x + r.s.w && p.y >= r.o.y && p.y < r.o.y + r.s.h
}

/// Una fila de la lista de agentes: el título de un grupo (sin panel) o un agente.
struct SideRow {
    rect: Rect,
    pane: Option<(usize, usize)>, // (id de la pestaña, id de la shell)
    state: Seen,
    title: String,
    sub: String,
    num: usize, // número de la pestaña (1, 2…)
}

/// La paleta de órdenes: lo escrito, todas las órdenes y las que encajan.
pub(super) struct Palette {
    query: String,
    items: Vec<PItem>,
    shown: Vec<usize>, // índices en `items`
    at: usize,         // la elegida, en `shown`
    top: usize,        // primera fila de la lista que se ve
}

struct PItem {
    group: &'static str,
    text: String,
    keys: &'static str,
    color: Option<u32>, // el punto de estado de un panel
    act: PAct,
}

enum PAct {
    Sel(&'static str),   // un método de la vista (como los del menú)
    Pane(usize, usize),  // ir a ese panel: (id de la pestaña, id de la shell)
}

/// Dónde va cada cosa de la paleta.
struct PalGeo {
    frame: Rect,
    input: Rect,
    rows: Vec<(Option<usize>, Rect)>, // None: título de grupo; Some(k): `shown[k]`
}

const PAL_ROW: f64 = 34.0;
const PAL_HEAD: f64 = 26.0;

impl Ui {
    // ------------------------------------------------------------ geometría

    /// Ancho de la lista de agentes (nunca más de media ventana).
    pub(super) fn side_w(&self) -> f64 {
        if self.side {
            SIDE_W.min(self.bounds().s.w / 2.0)
        } else {
            0.0
        }
    }

    /// Lo que ocupan los paneles: bajo la barra y a la derecha de la lista.
    pub(super) fn area(&self) -> Rect {
        let b = self.bounds();
        let x = self.side_w();
        rect(x, BAR_H, (b.s.w - x).max(1.0), (b.s.h - BAR_H).max(1.0))
    }

    /// Esquina del texto del panel activo.
    pub(super) fn origin(&self) -> (f64, f64) {
        let f = self.tabs[self.active].frame;
        (f.o.x + PAD, f.o.y + PAD)
    }

    /// Si el punto cae en el panel activo.
    pub(super) fn in_pane(&self, p: Point) -> bool {
        inside(self.tabs[self.active].frame, p)
    }

    pub(super) fn pane_at(&self, p: Point) -> Option<usize> {
        self.tabs[self.active].panes.iter().position(|q| inside(q.frame, p))
    }

    fn grid_of(&self, r: Rect) -> (usize, usize) {
        ((((r.s.w - 2.0 * PAD) / self.fonts.cw) as usize).max(2), (((r.s.h - 2.0 * PAD) / self.fonts.ch) as usize).max(1))
    }

    /// Reparte cada pestaña entre sus paneles y ajusta la rejilla de cada terminal.
    pub(super) fn layout(&mut self) {
        let area = self.area();
        let (cw, ch) = (self.fonts.cw, self.fonts.ch);
        for tab in &mut self.tabs {
            let mut frames = Vec::new();
            frames_of(&tab.layout, area, &mut frames);
            for (id, r) in frames {
                let Some(pi) = tab.pane_index(id) else { continue };
                let p = &mut tab.panes[pi];
                p.frame = r;
                let cols = (((r.s.w - 2.0 * PAD) / cw) as usize).max(2);
                let rows = (((r.s.h - 2.0 * PAD) / ch) as usize).max(1);
                let mut t = p.sh.term();
                if cols != t.cols || rows != t.rows {
                    t.resize(cols, rows);
                    p.sh.pty.resize(cols as u16, rows as u16);
                }
            }
        }
    }

    /// Separador bajo el punto (con unos puntos de margen para atinar).
    pub(super) fn sep_at(&self, p: Point) -> Option<Sep> {
        let mut seps = Vec::new();
        seps_of(&self.tabs[self.active].layout, self.area(), &mut Vec::new(), &mut seps);
        seps.into_iter().find(|s| {
            let l = s.line;
            if s.down {
                inside(rect(l.o.x, l.o.y - 4.0, l.s.w, l.s.h + 8.0), p)
            } else {
                inside(rect(l.o.x - 4.0, l.o.y, l.s.w + 8.0, l.s.h), p)
            }
        })
    }

    /// Arrastrando un separador: reparte de nuevo su trozo.
    pub(super) fn sep_drag_to(&mut self, p: Point) {
        let Some((path, down, area)) = self.sep_drag.clone() else { return };
        let (pos, a, len) = if down { (p.y, area.o.y, area.s.h) } else { (p.x, area.o.x, area.s.w) };
        let len = len.max(1.0);
        // Ninguno de los dos se queda con menos de unas pocas filas o columnas.
        let min = if down { 4.0 * self.fonts.ch } else { 20.0 * self.fonts.cw } + 2.0 * PAD;
        let at = ((pos - a).clamp(min.min(len / 2.0), (len - min).max(len / 2.0)) / len).clamp(0.05, 0.95) as f32;
        if let Node::Split { at: cur, .. } = self.tabs[self.active].layout.at_path(&path) {
            if (*cur - at).abs() > f32::EPSILON {
                *cur = at;
                self.redraw();
            }
        }
    }

    // ------------------------------------------------------------ paneles

    /// Todos los paneles, por orden: (pestaña, panel).
    pub(super) fn all_panes(&self) -> Vec<(usize, usize)> {
        self.tabs.iter().enumerate().flat_map(|(i, t)| (0..t.panes.len()).map(move |p| (i, p))).collect()
    }

    /// (pestaña, panel) de una shell.
    pub(super) fn find_pane(&self, sh: usize) -> Option<(usize, usize)> {
        self.tabs.iter().enumerate().find_map(|(i, t)| t.pane_index(sh).map(|p| (i, p)))
    }

    /// Deja activo el panel bajo el punto (si no está sobre una raya entre paneles).
    pub(super) fn focus_pane_at(&mut self, p: Point) {
        if self.sep_at(p).is_some() {
            return;
        }
        if let Some(pi) = self.pane_at(p).filter(|&pi| pi != self.tabs[self.active].focus) {
            self.focus_pane(pi);
        }
    }

    /// Va a un panel de cualquier pestaña.
    pub(super) fn go_pane(&mut self, i: usize, p: usize) {
        if i != self.active {
            self.select(i);
        }
        self.focus_pane(p);
    }

    /// Pasa al panel `pi` de la pestaña activa.
    pub(super) fn focus_pane(&mut self, pi: usize) {
        let focused = unsafe { msg![bool; self.win, "isKeyWindow"] };
        let tab = &mut self.tabs[self.active];
        if pi >= tab.panes.len() || pi == tab.focus {
            return;
        }
        // 1004: el programa de cada panel quiere saber si tiene el foco.
        if focused {
            let (from, to) = (&tab.panes[tab.focus], &tab.panes[pi]);
            if from.sh.term().focus_events {
                from.sh.pty.write(b"\x1b[O");
            }
            if to.sh.term().focus_events {
                to.sh.pty.write(b"\x1b[I");
            }
        }
        tab.focus = pi;
        if matches!(tab.agent, Agent::Done | Agent::Waiting) {
            tab.unseen = false;
        }
        self.selecting = false;
        self.mouse_btn = None;
        self.find = None;
        self.link = None;
        self.sync_title();
        self.redraw();
    }

    /// ⌘⌥ + flecha: al panel más cercano de ese lado (123 izquierda, 124 derecha, 125
    /// abajo, 126 arriba).
    pub(super) fn focus_dir(&mut self, code: u16) {
        let tab = &self.tabs[self.active];
        let me = tab.frame;
        let (l, t, r, b) = (me.o.x, me.o.y, me.o.x + me.s.w, me.o.y + me.s.h);
        let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
        let best = tab
            .panes
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != tab.focus)
            .filter_map(|(i, p)| {
                let f = p.frame;
                let (fl, ft, fr, fb) = (f.o.x, f.o.y, f.o.x + f.s.w, f.o.y + f.s.h);
                let (over_x, over_y) = (fl < r && fr > l, ft < b && fb > t);
                let d = match code {
                    123 if over_y && fr <= l + 1.0 => l - fr,
                    124 if over_y && fl >= r - 1.0 => fl - r,
                    126 if over_x && fb <= t + 1.0 => t - fb,
                    125 if over_x && ft >= b - 1.0 => ft - b,
                    _ => return None,
                };
                // a igual distancia, el que más se alinea con el centro del activo
                let off = if matches!(code, 123 | 124) { (cy - (ft + fb) / 2.0).abs() } else { (cx - (fl + fr) / 2.0).abs() };
                Some((d, off, i))
            })
            .min_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|x| x.2);
        if let Some(i) = best {
            self.focus_pane(i);
        }
    }

    /// Parte el panel activo en dos (`down`: uno encima de otro) con una terminal nueva en
    /// su misma carpeta, que pasa a ser la activa.
    pub(super) fn split(&mut self, down: bool) {
        self.layout();
        let (old, cwd) = (self.tabs[self.active].sh.id, self.tabs[self.active].cwd.clone());
        let new = self.next_id; // el id que tomará la shell nueva
        let mut layout = self.tabs[self.active].layout.clone();
        if !layout.split(old, new, down) {
            return;
        }
        let mut frames = Vec::new();
        frames_of(&layout, self.area(), &mut frames);
        let Some(r) = frames.iter().find(|f| f.0 == new).map(|f| f.1) else { return };
        let (cols, rows) = self.grid_of(r);
        // Demasiado pequeño para trabajar en él: no se parte.
        if cols < 20 || rows < 4 {
            unsafe { NSBeep() };
            return;
        }
        let Some(pane) = self.spawn_pane(&shell_argv(&[]), cwd.as_deref(), cols, rows) else { return };
        let tab = &mut self.tabs[self.active];
        if pane.sh.id != new {
            layout.map(&|id| if id == new { pane.sh.id } else { id });
        }
        tab.layout = layout;
        tab.panes.push(pane);
        let last = tab.panes.len() - 1;
        self.focus_pane(last);
        self.redraw();
    }

    /// ⌘W: cierra el panel activo (su shell avisará al terminar) o la pestaña si es el único.
    pub(super) fn close_pane(&mut self) {
        if self.tabs[self.active].panes.len() > 1 {
            self.tabs[self.active].sh.pty.kill();
        } else {
            self.close(self.active);
        }
    }

    /// La shell de un panel terminó: se quita el panel (su hermano se queda con su sitio) o,
    /// si era el único, la pestaña.
    pub(super) fn pane_exited(&mut self, sh: usize) {
        let Some((i, pi)) = self.find_pane(sh) else { return };
        if self.tabs[i].panes.len() == 1 {
            self.close(i);
            return;
        }
        if i == self.active {
            self.sep_drag = None;
            self.selecting = false;
            self.mouse_btn = None;
            self.find = None;
            self.link = None;
        }
        self.palette = None; // sus filas nombraban los paneles de antes
        let tab = &mut self.tabs[i];
        tab.panes.remove(pi);
        tab.layout.remove(sh);
        if tab.focus > pi || tab.focus >= tab.panes.len() {
            tab.focus = tab.focus.saturating_sub(1);
        }
        self.side_hover = None;
        self.sync_title();
        self.redraw();
    }

    // ------------------------------------------------------------ lista de agentes

    pub(super) fn toggle_side_now(&mut self) {
        self.side = !self.side;
        self.side_hover = None;
        crate::opts::set("LUCQA_AGENT_LIST", if self.side { "1" } else { "" });
        self.redraw();
    }

    /// Las filas de la lista: por grupos de urgencia y, dentro, en el orden de las pestañas.
    fn side_rows(&self) -> Vec<SideRow> {
        let mut list: Vec<(Seen, usize, usize)> = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            for (p, pane) in t.panes.iter().enumerate() {
                if let Some(st) = pane.state() {
                    list.push((st, i, p));
                }
            }
        }
        list.sort_by_key(|&(st, i, p)| (st, i, p));
        let w = self.side_w();
        let (mut rows, mut y, mut last) = (Vec::new(), BAR_H + 48.0, None);
        // Sin pisar los atajos de abajo: los que no caben, no se ven (ni se pulsan).
        let bottom = self.bounds().s.h - 64.0;
        for (st, i, p) in list {
            if y + if last != Some(st) { 28.0 + 48.0 } else { 48.0 } > bottom {
                break;
            }
            if last != Some(st) {
                rows.push(SideRow { rect: rect(10.0, y, w - 20.0, 28.0), pane: None, state: st, title: String::new(), sub: String::new(), num: 0 });
                y += 28.0;
                last = Some(st);
            }
            let (tab, pane) = (&self.tabs[i], &self.tabs[i].panes[p]);
            let mut title = tab.name.clone().unwrap_or_else(|| strip_status(tab_label(&pane.title)).to_string());
            if tab.panes.len() > 1 {
                title = format!("{title} · panel {}", p + 1);
            }
            let sub = format!("{} · {} · {}", st.word(), pane.app(), ago(pane.since));
            rows.push(SideRow { rect: rect(10.0, y, w - 20.0, 48.0), pane: Some((tab.id, pane.sh.id)), state: st, title, sub, num: i + 1 });
            y += 50.0;
        }
        // Cuántos hay en cada grupo, en su título.
        for k in 0..rows.len() {
            if rows[k].pane.is_none() {
                let n = rows[k + 1..].iter().take_while(|r| r.pane.is_some()).count();
                rows[k].title = format!("{} · {n}", rows[k].state.group());
            }
        }
        rows
    }

    /// Un clic en la lista: a ese agente. Devuelve si el clic era de la lista.
    pub(super) fn side_click(&mut self, p: Point, _flags: u64) -> bool {
        if !self.side || p.x >= self.side_w() {
            return false;
        }
        let hit = self.side_rows().into_iter().find(|r| inside(r.rect, p)).and_then(|r| r.pane);
        if let Some((tid, sh)) = hit {
            if let Some((i, pi)) = self.tabs.iter().position(|t| t.id == tid).and_then(|i| self.tabs[i].pane_index(sh).map(|pi| (i, pi))) {
                self.go_pane(i, pi);
            }
        }
        true
    }

    /// El ratón se mueve: la fila de la lista o de la paleta bajo él se ilumina, y sobre una
    /// raya entre paneles el puntero es el de redimensionar.
    pub(super) fn side_move(&mut self, p: Point) {
        if let Some(g) = self.palette_geo() {
            let k = g.rows.iter().find(|(k, r)| k.is_some() && inside(*r, p)).and_then(|(k, _)| *k);
            if let (Some(k), Some(pal)) = (k, self.palette.as_mut()) {
                if pal.at != k {
                    pal.at = k;
                    self.redraw();
                }
            }
            return;
        }
        let hov = if self.side && p.x < self.side_w() { self.side_rows().into_iter().find(|r| inside(r.rect, p)).and_then(|r| r.pane) } else { None };
        if hov != self.side_hover {
            self.side_hover = hov;
            self.redraw();
        }
        let sep = if p.y >= BAR_H && self.sep_drag.is_none() { self.sep_at(p).map(|s| s.down) } else { None };
        if sep.is_some() || self.sep_hover {
            unsafe {
                let c = match sep {
                    Some(true) => msg![Id; cls("NSCursor"), "resizeUpDownCursor"],
                    Some(false) => msg![Id; cls("NSCursor"), "resizeLeftRightCursor"],
                    None => msg![Id; cls("NSCursor"), "arrowCursor"],
                };
                msg![(); c, "set"];
            }
            self.sep_hover = sep.is_some();
        }
    }

    /// La lista de agentes, a la izquierda (como `draw_side` de app.rs).
    pub(super) unsafe fn draw_side(&self, ctx: Id, h: f64) {
        let w = self.side_w();
        fill_rect(ctx, rect(0.0, BAR_H, w, h - BAR_H), BAR_BG);
        fill_rect(ctx, rect(w - 1.0, BAR_H, 1.0, h - BAR_H), TAB_BG);
        CGContextSaveGState(ctx);
        CGContextClipToRect(ctx, rect(0.0, BAR_H, w - 1.0, h - BAR_H));
        let rows = self.side_rows();
        let n = rows.iter().filter(|r| r.pane.is_some()).count();
        draw_text(ctx, self.ui_bold, "Agentes", 20.0, BAR_H + 24.0, w - 120.0, FG);
        let count = match n {
            0 => String::new(),
            1 => "1 agente".to_string(),
            n => format!("{n} agentes"),
        };
        let cw = text_width(self.ui_font, &count);
        draw_text(ctx, self.ui_font, &count, w - 16.0 - cw, BAR_H + 24.0, cw + 2.0, TAB_DIM);
        if n == 0 {
            let msg = "Aquí salen los agentes (Claude Code, Codex, OpenCode…) de todas las pestañas: los que te necesitan, primero.";
            for (k, line) in wrap(self.ui_font, msg, w - 40.0).iter().enumerate() {
                draw_text(ctx, self.ui_font, line, 20.0, BAR_H + 58.0 + 18.0 * k as f64, w - 36.0, TAB_DIM);
            }
        }
        let current = (self.tabs[self.active].id, self.tabs[self.active].sh.id);
        for r in &rows {
            let Some(id) = r.pane else {
                draw_text(ctx, self.ui_small, &r.title, r.rect.o.x + 10.0, r.rect.o.y + 16.0, r.rect.s.w - 10.0, TAB_DIM);
                continue;
            };
            if self.side_hover == Some(id) {
                round_fill(ctx, r.rect, 6.0, TAB_HOVER, false);
            } else if id == current {
                round_fill(ctx, r.rect, 6.0, TAB_BG, false);
            }
            let mid = r.rect.o.y + r.rect.s.h / 2.0;
            state_icon(ctx, r.state, r.rect.o.x + 18.0, mid, 14.0);
            let x = r.rect.o.x + 36.0;
            let right = r.rect.o.x + r.rect.s.w;
            draw_text(ctx, self.ui_bold, &r.title, x, mid - 8.0, right - 28.0 - x, FG);
            let num = r.num.to_string();
            let nw = text_width(self.ui_small, &num);
            draw_text(ctx, self.ui_small, &num, right - 10.0 - nw, mid - 8.0, nw + 2.0, TAB_DIM);
            // «te necesita» en su color; lo demás, apagado.
            let word = r.state.word();
            let rest = r.sub.strip_prefix(word).unwrap_or(&r.sub);
            let ww = text_width(self.ui_small, word);
            draw_text(ctx, self.ui_small, word, x, mid + 9.0, right - 10.0 - x, r.state.color());
            draw_text(ctx, self.ui_small, rest, x + ww, mid + 9.0, right - 10.0 - x - ww, TAB_DIM);
        }
        // Abajo, los dos atajos.
        let mut y = h - 52.0;
        fill_rect(ctx, rect(16.0, y - 8.0, w - 32.0, 1.0), TAB_BG);
        for (keys, what) in [("⌘⇧A", "siguiente que te necesita"), ("⌘⇧B", "ocultar la lista")] {
            let kw = keycap(ctx, self.ui_small, keys, 16.0, y + 10.0);
            draw_text(ctx, self.ui_small, what, 16.0 + kw + 8.0, y + 10.0, w - 40.0 - kw, TAB_DIM);
            y += 22.0;
        }
        CGContextRestoreGState(ctx);
    }

    // ------------------------------------------------------------ paleta de órdenes

    pub(super) fn toggle_palette_now(&mut self) {
        if self.palette.take().is_some() {
            self.redraw();
            return;
        }
        self.end_rename(true);
        self.find = None;
        self.tip = None;
        let cmd = |group: &'static str, text: &str, keys: &'static str, sel: &'static str| PItem { group, text: text.to_string(), keys, color: None, act: PAct::Sel(sel) };
        let mut items = vec![
            cmd("AGENTES", "Ir al agente que te necesita", "⌘⇧A", "lucqaNextAgent:"),
            cmd("AGENTES", if self.side { "Ocultar la lista de agentes" } else { "Mostrar la lista de agentes" }, "⌘⇧B", "lucqaToggleSide:"),
        ];
        for (i, t) in self.tabs.iter().enumerate() {
            for (pi, p) in t.panes.iter().enumerate() {
                let mut text = t.name.clone().unwrap_or_else(|| strip_status(tab_label(&p.title)).to_string());
                if t.panes.len() > 1 {
                    text = format!("{text} · panel {}", pi + 1);
                }
                if let Some(st) = p.state() {
                    text = format!("{text} · {} {}", p.app(), st.word());
                }
                let keys = if i == self.active && pi == t.focus { "aquí" } else { "" };
                items.push(PItem { group: "PESTAÑAS", text, keys, color: p.state().map(Seen::color), act: PAct::Pane(t.id, p.sh.id) });
            }
        }
        let one = self.tabs[self.active].panes.len() == 1;
        items.extend([
            cmd("PESTAÑAS", "Nueva pestaña", "⌘T", "lucqaNewTab:"),
            cmd("PESTAÑAS", "Cambiar nombre de la pestaña", "", "lucqaRenameActive:"),
            cmd("PESTAÑAS", if one { "Cerrar pestaña" } else { "Cerrar panel" }, "⌘W", "lucqaCloseTab:"),
            cmd("PANELES", "Dividir a la derecha", "⌘D", "lucqaSplitRight:"),
            cmd("PANELES", "Dividir abajo", "⌘⇧D", "lucqaSplitDown:"),
            cmd("TEXTO", "Buscar en lo que salió", "⌘F", "lucqaFind:"),
            cmd("TEXTO", "Copiar", "⌘C", "copy:"),
            cmd("TEXTO", "Pegar", "⌘V", "paste:"),
            cmd("VENTANA", "Letra más grande", "⌘+", "lucqaFontBigger:"),
            cmd("VENTANA", "Letra más pequeña", "⌘-", "lucqaFontSmaller:"),
            cmd("VENTANA", "Tamaño de letra normal", "⌘0", "lucqaFontReset:"),
            cmd("VENTANA", "Opciones", "⌘,", "lucqaShowMenu:"),
            cmd("VENTANA", "Editar ~/.ssh/config", "", "lucqaEditSsh:"),
        ]);
        let mut p = Palette { query: String::new(), items, shown: Vec::new(), at: 0, top: 0 };
        filter(&mut p);
        self.palette = Some(p);
        self.redraw();
    }

    /// Las filas de la paleta, con un título cada vez que cambia el grupo.
    fn palette_entries(p: &Palette) -> Vec<Option<usize>> {
        let mut all = Vec::new();
        let mut last = "";
        for (k, &i) in p.shown.iter().enumerate() {
            if p.items[i].group != last {
                all.push(None);
                last = p.items[i].group;
            }
            all.push(Some(k));
        }
        all
    }

    fn palette_max_list(&self) -> f64 {
        (self.bounds().s.h - BAR_H - 16.0 - 52.0 - 70.0).clamp(PAL_ROW, 440.0)
    }

    /// Desplaza la lista para que se vea la elegida.
    fn palette_scroll(&mut self) {
        let max = self.palette_max_list();
        let Some(p) = self.palette.as_mut() else { return };
        let all = Self::palette_entries(p);
        let Some(sel) = all.iter().position(|e| *e == Some(p.at)) else { return };
        if sel < p.top {
            // con su título, si lo tiene justo encima
            p.top = if sel > 0 && all[sel - 1].is_none() { sel - 1 } else { sel };
        }
        let h = |e: &Option<usize>| if e.is_some() { PAL_ROW } else { PAL_HEAD };
        while p.top < sel && all[p.top..=sel].iter().map(h).sum::<f64>() > max {
            p.top += 1;
        }
    }

    fn palette_geo(&self) -> Option<PalGeo> {
        let p = self.palette.as_ref()?;
        let b = self.bounds();
        let w = 620.0f64.min(b.s.w - 24.0);
        let left = ((b.s.w - w) / 2.0).round();
        let top = BAR_H + 16.0;
        let input = rect(left + 8.0, top + 8.0, w - 16.0, 44.0);
        let max = self.palette_max_list();
        let all = Self::palette_entries(p);
        let mut y = input.o.y + input.s.h + 6.0;
        let list_top = y;
        let mut rows = Vec::new();
        for e in all.iter().skip(p.top.min(all.len().saturating_sub(1))) {
            let h = if e.is_some() { PAL_ROW } else { PAL_HEAD };
            if y + h - list_top > max {
                break;
            }
            rows.push((*e, rect(left + 8.0, y, w - 16.0, h)));
            y += h;
        }
        if all.is_empty() {
            y += PAL_ROW; // «Nada coincide»
        }
        let frame = rect(left, top, w, y - top + 36.0);
        Some(PalGeo { frame, input, rows })
    }

    /// Teclas con la paleta abierta. Devuelve si eran para ella.
    pub(super) fn palette_key(&mut self, code: u16, chars: &str) -> bool {
        let Some(p) = self.palette.as_mut() else { return false };
        match code {
            53 => self.palette = None,
            36 | 76 => {
                let at = p.at;
                self.palette_run(at);
                return true;
            }
            126 => p.at = p.at.saturating_sub(1),
            125 => p.at = (p.at + 1).min(p.shown.len().saturating_sub(1)),
            115 => p.at = 0,
            119 => p.at = p.shown.len().saturating_sub(1),
            51 => {
                p.query.pop();
                filter(p);
            }
            48 => {} // Tab: nada
            116 => p.at = p.at.saturating_sub(8),
            121 => p.at = (p.at + 8).min(p.shown.len().saturating_sub(1)),
            _ => {
                let add: String = chars.chars().filter(|c| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(c)).collect();
                if add.is_empty() {
                    return true; // ←, →, Supr, F1…: nada que escribir
                }
                p.query.push_str(&add);
                filter(p);
            }
        }
        self.palette_scroll();
        self.redraw();
        true
    }

    /// La rueda sobre la paleta: su lista sube o baja (la elegida se queda donde está).
    pub(super) fn palette_wheel(&mut self, dy: f64) {
        let Some(p) = self.palette.as_mut() else { return };
        let n = Self::palette_entries(p).len();
        p.top = if dy > 0.0 { p.top.saturating_sub(1) } else { (p.top + 1).min(n.saturating_sub(1)) };
        self.redraw();
    }

    /// Lo pegado con la paleta abierta va a lo que se busca.
    pub(super) fn palette_insert(&mut self, s: &str) {
        if let Some(p) = self.palette.as_mut() {
            p.query.push_str(s);
            filter(p);
        }
        self.redraw();
    }

    pub(super) fn palette_click(&mut self, at: Point) {
        let Some(g) = self.palette_geo() else { return };
        if !inside(g.frame, at) {
            self.palette = None;
            self.redraw();
            return;
        }
        if let Some(k) = g.rows.iter().find(|(k, r)| k.is_some() && inside(*r, at)).and_then(|(k, _)| *k) {
            self.palette_run(k);
        }
    }

    /// Ejecuta la orden `k` de las que se ven. Las del menú van después, fuera de este
    /// estado (son métodos de la vista que vuelven a entrar en él).
    fn palette_run(&mut self, k: usize) {
        let Some(p) = self.palette.take() else { return };
        self.redraw();
        let Some(item) = p.shown.get(k).map(|&i| &p.items[i]) else { return };
        match item.act {
            PAct::Sel(name) => unsafe {
                let s = sel(&format!("{name}\0"));
                msg![(); self.view, "performSelector:withObject:afterDelay:", s; Sel, NIL; Id, 0.0f64; f64];
            },
            PAct::Pane(tid, sh) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == tid) {
                    if let Some(pi) = self.tabs[i].pane_index(sh) {
                        self.go_pane(i, pi);
                    }
                }
            }
        }
    }

    /// La paleta, arriba en el centro (como `draw_palette` de app.rs).
    pub(super) unsafe fn draw_palette(&self, ctx: Id) {
        let (Some(p), Some(g)) = (self.palette.as_ref(), self.palette_geo()) else { return };
        let f = g.frame;
        round_fill(ctx, rect(f.o.x + 2.0, f.o.y + 6.0, f.s.w, f.s.h), 12.0, BAR_BG, false);
        round_fill(ctx, rect(f.o.x - 1.0, f.o.y - 1.0, f.s.w + 2.0, f.s.h + 2.0), 11.0, TAB_HOVER, false);
        round_fill(ctx, f, 10.0, TAB_BG, false);
        // Lo que se escribe, con una lupa y cuántas órdenes encajan.
        let mid = g.input.o.y + g.input.s.h / 2.0;
        magnifier(ctx, g.input.o.x + 14.0, mid, TAB_DIM);
        let count = match p.shown.len() {
            1 => "1 orden".to_string(),
            n => format!("{n} órdenes"),
        };
        let cw = text_width(self.ui_small, &count);
        let right = g.input.o.x + g.input.s.w - 12.0;
        draw_text(ctx, self.ui_small, &count, right - cw, mid, cw + 2.0, TAB_DIM);
        let x = g.input.o.x + 34.0;
        let max_w = right - cw - 16.0 - x;
        if p.query.is_empty() {
            fill_rect(ctx, rect(x, mid - 9.0, 1.5, 18.0), CURSOR);
            draw_text(ctx, self.ui_font, "Escribe una orden o el nombre de una pestaña…", x + 4.0, mid, max_w, TAB_DIM);
        } else {
            let tw = text_width(self.ui_font, &p.query).min(max_w);
            draw_text(ctx, self.ui_font, &p.query, x, mid, max_w, FG);
            fill_rect(ctx, rect(x + tw + 1.0, mid - 9.0, 1.5, 18.0), CURSOR);
        }
        fill_rect(ctx, rect(f.o.x, g.input.o.y + g.input.s.h + 2.0, f.s.w, 1.0), TAB_HOVER);
        if p.shown.is_empty() {
            draw_text(ctx, self.ui_font, "Nada coincide", g.input.o.x + 14.0, g.input.o.y + g.input.s.h + 6.0 + PAL_ROW / 2.0, f.s.w - 40.0, TAB_DIM);
        }
        for (e, r) in &g.rows {
            let rmid = r.o.y + r.s.h / 2.0;
            let Some(k) = e else {
                // el título del grupo de la fila siguiente
                let next = g.rows.iter().skip_while(|(_, rr)| rr.o.y <= r.o.y).find_map(|(k, _)| *k);
                if let Some(nk) = next {
                    draw_text(ctx, self.ui_small, p.items[p.shown[nk]].group, r.o.x + 12.0, rmid + 3.0, r.s.w - 24.0, TAB_DIM);
                }
                continue;
            };
            let it = &p.items[p.shown[*k]];
            if *k == p.at {
                round_fill(ctx, *r, 6.0, TAB_HOVER, false);
            }
            let tx = r.o.x + 34.0;
            match it.color {
                Some(c) => fill_oval(ctx, rect(r.o.x + 14.0, rmid - 4.0, 8.0, 8.0), c),
                None => fill_oval(ctx, rect(r.o.x + 16.0, rmid - 2.0, 4.0, 4.0), TAB_DIM),
            }
            let mut end = r.o.x + r.s.w - 10.0;
            if !it.keys.is_empty() {
                let kw = text_width(self.ui_small, it.keys) + 14.0;
                keycap(ctx, self.ui_small, it.keys, end - kw, rmid);
                end -= kw + 10.0;
            }
            draw_text(ctx, self.ui_font, &it.text, tx, rmid, end - tx, FG);
        }
        // Abajo, cómo se usa.
        let fy = f.o.y + f.s.h - 18.0;
        fill_rect(ctx, rect(f.o.x, f.o.y + f.s.h - 36.0, f.s.w, 1.0), TAB_HOVER);
        draw_text(ctx, self.ui_small, "↑↓ elegir    ↩ ejecutar    esc cerrar", f.o.x + 20.0, fy, f.s.w - 40.0, TAB_DIM);
    }
}

/// Deja en `shown` las órdenes que encajan con lo escrito.
fn filter(p: &mut Palette) {
    p.shown = (0..p.items.len()).filter(|&i| crate::layout::matches(&p.query, &format!("{} {}", p.items[i].text, p.items[i].group))).collect();
    p.at = 0;
    p.top = 0;
}

/// Parte un texto en líneas que quepan en `w`.
unsafe fn wrap(font: Id, s: &str, w: f64) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in s.split_whitespace() {
        let last = lines.last_mut().unwrap();
        let try_ = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
        if text_width(font, &try_) <= w || last.is_empty() {
            *last = try_;
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}

/// Una tecla dibujada como pastilla, con su borde izquierdo en `x`. Devuelve su ancho.
unsafe fn keycap(ctx: Id, font: Id, keys: &str, x: f64, mid: f64) -> f64 {
    let w = text_width(font, keys) + 14.0;
    round_fill(ctx, rect(x, mid - 10.0, w, 20.0), 5.0, BAR_BG, false);
    draw_text(ctx, font, keys, x + 7.0, mid, w, TAB_DIM);
    w
}

/// La lupa del recuadro de la paleta.
unsafe fn magnifier(ctx: Id, cx: f64, cy: f64, c: u32) {
    let (r, g, b) = rgbf(c);
    CGContextSetRGBStrokeColor(ctx, r, g, b, 1.0);
    CGContextSetLineWidth(ctx, 1.4);
    CGContextBeginPath(ctx);
    CGContextAddArc(ctx, cx - 1.5, cy - 1.5, 5.0, 0.0, std::f64::consts::TAU, 0);
    CGContextMoveToPoint(ctx, cx + 2.2, cy + 2.2);
    CGContextAddLineToPoint(ctx, cx + 6.0, cy + 6.0);
    CGContextStrokePath(ctx);
}

/// El símbolo de cada estado, con forma propia para que no dependa solo del color: rombo
/// con «!» (te necesita), círculo con visto (terminó), medio círculo (trabajando) y aro
/// (parado).
unsafe fn state_icon(ctx: Id, st: Seen, cx: f64, cy: f64, size: f64) {
    let c = st.color();
    let (r, g, b) = rgbf(c);
    let h = size / 2.0;
    CGContextSetRGBFillColor(ctx, r, g, b, 1.0);
    CGContextSetRGBStrokeColor(ctx, r, g, b, 1.0);
    CGContextSetLineWidth(ctx, 1.5);
    match st {
        Seen::Needs => {
            CGContextBeginPath(ctx);
            CGContextMoveToPoint(ctx, cx, cy - h);
            CGContextAddLineToPoint(ctx, cx + h, cy);
            CGContextAddLineToPoint(ctx, cx, cy + h);
            CGContextAddLineToPoint(ctx, cx - h, cy);
            CGContextClosePath(ctx);
            CGContextFillPath(ctx);
            fill_rect(ctx, rect(cx - 0.75, cy - h * 0.5, 1.5, h * 0.6), BAR_BG);
            fill_rect(ctx, rect(cx - 0.75, cy + h * 0.28, 1.5, 1.5), BAR_BG);
        }
        Seen::Finished => {
            fill_oval(ctx, rect(cx - h, cy - h, size, size), c);
            let (r, g, b) = rgbf(BAR_BG);
            CGContextSetRGBStrokeColor(ctx, r, g, b, 1.0);
            CGContextBeginPath(ctx);
            CGContextMoveToPoint(ctx, cx - h * 0.45, cy);
            CGContextAddLineToPoint(ctx, cx - h * 0.1, cy + h * 0.35);
            CGContextAddLineToPoint(ctx, cx + h * 0.5, cy - h * 0.35);
            CGContextStrokePath(ctx);
        }
        Seen::Working => {
            CGContextBeginPath(ctx);
            CGContextAddArc(ctx, cx, cy, h - 0.75, 0.0, std::f64::consts::TAU, 0);
            CGContextStrokePath(ctx);
            // la mitad izquierda, llena
            CGContextBeginPath(ctx);
            CGContextMoveToPoint(ctx, cx, cy - h + 0.75);
            CGContextAddArc(ctx, cx, cy, h - 0.75, -std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2, 1);
            CGContextClosePath(ctx);
            CGContextFillPath(ctx);
        }
        Seen::Idle => {
            CGContextBeginPath(ctx);
            CGContextAddArc(ctx, cx, cy, h - 0.75, 0.0, std::f64::consts::TAU, 0);
            CGContextStrokePath(ctx);
        }
    }
}

/// Si toca poner al día los «hace X» de la lista (cada 5 s).
pub(super) fn side_due() -> bool {
    thread_local! {
        static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    }
    LAST.with(|l| {
        let due = l.get().is_none_or(|t| t.elapsed() >= Duration::from_secs(5));
        if due {
            l.set(Some(Instant::now()));
        }
        due
    })
}

// ---------------------------------------------------------------- métodos de la vista

/// ⌘⇧B: muestra u oculta la lista de agentes.
pub(super) extern "C" fn toggle_side(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.toggle_side_now());
}

/// ⌘⇧P: abre o cierra la paleta de órdenes.
pub(super) extern "C" fn toggle_palette(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.toggle_palette_now());
}

/// ⌘D: divide el panel activo a lo ancho.
pub(super) extern "C" fn split_right(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.split(false));
}

/// ⌘⇧D: divide el panel activo a lo alto.
pub(super) extern "C" fn split_down(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.split(true));
}

/// Cambiar el nombre de la pestaña activa (desde la paleta).
pub(super) extern "C" fn rename_active(_: Id, _: Sel, _sender: Id) {
    with_ui(|u| u.start_rename(u.active));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los trozos de cada panel y las rayas entre ellos.
    #[test]
    fn frames_and_seps() {
        let mut n = Node::Leaf(1);
        n.split(1, 2, false);
        n.split(2, 3, true);
        let area = rect(100.0, 36.0, 1001.0, 800.0);
        let mut f = Vec::new();
        frames_of(&n, area, &mut f);
        assert_eq!(f.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!((f[0].1.o.x, f[0].1.s.w), (100.0, 500.0));
        assert_eq!(f[1].1.o.x, 601.0);
        assert_eq!((f[1].1.o.y + f[1].1.s.h, f[2].1.o.y), (436.0, 437.0));
        let mut s = Vec::new();
        seps_of(&n, area, &mut Vec::new(), &mut s);
        assert_eq!(s.len(), 2);
        assert!(!s[0].down && s[1].down && s[1].path == vec![true]);
    }
}
