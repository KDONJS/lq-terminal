//! Lexer y parser. Las variables se expanden al ejecutar (no al leer la línea),
//! así `set X=1; echo $X` funciona como se espera.

use std::env;

#[derive(Debug, Clone)]
pub enum Seg {
    Lit(String),    // texto sin comillas (los comodines * ? cuentan)
    Quoted(String), // texto entre comillas o escapado con `
    Var(String),    // $VAR o ${VAR}  -> vacío si no existe
    PctVar(String), // %VAR%          -> se deja literal si no existe (como cmd)
    Status,         // $?
    Cmd(String),    // $(orden)   -> su salida, sin el salto final
    Arith(String),  // $((expr))  -> resultado
    Home,           // ~
}

#[derive(Debug, Clone, Default)]
pub struct Word {
    pub segs: Vec<Seg>,
    pub quoted: bool,
}

impl Word {
    fn lit(&mut self, ch: char, quoted: bool) {
        match (self.segs.last_mut(), quoted) {
            (Some(Seg::Lit(s)), false) | (Some(Seg::Quoted(s)), true) => s.push(ch),
            _ => self.segs.push(if quoted {
                Seg::Quoted(ch.to_string())
            } else {
                Seg::Lit(ch.to_string())
            }),
        }
    }

    /// Texto si la palabra es un literal simple (para buscar alias).
    pub fn plain(&self) -> Option<&str> {
        match self.segs.as_slice() {
            [Seg::Lit(s)] => Some(s),
            _ => None,
        }
    }

    /// Expande la palabra. Devuelve (texto, ¿tiene comodines sin comillas?).
    pub fn expand(&self, last: i32) -> (String, bool) {
        let mut s = String::new();
        let mut glob = false;
        for seg in &self.segs {
            match seg {
                Seg::Lit(t) => {
                    glob |= t.contains(['*', '?']);
                    s.push_str(t);
                }
                Seg::Quoted(t) => s.push_str(t),
                Seg::Var(n) => s.push_str(&lookup(n, last).unwrap_or_default()),
                Seg::PctVar(n) => match lookup(n, last) {
                    Some(v) => s.push_str(&v),
                    None => {
                        s.push('%');
                        s.push_str(n);
                        s.push('%');
                    }
                },
                Seg::Status => s.push_str(&last.to_string()),
                Seg::Cmd(c) => s.push_str(&capture(c)),
                Seg::Arith(e) => match crate::arith::eval(e) {
                    Ok(v) => s.push_str(&v.to_string()),
                    Err(err) => eprintln!("lucqa: $(({e})): {err}"),
                },
                Seg::Home => s.push_str(&home()),
            }
        }
        (s, glob)
    }
}

/// Salida de una orden para `$(...)`: la ejecuta otra instancia de la shell (con la
/// misma carpeta y variables) y recoge lo que escribe.
fn capture(cmd: &str) -> String {
    let Ok(exe) = env::current_exe() else { return String::new() };
    let out = std::process::Command::new(exe)
        .arg("-c")
        .arg(cmd)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .output();
    let Ok(out) = out else { return String::new() };
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.trim_end_matches(['\r', '\n']).replace("\r\n", "\n")
}

/// Fin de un `(...)` que empieza en `from` (el índice tras el paréntesis abierto),
/// respetando paréntesis anidados y comillas.
fn close_paren(c: &[char], from: usize) -> Option<usize> {
    let (mut depth, mut q) = (1, None::<char>);
    for (k, &x) in c.iter().enumerate().skip(from) {
        match (q, x) {
            (Some(qc), _) if x == qc => q = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => q = Some(x),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn home() -> String {
    if cfg!(windows) {
        env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())
    } else {
        env::var("HOME").unwrap_or_else(|_| "/".into())
    }
}

/// Variable de entorno o, si no existe, una de las dinámicas de cmd y de bash.
fn lookup(name: &str, last: i32) -> Option<String> {
    if let Ok(v) = env::var(name) {
        return Some(v);
    }
    let t = || crate::term::now();
    let cwd = || env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    Some(match name.to_ascii_uppercase().as_str() {
        "ERRORLEVEL" => last.to_string(),
        "CD" | "PWD" => cwd(),
        "HOME" => home(),
        "USER" => env::var("USERNAME").ok()?,
        "HOSTNAME" => env::var("COMPUTERNAME").ok()?,
        "RANDOM" => (random() % 32768).to_string(),
        "DATE" => {
            let t = t();
            format!("{:02}/{:02}/{:04}", t.day, t.month, t.year)
        }
        "TIME" => {
            let t = t();
            format!("{:2}:{:02}:{:02},{:02}", t.hour, t.minute, t.second, t.ms / 10)
        }
        _ => return None,
    })
}

/// Números pseudoaleatorios (xorshift) para %RANDOM%: suficiente para scripts.
fn random() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEED: AtomicU64 = AtomicU64::new(0);
    let mut x = SEED.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    SEED.store(x, Ordering::Relaxed);
    x
}

#[derive(Debug, Clone)]
pub enum Tok {
    Word(Word),
    Pipe,     // |
    And,      // &&
    Or,       // ||
    Semi,     // ; o &  (& funciona como en cmd: ejecutar en secuencia)
    Out,      // >
    Append,   // >>
    In,       // <
    ErrOut,    // 2>
    ErrAppend, // 2>>
    ErrToOut,  // 2>&1
    OutToErr,  // >&2 (1>&2)
    AllOut,    // &> (salida y errores al mismo archivo)
    AllAppend, // &>>
}

pub fn lex(line: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        let nx = c.get(i + 1).copied();
        match c[i] {
            ' ' | '\t' | '\r' | '\n' => i += 1,
            '#' => break, // comentario
            '|' if nx == Some('|') => (out.push(Tok::Or), i += 2).1,
            '|' => (out.push(Tok::Pipe), i += 1).1,
            '&' if nx == Some('&') => (out.push(Tok::And), i += 2).1,
            '&' if nx == Some('>') && c.get(i + 2) == Some(&'>') => (out.push(Tok::AllAppend), i += 3).1,
            '&' if nx == Some('>') => (out.push(Tok::AllOut), i += 2).1,
            '&' | ';' => (out.push(Tok::Semi), i += 1).1,
            '>' if nx == Some('&') && c.get(i + 2) == Some(&'2') => (out.push(Tok::OutToErr), i += 3).1,
            '>' if nx == Some('&') && c.get(i + 2) == Some(&'1') => i += 3, // >&1: ya va ahí
            '>' if nx == Some('>') => (out.push(Tok::Append), i += 2).1,
            '>' => (out.push(Tok::Out), i += 1).1,
            // 1> y 1>> son > y >> (y 1>&2, >&2)
            '1' if nx == Some('>') => i += 1,
            '<' => (out.push(Tok::In), i += 1).1,
            '2' if nx == Some('>') => {
                if c.get(i + 2) == Some(&'&') && c.get(i + 3) == Some(&'1') {
                    out.push(Tok::ErrToOut);
                    i += 4;
                } else if c.get(i + 2) == Some(&'>') {
                    out.push(Tok::ErrAppend);
                    i += 3;
                } else {
                    out.push(Tok::ErrOut);
                    i += 2;
                }
            }
            _ => {
                let (w, j) = word(&c, i)?;
                out.push(Tok::Word(w));
                i = j;
            }
        }
    }
    Ok(out)
}

fn word(c: &[char], mut i: usize) -> Result<(Word, usize), String> {
    let start = i;
    let mut w = Word::default();
    while i < c.len() {
        match c[i] {
            ' ' | '\t' | '\r' | '\n' | '|' | '&' | ';' | '>' | '<' => break,
            '\'' => {
                let s = i + 1;
                let end = c[s..].iter().position(|&x| x == '\'').ok_or("comilla ' sin cerrar")?;
                w.segs.push(Seg::Quoted(c[s..s + end].iter().collect()));
                w.quoted = true;
                i = s + end + 1;
            }
            '"' => {
                w.quoted = true;
                w.segs.push(Seg::Quoted(String::new()));
                i += 1;
                loop {
                    match c.get(i) {
                        None => return Err("comilla \" sin cerrar".into()),
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some('`') if i + 1 < c.len() => {
                            w.lit(c[i + 1], true);
                            i += 2;
                        }
                        Some('$') | Some('%') => i = var(c, i, &mut w, true),
                        Some(&x) => {
                            w.lit(x, true);
                            i += 1;
                        }
                    }
                }
            }
            // ` es el carácter de escape (como en PowerShell): \ queda libre para las rutas.
            '`' => {
                if let Some(&x) = c.get(i + 1) {
                    w.lit(x, true);
                }
                i += 2;
            }
            '$' | '%' => i = var(c, i, &mut w, false),
            '~' if i == start && matches!(c.get(i + 1), None | Some(' ' | '\t' | '\\' | '/')) => {
                w.segs.push(Seg::Home);
                i += 1;
            }
            x => {
                w.lit(x, false);
                i += 1;
            }
        }
    }
    Ok((w, i))
}

fn var(c: &[char], i: usize, w: &mut Word, q: bool) -> usize {
    let is_id = |x: char| x.is_alphanumeric() || x == '_';
    if c[i] == '$' {
        match c.get(i + 1) {
            Some('?') => {
                w.segs.push(Seg::Status);
                i + 2
            }
            Some('(') if c.get(i + 2) == Some(&'(') => match close_paren(c, i + 3) {
                // $(( expr )): la expresión acaba en "))"
                Some(end) if c.get(end + 1) == Some(&')') => {
                    w.segs.push(Seg::Arith(c[i + 3..end].iter().collect()));
                    end + 2
                }
                _ => (w.lit('$', q), i + 1).1,
            },
            Some('(') => match close_paren(c, i + 2) {
                Some(end) => {
                    w.segs.push(Seg::Cmd(c[i + 2..end].iter().collect()));
                    end + 1
                }
                None => (w.lit('$', q), i + 1).1,
            },
            Some('{') => match c[i + 2..].iter().position(|&x| x == '}') {
                Some(end) => {
                    w.segs.push(Seg::Var(c[i + 2..i + 2 + end].iter().collect()));
                    i + 3 + end
                }
                None => (w.lit('$', q), i + 1).1,
            },
            Some(&x) if is_id(x) => {
                let mut j = i + 1;
                while j < c.len() && is_id(c[j]) {
                    j += 1;
                }
                w.segs.push(Seg::Var(c[i + 1..j].iter().collect()));
                j
            }
            _ => (w.lit('$', q), i + 1).1,
        }
    } else {
        let mut j = i + 1;
        while j < c.len() && !matches!(c[j], '%' | '"') && !c[j].is_whitespace() {
            j += 1;
        }
        if j < c.len() && c[j] == '%' && j > i + 1 {
            w.segs.push(Seg::PctVar(c[i + 1..j].iter().collect()));
            j + 1
        } else {
            w.lit('%', q);
            i + 1
        }
    }
}

#[derive(Debug, Default)]
pub struct Redirs {
    pub stdin: Option<Word>,
    pub stdout: Option<(Word, bool)>, // (destino, append)
    pub stderr: Option<Word>,
    pub err_append: bool,
    pub err_to_out: bool,
    pub out_to_err: bool,
}

#[derive(Debug, Default)]
pub struct Cmd {
    pub argv: Vec<Word>,
    pub redir: Redirs,
}

impl Cmd {
    fn is_empty(&self) -> bool {
        self.argv.is_empty()
            && self.redir.stdin.is_none()
            && self.redir.stdout.is_none()
            && self.redir.stderr.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Conn {
    Seq,
    And,
    Or,
}

pub type Pipeline = Vec<Cmd>;

/// Convierte tokens en una lista de pipelines unidos por ; && ||
pub fn parse(toks: Vec<Tok>) -> Result<Vec<(Conn, Pipeline)>, String> {
    let mut list = Vec::new();
    let mut pl: Pipeline = Vec::new();
    let mut cur = Cmd::default();
    let mut conn = Conn::Seq;
    let mut it = toks.into_iter();

    while let Some(t) = it.next() {
        match t {
            Tok::Word(w) => cur.argv.push(w),
            Tok::ErrToOut => cur.redir.err_to_out = true,
            Tok::OutToErr => cur.redir.out_to_err = true,
            Tok::Out | Tok::Append | Tok::In | Tok::ErrOut | Tok::ErrAppend | Tok::AllOut | Tok::AllAppend => {
                let Some(Tok::Word(target)) = it.next() else {
                    return Err("falta el archivo después de la redirección".into());
                };
                match t {
                    Tok::Out => cur.redir.stdout = Some((target, false)),
                    Tok::Append => cur.redir.stdout = Some((target, true)),
                    Tok::In => cur.redir.stdin = Some(target),
                    Tok::AllOut | Tok::AllAppend => {
                        cur.redir.stdout = Some((target, matches!(t, Tok::AllAppend)));
                        cur.redir.err_to_out = true;
                    }
                    _ => {
                        cur.redir.stderr = Some(target);
                        cur.redir.err_append = matches!(t, Tok::ErrAppend);
                    }
                }
            }
            Tok::Pipe => {
                if cur.is_empty() {
                    return Err("'|' sin comando delante".into());
                }
                pl.push(std::mem::take(&mut cur));
            }
            Tok::And | Tok::Or | Tok::Semi => {
                if !cur.is_empty() {
                    pl.push(std::mem::take(&mut cur));
                } else if !pl.is_empty() {
                    return Err("'|' sin comando detrás".into());
                }
                let next = match t {
                    Tok::And => Conn::And,
                    Tok::Or => Conn::Or,
                    _ => Conn::Seq,
                };
                if pl.is_empty() {
                    if next != Conn::Seq || conn != Conn::Seq {
                        return Err("falta un comando junto a && / ||".into());
                    }
                    continue;
                }
                list.push((conn, std::mem::take(&mut pl)));
                conn = next;
            }
        }
    }
    if !cur.is_empty() {
        pl.push(cur);
    } else if !pl.is_empty() {
        return Err("'|' sin comando detrás".into());
    }
    if !pl.is_empty() {
        list.push((conn, pl));
    } else if conn != Conn::Seq {
        return Err("falta un comando después de && / ||".into());
    }
    Ok(list)
}

#[cfg(test)]
mod redir_tests {
    use super::*;

    fn one(line: &str) -> Redirs {
        let mut l = parse(lex(line).unwrap()).unwrap();
        let (_, mut pl) = l.remove(0);
        pl.remove(0).redir
    }

    #[test]
    fn redirections() {
        assert!(one("echo hola >&2").out_to_err);
        assert!(one("echo hola 1>&2").out_to_err);
        let r = one("echo hola 1>uno.txt");
        assert!(r.stdout.is_some_and(|(_, append)| !append));
        let r = one("nada 2>>err.txt");
        assert!(r.stderr.is_some() && r.err_append);
        let r = one("cargo build &> todo.log");
        assert!(r.err_to_out && r.stdout.is_some_and(|(_, append)| !append));
        let r = one("cargo build &>> todo.log");
        assert!(r.err_to_out && r.stdout.is_some_and(|(_, append)| append));
        assert!(one("echo 21>x").stdout.is_some());
    }
}
