//! Prompt: el tema (LUCQA_THEME=estelar|tundra|clasico) o uno propio con LUCQA_PROMPT.
//!
//! Marcadores: {cwd} {dir} {git} {branch} {code} {user} {host} {time} {nl} {icon:NOMBRE}
//! Colores:    {red} {green} {yellow} {blue} {magenta} {cyan} {gray} {bold} {reset}

use crate::parse::home;
use crate::term::{self, sgr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs};

pub const DEFAULT: &str = "{cyan}{cwd}{reset}{git} {code}{magenta}>{reset} ";

/// Devuelve (prompt, título de ventana). `took`: lo que tardó la última orden;
/// `fresh`: la pantalla está limpia (primer prompt o tras `cls`), sin línea en blanco arriba.
pub fn render(last: i32, took: Option<Duration>, fresh: bool) -> (String, String) {
    let cwd = short_cwd();
    let title = format!("lucqa  {cwd}");
    let fmt = match env::var("LUCQA_PROMPT") {
        Ok(f) => f,
        Err(_) => {
            let theme = env::var("LUCQA_THEME").unwrap_or_default().to_ascii_lowercase();
            if term::color() && !matches!(theme.as_str(), "clasico" | "clásico" | "classic") {
                return (crate::theme::render(&theme, last, took, fresh), title);
            }
            DEFAULT.into()
        }
    };
    let mut branch: Option<Option<String>> = None; // se calcula solo si se usa
    let mut out = String::new();
    let mut rest = fmt.as_str();
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(j) = after.find('}') else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let key = &after[..j];
        let mut git = || branch.get_or_insert_with(git_branch).clone();
        let v = match key {
            "cwd" => cwd.clone(),
            "dir" => Path::new(&cwd).file_name().map_or(cwd.clone(), |n| n.to_string_lossy().into_owned()),
            "git" => git().map(|b| paint("33", &format!(" ({b})"))).unwrap_or_default(),
            "branch" => git().unwrap_or_default(),
            "code" if last != 0 => paint("31", &format!("[{last}] ")),
            "code" => String::new(),
            "user" => env::var("USERNAME").unwrap_or_default(),
            "host" => env::var("COMPUTERNAME").unwrap_or_default(),
            "time" => now(),
            "nl" => "\n".into(),
            k if k.starts_with("icon:") => match crate::glyphs::icon(&k[5..]) {
                Some(c) if env::var_os("LUCQA_TERM").is_some() => format!("{c} "),
                _ => String::new(),
            },
            k => match color_code(k) {
                Some(c) if term::color() => format!("\x1b[{c}m"),
                Some(_) => String::new(),
                None => format!("{{{k}}}"), // marcador desconocido: se deja tal cual
            },
        };
        out.push_str(&v);
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    (out, title)
}

fn paint(code: &str, s: &str) -> String {
    sgr(code, s, term::color())
}

fn color_code(k: &str) -> Option<&'static str> {
    Some(match k {
        "reset" => "0",
        "bold" => "1",
        "red" => "31",
        "green" => "32",
        "yellow" => "33",
        "blue" => "34",
        "magenta" => "35",
        "cyan" => "36",
        "gray" | "grey" => "90",
        _ => return None,
    })
}

/// Directorio actual con la carpeta de usuario abreviada como ~
pub fn short_cwd() -> String {
    let cwd = env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let h = home();
    if cwd.len() >= h.len()
        && cwd.is_char_boundary(h.len())
        && cwd[..h.len()].eq_ignore_ascii_case(&h)
        && matches!(cwd[h.len()..].chars().next(), None | Some('\\' | '/'))
    {
        format!("~{}", &cwd[h.len()..])
    } else {
        cwd
    }
}

/// Rama de git leyendo .git/HEAD directamente: sin lanzar git (microsegundos).
fn git_branch() -> Option<String> {
    head(&git_dir()?)
}

pub enum GitHost {
    GitHub,
    GitLab,
    Other,
}

/// Rama y dónde vive el remoto "origin" (para el logo de GitHub o GitLab).
pub fn git_info() -> Option<(String, GitHost)> {
    let dir = git_dir()?;
    let branch = head(&dir)?;
    // En un worktree la configuración está en el repositorio común.
    let common = fs::read_to_string(dir.join("commondir"))
        .ok()
        .map(|c| dir.join(c.trim()))
        .unwrap_or_else(|| dir.clone());
    let config = fs::read_to_string(common.join("config")).unwrap_or_default().to_lowercase();
    let origin = config.split("[remote \"origin\"]").nth(1).unwrap_or("");
    let origin = origin.split("\n[").next().unwrap_or("");
    let host = if origin.contains("github") {
        GitHost::GitHub
    } else if origin.contains("gitlab") {
        GitHost::GitLab
    } else {
        GitHost::Other
    };
    Some((branch, host))
}

fn git_dir() -> Option<PathBuf> {
    find_git().map(|(_, g)| g)
}

/// Carpeta raíz del repositorio (la que contiene .git).
pub fn repo_root() -> Option<PathBuf> {
    find_git().map(|(root, _)| root)
}

fn find_git() -> Option<(PathBuf, PathBuf)> {
    let mut d = env::current_dir().ok()?;
    loop {
        let g = d.join(".git");
        if g.is_dir() {
            return Some((d, g));
        }
        if g.is_file() {
            // worktree o submódulo: el archivo .git contiene "gitdir: <ruta>"
            let s = fs::read_to_string(&g).ok()?;
            let p = PathBuf::from(s.trim().strip_prefix("gitdir:")?.trim());
            let p = if p.is_absolute() { p } else { d.join(p) };
            return Some((d, p));
        }
        if !d.pop() {
            return None;
        }
    }
}

fn head(git_dir: &Path) -> Option<String> {
    let s = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let s = s.trim();
    Some(match s.strip_prefix("ref: refs/heads/") {
        Some(b) => b.to_string(),
        None => s.get(..7)?.to_string(), // HEAD separado: hash corto
    })
}

fn now() -> String {
    let t = term::now();
    format!("{:02}:{:02}", t.hour, t.minute)
}
