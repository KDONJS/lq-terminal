//! Ejecución de pipelines: internos y externos, pipes, redirecciones y comodines.

use crate::builtins::{self, Io};
use crate::parse::{Cmd, Word};
use crate::shell::Shell;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, PipeReader, Read, Write};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};

/// De dónde lee un comando su entrada.
pub enum Input {
    Inherit,
    Bytes(Vec<u8>), // salida capturada de un comando interno
    File(File),
    Pipe(PipeReader),
}

impl Input {
    pub fn reader(self) -> Box<dyn Read> {
        match self {
            Input::Inherit => Box::new(io::stdin()),
            Input::Bytes(b) => Box::new(io::Cursor::new(b)),
            Input::File(f) => Box::new(f),
            Input::Pipe(p) => Box::new(p),
        }
    }

    fn into_stdio(self, feeders: &mut Vec<JoinHandle<()>>) -> io::Result<Stdio> {
        Ok(match self {
            Input::Inherit => Stdio::inherit(),
            Input::File(f) => f.into(),
            Input::Pipe(p) => p.into(),
            Input::Bytes(b) => {
                let (r, mut w) = io::pipe()?;
                feeders.push(thread::spawn(move || {
                    let _ = w.write_all(&b);
                }));
                r.into()
            }
        })
    }
}

enum Out {
    Inherit,
    File(File),
    Pipe,
    Stderr, // >&2
}

/// Mensaje de error del sistema sin el sufijo " (os error N)".
pub fn msg(e: &io::Error) -> String {
    let s = e.to_string();
    s.split(" (os error").next().unwrap_or(&s).trim().to_string()
}

pub fn run_pipeline(sh: &mut Shell, pl: &[Cmd]) -> i32 {
    let mut prev = Input::Inherit;
    let mut children: Vec<Child> = Vec::new();
    let mut feeders = Vec::new();
    let mut code = 0;
    let mut last_is_child = false;

    for (idx, cmd) in pl.iter().enumerate() {
        let is_last = idx + 1 == pl.len();
        last_is_child = false;
        match stage(sh, cmd, is_last, pl.len() == 1, std::mem::replace(&mut prev, Input::Inherit), &mut feeders) {
            Stage::Done(c, next) => {
                code = c;
                prev = next;
            }
            Stage::Spawned(child, next) => {
                children.push(child);
                last_is_child = true;
                prev = next;
            }
        }
        if sh.exit.is_some() {
            break;
        }
    }

    let mut child_code = 0;
    for mut ch in children {
        child_code = ch.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        // STATUS_CONTROL_C_EXIT (0xC000013A): terminado con Ctrl+C -> 130, como en bash
        if child_code == 0xC000_013Au32 as i32 {
            child_code = 130;
        }
    }
    for f in feeders {
        let _ = f.join();
    }
    if last_is_child {
        child_code
    } else {
        code
    }
}

enum Stage {
    Done(i32, Input),
    Spawned(Child, Input),
}

fn fail(m: String) -> Stage {
    eprintln!("lucqa: {m}");
    // Entrada vacía para la siguiente etapa: nunca se queda esperando al teclado.
    Stage::Done(1, Input::Bytes(Vec::new()))
}

fn stage(sh: &mut Shell, cmd: &Cmd, is_last: bool, alone: bool, prev: Input, feeders: &mut Vec<JoinHandle<()>>) -> Stage {
    let last = sh.last;
    let mut argv = expand_argv(&cmd.argv, last);
    let mut raw = expand_words(&cmd.argv, last, false); // sin comodines: para cmd.exe
    echo_dot(&mut argv);
    echo_dot(&mut raw);

    let input = match &cmd.redir.stdin {
        Some(w) => {
            let p = w.expand(last).0;
            match File::open(dev_null(&p)) {
                Ok(f) => Input::File(f),
                Err(e) => return fail(format!("{p}: {}", msg(&e))),
            }
        }
        None => prev,
    };
    let out = match &cmd.redir.stdout {
        Some((w, append)) => {
            let p = w.expand(last).0;
            match open_out(&p, *append) {
                Ok(f) => Out::File(f),
                Err(e) => return fail(format!("{p}: {}", msg(&e))),
            }
        }
        None if cmd.redir.out_to_err => Out::Stderr,
        None if !is_last => Out::Pipe,
        None => Out::Inherit,
    };
    let mut err = match &cmd.redir.stderr {
        Some(w) => {
            let p = w.expand(last).0;
            match open_out(&p, cmd.redir.err_append) {
                Ok(f) => Some(f),
                Err(e) => return fail(format!("{p}: {}", msg(&e))),
            }
        }
        None => None,
    };
    // `>&2` con los errores a un archivo: la salida va a ese archivo.
    let out = match (out, &err) {
        (Out::Stderr, Some(f)) => match f.try_clone() {
            Ok(f) => Out::File(f),
            Err(e) => return fail(msg(&e)),
        },
        (o, _) => o,
    };

    // Solo redirecciones (p. ej. `> vacio.txt`): el archivo ya se creó.
    let Some(name) = argv.first() else {
        return Stage::Done(0, Input::Bytes(Vec::new()));
    };

    // NOMBRE=valor  ->  asigna una variable de entorno
    if argv.len() == 1 {
        if let Some((k, v)) = assignment(name) {
            if v.is_empty() {
                env::remove_var(k);
            } else {
                env::set_var(k, v);
            }
            return Stage::Done(0, Input::Bytes(Vec::new()));
        }
    }

    if use_builtin(name, &raw[1..]) {
        if cmd.redir.err_to_out && err.is_none() {
            if let Out::File(f) = &out {
                err = f.try_clone().ok();
            }
        }
        let (c, buf) = run_builtin(sh, &argv, input, out, err);
        return Stage::Done(c, buf.map(Input::Bytes).unwrap_or(Input::Inherit));
    }

    let (mut c, gui) = match build_command(&argv, &raw) {
        Ok(x) => x,
        Err(m) => {
            eprintln!("{m}");
            return Stage::Done(127, Input::Bytes(Vec::new()));
        }
    };
    let detach = gui && alone && matches!(out, Out::Inherit);
    // Las apps de ventana y `start` salen del Job Object de la terminal: así, al cerrar
    // una pestaña de lucqa-term mueren los procesos de consola pero no tu editor.
    #[cfg_attr(not(windows), allow(unused_variables))]
    let breakaway = gui || argv[0].eq_ignore_ascii_case("start");
    let spawned = (move || -> io::Result<(Child, Option<PipeReader>)> {
        c.stdin(input.into_stdio(feeders)?);
        let mut next = None;
        match out {
            Out::Inherit => {}
            Out::Stderr => {
                c.stdout(std::process::Stdio::from(io::stderr()));
            }
            Out::File(f) => {
                if cmd.redir.err_to_out {
                    c.stderr(f.try_clone()?);
                }
                c.stdout(f);
            }
            Out::Pipe => {
                let (r, w) = io::pipe()?;
                if cmd.redir.err_to_out {
                    c.stderr(w.try_clone()?);
                }
                c.stdout(w);
                next = Some(r);
            }
        }
        if let Some(f) = err {
            c.stderr(f);
        }
        #[cfg(windows)]
        if breakaway {
            c.creation_flags(CREATE_BREAKAWAY_FROM_JOB);
            match c.spawn() {
                Ok(child) => return Ok((child, next)),
                // El job no permite salir: se lanza dentro, como siempre.
                Err(e) if e.raw_os_error() == Some(5) => {
                    c.creation_flags(0);
                }
                Err(e) => return Err(e),
            }
        }
        Ok((c.spawn()?, next))
        // `c` se destruye aquí: libera nuestras copias de los extremos del pipe
    })();

    match spawned {
        // Apps de ventana (notepad, code...) no bloquean el shell, igual que en cmd.
        Ok((_child, _)) if detach => Stage::Done(0, Input::Inherit),
        Ok((child, next)) => Stage::Spawned(child, next.map(Input::Pipe).unwrap_or(Input::Bytes(Vec::new()))),
        Err(e) => {
            eprintln!("lucqa: {}: {}", name, msg(&e));
            Stage::Done(126, Input::Bytes(Vec::new()))
        }
    }
}

fn run_builtin(sh: &mut Shell, argv: &[String], input: Input, out: Out, err: Option<File>) -> (i32, Option<Vec<u8>>) {
    let piped = matches!(out, Out::Pipe);
    let tty = matches!(out, Out::Inherit) && io::IsTerminal::is_terminal(&io::stdout());
    let mut buf = Vec::new();
    let mut to_err = io::stderr();
    let mut so = io::stdout().lock();
    let mut se = io::stderr().lock();
    let code = {
        let mut fo;
        let out: &mut dyn Write = match out {
            Out::File(f) => {
                fo = f;
                &mut fo
            }
            Out::Pipe => &mut buf,
            Out::Inherit => &mut so,
            Out::Stderr => &mut to_err,
        };
        let mut fe;
        let err: &mut dyn Write = match err {
            Some(f) => {
                fe = f;
                &mut fe
            }
            None => &mut se,
        };
        let mut t = Io { input, out, err, tty };
        let c = builtins::run(sh, argv, &mut t);
        let _ = t.out.flush();
        let _ = t.err.flush();
        c
    };
    (code, piped.then_some(buf))
}

fn open_out(p: &str, append: bool) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(dev_null(p))
}

fn dev_null(p: &str) -> &str {
    // En Windows /dev/null es NUL; en macOS y Linux existe de verdad.
    if cfg!(windows) && p == "/dev/null" {
        "NUL"
    } else {
        p
    }
}

fn assignment(s: &str) -> Option<(&str, &str)> {
    let (k, v) = s.split_once('=')?;
    let mut ch = k.chars();
    let ok = ch.next().is_some_and(|c| c.is_alphabetic() || c == '_') && ch.all(|c| c.is_alphanumeric() || c == '_');
    ok.then_some((k, v))
}

/// Internos con el mismo nombre que un comando de Windows: si llevan opciones /x
/// (p. ej. `rd /s /q`, `copy /y`, `sort /r`) se deja paso al comando de Windows.
const WIN_SWITCHED: &[&str] = &["tree", "copy", "del", "erase", "move", "ren", "rename", "rd", "rmdir", "sort", "where", "date"];

/// ¿Es una opción al estilo Windows? `/s`, `/q`, `/a:h`, `/-y`, `/?`...
pub fn is_switch(a: &str) -> bool {
    a.strip_prefix('/').is_some_and(|r| {
        !r.is_empty() && r.len() <= 8 && r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '?'))
    })
}

fn use_builtin(name: &str, args: &[String]) -> bool {
    if !builtins::is_builtin(name) {
        return false;
    }
    let n = name.to_ascii_lowercase();
    if WIN_SWITCHED.contains(&n.as_str()) && args.iter().any(|a| is_switch(a)) {
        return false;
    }
    n != "find" || crate::unix::linux_find(args)
}

/// `echo.`, `echo,hola`, `echo:` (trucos de cmd para imprimir líneas vacías o texto pegado).
fn echo_dot(argv: &mut Vec<String>) {
    let Some(first) = argv.first() else { return };
    let lower = first.to_ascii_lowercase();
    if lower.len() > 4 && lower.starts_with("echo") && ".,:;(/".contains(&lower[4..5]) {
        let rest = first[5..].to_string();
        argv[0] = "echo".into();
        if !rest.is_empty() {
            argv.insert(1, rest);
        }
    }
}

pub fn expand_argv(words: &[Word], last: i32) -> Vec<String> {
    expand_words(words, last, true)
}

pub fn expand_words(words: &[Word], last: i32, globbing: bool) -> Vec<String> {
    let mut out = Vec::with_capacity(words.len());
    for w in words {
        let (s, g) = w.expand(last);
        if s.is_empty() && !w.quoted {
            continue; // $VAR vacía sin comillas desaparece, como en bash
        }
        if g && globbing {
            let m = glob(&s);
            if !m.is_empty() {
                out.extend(m);
                continue;
            }
        }
        out.push(s);
    }
    out
}

/// Comodines * y ? en el último componente de la ruta (sin distinguir mayúsculas).
pub fn glob(pat: &str) -> Vec<String> {
    let (dir, file) = match pat.rfind(['\\', '/']) {
        Some(i) => pat.split_at(i + 1),
        None => ("", pat),
    };
    if dir.contains(['*', '?']) {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(if dir.is_empty() { "." } else { dir }) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| (file.starts_with('.') || !n.starts_with('.')) && wild(file, n))
        .map(|n| format!("{dir}{n}"))
        .collect();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

pub fn wild(p: &str, s: &str) -> bool {
    let p: Vec<char> = p.to_lowercase().chars().collect();
    let s: Vec<char> = s.to_lowercase().chars().collect();
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(windows)]
pub const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// Comandos internos de cmd.exe (no existen como .exe): los ejecuta cmd tal cual.
pub const CMD_INTERNALS: &[&str] = &[
    "dir", "for", "if", "ver", "vol", "start", "mklink", "assoc", "ftype", "color", "call", "date", "time", "copy",
    "del", "erase", "move", "ren", "rename", "rd", "rmdir", "md", "mkdir", "type", "verify", "break", "dpath",
    "goto", "shift", "setlocal", "endlocal", "prompt", "title", "path", "pushd", "popd", "echo", "set", "cls",
];

#[cfg_attr(not(windows), allow(unused_variables))]
fn build_command(argv: &[String], raw: &[String]) -> Result<(Command, bool), String> {
    if let Some(p) = resolve(&argv[0]) {
        let gui = is_gui(&p);
        let mut c = Command::new(&p);
        #[cfg(windows)]
        if p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("find")) {
            // find.exe exige el texto entre comillas: find "hola" archivo.txt
            let mut quoted = false;
            for a in &raw[1..] {
                if !quoted && !is_switch(a) {
                    c.raw_arg(format!("\"{a}\""));
                    quoted = true;
                } else {
                    c.arg(a);
                }
            }
            return Ok((c, gui));
        }
        c.args(&argv[1..]);
        return Ok((c, gui));
    }
    #[cfg(windows)]
    if CMD_INTERNALS.iter().any(|n| n.eq_ignore_ascii_case(&argv[0])) {
        // A cmd le llega la orden como se escribió (sin comodines expandidos), entre
        // comillas externas con /s para que respete las internas.
        let joined: Vec<String> = raw
            .iter()
            .map(|a| {
                if a.is_empty() || a.contains([' ', '\t', '&', '|', '<', '>', '^']) {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                }
            })
            .collect();
        let mut c = Command::new(env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()));
        c.raw_arg("/d /s /c").raw_arg(format!("\"{}\"", joined.join(" ")));
        return Ok((c, false));
    }
    Err(format!("lucqa: comando no encontrado: {}", argv[0]))
}

/// Busca un ejecutable respetando PATHEXT (.exe, .cmd, .bat...), como hace cmd.
/// No busca en el directorio actual (igual que PowerShell): usa .\programa.
pub fn pathext() -> Vec<String> {
    env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
        .split(';')
        .filter(|e| !e.is_empty())
        .map(|e| e.to_lowercase())
        .collect()
}

#[cfg(unix)]
pub fn resolve(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    // Un archivo (no carpeta) con algún permiso de ejecución.
    let try_in = |p: PathBuf| fs::metadata(&p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).then_some(p);
    if name.contains('/') {
        return try_in(PathBuf::from(name));
    }
    env::split_paths(&env::var_os("PATH")?).find_map(|d| try_in(d.join(name)))
}

#[cfg(windows)]
pub fn resolve(name: &str) -> Option<PathBuf> {
    let exts = pathext();
    let has_ext = Path::new(name)
        .extension()
        .is_some_and(|e| exts.contains(&format!(".{}", e.to_string_lossy().to_lowercase())));
    let try_in = |base: PathBuf| -> Option<PathBuf> {
        if has_ext && base.is_file() {
            return Some(base);
        }
        exts.iter().find_map(|e| {
            let mut s = base.clone().into_os_string();
            s.push(e);
            let p = PathBuf::from(s);
            p.is_file().then_some(p)
        })
    };
    if name.contains(['\\', '/', ':']) {
        return try_in(PathBuf::from(name));
    }
    env::split_paths(&env::var_os("PATH")?).find_map(|d| try_in(d.join(name)))
}

/// ¿Es un .exe de subsistema gráfico? (lee 1 KB de la cabecera PE)
fn is_gui(p: &Path) -> bool {
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return false;
    }
    let mut h = [0u8; 1024];
    let Ok(n) = File::open(p).and_then(|mut f| f.read(&mut h)) else {
        return false;
    };
    let h = &h[..n];
    let rd16 = |o: usize| h.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let Some(pe) = h.get(0x3c..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else {
        return false;
    };
    h.get(pe..pe + 4) == Some(b"PE\0\0") && rd16(pe + 24 + 68) == Some(2)
}
