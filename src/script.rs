//! Control de flujo con la sintaxis de bash, en una línea o en varias:
//!
//! ```text
//! for f in *.txt; do echo $f; done
//! while test $N -lt 3; do set /a N+=1; done
//! if test -f Cargo.toml; then cargo build; elif test -f package.json; then npm i; else echo nada; fi
//! ```
//!
//! Más `break`, `continue`, `test`/`[` y `true`/`false` (internos). Los `for`/`if` de cmd
//! (`for %i in (*) do ...`, `if exist x ...`) siguen yendo a cmd.exe.

use crate::parse::{lex, Tok};
use crate::shell::Shell;
use crate::term;

enum Node {
    Cmd(String),
    For(String, String, Vec<Node>),
    While(String, Vec<Node>, bool), // until = true
    If(Vec<(String, Vec<Node>)>, Vec<Node>),
}

#[derive(PartialEq)]
enum Flow {
    Normal,
    Break,
    Continue,
}

const OPEN: &[&str] = &["for", "while", "until", "if"];

/// Parte en sentencias por `;` y saltos de línea fuera de comillas y de $( ), y separa
/// las palabras clave que empiezan una sentencia: "do echo x" -> "do", "echo x".
fn statements(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut cur, mut q, mut depth) = (String::new(), None::<char>, 0i32);
    for c in line.chars() {
        match (q, c) {
            (Some(qc), _) if c == qc => q = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => q = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ';' | '\n') if depth <= 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    parts.push(cur);
    let mut out = Vec::new();
    for p in parts {
        let mut p = p.trim().to_string();
        while let Some(kw) = ["do", "then", "else"].iter().find(|k| first_word(&p) == **k && p.len() > k.len()) {
            out.push(kw.to_string());
            p = p[kw.len()..].trim().to_string();
        }
        if !p.is_empty() {
            out.push(p);
        }
    }
    out
}

fn first_word(s: &str) -> String {
    s.split_whitespace().next().unwrap_or("").to_lowercase()
}

/// Palabra clave de la sentencia (para/abre/cierra bloques), o "" si es una orden.
fn keyword(s: &str) -> &'static str {
    let w = first_word(s);
    for k in ["for", "while", "until", "if", "elif"] {
        if w == k && s.len() > k.len() {
            return k;
        }
    }
    for k in ["do", "done", "then", "else", "fi"] {
        if s.trim().eq_ignore_ascii_case(k) {
            return k;
        }
    }
    ""
}

/// ¿Es un bloque de bash (y no el `for`/`if` de cmd)?
pub fn is_block(line: &str) -> bool {
    let st = statements(line);
    let Some(first) = st.first() else { return false };
    match keyword(first) {
        "for" => !first.contains('%') && st.iter().any(|s| keyword(s) == "do"),
        "while" | "until" => true,
        "if" => st.iter().any(|s| keyword(s) == "then"),
        _ => false,
    }
}

/// Parte un texto de varias líneas en órdenes: las líneas sueltas por separado y los
/// bloques for/while/if de varias líneas juntos.
pub fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending = String::new();
    for l in text.split('\n') {
        if !pending.is_empty() {
            pending.push('\n');
        }
        pending.push_str(l);
        if !incomplete(&pending) {
            out.push(std::mem::take(&mut pending));
        }
    }
    if !pending.is_empty() {
        out.push(pending);
    }
    out
}

/// ¿Falta cerrar algún bloque? (para pedir más líneas, como el `>` de bash)
pub fn incomplete(text: &str) -> bool {
    let st = statements(text);
    let Some(first) = st.first() else { return false };
    let bash = match keyword(first) {
        "for" => !first.contains('%') && first.to_lowercase().contains(" in "),
        "while" | "until" => true,
        "if" => st.iter().any(|s| keyword(s) == "then") || text.trim_end().ends_with("then"),
        _ => false,
    };
    if !bash {
        return false;
    }
    let open = st.iter().filter(|s| OPEN.contains(&keyword(s))).count();
    let close = st.iter().filter(|s| matches!(keyword(s), "done" | "fi")).count();
    open > close
}

fn parse(st: &[String], i: &mut usize, stop: &[&str]) -> Result<Vec<Node>, String> {
    let mut out = Vec::new();
    while *i < st.len() {
        let s = &st[*i];
        let k = keyword(s);
        if stop.contains(&k) {
            return Ok(out);
        }
        *i += 1;
        let expect = |i: &mut usize, kw: &str| -> Result<(), String> {
            if st.get(*i).is_some_and(|s| keyword(s) == kw) {
                *i += 1;
                Ok(())
            } else {
                Err(format!("se esperaba «{kw}»"))
            }
        };
        let rest = |s: &str, k: &str| s.trim()[k.len()..].trim().to_string();
        match k {
            "for" => {
                let head = rest(s, "for");
                let (var, items) = head.split_once(char::is_whitespace).ok_or("for: falta la variable")?;
                let items = items.trim();
                let items = items.strip_prefix("in").filter(|r| r.is_empty() || r.starts_with(char::is_whitespace)).ok_or("for: falta «in»")?;
                expect(i, "do")?;
                let body = parse(st, i, &["done"])?;
                expect(i, "done")?;
                out.push(Node::For(var.to_string(), items.trim().to_string(), body));
            }
            "while" | "until" => {
                let cond = rest(s, k);
                expect(i, "do")?;
                let body = parse(st, i, &["done"])?;
                expect(i, "done")?;
                out.push(Node::While(cond, body, k == "until"));
            }
            "if" => {
                let mut branches = Vec::new();
                let mut cond = rest(s, "if");
                let mut otherwise = Vec::new();
                loop {
                    expect(i, "then")?;
                    let body = parse(st, i, &["elif", "else", "fi"])?;
                    branches.push((cond, body));
                    match st.get(*i).map(|s| keyword(s)) {
                        Some("elif") => {
                            cond = rest(&st[*i], "elif");
                            *i += 1;
                        }
                        Some("else") => {
                            *i += 1;
                            otherwise = parse(st, i, &["fi"])?;
                            expect(i, "fi")?;
                            break;
                        }
                        _ => {
                            expect(i, "fi")?;
                            break;
                        }
                    }
                }
                out.push(Node::If(branches, otherwise));
            }
            "" => out.push(Node::Cmd(s.clone())),
            k => return Err(format!("«{k}» inesperado")),
        }
    }
    Ok(out)
}

/// Ejecuta la línea si es un bloque de bash. None: no lo es (sigue el camino normal).
pub fn run(sh: &mut Shell, line: &str) -> Option<i32> {
    if !is_block(line) {
        return None;
    }
    let st = statements(line);
    let mut i = 0;
    match parse(&st, &mut i, &[]) {
        Ok(nodes) if i == st.len() => {
            exec(sh, &nodes);
        }
        Ok(_) => {
            eprintln!("lucqa: «{}» inesperado", st[i]);
            sh.last = 2;
        }
        Err(e) => {
            eprintln!("lucqa: {e}");
            sh.last = 2;
        }
    }
    Some(sh.last)
}

fn exec(sh: &mut Shell, nodes: &[Node]) -> Flow {
    for n in nodes {
        if sh.exit.is_some() || term::interrupted() {
            return Flow::Break;
        }
        match n {
            Node::Cmd(c) => match first_word(c).as_str() {
                "break" => return Flow::Break,
                "continue" => return Flow::Continue,
                _ => {
                    sh.run_line(c);
                }
            },
            Node::For(var, items, body) => {
                let words: Vec<_> = lex(items)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|t| match t {
                        Tok::Word(w) => Some(w),
                        _ => None,
                    })
                    .collect();
                for item in crate::exec::expand_argv(&words, sh.last) {
                    if term::interrupted() {
                        break;
                    }
                    std::env::set_var(var, &item);
                    if exec(sh, body) == Flow::Break {
                        break;
                    }
                }
            }
            Node::While(cond, body, until) => {
                // Como en bash: el código es el de la última vuelta (0 si no hubo ninguna).
                let mut status = 0;
                loop {
                    if term::interrupted() || sh.exit.is_some() {
                        break;
                    }
                    let ok = sh.run_line(cond) == 0;
                    if ok == *until {
                        break;
                    }
                    let f = exec(sh, body);
                    status = sh.last;
                    if f == Flow::Break {
                        break;
                    }
                }
                sh.last = status;
            }
            Node::If(branches, otherwise) => {
                let mut done = false;
                for (cond, body) in branches {
                    if sh.run_line(cond) == 0 {
                        let f = exec(sh, body);
                        if f != Flow::Normal {
                            return f;
                        }
                        done = true;
                        break;
                    }
                }
                if !done {
                    sh.last = 0; // ninguna condición se cumplió: no es un error
                    let f = exec(sh, otherwise);
                    if f != Flow::Normal {
                        return f;
                    }
                }
            }
        }
    }
    Flow::Normal
}

/// `test` y `[ ... ]`: archivos (-e -f -d -s), textos (-z -n = !=), números (-eq -ne
/// -lt -le -gt -ge) y `!` para negar.
pub fn test(args: &[String]) -> i32 {
    let mut a: Vec<&str> = args.iter().map(String::as_str).collect();
    if a.last() == Some(&"]") {
        a.pop();
    }
    let mut neg = false;
    while a.first() == Some(&"!") {
        neg = !neg;
        a.remove(0);
    }
    let num = |s: &str| s.trim().parse::<i64>().ok();
    let r = match a.as_slice() {
        [] => false,
        [s] => !s.is_empty(),
        ["-e", p] => std::path::Path::new(p).exists(),
        ["-f", p] => std::path::Path::new(p).is_file(),
        ["-d", p] => std::path::Path::new(p).is_dir(),
        ["-s", p] => std::fs::metadata(p).is_ok_and(|m| m.len() > 0),
        ["-z", s] => s.is_empty(),
        ["-n", s] => !s.is_empty(),
        [x, "=" | "==", y] => x == y,
        [x, "!=", y] => x != y,
        [x, op, y] => match (num(x), num(y)) {
            (Some(x), Some(y)) => match *op {
                "-eq" => x == y,
                "-ne" => x != y,
                "-lt" => x < y,
                "-le" => x <= y,
                "-gt" => x > y,
                "-ge" => x >= y,
                _ => return 2,
            },
            _ => return 2,
        },
        _ => return 2,
    };
    i32::from(r == neg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_detect() {
        assert_eq!(statements("for f in *; do echo \"a;b\"; done"), ["for f in *", "do", "echo \"a;b\"", "done"]);
        assert!(is_block("for f in a b; do echo $f; done"));
        assert!(!is_block("for %i in (*.txt) do echo %i"));
        assert!(!is_block("if exist x echo y"));
        assert!(is_block("if test -f x; then echo si; fi"));
        assert!(incomplete("for f in a b; do"));
        assert!(incomplete("if test 1 = 1; then"));
        assert!(!incomplete("for f in a b; do echo $f; done"));
        assert!(!incomplete("if exist x echo y"));
        let st = statements("if a; then b; elif c; then d; else e; fi");
        let mut i = 0;
        let n = parse(&st, &mut i, &[]).unwrap();
        assert!(matches!(&n[0], Node::If(b, e) if b.len() == 2 && e.len() == 1));
        assert_eq!(i, st.len());
        let st = statements("for f in a; do echo; fi");
        assert!(parse(&st, &mut 0, &[]).is_err());
    }

    #[test]
    fn tests() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(test(&s(&["3", "-lt", "5"])), 0);
        assert_eq!(test(&s(&["3", "-gt", "5", "]"])), 1);
        assert_eq!(test(&s(&["!", "-z", "x"])), 0);
        assert_eq!(test(&s(&["a", "=", "a"])), 0);
        assert_eq!(test(&s(&["-d", "."])), 0);
    }
}
