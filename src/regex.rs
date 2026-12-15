//! Expresiones regulares mínimas para grep (sintaxis extendida, como `grep -E`):
//!   .  [abc]  [^a-z]  *  +  ?  {n}  {n,}  {n,m}  a|b  ( )  ^  $  \d \w \s \D \W \S \b
//! Motor de vuelta atrás: pequeño y suficiente para líneas de texto.

#[derive(Debug)]
enum Node {
    Char(char),
    Any,
    Class(Vec<(char, char)>, bool), // rangos, negada
    Start,
    End,
    WordB,
    Group(Vec<Vec<Node>>), // alternativas
    Repeat(Box<Node>, usize, usize),
}

pub struct Regex {
    root: Node,
    icase: bool,
}

const MAX: usize = usize::MAX;

impl Regex {
    pub fn new(pattern: &str, icase: bool, fixed: bool) -> Result<Regex, String> {
        let c: Vec<char> = pattern.chars().collect();
        if fixed {
            return Ok(Regex { root: Node::Group(vec![c.into_iter().map(Node::Char).collect()]), icase });
        }
        let mut pos = 0;
        let root = parse_alt(&c, &mut pos)?;
        if pos < c.len() {
            return Err("')' sin '(' de apertura".into());
        }
        Ok(Regex { root, icase })
    }

    /// Primera coincidencia a partir de `from`: (inicio, fin) en índices de carácter.
    pub fn find_at(&self, s: &[char], from: usize) -> Option<(usize, usize)> {
        for start in from..=s.len() {
            let mut end = None;
            if self.node(&self.root, start, s, &mut |p| {
                end = Some(p);
                true
            }) {
                return end.map(|e| (start, e));
            }
        }
        None
    }

    /// Todas las coincidencias (sin solaparse) de una línea.
    pub fn find_all(&self, s: &[char]) -> Vec<(usize, usize)> {
        let mut v = Vec::new();
        let mut pos = 0;
        while pos <= s.len() {
            let Some((a, b)) = self.find_at(s, pos) else { break };
            v.push((a, b));
            pos = if b > a { b } else { b + 1 };
        }
        v
    }

    fn eq(&self, a: char, b: char) -> bool {
        a == b || (self.icase && a.to_lowercase().eq(b.to_lowercase()))
    }

    fn in_class(&self, ranges: &[(char, char)], c: char) -> bool {
        let hit = |c: char| ranges.iter().any(|&(a, b)| a <= c && c <= b);
        hit(c) || (self.icase && (c.to_lowercase().any(hit) || c.to_uppercase().any(hit)))
    }

    fn seq(&self, nodes: &[Node], pos: usize, s: &[char], k: &mut dyn FnMut(usize) -> bool) -> bool {
        match nodes.split_first() {
            None => k(pos),
            Some((n, rest)) => self.node(n, pos, s, &mut |p| self.seq(rest, p, s, k)),
        }
    }

    fn node(&self, n: &Node, pos: usize, s: &[char], k: &mut dyn FnMut(usize) -> bool) -> bool {
        let at = s.get(pos).copied();
        match n {
            Node::Char(c) => at.is_some_and(|x| self.eq(x, *c)) && k(pos + 1),
            Node::Any => at.is_some() && k(pos + 1),
            Node::Class(r, neg) => at.is_some_and(|x| self.in_class(r, x) != *neg) && k(pos + 1),
            Node::Start => pos == 0 && k(pos),
            Node::End => pos == s.len() && k(pos),
            Node::WordB => {
                let before = pos > 0 && is_word(s[pos - 1]);
                let after = at.is_some_and(is_word);
                before != after && k(pos)
            }
            Node::Group(alts) => alts.iter().any(|q| self.seq(q, pos, s, k)),
            Node::Repeat(inner, min, max) => self.rep(inner, *min, *max, 0, pos, s, k),
        }
    }

    /// Repetición voraz: intenta una vez más y, si no, se conforma.
    #[allow(clippy::too_many_arguments)]
    fn rep(&self, inner: &Node, min: usize, max: usize, n: usize, pos: usize, s: &[char], k: &mut dyn FnMut(usize) -> bool) -> bool {
        if n < max && self.node(inner, pos, s, &mut |p| p != pos && self.rep(inner, min, max, n + 1, p, s, k)) {
            return true;
        }
        n >= min && k(pos)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn parse_alt(c: &[char], pos: &mut usize) -> Result<Node, String> {
    let mut alts = vec![parse_seq(c, pos)?];
    while c.get(*pos) == Some(&'|') {
        *pos += 1;
        alts.push(parse_seq(c, pos)?);
    }
    Ok(Node::Group(alts))
}

fn parse_seq(c: &[char], pos: &mut usize) -> Result<Vec<Node>, String> {
    let mut seq = Vec::new();
    while let Some(&ch) = c.get(*pos) {
        if ch == '|' || ch == ')' {
            break;
        }
        *pos += 1;
        let atom = match ch {
            '(' => {
                let g = parse_alt(c, pos)?;
                if c.get(*pos) != Some(&')') {
                    return Err("falta ')'".into());
                }
                *pos += 1;
                g
            }
            '[' => parse_class(c, pos)?,
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '\\' => {
                let e = *c.get(*pos).ok_or("'\\' al final del patrón")?;
                *pos += 1;
                escape(e)
            }
            x => Node::Char(x),
        };
        seq.push(quantifiers(c, pos, atom));
    }
    Ok(seq)
}

fn quantifiers(c: &[char], pos: &mut usize, mut atom: Node) -> Node {
    loop {
        let (min, max) = match c.get(*pos) {
            Some('*') => (0, MAX),
            Some('+') => (1, MAX),
            Some('?') => (0, 1),
            Some('{') => match braces(&c[*pos..]) {
                Some((a, b, len)) => {
                    *pos += len - 1;
                    (a, b)
                }
                None => return atom, // '{' literal
            },
            _ => return atom,
        };
        *pos += 1;
        atom = Node::Repeat(Box::new(atom), min, max);
    }
}

/// {n} {n,} {n,m} -> (min, max, caracteres consumidos)
fn braces(c: &[char]) -> Option<(usize, usize, usize)> {
    let end = c.iter().position(|&x| x == '}')?;
    let inner: String = c[1..end].iter().collect();
    let (a, b) = match inner.split_once(',') {
        Some((a, "")) => (a.parse().ok()?, MAX),
        Some((a, b)) => (a.parse().ok()?, b.parse().ok()?),
        None => {
            let n = inner.parse().ok()?;
            (n, n)
        }
    };
    Some((a, b, end + 1))
}

fn class_of(e: char) -> Option<(Vec<(char, char)>, bool)> {
    let digit = vec![('0', '9')];
    let word = vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')];
    let space = vec![(' ', ' '), ('\t', '\r')];
    Some(match e {
        'd' => (digit, false),
        'D' => (digit, true),
        'w' => (word, false),
        'W' => (word, true),
        's' => (space, false),
        'S' => (space, true),
        _ => return None,
    })
}

fn escape(e: char) -> Node {
    if let Some((r, neg)) = class_of(e) {
        return Node::Class(r, neg);
    }
    match e {
        'b' => Node::WordB,
        't' => Node::Char('\t'),
        'n' => Node::Char('\n'),
        x => Node::Char(x),
    }
}

fn parse_class(c: &[char], pos: &mut usize) -> Result<Node, String> {
    let neg = c.get(*pos) == Some(&'^');
    if neg {
        *pos += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    loop {
        let ch = *c.get(*pos).ok_or("falta ']'")?;
        *pos += 1;
        if ch == ']' && !first {
            break;
        }
        first = false;
        let lo = if ch == '\\' {
            let e = *c.get(*pos).ok_or("falta ']'")?;
            *pos += 1;
            if let Some((r, false)) = class_of(e) {
                ranges.extend(r);
                continue;
            }
            e
        } else {
            ch
        };
        if c.get(*pos) == Some(&'-') && c.get(*pos + 1).is_some_and(|&x| x != ']') {
            let hi = c[*pos + 1];
            *pos += 2;
            ranges.push((lo, hi));
        } else {
            ranges.push((lo, lo));
        }
    }
    Ok(Node::Class(ranges, neg))
}

#[cfg(test)]
mod tests {
    use super::Regex;

    fn m(p: &str, s: &str) -> Option<(usize, usize)> {
        let s: Vec<char> = s.chars().collect();
        Regex::new(p, false, false).unwrap().find_at(&s, 0)
    }

    #[test]
    fn basics() {
        assert_eq!(m("abc", "xxabcxx"), Some((2, 5)));
        assert_eq!(m("a.c", "abc"), Some((0, 3)));
        assert_eq!(m("^ab", "cab"), None);
        assert_eq!(m("b$", "ab"), Some((1, 2)));
        assert_eq!(m("a+", "caaat"), Some((1, 4)));
        assert_eq!(m("colou?r", "color"), Some((0, 5)));
        assert_eq!(m("[0-9]{3}", "ab1234"), Some((2, 5)));
        assert_eq!(m("gato|perro", "un perro"), Some((3, 8)));
        assert_eq!(m("(ab)+c", "xababc"), Some((1, 6)));
        assert_eq!(m("\\d+", "v12.5"), Some((1, 3)));
        assert_eq!(m("\\bfn\\b", "afn fn"), Some((4, 6)));
        assert_eq!(m("[^a-z]", "abC"), Some((2, 3)));
        assert_eq!(m(".*", ""), Some((0, 0)));
    }

    #[test]
    fn icase() {
        let s: Vec<char> = "Hola MUNDO".chars().collect();
        assert_eq!(Regex::new("mundo", true, false).unwrap().find_at(&s, 0), Some((5, 10)));
        assert_eq!(Regex::new("[m]undo", true, false).unwrap().find_at(&s, 0), Some((5, 10)));
    }
}
