//! Utilidades tipo Linux que Windows no trae: grep, head, tail, wc, sort, uniq, find,
//! tee, sleep, basename, dirname, date. Todas leen archivos o la entrada del pipe.

use crate::builtins::{Io, R};
use crate::exec::{msg, wild, Input};
use crate::regex::Regex;
use crate::term::{self, sgr};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Opciones estilo getopt: `-abc`, `-n 5`, `-n5`, `-5` (equivale a -n 5), `--`.
struct Opts {
    flags: String,
    vals: HashMap<char, String>,
    rest: Vec<String>,
}

impl Opts {
    fn has(&self, c: char) -> bool {
        self.flags.contains(c)
    }
}

fn opts(a: &[String], with_value: &str, allowed: &str) -> Result<Opts, String> {
    let mut o = Opts { flags: String::new(), vals: HashMap::new(), rest: Vec::new() };
    let mut i = 0;
    while i < a.len() {
        let s = &a[i];
        if s == "--" {
            o.rest.extend(a[i + 1..].iter().cloned());
            break;
        }
        if s.len() > 1 && s.starts_with('-') {
            let body = &s[1..];
            if body.chars().all(|c| c.is_ascii_digit()) && with_value.contains('n') {
                o.vals.insert('n', body.to_string());
                i += 1;
                continue;
            }
            for (j, c) in body.char_indices() {
                if with_value.contains(c) {
                    let v = if j + 1 < body.len() {
                        body[j + 1..].to_string()
                    } else {
                        i += 1;
                        a.get(i).cloned().ok_or(format!("falta el valor de -{c}"))?
                    };
                    o.vals.insert(c, v);
                    break;
                }
                if !allowed.contains(c) {
                    return Err(format!("opción desconocida -{c}"));
                }
                o.flags.push(c);
            }
        } else {
            o.rest.push(s.clone());
        }
        i += 1;
    }
    Ok(o)
}

fn number(o: &Opts, c: char, def: usize) -> Result<usize, String> {
    match o.vals.get(&c) {
        Some(v) => v.parse().map_err(|_| format!("número no válido: {v}")),
        None => Ok(def),
    }
}

/// Fuentes de texto: los archivos indicados o, si no hay, la entrada (pipe o teclado).
fn sources(files: &[String], t: &mut Io) -> Vec<(String, Result<String, String>)> {
    if files.is_empty() {
        let mut buf = Vec::new();
        let input = std::mem::replace(&mut t.input, Input::Inherit);
        let r = input.reader().read_to_end(&mut buf).map_err(|e| msg(&e));
        return vec![("(entrada)".into(), r.map(|_| String::from_utf8_lossy(&buf).into_owned()))];
    }
    files
        .iter()
        .map(|f| (f.clone(), fs::read(f).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| msg(&e))))
        .collect()
}

fn out(t: &mut Io, s: &str) -> io::Result<()> {
    t.out.write_all(s.as_bytes())?;
    t.out.write_all(b"\n")
}

/// Escribir ignorando "tubería rota" (p. ej. `grep x | head -1`).
fn done(r: io::Result<()>) -> Result<(), String> {
    match r {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(msg(&e)),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------- grep

pub fn grep(a: &[String], t: &mut Io) -> R {
    let o = opts(a, "e", "ivnclrRFEhHwsq")?;
    let mut rest = o.rest.clone();
    let pattern = match o.vals.get(&'e') {
        Some(p) => p.clone(),
        None if !rest.is_empty() => rest.remove(0),
        None => return Err("uso: grep [-ivnclrFw] PATRÓN [ARCHIVO...]".into()),
    };
    let fixed = o.has('F') || !pattern.contains(['.', '[', '(', '*', '+', '?', '{', '|', '^', '$', '\\']);
    let pattern = if o.has('w') { format!("\\b({})\\b", if fixed { escape(&pattern) } else { pattern }) } else { pattern };
    let fixed = fixed && !o.has('w');
    let re = Regex::new(&pattern, o.has('i'), fixed)?;
    let recursive = o.has('r') || o.has('R');

    let mut files: Vec<String> = Vec::new();
    if recursive && rest.is_empty() {
        rest.push(".".into());
    }
    for f in &rest {
        let p = Path::new(f);
        if p.is_dir() {
            if recursive {
                walk_files(p, &mut files);
            } else if !o.has('s') {
                let _ = writeln!(t.err, "grep: {f}: es un directorio");
            }
        } else {
            files.push(f.clone());
        }
    }
    let show_name = (files.len() > 1 || recursive) && !o.has('h') || o.has('H');
    let color = t.tty && term::color();
    let mut any = false;

    let srcs = if rest.is_empty() { sources(&[], t) } else { Vec::new() };
    let file_srcs = files.iter().map(|f| {
        let r = fs::read(f).map_err(|e| msg(&e)).and_then(|b| {
            if b.iter().take(8000).any(|&x| x == 0) {
                Err("binario".into())
            } else {
                Ok(String::from_utf8_lossy(&b).into_owned())
            }
        });
        (f.clone(), r)
    });
    for (name, text) in srcs.into_iter().chain(file_srcs) {
        if term::interrupted() {
            break;
        }
        let text = match text {
            Ok(x) => x,
            Err(e) if e == "binario" => continue,
            Err(e) => {
                if !o.has('s') {
                    let _ = writeln!(t.err, "grep: {name}: {e}");
                }
                continue;
            }
        };
        let lines: Vec<&str> = text.lines().collect();
        let hits = match_lines(&re, &lines);
        let mut count = 0;
        for (i, (line, spans)) in lines.iter().zip(&hits).enumerate() {
            let matched = spans.is_some() != o.has('v');
            if !matched {
                continue;
            }
            count += 1;
            any = true;
            if o.has('q') {
                return Ok(0);
            }
            if o.has('c') || o.has('l') {
                continue;
            }
            let mut s = String::new();
            if show_name {
                s += &sgr("35", &name, color);
                s += &sgr("36", ":", color);
            }
            if o.has('n') {
                s += &sgr("32", &(i + 1).to_string(), color);
                s += &sgr("36", ":", color);
            }
            match spans {
                Some(sp) if color && !o.has('v') => s += &highlight(line, sp),
                _ => s += line,
            }
            done(out(t, &s))?;
        }
        if o.has('l') && count > 0 {
            done(out(t, &sgr("35", &name, color)))?;
        } else if o.has('c') {
            let s = if show_name { format!("{}:{count}", sgr("35", &name, color)) } else { count.to_string() };
            done(out(t, &s))?;
        }
    }
    Ok(if any { 0 } else { 1 })
}

fn escape(s: &str) -> String {
    s.chars().flat_map(|c| if "\\.[]()*+?{}|^$".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

/// Busca en todas las líneas en un hilo con pila grande (el motor es recursivo).
fn match_lines(re: &Regex, lines: &[&str]) -> Vec<Option<Vec<(usize, usize)>>> {
    let work = || {
        lines
            .iter()
            .map(|l| {
                let c: Vec<char> = l.chars().collect();
                let v = re.find_all(&c);
                (!v.is_empty()).then_some(v)
            })
            .collect()
    };
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(256 << 20) // solo se reserva, no se usa salvo líneas enormes
            .spawn_scoped(s, work)
            .ok()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    })
}

fn highlight(line: &str, spans: &[(usize, usize)]) -> String {
    let c: Vec<char> = line.chars().collect();
    let mut s = String::new();
    let mut pos = 0;
    for &(a, b) in spans {
        s.extend(&c[pos..a]);
        s += "\x1b[1;31m";
        s.extend(&c[a..b]);
        s += "\x1b[0m";
        pos = b;
    }
    s.extend(&c[pos..]);
    s
}

fn walk_files(dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut v: Vec<_> = rd.flatten().collect();
    v.sort_by_key(|e| e.file_name());
    for e in v {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(md) = e.metadata() else { continue };
        let p = e.path();
        if is_dir_entry(&md, &p) {
            // carpetas ocultas (.git, .cargo...) y enlaces: se saltan
            if !name.starts_with('.') && crate::builtins::attrs(&md) & 0x400 == 0 {
                walk_files(&p, out);
            }
        } else {
            out.push(display(&p));
        }
    }
}

/// ¿Es una carpeta, contando los enlaces a carpetas (que luego no se recorren)? Con
/// metadatos sin seguir el enlace: en Windows una unión o un enlace a carpeta lleva el
/// atributo de carpeta (pero `is_dir()` es falso); en Unix se mira a dónde apunta.
fn is_dir_entry(md: &fs::Metadata, p: &Path) -> bool {
    let a = crate::builtins::attrs(md);
    a & 0x10 != 0 || (a & 0x400 != 0 && p.is_dir())
}

fn display(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(".\\").or_else(|| s.strip_prefix("./")).map(String::from).unwrap_or(s)
}

// ---------------------------------------------------------------- head / tail

pub fn head(a: &[String], t: &mut Io) -> R {
    let o = opts(a, "nc", "qv")?;
    let n = number(&o, 'n', 10)?;
    let multi = o.rest.len() > 1;
    let mut code = 0;
    let names: Vec<Option<String>> = if o.rest.is_empty() { vec![None] } else { o.rest.iter().cloned().map(Some).collect() };
    for (i, name) in names.iter().enumerate() {
        let reader: Box<dyn Read> = match name {
            None => std::mem::replace(&mut t.input, Input::Inherit).reader(),
            Some(f) => match File::open(f) {
                Ok(fh) => Box::new(fh),
                Err(e) => {
                    let _ = writeln!(t.err, "head: {f}: {}", msg(&e));
                    code = 1;
                    continue;
                }
            },
        };
        if multi {
            done(out(t, &format!("{}==> {} <==", if i > 0 { "\n" } else { "" }, name.as_deref().unwrap_or("-"))))?;
        }
        if let Some(c) = o.vals.get(&'c') {
            let c: u64 = c.parse().map_err(|_| "número no válido")?;
            done(io::copy(&mut reader.take(c), &mut *t.out).map(|_| ()))?;
            continue;
        }
        let mut r = BufReader::new(reader);
        let mut line = Vec::new();
        for _ in 0..n {
            line.clear();
            match r.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => done(t.out.write_all(&line))?,
            }
        }
    }
    Ok(code)
}

pub fn tail(a: &[String], t: &mut Io) -> R {
    let o = opts(a, "n", "fF")?;
    let n = number(&o, 'n', 10)?;
    if o.rest.is_empty() {
        let (_, text) = sources(&[], t).remove(0);
        let text = text?;
        let lines: Vec<&str> = text.lines().collect();
        for l in &lines[lines.len().saturating_sub(n)..] {
            done(out(t, l))?;
        }
        return Ok(0);
    }
    let multi = o.rest.len() > 1;
    for (i, f) in o.rest.iter().enumerate() {
        if multi {
            done(out(t, &format!("{}==> {f} <==", if i > 0 { "\n" } else { "" })))?;
        }
        let mut fh = File::open(f).map_err(|e| format!("{f}: {}", msg(&e)))?;
        let (bytes, mut pos) = last_lines(&mut fh, n).map_err(|e| msg(&e))?;
        done(t.out.write_all(&bytes))?;
        let _ = t.out.flush();
        if o.has('f') || o.has('F') {
            // Seguir el archivo hasta Ctrl+C.
            while !term::interrupted() {
                std::thread::sleep(Duration::from_millis(250));
                let len = fs::metadata(f).map(|m| m.len()).unwrap_or(pos);
                if len < pos {
                    pos = 0; // se truncó o rotó
                }
                if len > pos {
                    let mut fh = File::open(f).map_err(|e| msg(&e))?;
                    fh.seek(SeekFrom::Start(pos)).map_err(|e| msg(&e))?;
                    let mut buf = Vec::new();
                    fh.read_to_end(&mut buf).map_err(|e| msg(&e))?;
                    pos += buf.len() as u64;
                    done(t.out.write_all(&buf))?;
                    let _ = t.out.flush();
                }
            }
        }
    }
    Ok(0)
}

/// Lee desde el final del archivo hacia atrás lo justo para N líneas (vale para logs enormes).
fn last_lines(f: &mut File, n: usize) -> io::Result<(Vec<u8>, u64)> {
    let len = f.metadata()?.len();
    let mut chunk = 64 * 1024u64;
    loop {
        let start = len.saturating_sub(chunk);
        f.seek(SeekFrom::Start(start))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        let body = buf.strip_suffix(b"\n").unwrap_or(&buf);
        let nl: Vec<usize> = body.iter().enumerate().filter(|(_, &b)| b == b'\n').map(|(i, _)| i).collect();
        if nl.len() >= n || start == 0 {
            let cut = if n == 0 { buf.len() } else if nl.len() >= n { nl[nl.len() - n] + 1 } else { 0 };
            let mut out = buf[cut..].to_vec();
            if !out.is_empty() && !out.ends_with(b"\n") {
                out.push(b'\n');
            }
            return Ok((out, len));
        }
        chunk *= 4;
    }
}

// ---------------------------------------------------------------- wc / sort / uniq

pub fn wc(a: &[String], t: &mut Io) -> R {
    let o = opts(a, "", "lwcm")?;
    let all = !(o.has('l') || o.has('w') || o.has('c') || o.has('m'));
    let mut total = (0, 0, 0);
    let srcs = sources(&o.rest, t);
    let n = srcs.len();
    let mut code = 0;
    let show = |t: &mut Io, l: usize, w: usize, c: usize, name: &str| {
        let mut s = String::new();
        if all || o.has('l') {
            s += &format!("{l:>8}");
        }
        if all || o.has('w') {
            s += &format!("{w:>8}");
        }
        if all || o.has('c') || o.has('m') {
            s += &format!("{c:>8}");
        }
        if !o.rest.is_empty() {
            s += &format!(" {name}");
        }
        out(t, &s)
    };
    for (name, text) in srcs {
        let text = match text {
            Ok(x) => x,
            Err(e) => {
                let _ = writeln!(t.err, "wc: {name}: {e}");
                code = 1;
                continue;
            }
        };
        let c = if o.has('m') { text.chars().count() } else { text.len() };
        let (l, w) = (text.matches('\n').count(), text.split_whitespace().count());
        total = (total.0 + l, total.1 + w, total.2 + c);
        done(show(t, l, w, c, &name))?;
    }
    if n > 1 {
        done(show(t, total.0, total.1, total.2, "total"))?;
    }
    Ok(code)
}

fn all_lines(files: &[String], t: &mut Io, cmd: &str) -> Result<Vec<String>, String> {
    let mut v = Vec::new();
    for (name, text) in sources(files, t) {
        v.extend(text.map_err(|e| format!("{cmd}: {name}: {e}"))?.lines().map(String::from));
    }
    Ok(v)
}

pub fn sort(a: &[String], t: &mut Io) -> R {
    let o = opts(a, "", "rnufb")?;
    let mut v = all_lines(&o.rest, t, "sort")?;
    let key = |s: &String| -> String {
        let s = if o.has('b') { s.trim_start() } else { s };
        if o.has('f') {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    if o.has('n') {
        let num = |s: &String| {
            let s = s.trim_start();
            let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(s.len());
            s[..end].parse::<f64>().unwrap_or(0.0)
        };
        v.sort_by(|a, b| num(a).total_cmp(&num(b)).then_with(|| a.cmp(b)));
    } else {
        v.sort_by_key(key);
    }
    if o.has('u') {
        v.dedup_by(|a, b| key(a) == key(b));
    }
    if o.has('r') {
        v.reverse();
    }
    for l in v {
        done(out(t, &l))?;
    }
    Ok(0)
}

pub fn uniq(a: &[String], t: &mut Io) -> R {
    let o = opts(a, "", "cdiu")?;
    let v = all_lines(&o.rest, t, "uniq")?;
    let same = |a: &str, b: &str| if o.has('i') { a.eq_ignore_ascii_case(b) } else { a == b };
    let mut i = 0;
    while i < v.len() {
        let mut j = i + 1;
        while j < v.len() && same(&v[i], &v[j]) {
            j += 1;
        }
        let n = j - i;
        if (!o.has('d') || n > 1) && (!o.has('u') || n == 1) {
            let s = if o.has('c') { format!("{n:>7} {}", v[i]) } else { v[i].clone() };
            done(out(t, &s))?;
        }
        i = j;
    }
    Ok(0)
}

// ---------------------------------------------------------------- find

/// ¿Parece un `find` de Linux? Si no, se usa find.exe de Windows (find "texto" archivo).
pub fn linux_find(a: &[String]) -> bool {
    a.is_empty() || a.iter().any(|s| s.starts_with('-')) || Path::new(&a[0]).is_dir()
}

pub fn find(a: &[String], t: &mut Io) -> R {
    let mut paths = Vec::new();
    let (mut name, mut iname, mut kind, mut maxd, mut mind) = (None, None, None, usize::MAX, 0usize);
    let mut i = 0;
    while i < a.len() {
        let val = || a.get(i + 1).cloned().ok_or(format!("falta el valor de {}", a[i]));
        match a[i].as_str() {
            "-name" => name = Some(val()?),
            "-iname" => iname = Some(val()?),
            "-type" => kind = Some(val()?),
            "-maxdepth" => maxd = val()?.parse().map_err(|_| "número no válido")?,
            "-mindepth" => mind = val()?.parse().map_err(|_| "número no válido")?,
            s if s.starts_with('-') => return Err(format!("opción desconocida {s}")),
            p => {
                paths.push(p.to_string());
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    if paths.is_empty() {
        paths.push(".".into());
    }
    let pat = name.or(iname);
    let color = t.tty && term::color();
    for p in paths {
        let root = PathBuf::from(&p);
        if !root.exists() {
            let _ = writeln!(t.err, "find: {p}: no existe");
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        while let Some((path, depth)) = stack.pop() {
            if term::interrupted() {
                return Ok(130);
            }
            let md = fs::symlink_metadata(&path);
            let is_dir = md.as_ref().is_ok_and(|m| is_dir_entry(m, &path));
            let fname = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone());
            let ok_kind = match kind.as_deref() {
                Some("d") => is_dir,
                Some("f") => !is_dir,
                _ => true,
            };
            let ok_name = pat.as_deref().is_none_or(|pat| wild(pat, &fname));
            if depth >= mind && ok_kind && ok_name {
                let s = path.display().to_string();
                done(out(t, &if is_dir { sgr("1;34", &s, color) } else { s }))?;
            }
            let reparse = md.as_ref().is_ok_and(|m| crate::builtins::attrs(m) & 0x400 != 0);
            if is_dir && depth < maxd && !reparse {
                if let Ok(rd) = fs::read_dir(&path) {
                    let mut kids: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                    kids.sort_by_key(|k| std::cmp::Reverse(k.to_string_lossy().to_lowercase()));
                    stack.extend(kids.into_iter().map(|k| (k, depth + 1)));
                }
            }
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------- pequeñas

pub fn tee(a: &[String], t: &mut Io) -> R {
    let o = opts(a, "", "a")?;
    let mut files = Vec::new();
    for f in &o.rest {
        let fh = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(o.has('a'))
            .truncate(!o.has('a'))
            .open(f)
            .map_err(|e| format!("{f}: {}", msg(&e)))?;
        files.push(fh);
    }
    let mut r = std::mem::replace(&mut t.input, Input::Inherit).reader();
    let mut buf = [0u8; 8192];
    loop {
        let n = r.read(&mut buf).map_err(|e| msg(&e))?;
        if n == 0 {
            break;
        }
        done(t.out.write_all(&buf[..n]))?;
        for f in &mut files {
            f.write_all(&buf[..n]).map_err(|e| msg(&e))?;
        }
    }
    Ok(0)
}

pub fn sleep(a: &[String]) -> R {
    let secs: f64 = a.first().ok_or("uso: sleep SEGUNDOS")?.trim_end_matches('s').parse().map_err(|_| "número no válido")?;
    let end = std::time::Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    while std::time::Instant::now() < end {
        if term::interrupted() {
            return Ok(130);
        }
        std::thread::sleep(Duration::from_millis(50).min(end - std::time::Instant::now()));
    }
    Ok(0)
}

pub fn basename(a: &[String], t: &mut Io) -> R {
    let p = a.first().ok_or("falta el operando")?;
    let mut b = Path::new(p.trim_end_matches(['\\', '/'])).file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned());
    if let Some(suf) = a.get(1) {
        if b.ends_with(suf.as_str()) && b != *suf {
            b.truncate(b.len() - suf.len());
        }
    }
    done(out(t, &b))?;
    Ok(0)
}

pub fn dirname(a: &[String], t: &mut Io) -> R {
    let p = a.first().ok_or("falta el operando")?;
    let d = Path::new(p.trim_end_matches(['\\', '/'])).parent().map(|d| d.display().to_string()).unwrap_or_default();
    done(out(t, if d.is_empty() { "." } else { &d }))?;
    Ok(0)
}

const DAYS: [&str; 7] = ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"];
const MONTHS: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre",
    "diciembre",
];

/// `date` o `date +FORMATO` (%Y %m %d %H %M %S %A %B %j-no %s-no %%)
pub fn date(a: &[String], t: &mut Io) -> R {
    let n = term::now();
    let s = match a.first().and_then(|f| f.strip_prefix('+')) {
        Some(fmt) => {
            let mut s = String::new();
            let mut it = fmt.chars();
            while let Some(c) = it.next() {
                if c != '%' {
                    s.push(c);
                    continue;
                }
                match it.next() {
                    Some('Y') => s += &format!("{:04}", n.year),
                    Some('m') => s += &format!("{:02}", n.month),
                    Some('d') => s += &format!("{:02}", n.day),
                    Some('H') => s += &format!("{:02}", n.hour),
                    Some('M') => s += &format!("{:02}", n.minute),
                    Some('S') => s += &format!("{:02}", n.second),
                    Some('A') => s += DAYS[n.dow as usize % 7],
                    Some('B') => s += MONTHS[(n.month as usize + 11) % 12],
                    Some('F') => s += &format!("{:04}-{:02}-{:02}", n.year, n.month, n.day),
                    Some('T') => s += &format!("{:02}:{:02}:{:02}", n.hour, n.minute, n.second),
                    Some('%') => s.push('%'),
                    Some(x) => {
                        s.push('%');
                        s.push(x);
                    }
                    None => s.push('%'),
                }
            }
            s
        }
        None => format!(
            "{}, {} de {} de {}, {:02}:{:02}:{:02}",
            DAYS[n.dow as usize % 7],
            n.day,
            MONTHS[(n.month as usize + 11) % 12],
            n.year,
            n.hour,
            n.minute,
            n.second
        ),
    };
    done(out(t, &s))?;
    Ok(0)
}
