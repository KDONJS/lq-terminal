//! Lo que la terminal comparte en Windows y en macOS sobre paneles, la lista de agentes y
//! la paleta de órdenes: cómo se reparten los paneles de una pestaña (y cómo se guardan en
//! la sesión), en qué grupo de la lista va cada agente y qué órdenes encajan con lo que se
//! escribe en la paleta. Lo que se dibuja y dónde lo pone cada sistema (`app.rs`, `mac.rs`).

use crate::status::{strip_status, tab_label, Agent};

/// Cómo se reparten los paneles de una pestaña: uno solo, o dos partes de un trozo (lado
/// a lado o una encima de otra), cada una a su vez repartida igual.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Leaf(usize), // el id de la shell del panel
    Split { down: bool, at: f32, a: Box<Node>, b: Box<Node> },
}

impl Node {
    /// Los paneles, de izquierda a derecha y de arriba abajo.
    pub fn leaves(&self, out: &mut Vec<usize>) {
        match self {
            Node::Leaf(id) => out.push(*id),
            Node::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    /// El nodo al final de `path` (false: parte a, true: parte b).
    pub fn at_path(&mut self, path: &[bool]) -> &mut Node {
        match (path.split_first(), self) {
            (Some((&side, rest)), Node::Split { a, b, .. }) => if side { b } else { a }.at_path(rest),
            (_, n) => n,
        }
    }

    /// Parte el panel `id` en dos: él queda en la primera parte y `new` en la segunda.
    pub fn split(&mut self, id: usize, new: usize, down: bool) -> bool {
        match self {
            Node::Leaf(x) if *x == id => {
                *self = Node::Split { down, at: 0.5, a: Box::new(Node::Leaf(id)), b: Box::new(Node::Leaf(new)) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => a.split(id, new, down) || b.split(id, new, down),
        }
    }

    /// Quita el panel `id`: su hermano se queda con todo el trozo.
    pub fn remove(&mut self, id: usize) -> bool {
        let Node::Split { a, b, .. } = self else { return false };
        let keep = match (&**a, &**b) {
            (Node::Leaf(x), _) if *x == id => Some((**b).clone()),
            (_, Node::Leaf(x)) if *x == id => Some((**a).clone()),
            _ => None,
        };
        match keep {
            Some(n) => {
                *self = n;
                true
            }
            None => a.remove(id) || b.remove(id),
        }
    }

    /// Las dos partes de un trozo (x, ancho) o (y, alto) y dónde va la raya entre ellas:
    /// `(inicio de a, tamaño de a, inicio de b, tamaño de b)`.
    #[cfg_attr(windows, allow(dead_code))] // Windows reparte en píxeles enteros (`app.rs`)
    pub fn cut_span(start: f64, len: f64, at: f32, gap: f64) -> (f64, f64, f64, f64) {
        let a = (len * at as f64).floor();
        (start, a, start + a + gap, (len - a - gap).max(0.0))
    }

    /// Para la sesión: `(|0.500,0,(-0.400,1,2))` es «el 0 a la izquierda y, a la derecha,
    /// el 1 encima del 2». Las hojas son la posición de cada panel en la pestaña.
    pub fn encode(&self, index: &dyn Fn(usize) -> usize) -> String {
        match self {
            Node::Leaf(id) => index(*id).to_string(),
            Node::Split { down, at, a, b } => format!("({}{:.3},{},{})", if *down { '-' } else { '|' }, at, a.encode(index), b.encode(index)),
        }
    }

    /// Lo contrario de `encode`, con las hojas en posiciones (0..n, cada una una vez) y n.
    /// `None` si el texto no es válido.
    pub fn decode(text: &str) -> Option<(Node, usize)> {
        fn node(s: &mut &str) -> Option<Node> {
            if let Some(rest) = s.strip_prefix('(') {
                let down = match rest.chars().next()? {
                    '-' => true,
                    '|' => false,
                    _ => return None,
                };
                let (at, rest) = rest[1..].split_once(',')?;
                let at: f32 = at.parse().ok().filter(|a: &f32| (0.05..=0.95).contains(a))?;
                *s = rest;
                let a = node(s)?;
                *s = s.strip_prefix(',')?;
                let b = node(s)?;
                *s = s.strip_prefix(')')?;
                Some(Node::Split { down, at, a: Box::new(a), b: Box::new(b) })
            } else {
                let n = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
                let leaf = s[..n].parse().ok()?;
                *s = &s[n..];
                Some(Node::Leaf(leaf))
            }
        }
        let mut s = text.trim();
        let n = node(&mut s)?;
        let mut seen = Vec::new();
        n.leaves(&mut seen);
        seen.sort_unstable();
        (s.is_empty() && seen.iter().enumerate().all(|(i, &l)| i == l) && seen.len() <= 16).then_some((n, seen.len()))
    }

    /// Cambia cada hoja por lo que diga `f` (de posición a id de shell).
    pub fn map(&mut self, f: &dyn Fn(usize) -> usize) {
        match self {
            Node::Leaf(x) => *x = f(*x),
            Node::Split { a, b, .. } => {
                a.map(f);
                b.map(f);
            }
        }
    }
}

/// Los cuatro estados de un agente en la lista, por urgencia (el orden de los grupos).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Seen {
    Needs,    // pide algo
    Finished, // terminó sin que se viera
    Working,
    Idle, // terminó y ya se vio
}

impl Seen {
    /// En qué grupo de la lista va un agente (None: no hay agente).
    pub fn of(agent: Agent, unseen: bool) -> Option<Seen> {
        match agent {
            Agent::No => None,
            Agent::Waiting => Some(Seen::Needs),
            Agent::Done if unseen => Some(Seen::Finished),
            Agent::Done => Some(Seen::Idle),
            Agent::Working => Some(Seen::Working),
        }
    }

    /// Ámbar, verde, azul y gris: los del punto de cada pestaña.
    pub fn color(self) -> u32 {
        match self {
            Seen::Needs => 0xE0AF68,
            Seen::Finished => 0x9ECE6A,
            Seen::Working => 0x7AA2F7,
            Seen::Idle => 0x7A82A8,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Seen::Needs => "te necesita",
            Seen::Finished => "terminó",
            Seen::Working => "trabajando",
            Seen::Idle => "parado",
        }
    }

    pub fn group(self) -> &'static str {
        match self {
            Seen::Needs => "TE NECESITAN",
            Seen::Finished => "TERMINARON SIN QUE LOS VIERAS",
            Seen::Working => "TRABAJANDO",
            Seen::Idle => "PARADOS",
        }
    }
}

/// Cómo se llama el agente de un panel: lo que dijo él mismo (OSC 7501) o lo que se ve en
/// el título.
pub fn agent_app(said: Option<&str>, title: &str) -> String {
    if let Some(a) = said.filter(|a| !a.is_empty()) {
        return a.to_string();
    }
    let t = strip_status(tab_label(title)).to_lowercase();
    for k in ["claude", "codex", "opencode", "gemini", "copilot", "cursor", "aider", "pi"] {
        if t.split(|c: char| !c.is_alphanumeric()).any(|w| w == k) {
            return k.into();
        }
    }
    "agente".into()
}

/// Minúsculas, sin tildes y la ñ como n: «Pestaña» y «pestana» son lo mismo al buscar.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Si una orden de la paleta encaja con lo escrito: todas las palabras, en cualquier orden.
pub fn matches(query: &str, text: &str) -> bool {
    let hay = fold(text);
    fold(query).split_whitespace().all(|w| hay.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_session_text() {
        let mut n = Node::Leaf(1);
        assert!(n.split(1, 2, false));
        assert!(n.split(2, 3, true));
        assert!(!n.split(9, 10, true));
        let mut l = Vec::new();
        n.leaves(&mut l);
        assert_eq!(l, vec![1, 2, 3]);
        if let Node::Split { at, .. } = n.at_path(&[true]) {
            *at = 0.25;
        }
        let text = n.encode(&|id| id - 1);
        assert_eq!(text, "(|0.500,0,(-0.250,1,2))");
        let (mut back, count) = Node::decode(&text).unwrap();
        assert_eq!(count, 3);
        back.map(&|j| j + 1);
        assert_eq!(back, n);
        for bad in ["", "(|0.5,0,0)", "(|0.5,0,2)", "(x0.5,0,1)", "(|0.5,0,1", "(|1.5,0,1)", "(|0.5,0,1)x", "0,1"] {
            assert!(Node::decode(bad).is_none(), "{bad}");
        }
        assert_eq!(Node::decode("0").map(|d| d.1), Some(1));
        assert!(n.remove(2));
        assert_eq!(n, Node::Split { down: false, at: 0.5, a: Box::new(Node::Leaf(1)), b: Box::new(Node::Leaf(3)) });
        assert!(n.remove(1));
        assert_eq!(n, Node::Leaf(3));
        assert!(!n.remove(3));
        assert_eq!(Node::cut_span(100.0, 1001.0, 0.5, 1.0), (100.0, 500.0, 601.0, 500.0));
    }

    #[test]
    fn list_and_palette() {
        assert_eq!(Seen::of(Agent::Waiting, false), Some(Seen::Needs));
        assert_eq!(Seen::of(Agent::Done, true), Some(Seen::Finished));
        assert_eq!(Seen::of(Agent::Done, false), Some(Seen::Idle));
        assert_eq!(Seen::of(Agent::No, true), None);
        assert!(Seen::Needs < Seen::Finished && Seen::Working < Seen::Idle);
        assert_eq!(agent_app(Some("mi-agente"), "x"), "mi-agente");
        assert_eq!(agent_app(None, "✳ Claude Code"), "claude");
        assert_eq!(agent_app(Some(""), "pwsh"), "agente");
        assert!(matches("PESTANA nue", "Nueva pestaña"));
        assert!(matches("", "lo que sea"));
        assert!(!matches("dividir x", "Dividir abajo"));
    }
}
