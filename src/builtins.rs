//! Comandos internos: se ejecutan dentro del proceso, sin lanzar nada.

use crate::exec::{self, msg, Input};
use crate::parse::home;
use crate::shell::Shell;
use crate::term::{self, sgr};
use crate::theme::{file_kind, FileIcons};
use crate::{arith, jump, procs, unix};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{env, fs};

pub struct Io<'a> {
    pub input: Input,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
    pub tty: bool, // salida a la consola (colores / columnas)
}

pub const NAMES: &[&str] = &[
    // archivos y carpetas
    "cd", "cd..", "chdir", "pwd", "pushd", "popd", "dirs", "ls", "cat", "type", "mkdir", "md", "rm", "del",
    "erase", "rmdir", "rd", "cp", "copy", "mv", "move", "ren", "rename", "touch", "z", "tree", "du", "open",
    // texto (estilo Linux)
    "echo", "grep", "head", "tail", "wc", "sort", "uniq", "find", "tee", "basename", "dirname",
    // entorno y sesión
    "set", "export", "unset", "env", "printenv", "path", "which", "where", "alias", "unalias", "history",
    "source", ".", "title", "cls", "clear", "date", "sleep", "true", "false", "ps", "kill", "help", "exit",
    "test", "[",
    // ssh (usa el ssh de Windows)
    "ssh-copy-id",
];

const HELP: &str = "\
lucqa - shell ligera para Windows

Archivos:   ls [-altSr1] · cd [dir|-|~] · pwd · pushd/popd/dirs · cat [-n] · touch · mkdir
            cp [-r] · mv · rm [-rf] · rmdir · find [ruta] [-name P] [-type f|d] [-maxdepth N]
            z palabras (salta a una carpeta frecuente; z -l lista) · tree [-a] [-d] [-L N]
            du [-s] [ruta] (qué ocupa espacio) · open [archivo|carpeta|url]
Texto:      echo [-n] · grep [-ivnclrwF] PATRÓN · head/tail [-n N] [-f] · wc [-lwc]
            sort [-rnuf] · uniq [-cdi] · tee [-a] · basename · dirname
Entorno:    set/export N=v · set /a N=expr · set /p N=pregunta · unset · env · path
            alias n=cmd · unalias · which · history [-c] · source · title · date [+FMT]
SSH:        ssh-copy-id [-i clave] [-p puerto] [usuario@]servidor (copia tu clave pública)
            Tab completa los servidores de ~/.ssh/config y known_hosts en ssh/scp/sftp
Procesos:   ps [filtro] · kill PID|nombre · sleep N · time COMANDO · true · false
Sesión:     cls/clear · exit [n] · Ctrl+L limpia · Ctrl+D sale · Tab completa · ↑/↓ historial
Edición:    → o Fin aceptan la sugerencia gris · Ctrl+→ una palabra · Ctrl+R busca en el historial
            Ctrl+←/→ por palabras · Ctrl+Retroceso/Ctrl+W borran palabra · Ctrl+U/K · Esc borra
            Seleccionar: Mayús+←/→ (con Ctrl por palabras), Mayús+Inicio/Fin, Ctrl+A todo, o el
            ratón en lucqa-term · Retroceso/Supr borran · escribir reemplaza · Ctrl+X corta ·
            Ctrl+C copia · Ctrl+Z deshace · Alt+. último argumento
            Texto pegado con varias líneas: se muestra y espera Enter (Esc lo descarta)
Scripts:    for f in *.txt; do echo $f; done · while COND; do ...; done · until
            if test -f x; then ...; elif ...; else ...; fi · break · continue
            test/[ -e -f -d -s -z -n = != -eq -ne -lt -le -gt -ge ! ]
            $(orden) su salida · $((2*(3+4))) aritmética · !! última orden · !$ su último argumento
            una carpeta sola entra en ella (..  ...  src); Tab la completa
IA:         ? texto  propone una orden (queda escrita para revisarla) · ?? o Alt+E explica
            el último error · ? --clave guarda la clave de Claude · ? ayuda y variables

Comandos de Windows: dir, for, if, start, ver, mklink, assoc... los ejecuta cmd.exe tal cual.
  copy/del/rd/move/sort/find/date/where con opciones /x (p. ej. rd /s /q) también van a cmd.

Operadores:  a | b   a > f   a >> f   a < f   a 2> f   a 2>&1   a && b   a || b   a ; b   a & b
Variables:   $VAR  ${VAR}  %VAR%  $?  %ERRORLEVEL%  %CD%  %DATE%  %TIME%  %RANDOM%  ~
Comillas:    \"con $VAR\"   'literal'   ` escapa un carácter      Comodines: * ?
Inicio:      %USERPROFILE%\\.lucqarc · prompt en LUCQA_PROMPT · historial en .lucqa_history
";

pub fn is_builtin(name: &str) -> bool {
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub type R = Result<i32, String>;

pub fn run(sh: &mut Shell, argv: &[String], t: &mut Io) -> i32 {
    let name = argv[0].to_lowercase();
    let a = &argv[1..];
    let r = match name.as_str() {
        "cd" | "chdir" => cd(sh, a, t),
        "cd.." => cd(sh, &["..".into()], t),
        "pwd" => cwd().map(|p| (wl(t, &p.display().to_string()), 0).1),
        "pushd" => pushd(sh, a, t),
        "popd" => match sh.dirstack.pop() {
            Some(d) => env::set_current_dir(&d).map(|_| 0).map_err(|e| format!("{}: {}", d.display(), msg(&e))),
            None => Err("la pila de directorios está vacía".into()),
        },
        "dirs" => dirs(sh, t),
        "ls" => ls(a, t),
        "z" => z(sh, a, t),
        "tree" => tree(a, t),
        "du" => du(a, t),
        "open" => open(a),
        "ssh-copy-id" => ssh_copy_id(a, t),
        "cat" | "type" => cat(a, t),
        "echo" => echo(a, t),
        "cls" | "clear" => Ok((write!(t.out, "\x1b[2J\x1b[3J\x1b[H"), 0).1),
        "mkdir" | "md" => each(&flags(a).1, |p| fs::create_dir_all(p)),
        "rm" | "del" | "erase" => rm(a),
        "rmdir" | "rd" => each(a, |p| fs::remove_dir(p)),
        "cp" | "copy" => cp(a),
        "mv" | "move" | "ren" | "rename" => mv(a),
        "grep" => unix::grep(a, t),
        "head" => unix::head(a, t),
        "tail" => unix::tail(a, t),
        "wc" => unix::wc(a, t),
        "sort" => unix::sort(a, t),
        "uniq" => unix::uniq(a, t),
        "find" => unix::find(a, t),
        "tee" => unix::tee(a, t),
        "basename" => unix::basename(a, t),
        "dirname" => unix::dirname(a, t),
        "date" => unix::date(a, t),
        "sleep" => unix::sleep(a),
        "ps" => procs::ps(a, t),
        "kill" => procs::kill(a, t),
        "true" => Ok(0),
        "test" | "[" => Ok(crate::script::test(a)),
        "false" => Ok(1),
        "title" => {
            sh.title = (!a.is_empty()).then(|| a.join(" "));
            Ok(0)
        }
        "path" => {
            if a.is_empty() {
                wl(t, &format!("PATH={}", env::var("PATH").unwrap_or_default()));
            } else {
                let p = a.join(" ");
                env::set_var("PATH", if p == ";" { "" } else { &p });
            }
            Ok(0)
        }
        "printenv" if !a.is_empty() => match env::var(&a[0]) {
            Ok(v) => Ok((wl(t, &v), 0).1),
            Err(_) => Err(format!("{}: no definida", a[0])),
        },
        "printenv" => set(&[], t),
        "touch" => each(a, |p| {
            fs::OpenOptions::new().create(true).truncate(false).write(true).open(p)?.set_modified(SystemTime::now())
        }),
        "set" | "export" => set(a, t),
        "env" => set(&[], t),
        "unset" => {
            for k in a {
                env::remove_var(k);
            }
            Ok(0)
        }
        "which" | "where" => which(sh, a, t),
        "alias" => alias(sh, a, t),
        "unalias" => {
            for k in a {
                sh.aliases.remove(&k.to_lowercase());
            }
            Ok(0)
        }
        "history" if a.first().is_some_and(|s| s == "-c") => {
            sh.history.clear();
            sh.hist_ctx.clear();
            let _ = fs::write(crate::history::path(), "");
            Ok(0)
        }
        "history" => {
            for (i, l) in sh.history.iter().enumerate() {
                let _ = writeln!(t.out, "{:>4}  {l}", i + 1);
            }
            Ok(0)
        }
        "source" | "." => match a.first() {
            Some(p) => sh.source(Path::new(p)).map_err(|e| format!("{p}: {}", msg(&e))),
            None => Err("falta el archivo".into()),
        },
        "help" => Ok((t.out.write_all(HELP.as_bytes()), 0).1),
        "exit" => {
            // exit /b N (estilo cmd) = exit N
            let n = a.iter().find(|s| !s.eq_ignore_ascii_case("/b"));
            let c = n.map_or(sh.last, |s| s.parse().unwrap_or(1));
            sh.exit = Some(c);
            Ok(c)
        }
        _ => Err("interno desconocido".into()),
    };
    match r {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(t.err, "{name}: {e}");
            1
        }
    }
}

fn pushd(sh: &mut Shell, a: &[String], t: &mut Io) -> R {
    let here = cwd()?;
    let r = cd(sh, a, t)?;
    sh.dirstack.push(here);
    Ok(r)
}

fn dirs(sh: &Shell, t: &mut Io) -> R {
    let mut v = vec![cwd()?];
    v.extend(sh.dirstack.iter().rev().cloned());
    wl(t, &v.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("  "));
    Ok(0)
}

fn wl(t: &mut Io, s: &str) {
    let _ = writeln!(t.out, "{s}");
}

fn cwd() -> Result<PathBuf, String> {
    env::current_dir().map_err(|e| msg(&e))
}

/// Separa "-rf" en letras de opción y el resto en argumentos.
fn flags(a: &[String]) -> (String, Vec<String>) {
    let mut f = String::new();
    let mut rest = Vec::new();
    for s in a {
        match s.strip_prefix('-') {
            Some(x) if !x.is_empty() => f.push_str(x),
            _ => rest.push(s.clone()),
        }
    }
    (f, rest)
}

fn each(a: &[String], f: impl Fn(&Path) -> io::Result<()>) -> R {
    if a.is_empty() {
        return Err("falta el operando".into());
    }
    for p in a {
        f(Path::new(p)).map_err(|e| format!("{p}: {}", msg(&e)))?;
    }
    Ok(0)
}

fn cd(sh: &mut Shell, a: &[String], t: &mut Io) -> R {
    let a: Vec<&String> = a.iter().filter(|s| !s.eq_ignore_ascii_case("/d")).collect();
    let target = match a.first().map(|s| s.as_str()) {
        None => PathBuf::from(home()),
        Some("-") => {
            let p = sh.prev_dir.clone().ok_or("no hay directorio anterior")?;
            wl(t, &p.display().to_string());
            p
        }
        Some(p) => PathBuf::from(p),
    };
    let before = env::current_dir().ok();
    env::set_current_dir(&target).map_err(|e| format!("{}: {}", target.display(), msg(&e)))?;
    sh.prev_dir = before;
    Ok(0)
}

fn echo(a: &[String], t: &mut Io) -> R {
    // `echo off` / `echo on` de los .bat: aquí no hay eco de órdenes que apagar.
    if a.len() == 1 && (a[0].eq_ignore_ascii_case("off") || a[0].eq_ignore_ascii_case("on")) {
        return Ok(0);
    }
    let (nl, rest) = match a.first() {
        Some(f) if f == "-n" => (false, &a[1..]),
        _ => (true, a),
    };
    let _ = write!(t.out, "{}{}", rest.join(" "), if nl { "\n" } else { "" });
    Ok(0)
}

fn cat(a: &[String], t: &mut Io) -> R {
    let ok = |r: io::Result<u64>| match r {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(msg(&e)),
        _ => Ok(()),
    };
    let (f, files) = flags(a);
    if f.contains('n') {
        // cat -n: numerar líneas
        let mut n = 0;
        let srcs: Vec<Box<dyn io::Read>> = if files.is_empty() {
            vec![std::mem::replace(&mut t.input, Input::Inherit).reader()]
        } else {
            files.iter().map(|p| fs::File::open(p).map(|f| Box::new(f) as Box<dyn io::Read>)).collect::<Result<_, _>>().map_err(|e| msg(&e))?
        };
        for r in srcs {
            for line in io::BufRead::lines(io::BufReader::new(r)) {
                n += 1;
                let line = line.unwrap_or_default();
                if writeln!(t.out, "{n:>6}  {line}").is_err() {
                    return Ok(0);
                }
            }
        }
        return Ok(0);
    }
    let a = &files;
    if a.is_empty() {
        let input = std::mem::replace(&mut t.input, Input::Inherit);
        ok(io::copy(&mut input.reader(), &mut *t.out))?;
        return Ok(0);
    }
    let mut code = 0;
    for p in a {
        let r = fs::File::open(p).and_then(|mut f| io::copy(&mut f, &mut *t.out));
        if let Err(e) = ok(r) {
            let _ = writeln!(t.err, "cat: {p}: {e}");
            code = 1;
        }
    }
    Ok(code)
}

fn rm(a: &[String]) -> R {
    let (f, paths) = flags(a);
    let (rec, force) = (f.contains(['r', 'R']), f.contains('f'));
    if paths.is_empty() {
        return Err("falta el operando".into());
    }
    for p in &paths {
        let path = Path::new(p);
        let md = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(_) if force => continue,
            Err(e) => return Err(format!("{p}: {}", msg(&e))),
        };
        let r = if md.is_dir() {
            if !rec {
                return Err(format!("{p}: es un directorio (usa -r)"));
            }
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path).or_else(|e| {
                if md.is_symlink() {
                    fs::remove_dir(path) // enlace a carpeta
                } else if force && md.permissions().readonly() {
                    let mut pm = md.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    pm.set_readonly(false);
                    fs::set_permissions(path, pm)?;
                    fs::remove_file(path)
                } else {
                    Err(e)
                }
            })
        };
        r.map_err(|e| format!("{p}: {}", msg(&e)))?;
    }
    Ok(0)
}

/// Divide "origen... destino" y calcula el destino de cada origen.
fn targets(a: &[String], usage: &str) -> Result<(String, Vec<(PathBuf, PathBuf)>), String> {
    let (f, p) = flags(a);
    if p.len() < 2 {
        return Err(format!("uso: {usage}"));
    }
    let (srcs, dst) = p.split_at(p.len() - 1);
    let dst = Path::new(&dst[0]);
    let into = dst.is_dir();
    if srcs.len() > 1 && !into {
        return Err(format!("{}: no es un directorio", dst.display()));
    }
    let mut v = Vec::new();
    for s in srcs {
        let sp = PathBuf::from(s);
        let to = if into {
            dst.join(sp.file_name().ok_or_else(|| format!("{s}: nombre no válido"))?)
        } else {
            dst.to_path_buf()
        };
        v.push((sp, to));
    }
    Ok((f, v))
}

/// ¿Queda `dst` dentro de la carpeta `src` (o es ella)? `dst` puede no existir aún.
fn inside_itself(src: &Path, dst: &Path) -> bool {
    let Ok(s) = fs::canonicalize(src) else { return false };
    let d = match fs::canonicalize(dst) {
        Ok(d) => d,
        Err(_) => {
            // Se sube hasta la primera carpeta que existe y se le añade el resto.
            let mut base = dst.to_path_buf();
            let mut rest = Vec::new();
            loop {
                if let Ok(c) = fs::canonicalize(&base) {
                    break rest.iter().rev().fold(c, |p: PathBuf, n| p.join(n));
                }
                match (base.file_name().map(|n| n.to_owned()), base.parent()) {
                    (Some(n), Some(p)) => {
                        rest.push(n);
                        base = if p.as_os_str().is_empty() { PathBuf::from(".") } else { p.to_path_buf() };
                    }
                    _ => return false,
                }
            }
        }
    };
    d.starts_with(&s)
}

fn cp(a: &[String]) -> R {
    let (f, pairs) = targets(a, "cp [-r] origen... destino")?;
    for (s, d) in pairs {
        let r = if s.is_dir() {
            if !f.contains(['r', 'R']) {
                return Err(format!("{}: es un directorio (usa -r)", s.display()));
            }
            if inside_itself(&s, &d) {
                return Err(format!("{}: no se puede copiar una carpeta dentro de sí misma", s.display()));
            }
            copy_tree(&s, &d)
        } else {
            fs::copy(&s, &d).map(|_| ())
        };
        r.map_err(|e| format!("{}: {}", s.display(), msg(&e)))?;
    }
    Ok(0)
}

fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &to)?;
        } else {
            fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

fn mv(a: &[String]) -> R {
    let (_, pairs) = targets(a, "mv origen... destino")?;
    for (s, d) in pairs {
        if s.is_dir() && inside_itself(&s, &d) {
            return Err(format!("{}: no se puede mover una carpeta dentro de sí misma", s.display()));
        }
        let moved = match fs::rename(&s, &d) {
            // Otra unidad (Windows: error 17; Unix: EXDEV 18): copiar y borrar el original.
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices || e.raw_os_error() == Some(if cfg!(windows) { 17 } else { 18 }) => {
                if s.is_dir() {
                    copy_tree(&s, &d).and_then(|_| fs::remove_dir_all(&s))
                } else {
                    fs::copy(&s, &d).and_then(|_| fs::remove_file(&s))
                }
            }
            r => r,
        };
        moved.map_err(|e| format!("{}: {}", s.display(), msg(&e)))?;
    }
    Ok(0)
}

fn sorted_env() -> Vec<(String, String)> {
    let mut v: Vec<_> = env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect();
    v.sort_by_key(|(k, _)| k.to_lowercase());
    v
}

fn set(a: &[String], t: &mut Io) -> R {
    match a.first().map(|s| s.to_ascii_lowercase()).as_deref() {
        // set /a X=2*(3+4), Y+=1   -> aritmética entera, como en cmd
        Some("/a") => {
            let mut v = 0;
            for part in a[1..].join(" ").split(',') {
                v = arith::assign(part.trim())?;
            }
            if t.tty {
                wl(t, &v.to_string()); // como cmd: el resultado solo se ve en la consola
            }
            return Ok(0);
        }
        // set /p NOMBRE=Pregunta: -> lee una línea de la entrada
        Some("/p") => {
            let s = a[1..].join(" ");
            let (k, q) = s.split_once('=').ok_or("uso: set /p NOMBRE=pregunta")?;
            let _ = write!(t.out, "{q}");
            let _ = t.out.flush();
            let mut line = String::new();
            let input = std::mem::replace(&mut t.input, Input::Inherit);
            let _ = io::BufRead::read_line(&mut io::BufReader::new(input.reader()), &mut line);
            let line = line.trim_end_matches(['\r', '\n']);
            if !line.is_empty() {
                env::set_var(k.trim(), line);
            }
            return Ok(0);
        }
        _ => {}
    }
    let s = a.join(" ");
    if let Some((k, v)) = s.split_once('=') {
        let k = k.trim();
        if k.is_empty() {
            return Err("falta el nombre de la variable".into());
        }
        if v.is_empty() {
            env::remove_var(k);
        } else {
            env::set_var(k, v);
        }
        return Ok(0);
    }
    // Sin '=': lista las variables (las que empiezan por el prefijo, como en cmd).
    let pre = s.to_lowercase();
    let mut found = false;
    for (k, v) in sorted_env() {
        if k.to_lowercase().starts_with(&pre) {
            found = true;
            let line = format!("{}={v}", sgr("33", &k, t.tty && term::color()));
            wl(t, &line);
        }
    }
    if found {
        Ok(0)
    } else {
        Err(format!("{s}: variable no definida"))
    }
}

fn which(sh: &Shell, a: &[String], t: &mut Io) -> R {
    let mut code = 0;
    for n in a {
        let line = if let Some(v) = sh.aliases.get(&n.to_lowercase()) {
            format!("{n}: alias de '{v}'")
        } else if is_builtin(n) {
            format!("{n}: comando interno de lucqa")
        } else if let Some(p) = exec::resolve(n) {
            p.display().to_string()
        } else {
            let _ = writeln!(t.err, "{n}: no encontrado");
            code = 1;
            continue;
        };
        wl(t, &line);
    }
    Ok(code)
}

fn alias(sh: &mut Shell, a: &[String], t: &mut Io) -> R {
    if a.is_empty() {
        for (k, v) in &sh.aliases {
            let _ = writeln!(t.out, "alias {k}='{v}'");
        }
        return Ok(0);
    }
    let s = a.join(" ");
    match s.split_once('=') {
        Some((k, v)) => {
            sh.aliases.insert(k.trim().to_lowercase(), v.trim().to_string());
            Ok(0)
        }
        None => match sh.aliases.get(&s.to_lowercase()) {
            Some(v) => Ok((wl(t, &format!("alias {s}='{v}'")), 0).1),
            None => Err(format!("{s}: no definido")),
        },
    }
}

// ---------------------------------------------------------------- ls

const A_RO: u32 = 0x1;
const A_HIDDEN: u32 = 0x2;
const A_SYSTEM: u32 = 0x4;
const A_DIR: u32 = 0x10;
const A_REPARSE: u32 = 0x400;

/// Atributos de archivo al estilo Windows (A_*), también en Unix.
#[cfg(windows)]
pub fn attrs(md: &fs::Metadata) -> u32 {
    std::os::windows::fs::MetadataExt::file_attributes(md)
}
/// En Unix se sintetizan: carpeta, enlace y solo lectura. Lo oculto va por el punto inicial.
// ponytail: un enlace a carpeta no marca A_DIR (habría que seguirlo); basta para ls/tree/find.
#[cfg(not(windows))]
pub fn attrs(md: &fs::Metadata) -> u32 {
    let mut a = 0;
    if md.is_dir() {
        a |= A_DIR;
    }
    if md.file_type().is_symlink() {
        a |= A_REPARSE;
    }
    if md.permissions().readonly() {
        a |= A_RO;
    }
    a
}

/// Última escritura como FILETIME (100 ns desde 1601), lo que espera `term::local_time`.
#[cfg(windows)]
fn mtime(md: &fs::Metadata) -> u64 {
    std::os::windows::fs::MetadataExt::last_write_time(md)
}
#[cfg(not(windows))]
fn mtime(md: &fs::Metadata) -> u64 {
    let since = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    (since.as_secs() + 11_644_473_600) * 10_000_000 + since.subsec_nanos() as u64 / 100
}

struct Ent {
    name: String,
    len: u64,
    attrs: u32,
    mtime: u64,
}

impl Ent {
    fn new(name: String, md: &fs::Metadata) -> Self {
        Ent { name, len: md.len(), attrs: attrs(md), mtime: mtime(md) }
    }
    fn dir(&self) -> bool {
        self.attrs & A_DIR != 0
    }
    fn style(&self) -> &'static str {
        let ext = self.name.rsplit_once('.').map(|x| x.1.to_ascii_lowercase()).unwrap_or_default();
        if self.attrs & A_REPARSE != 0 {
            "36"
        } else if self.dir() {
            "1;34"
        } else if self.attrs & A_HIDDEN != 0 {
            "2"
        } else if matches!(ext.as_str(), "exe" | "bat" | "cmd" | "ps1" | "com" | "msi") {
            "32"
        } else {
            match file_kind(&self.name, false) {
                "image" => "35",
                "archive" => "31",
                "media" => "33",
                "lock" => "2",
                _ => "",
            }
        }
    }
}

fn ls(a: &[String], t: &mut Io) -> R {
    let (f, mut paths) = flags(a);
    if let Some(bad) = f.chars().find(|c| !"alAh1tSr".contains(*c)) {
        return Err(format!("opción desconocida -{bad}"));
    }
    let (all, long, one) = (f.contains(['a', 'A']), f.contains('l'), f.contains('1'));
    if paths.is_empty() {
        paths.push(".".into());
    }
    let mut code = 0;
    for (i, p) in paths.iter().enumerate() {
        let md = match fs::metadata(p) {
            Ok(m) => m,
            Err(e) => {
                let _ = writeln!(t.err, "ls: {p}: {}", msg(&e));
                code = 1;
                continue;
            }
        };
        if !md.is_dir() {
            show(&[Ent::new(p.clone(), &md)], long, one, t);
            continue;
        }
        let mut v: Vec<Ent> = match fs::read_dir(p) {
            Ok(rd) => rd
                .filter_map(|d| {
                    let d = d.ok()?;
                    Some(Ent::new(d.file_name().to_string_lossy().into_owned(), &d.metadata().ok()?))
                })
                .filter(|e| all || (e.attrs & A_HIDDEN == 0 && !e.name.starts_with('.')))
                .collect(),
            Err(e) => {
                let _ = writeln!(t.err, "ls: {p}: {}", msg(&e));
                code = 1;
                continue;
            }
        };
        if f.contains('t') {
            v.sort_by(|x, y| y.mtime.cmp(&x.mtime)); // más reciente primero
        } else if f.contains('S') {
            v.sort_by(|x, y| y.len.cmp(&x.len)); // más grande primero
        } else {
            v.sort_by(|x, y| y.dir().cmp(&x.dir()).then_with(|| x.name.to_lowercase().cmp(&y.name.to_lowercase())));
        }
        if f.contains('r') {
            v.reverse();
        }
        if paths.len() > 1 {
            let _ = writeln!(t.out, "{}{p}:", if i > 0 { "\n" } else { "" });
        }
        show(&v, long, one, t);
    }
    Ok(code)
}

fn show(v: &[Ent], long: bool, one: bool, t: &mut Io) {
    let color = t.tty && term::color();
    let icons = if t.tty { FileIcons::new() } else { None };
    let cell = |e: &Ent| {
        let mut n = e.name.clone();
        if e.dir() {
            n.push(std::path::MAIN_SEPARATOR);
        }
        let icon = icons.as_ref().map(|i| i.get(&e.name, e.dir())).unwrap_or_default();
        let w = icon.chars().count() + n.chars().count();
        (format!("{icon}{}", sgr(e.style(), &n, color)), w)
    };
    if long {
        for e in v {
            let st = term::local_time(e.mtime);
            let fl = |bit, c| if e.attrs & bit != 0 { c } else { '-' };
            let size = if e.dir() { String::new() } else { human(e.len) };
            let _ = writeln!(
                t.out,
                "{}{}{}{} {:04}-{:02}-{:02} {:02}:{:02} {:>7}  {}",
                fl(A_DIR, 'd'),
                fl(A_RO, 'r'),
                fl(A_HIDDEN, 'h'),
                fl(A_SYSTEM, 's'),
                st.year,
                st.month,
                st.day,
                st.hour,
                st.minute,
                size,
                cell(e).0
            );
        }
        return;
    }
    if !t.tty || one {
        for e in v {
            let s = if t.tty { cell(e).0 } else { e.name.clone() };
            let _ = writeln!(t.out, "{s}");
        }
        return;
    }
    // Columnas, rellenando de arriba abajo como `ls`.
    let cells: Vec<(String, usize)> = v.iter().map(cell).collect();
    let Some(maxw) = cells.iter().map(|c| c.1).max() else { return };
    let colw = maxw + 2;
    let cols = ((term::width() - 1) / colw).max(1);
    let rows = cells.len().div_ceil(cols);
    for r in 0..rows {
        let mut line = String::new();
        for c in 0..cols {
            if let Some((s, w)) = cells.get(c * rows + r) {
                line.push_str(s);
                if (c + 1) * rows + r < cells.len() {
                    line.push_str(&" ".repeat(colw - w));
                }
            }
        }
        wl(t, &line);
    }
}

fn human(n: u64) -> String {
    const U: [&str; 5] = ["B", "K", "M", "G", "T"];
    let (mut f, mut i) = (n as f64, 0);
    while f >= 1024.0 && i < 4 {
        f /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n}B")
    } else {
        format!("{f:.1}{}", U[i])
    }
}

// ---------------------------------------------------------------- z, tree, du, open

fn z(sh: &mut Shell, a: &[String], t: &mut Io) -> R {
    match a.first().map(String::as_str) {
        None => cd(sh, &[], t),
        Some("-") => cd(sh, a, t),
        Some("-h" | "--help") => {
            wl(t, "uso: z palabras...   salta a la carpeta más usada que encaja (la última palabra, en su nombre)");
            wl(t, "     z -l [palabras]  lista las carpetas conocidas con su puntuación");
            wl(t, "     z -              vuelve a la carpeta anterior");
            Ok(0)
        }
        Some("-l" | "--list") => {
            for (score, p) in jump::matches(&a[1..]).into_iter().take(30) {
                wl(t, &format!("{score:>8.1}  {p}"));
            }
            Ok(0)
        }
        Some(_) => {
            // Una ruta que existe va directa, como con cd.
            if a.len() == 1 && Path::new(&a[0]).is_dir() {
                return cd(sh, a, t);
            }
            let here = env::current_dir().ok();
            for (_, p) in jump::matches(a) {
                let path = PathBuf::from(&p);
                if !path.is_dir() {
                    jump::forget(&p);
                    continue;
                }
                if here.as_ref().is_some_and(|h| h.as_os_str().eq_ignore_ascii_case(path.as_os_str())) {
                    continue;
                }
                return cd(sh, &[p], t);
            }
            Err(format!("{}: ninguna carpeta conocida encaja (z -l las lista)", a.join(" ")))
        }
    }
}

struct TreeOpts {
    all: bool,
    dirs_only: bool,
    depth: usize,
    color: bool,
    icons: Option<FileIcons>,
}

fn tree(a: &[String], t: &mut Io) -> R {
    let mut o = TreeOpts { all: false, dirs_only: false, depth: usize::MAX, color: t.tty && term::color(), icons: None };
    if t.tty {
        o.icons = FileIcons::new();
    }
    let mut root = None;
    let mut it = a.iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "-L" => o.depth = it.next().and_then(|n| n.parse().ok()).ok_or("-L necesita un número")?,
            f if f.starts_with('-') && f.len() > 1 => {
                for c in f[1..].chars() {
                    match c {
                        'a' => o.all = true,
                        'd' => o.dirs_only = true,
                        _ => return Err(format!("opción desconocida -{c} (uso: tree [-a] [-d] [-L N] [ruta])")),
                    }
                }
            }
            p => root = Some(p.to_string()),
        }
    }
    let root = root.unwrap_or_else(|| ".".into());
    if !Path::new(&root).is_dir() {
        return Err(format!("{root}: no es una carpeta"));
    }
    wl(t, &sgr("1;34", &root, o.color));
    let mut counts = (0usize, 0usize);
    tree_walk(Path::new(&root), "", 0, &o, &mut counts, t);
    let _ = writeln!(t.out, "\n{} carpetas, {} archivos", counts.0, counts.1);
    Ok(0)
}

fn tree_walk(dir: &Path, prefix: &str, level: usize, o: &TreeOpts, counts: &mut (usize, usize), t: &mut Io) -> bool {
    if term::interrupted() {
        return false;
    }
    let Ok(rd) = fs::read_dir(dir) else { return true };
    let mut v: Vec<Ent> = rd
        .filter_map(|d| {
            let d = d.ok()?;
            Some(Ent::new(d.file_name().to_string_lossy().into_owned(), &d.metadata().ok()?))
        })
        .filter(|e| o.all || (e.attrs & A_HIDDEN == 0 && !e.name.starts_with('.')))
        .filter(|e| !o.dirs_only || e.dir())
        .collect();
    v.sort_by(|x, y| y.dir().cmp(&x.dir()).then_with(|| x.name.to_lowercase().cmp(&y.name.to_lowercase())));
    for (i, e) in v.iter().enumerate() {
        let last = i + 1 == v.len();
        let branch = if last { "└── " } else { "├── " };
        let icon = o.icons.as_ref().map(|ic| ic.get(&e.name, e.dir())).unwrap_or_default();
        let line = format!("{prefix}{}{icon}{}", sgr("2", branch, o.color), sgr(e.style(), &e.name, o.color));
        if writeln!(t.out, "{line}").is_err() {
            return false;
        }
        if e.dir() {
            counts.0 += 1;
            // Los enlaces a carpetas no se siguen (podrían dar vueltas).
            if e.attrs & A_REPARSE == 0 && level + 1 < o.depth {
                let deeper = format!("{prefix}{}", sgr("2", if last { "    " } else { "│   " }, o.color));
                if !tree_walk(&dir.join(&e.name), &deeper, level + 1, o, counts, t) {
                    return false;
                }
            }
        } else {
            counts.1 += 1;
        }
    }
    true
}

/// Tamaño total de una carpeta (sin seguir enlaces). None si se interrumpió.
fn size_of(p: &Path) -> Option<u64> {
    let md = fs::symlink_metadata(p).ok()?;
    if !md.is_dir() {
        return Some(md.len());
    }
    let mut total = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        if term::interrupted() {
            return None;
        }
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if attrs(&md) & A_REPARSE != 0 {
                continue;
            }
            if md.is_dir() {
                stack.push(e.path());
            } else {
                total += md.len();
            }
        }
    }
    Some(total)
}

fn du(a: &[String], t: &mut Io) -> R {
    let (f, mut paths) = flags(a);
    if let Some(bad) = f.chars().find(|c| !"sh".contains(*c)) {
        return Err(format!("opción desconocida -{bad} (uso: du [-s] [ruta...])"));
    }
    if paths.is_empty() {
        paths.push(".".into());
    }
    let color = t.tty && term::color();
    for p in &paths {
        let path = Path::new(p);
        if f.contains('s') || !path.is_dir() {
            let n = size_of(path).ok_or("interrumpido")?;
            wl(t, &format!("{:>8}  {p}", human(n)));
            continue;
        }
        // Lo que ocupa cada cosa de la carpeta, de mayor a menor, con una barra.
        let mut v: Vec<(u64, String, bool)> = Vec::new();
        for e in fs::read_dir(path).map_err(|e| format!("{p}: {}", msg(&e)))?.flatten() {
            let child = e.path();
            let dir = child.is_dir();
            let n = size_of(&child).ok_or("interrumpido")?;
            v.push((n, e.file_name().to_string_lossy().into_owned(), dir));
        }
        v.sort_by(|x, y| y.0.cmp(&x.0));
        let total: u64 = v.iter().map(|x| x.0).sum();
        let top = v.first().map_or(1, |x| x.0.max(1));
        for (n, name, dir) in &v {
            let fill = (n * 20).div_ceil(top) as usize;
            let bar = format!("{}{}", "█".repeat(fill.min(20)), "░".repeat(20 - fill.min(20)));
            let shown = if *dir { format!("{name}{}", std::path::MAIN_SEPARATOR) } else { name.clone() };
            let name = sgr(if *dir { "1;34" } else { "" }, &shown, color);
            wl(t, &format!("{:>8}  {}  {name}", human(*n), sgr("36", &bar, color)));
        }
        wl(t, &format!("{}  {}", sgr("1", &format!("{:>8}", human(total)), color), sgr("2", &format!("total en {p}"), color)));
    }
    Ok(0)
}

#[cfg(windows)]
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(hwnd: isize, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
}

/// Abre con el programa asociado: un archivo, una carpeta (en el Explorador) o una URL.
/// `ssh-copy-id`, que el OpenSSH de Windows no trae: añade tu clave pública al
/// `~/.ssh/authorized_keys` del servidor (sin repetirla). La clave va por la entrada
/// estándar, como en el original; la contraseña la pide ssh en la consola.
fn ssh_copy_id(a: &[String], t: &mut Io) -> R {
    const USO: &str = "uso: ssh-copy-id [-i clave] [-p puerto] [-o opción] [-J salto] [usuario@]servidor";
    let (mut key, mut pass, mut dest) = (None::<PathBuf>, Vec::<String>::new(), None::<String>);
    let mut it = a.iter();
    while let Some(w) = it.next() {
        match w.as_str() {
            "-h" | "--help" => return Ok((wl(t, USO), 0).1),
            "-i" => key = Some(PathBuf::from(it.next().ok_or(USO)?)),
            "-p" | "-o" | "-J" | "-F" => {
                pass.push(w.clone());
                pass.push(it.next().ok_or(USO)?.clone());
            }
            o if o.starts_with('-') => return Err(format!("opción desconocida: {o}\n{USO}")),
            d if dest.is_none() => dest = Some(d.to_string()),
            d => return Err(format!("sobra «{d}»\n{USO}")),
        }
    }
    let dest = dest.ok_or(USO)?;
    let ssh_dir = crate::ssh::dir();
    let pubfile = match key {
        // -i acepta la privada o la .pub
        Some(k) if k.extension().is_some_and(|e| e == "pub") => k,
        Some(k) => PathBuf::from(format!("{}.pub", k.display())),
        None => ["id_ed25519", "id_ecdsa", "id_rsa"]
            .iter()
            .map(|n| ssh_dir.join(format!("{n}.pub")))
            .find(|p| p.is_file())
            .ok_or("no hay clave en ~/.ssh: créala con «ssh-keygen -t ed25519» o indica una con -i")?,
    };
    let text = fs::read_to_string(&pubfile).map_err(|e| format!("{}: {}", pubfile.display(), msg(&e)))?;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let kind = line.split_whitespace().next().unwrap_or("");
    if !(kind.starts_with("ssh-") || kind.starts_with("ecdsa-") || kind.starts_with("sk-")) {
        return Err(format!("{}: no parece una clave pública", pubfile.display()));
    }
    let shown = pubfile.display().to_string();
    let shown = match shown.strip_prefix(&home()) {
        Some(rest) => format!("~{rest}"),
        None => shown,
    };
    wl(t, &format!("copiando {shown} a {dest}…"));
    // En el servidor (sh): crea ~/.ssh si falta, no repite la clave (sale con 3) y añade el
    // salto de línea que le falte al archivo antes de escribirla.
    let script = r#"umask 077; mkdir -p ~/.ssh && f=~/.ssh/authorized_keys && touch "$f" && k=$(cat) && if grep -qxF "$k" "$f"; then exit 3; fi; if [ -s "$f" ] && [ -n "$(tail -c1 "$f")" ]; then echo >> "$f"; fi; printf '%s\n' "$k" >> "$f""#;
    let mut child = std::process::Command::new("ssh")
        .args(&pass)
        .arg(&dest)
        .arg(script)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| "no se encontró ssh: instala «Cliente OpenSSH» en Configuración › Sistema › Características opcionales")?;
    if let Some(mut si) = child.stdin.take() {
        let _ = writeln!(si, "{line}");
    }
    match child.wait().map_err(|e| msg(&e))?.code() {
        Some(0) => Ok((wl(t, &format!("clave añadida: ya puedes entrar con «ssh {dest}» sin contraseña")), 0).1),
        Some(3) => Ok((wl(t, &format!("la clave ya estaba en {dest}")), 0).1),
        Some(c) => Err(format!("ssh terminó con código {c}: no se copió la clave")),
        None => Err("ssh se interrumpió: no se copió la clave".into()),
    }
}

fn open(a: &[String]) -> R {
    let targets = if a.is_empty() { vec![".".to_string()] } else { a.to_vec() };
    for p in targets {
        // Primero con el Explorador fuera del Job Object de la terminal, para que lo que
        // se abra no se cierre con la pestaña; si no se puede, ShellExecute directo.
        let full = std::path::Path::new(&p).canonicalize().map(|f| f.display().to_string().trim_start_matches(r"\\?\").to_string());
        let target = full.unwrap_or_else(|_| p.clone());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let windir = std::env::var("windir").unwrap_or_else(|_| r"C:\Windows".into());
            let mut c = std::process::Command::new(format!(r"{windir}\explorer.exe"));
            c.arg(&target).creation_flags(crate::exec::CREATE_BREAKAWAY_FROM_JOB);
            if c.spawn().is_ok() {
                continue;
            }
        }
        #[cfg(windows)]
        {
            let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
            let r = unsafe { ShellExecuteW(0, w("open").as_ptr(), w(&p).as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
            if r <= 32 {
                return Err(format!("{p}: no se pudo abrir"));
            }
        }
        // `open` en macOS, `xdg-open` en Linux (el que abre según el escritorio).
        #[cfg(unix)]
        {
            let tool = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
            let ok = std::process::Command::new(tool)
                .arg(&target)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                return Err(format!("{p}: no se pudo abrir"));
            }
        }
    }
    Ok(0)
}
