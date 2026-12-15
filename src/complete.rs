//! Autocompletado con Tab: comandos (internos, alias, PATH) y rutas.

use crate::builtins::NAMES;
use crate::exec::pathext;
use crate::parse::home;
use crate::shell::Shell;
use std::sync::Mutex;
use std::{env, fs};

/// Dado el texto antes del cursor, devuelve (texto nuevo, candidatos a listar).
/// La lista solo viene llena cuando hay varias opciones y no se pudo avanzar más.
pub fn complete(sh: &Shell, before: &str) -> (String, Vec<String>) {
    let (start, cmd_pos, cmd) = token_start(before);
    let tok = &before[start..];
    let quoted = tok.contains('"');
    let raw = tok.replace('"', ""); // "Program Files\"sub -> Program Files\sub

    let is_path = raw.contains(['\\', '/', ':']) || raw.starts_with('.') || raw.starts_with('~');
    // Servidores de ssh/scp/sftp: antes que las rutas, porque `web.prod` lleva un punto.
    let hosts = if cmd_pos { Vec::new() } else { ssh_args(&cmd, &before[..start], &raw) };
    let tool = if cmd_pos || is_path { Vec::new() } else { tool_args(&before[..start], &raw) };
    let cands: Vec<(String, String)> = if !hosts.is_empty() {
        hosts
    } else if cmd_pos && !is_path {
        // Primera palabra: órdenes y también carpetas (escribir solo una carpeta entra en
        // ella). Si alguna carpeta de aquí coincide, compite solo con los internos y alias:
        // si no, `we` no llegaría nunca a `web\` por culpa de `wevtutil.exe` y compañía.
        let dirs = if raw.is_empty() { Vec::new() } else { paths(&raw, true) };
        let cmds = commands(sh, &raw);
        let mut v: Vec<(String, String)> = if dirs.is_empty() {
            cmds.into_iter().map(|c| (c.clone(), c)).collect()
        } else {
            cmds.into_iter()
                .filter(|c| crate::builtins::is_builtin(c) || sh.aliases.contains_key(&c.to_lowercase()))
                .map(|c| (c.clone(), c))
                .collect()
        };
        v.extend(dirs);
        v
    } else if !tool.is_empty() {
        tool.into_iter().map(|c| (c.clone(), c)).collect()
    } else {
        let dirs_only = matches!(cmd.to_lowercase().as_str(), "cd" | "chdir" | "rd" | "rmdir");
        paths(&raw, dirs_only)
    };
    if cands.is_empty() {
        return (before.to_string(), Vec::new());
    }

    let single = cands.len() == 1;
    let rep = if single {
        cands[0].0.clone() // única opción: se escribe tal cual (con sus mayúsculas)
    } else {
        // varias: se respeta lo tecleado y solo se añade la parte común que falta
        let lcp = common_prefix(cands.iter().map(|c| c.0.as_str()));
        let tail: String = lcp.chars().skip(raw.chars().count()).collect();
        format!("{raw}{tail}")
    };
    let is_dir = rep.ends_with(['\\', '/']) || rep.ends_with(':'); // `servidor:` sigue con su ruta
    let needs_quote = quoted || rep.contains(' ');
    let mut new_tok = if needs_quote { format!("\"{rep}") } else { rep };
    if single {
        if needs_quote {
            new_tok.push('"');
        }
        if !is_dir {
            new_tok.push(' ');
        }
    }
    let new_before = format!("{}{}", &before[..start], new_tok);
    let list = if new_before == before && !single {
        cands.into_iter().map(|c| c.1).collect()
    } else {
        Vec::new()
    };
    (new_before, list)
}

/// Inicio (en bytes) de la palabra que se está escribiendo, si está en posición de
/// comando, y el comando de la orden actual.
fn token_start(s: &str) -> (usize, bool, String) {
    let (mut start, mut words, mut q) = (0usize, 0usize, None::<char>);
    let mut cmd = String::new();
    for (i, c) in s.char_indices() {
        if let Some(qc) = q {
            if c == qc {
                q = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => q = Some(c),
            ' ' | '\t' => {
                if i > start {
                    if words == 0 {
                        cmd = s[start..i].trim_matches('"').to_string();
                    }
                    words += 1;
                }
                start = i + 1;
            }
            '|' | '&' | ';' => {
                words = 0;
                cmd.clear();
                start = i + 1;
            }
            '<' | '>' => {
                words = words.max(1); // lo que sigue a una redirección es un archivo
                start = i + 1;
            }
            _ => {}
        }
    }
    (start, words == 0, cmd)
}

fn common_prefix<'a>(mut it: impl Iterator<Item = &'a str>) -> String {
    let Some(first) = it.next() else { return String::new() };
    let mut len = first.len();
    for s in it {
        len = first
            .char_indices()
            .zip(s.chars())
            .take_while(|((i, a), b)| *i < len && a.to_lowercase().eq(b.to_lowercase()))
            .last()
            .map_or(0, |((i, a), _)| i + a.len_utf8());
    }
    first[..len].to_string()
}

fn matches(name: &str, prefix: &str) -> bool {
    name.to_lowercase().starts_with(&prefix.to_lowercase())
}

/// Ejecutables del PATH (sin extensión), leídos una vez y de nuevo solo si cambia PATH.
fn with_exes<T>(f: impl FnOnce(&[String]) -> T) -> T {
    static CACHE: Mutex<Option<(String, Vec<String>)>> = Mutex::new(None);
    let path = env::var("PATH").unwrap_or_default();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.as_ref().is_none_or(|(p, _)| *p != path) {
        let exts = pathext();
        let mut v = Vec::new();
        for dir in env::split_paths(&path) {
            let Ok(rd) = fs::read_dir(dir) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some((stem, ext)) = name.rsplit_once('.') {
                    if exts.contains(&format!(".{}", ext.to_lowercase())) {
                        v.push(stem.to_string());
                    }
                }
            }
        }
        *cache = Some((path, v));
    }
    f(&cache.as_ref().unwrap().1)
}

/// ¿Hay un ejecutable con este nombre en el PATH? (`git`, `git.exe`)
pub fn is_command(name: &str) -> bool {
    let exts = pathext();
    let stem = match name.rsplit_once('.') {
        Some((s, e)) if exts.contains(&format!(".{}", e.to_lowercase())) => s,
        _ => name,
    };
    with_exes(|v| v.iter().any(|e| e.eq_ignore_ascii_case(stem)))
}

// ---------------------------------------------------------------- herramientas

const GIT: &[&str] = &[
    "add", "bisect", "blame", "branch", "checkout", "cherry-pick", "clean", "clone", "commit", "config", "diff",
    "fetch", "grep", "init", "log", "merge", "mv", "pull", "push", "rebase", "reflog", "remote", "reset", "restore",
    "revert", "rm", "show", "stash", "status", "switch", "tag", "worktree",
];
const CARGO: &[&str] = &[
    "add", "bench", "build", "check", "clean", "clippy", "doc", "fmt", "init", "install", "new", "publish", "remove",
    "run", "search", "test", "tree", "uninstall", "update",
];
const NPM: &[&str] = &["ci", "exec", "init", "install", "outdated", "publish", "run", "start", "test", "uninstall", "update"];

/// Subórdenes conocidas de una herramienta (para completar y para corregir erratas).
pub fn subcommands(cmd: &str) -> &'static [&'static str] {
    match cmd.to_lowercase().trim_end_matches(".exe").trim_end_matches(".cmd") {
        "git" => GIT,
        "cargo" => CARGO,
        "npm" => NPM,
        _ => &[],
    }
}

/// Argumentos que entienden algunas herramientas, leyendo archivos (sin lanzar nada):
/// subórdenes de git/cargo/npm, ramas de git, scripts de package.json, objetivos de make.
fn tool_args(before: &str, prefix: &str) -> Vec<String> {
    let seg = before.rsplit(['|', '&', ';']).next().unwrap_or("");
    let words: Vec<&str> = seg.split_whitespace().collect();
    let Some(cmd) = words.first().map(|w| w.to_lowercase()) else { return Vec::new() };
    let cmd = cmd.trim_end_matches(".exe").trim_end_matches(".cmd");
    let args: Vec<&str> = words[1..].iter().copied().filter(|w| !w.starts_with('-')).collect();
    let mut v: Vec<String> = match (cmd, args.as_slice()) {
        ("git", []) => GIT.iter().map(|s| s.to_string()).collect(),
        ("git", [sub, ..]) if matches!(*sub, "checkout" | "switch" | "merge" | "rebase" | "branch" | "diff" | "log" | "cherry-pick" | "reset" | "push" | "pull") => {
            git_branches()
        }
        ("cargo", []) => CARGO.iter().map(|s| s.to_string()).collect(),
        ("npm" | "pnpm" | "bun", []) => {
            let mut v: Vec<String> = NPM.iter().map(|s| s.to_string()).collect();
            if cmd != "npm" {
                v.extend(npm_scripts());
            }
            v
        }
        ("npm" | "pnpm" | "bun" | "yarn", ["run" | "run-script"]) => npm_scripts(),
        ("yarn", []) => npm_scripts(),
        ("make" | "mingw32-make" | "nmake", _) => make_targets(),
        ("just", []) => just_recipes(),
        _ => return Vec::new(),
    };
    v.retain(|c| matches(c, prefix));
    v.sort();
    v.dedup();
    v
}

/// Servidores para `ssh`, `scp`, `sftp`, `rsync`, `mosh` y `ssh-copy-id` (de ~/.ssh/config y
/// known_hosts). Vacío si en esa posición no va un servidor. `usuario@` se respeta, y en
/// scp/rsync el servidor se completa con `:` para seguir con la ruta remota.
fn ssh_args(cmd: &str, before: &str, raw: &str) -> Vec<(String, String)> {
    let cmd = cmd.to_lowercase();
    let cmd = cmd.trim_end_matches(".exe");
    let copy = matches!(cmd, "scp" | "rsync");
    if !copy && !crate::ssh::is_login(cmd) && cmd != "ssh-copy-id" {
        return Vec::new();
    }
    let seg = before.rsplit(['|', '&', ';']).next().unwrap_or("");
    let (mut positional, mut prev_opt) = (0, None::<&str>);
    for w in seg.split_whitespace().skip(1) {
        if prev_opt.take().is_some() {
            continue; // valor de la opción anterior (`-p 22`)
        }
        if w.starts_with('-') {
            prev_opt = crate::ssh::takes_value(w).then_some(w);
        } else {
            positional += 1;
        }
    }
    let wants_host = match prev_opt {
        Some("-J") => true, // salto: otro servidor
        Some(_) => false,   // `-i clave`, `-p 22`…
        None => copy || positional == 0,
    };
    // En scp/rsync, una ruta local (C:\x, .\x, ~/x) o remota ya empezada (srv:/x) no es un servidor.
    let local = raw.contains(['\\', '/', ':']) || raw.starts_with(['.', '~']);
    if !wants_host || (copy && local) {
        return Vec::new();
    }
    let (user, part) = match raw.rsplit_once('@') {
        Some((u, h)) => (format!("{u}@"), h),
        None => (String::new(), raw),
    };
    let suffix = if copy { ":" } else { "" };
    crate::ssh::hosts()
        .into_iter()
        .filter(|h| matches(h, part))
        .map(|h| (format!("{user}{h}{suffix}"), h))
        .collect()
}

/// Carpeta .git del repositorio actual (subiendo carpetas; también worktrees).
fn git_dir() -> Option<std::path::PathBuf> {
    let mut d = env::current_dir().ok()?;
    loop {
        let g = d.join(".git");
        if g.is_dir() {
            return Some(g);
        }
        if let Ok(t) = fs::read_to_string(&g) {
            let p = t.trim().strip_prefix("gitdir:")?.trim().to_string();
            // un worktree apunta a .git/worktrees/x; las ramas están en la carpeta común
            let p = std::path::PathBuf::from(p);
            let common = fs::read_to_string(p.join("commondir")).ok().map(|c| p.join(c.trim()));
            return Some(common.unwrap_or(p));
        }
        if !d.pop() {
            return None;
        }
    }
}

fn git_branches() -> Vec<String> {
    let Some(g) = git_dir() else { return Vec::new() };
    let mut v = Vec::new();
    fn walk(dir: &std::path::Path, prefix: &str, v: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let name = format!("{prefix}{}", e.file_name().to_string_lossy());
            if e.path().is_dir() {
                walk(&e.path(), &format!("{name}/"), v);
            } else if name != "HEAD" {
                v.push(name);
            }
        }
    }
    walk(&g.join("refs").join("heads"), "", &mut v);
    let mut remotes = Vec::new();
    walk(&g.join("refs").join("remotes"), "", &mut remotes);
    if let Ok(packed) = fs::read_to_string(g.join("packed-refs")) {
        for l in packed.lines() {
            if let Some(r) = l.split_whitespace().nth(1) {
                if let Some(b) = r.strip_prefix("refs/heads/") {
                    v.push(b.to_string());
                } else if let Some(b) = r.strip_prefix("refs/remotes/") {
                    remotes.push(b.to_string());
                }
            }
        }
    }
    // origin/rama -> también "rama", que git switch crea siguiendo la remota
    for r in remotes {
        if let Some((_, b)) = r.split_once('/') {
            if b != "HEAD" {
                v.push(b.to_string());
            }
        }
    }
    v
}

fn npm_scripts() -> Vec<String> {
    let Ok(text) = fs::read_to_string("package.json") else { return Vec::new() };
    let Some(j) = crate::ai::Json::parse(text.trim_start_matches('\u{feff}')) else { return Vec::new() };
    match j.get("scripts") {
        Some(crate::ai::Json::Obj(o)) => o.iter().map(|(k, _)| k.clone()).collect(),
        _ => Vec::new(),
    }
}

fn make_targets() -> Vec<String> {
    let text = ["Makefile", "makefile", "GNUmakefile"].iter().find_map(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines()
        .filter(|l| !l.starts_with(['\t', ' ', '.', '#']))
        .filter_map(|l| {
            let (t, rest) = l.split_once(':')?;
            (!rest.starts_with('=') && !t.contains(['=', '$', '%'])).then_some(t)
        })
        .flat_map(|t| t.split_whitespace().map(str::to_string))
        .collect()
}

fn just_recipes() -> Vec<String> {
    let text = ["justfile", "Justfile", ".justfile"].iter().find_map(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines()
        .filter(|l| l.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
        .filter_map(|l| {
            let (head, rest) = l.split_once(':')?;
            (!rest.starts_with('=')).then(|| head.split_whitespace().next().map(str::to_string)).flatten()
        })
        .collect()
}

/// La orden conocida más parecida a `name` (un error de tecleo), si la hay.
/// Admite 1 cambio en nombres cortos y 2 en los largos; gana la más cercana y,
/// a igualdad, los internos y alias (que van primero).
pub fn closest(sh: &Shell, name: &str) -> Option<String> {
    let n = name.chars().count();
    if !(2..=40).contains(&n) || name.contains(['\\', '/', ':', '.', '$', '%', '=']) {
        return None;
    }
    let max = if n <= 4 { 1 } else { 2 };
    with_exes(|exes| {
        NAMES
            .iter()
            .map(|s| s.to_string())
            .chain(sh.aliases.keys().cloned())
            .chain(exes.iter().map(|e| e.to_lowercase()))
            .filter(|c| c.chars().count().abs_diff(n) <= max)
            .map(|c| (crate::guard::distance(name, &c), c))
            .filter(|(d, _)| *d <= max && *d > 0)
            .min_by_key(|(d, _)| *d)
            .map(|(_, c)| c)
    })
}

fn commands(sh: &Shell, prefix: &str) -> Vec<String> {
    let mut out: Vec<String> = with_exes(|exes| {
        NAMES
            .iter()
            .map(|s| s.to_string())
            .chain(sh.aliases.keys().cloned())
            .chain(exes.iter().cloned())
            .filter(|n| matches(n, prefix))
            .collect()
    });
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

fn paths(raw: &str, dirs_only: bool) -> Vec<(String, String)> {
    let (dir_part, prefix) = match raw.rfind(['\\', '/']) {
        Some(i) => raw.split_at(i + 1),
        None if raw.len() == 2 && raw.ends_with(':') => (raw, ""), // "C:" -> contenido de C:
        None => ("", raw),
    };
    let real = if dir_part.is_empty() {
        ".".to_string()
    } else if let Some(r) = dir_part.strip_prefix('~') {
        format!("{}{r}", home())
    } else {
        dir_part.to_string()
    };
    let Ok(rd) = fs::read_dir(&real) else { return Vec::new() };
    let mut v: Vec<(String, String)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if !matches(&name, prefix) || (name.starts_with('.') && !prefix.starts_with('.')) {
                return None;
            }
            // sigue enlaces: un enlace a carpeta se completa como carpeta
            let dir = e.path().is_dir();
            if dirs_only && !dir {
                return None;
            }
            let slash = if dir { std::path::MAIN_SEPARATOR_STR } else { "" };
            Some((format!("{dir_part}{name}{slash}"), format!("{name}{slash}")))
        })
        .collect();
    v.sort_by_key(|c| c.1.to_lowercase());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_positions() {
        assert_eq!(token_start("gi"), (0, true, String::new()));
        assert_eq!(token_start("git sta").0, 4);
        assert!(!token_start("git sta").1);
        assert!(token_start("ls | so").1);
        assert!(!token_start("echo > ar").1);
        assert_eq!(token_start("cd \"Program Fi").0, 3);
        assert_eq!(token_start("cd src").2, "cd");
    }

    #[test]
    fn tools() {
        assert!(tool_args("git ", "sta").contains(&"status".to_string()));
        assert!(tool_args("ls | git ", "ch").contains(&"checkout".to_string()));
        assert!(tool_args("cargo ", "b").contains(&"build".to_string()));
        assert!(tool_args("echo ", "b").is_empty());
    }

    #[test]
    fn ssh_positions() {
        // Sin ~/.ssh de pruebas no hay servidores; aquí se comprueba solo cuándo se piden.
        assert!(ssh_args("ls", "ls ", "").is_empty());
        assert!(ssh_args("ssh", "ssh -i ", "").is_empty());
    }

    #[test]
    fn prefix() {
        assert_eq!(common_prefix(["Cargo.toml", "cargo.lock"].into_iter()), "Cargo.");
        assert_eq!(common_prefix(["abc"].into_iter()), "abc");
    }
}
