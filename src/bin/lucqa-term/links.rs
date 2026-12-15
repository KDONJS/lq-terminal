//! Ctrl+clic: URLs y rutas de archivo en el texto de la terminal.
//!
//! Se reconoce lo que hay bajo el ratón: `https://...`, `www....`, y rutas que existen,
//! relativas a la carpeta de la shell (que esta avisa con OSC 9;9), con número de línea
//! opcional: `src\main.rs:42:7` (rustc, grep -n...) o `Program.cs(42,7)` (MSVC, dotnet).
//! Reconocerlos es igual en Windows y en macOS; abrirlos, propio de cada uno (`open`).

#[cfg(windows)]
use crate::win::*;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::ptr::null;

pub enum Link {
    Url(String),
    File { path: PathBuf, line: Option<u32>, col: Option<u32> },
}

const DELIMS: &str = " \t\"'<>|`\0";

/// Busca un enlace en la fila (un carácter por columna; '\0' en la segunda mitad de los
/// anchos) en la columna `at`. Devuelve (columna inicial, columna final exclusiva, enlace).
pub fn find(row: &[char], at: usize, cwd: Option<&str>) -> Option<(usize, usize, Link)> {
    if row.get(at).is_none_or(|c| DELIMS.contains(*c)) {
        return None;
    }
    let mut l = at;
    while l > 0 && !DELIMS.contains(row[l - 1]) {
        l -= 1;
    }
    let mut r = at + 1;
    while r < row.len() && !DELIMS.contains(row[r]) {
        r += 1;
    }
    while l < r && "([{".contains(row[l]) {
        l += 1;
    }
    let tok: String = row[l..r].iter().collect();
    let lower = tok.to_ascii_lowercase();
    if ["http://", "https://", "file://", "www."].iter().any(|p| lower.starts_with(p)) {
        let t = tok.trim_end_matches(|c| ".,;:!?)]}".contains(c));
        let url = if lower.starts_with("www.") { format!("https://{t}") } else { t.to_string() };
        return Some((l, l + t.chars().count(), Link::Url(url)));
    }
    let (text, line, col) = split_position(&tok);
    let path = resolve(&text, cwd)?;
    let used = if line.is_some() { tok.trim_end_matches(|c| ".,;!?]}".contains(c)).chars().count() } else { text.chars().count() };
    Some((l, l + used, Link::File { path, line, col }))
}

/// "a.rs:12:5" -> ("a.rs", 12, 5); "a.cs(12,5)" -> ("a.cs", 12, 5).
fn split_position(tok: &str) -> (String, Option<u32>, Option<u32>) {
    let t = tok.trim_end_matches(|c| ".,;:!?]}".contains(c));
    if let (Some(open), true) = (t.rfind('('), t.ends_with(')')) {
        let inner = &t[open + 1..t.len() - 1];
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit() || c == ',') {
            let mut it = inner.split(',').map(|n| n.parse().ok());
            return (t[..open].to_string(), it.next().flatten(), it.next().flatten());
        }
    }
    let mut t = t.trim_end_matches(')');
    let mut nums = Vec::new();
    while nums.len() < 2 {
        match t.rsplit_once(':') {
            Some((head, tail)) if head.len() > 1 && !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) => {
                nums.push(tail.parse().ok());
                t = head;
            }
            _ => break,
        }
    }
    nums.reverse();
    (t.to_string(), nums.first().copied().flatten(), nums.get(1).copied().flatten())
}

fn resolve(text: &str, cwd: Option<&str>) -> Option<PathBuf> {
    if text.is_empty() || text.len() > 400 {
        return None;
    }
    let p = if let Some(rest) = text.strip_prefix('~') {
        PathBuf::from(format!("{}{rest}", std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok()?))
    } else {
        let p = PathBuf::from(text);
        if p.is_absolute() || text.starts_with('\\') {
            p
        } else {
            Path::new(cwd?).join(p)
        }
    };
    p.exists().then_some(p)
}

#[cfg(windows)]
fn shell_open(file: &str, params: Option<&str>) -> bool {
    let params = params.map(wide);
    let r = unsafe {
        ShellExecuteW(0, wide("open").as_ptr(), wide(file).as_ptr(), params.as_ref().map_or(null(), |p| p.as_ptr()), null(), 1)
    };
    r > 32
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(key: isize, sub: *const u16, opts: u32, sam: u32, out: *mut isize) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}

/// ¿Está registrado el protocolo vscode:// (VS Code instalado)?
#[cfg(windows)]
fn has_vscode() -> bool {
    let mut k = 0;
    let ok = unsafe { RegOpenKeyExW(0x8000_0000u32 as i32 as isize, wide("vscode").as_ptr(), 0, 0x20019, &mut k) } == 0;
    if ok {
        unsafe { RegCloseKey(k) };
    }
    ok
}

/// Extensiones que no se abren en un editor de código sino con su programa.
const BINARY: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "ico", "webp", "pdf", "exe", "msi", "zip", "7z", "rar", "docx", "xlsx",
    "pptx", "mp3", "mp4", "mkv", "wav", "avi", "mov", "lnk",
];

/// Lo que Windows ejecutaría en vez de abrir: con Ctrl+clic nunca se lanza, solo se
/// muestra en el Explorador (un texto de la salida no debe poder ejecutar nada).
#[cfg(windows)]
const EXECUTABLE: &[&str] = &[
    "exe", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "msi", "msp", "msc", "scr",
    "lnk", "hta", "cpl", "jar", "reg", "pif", "appref-ms", "url", "application", "appx", "msix", "inf", "scf",
];

/// Los enlaces que puede poner cualquier programa (OSC 8) o que aparecen en la salida solo
/// se abren si son web o correo: otros esquemas (ms-msdt:, search-ms:...) se han usado
/// para atacar.
fn safe_url(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "www."].iter().any(|p| l.starts_with(p))
}

#[cfg(windows)]
pub fn open(link: &Link) {
    match link {
        Link::Url(u) if u.to_ascii_lowercase().starts_with("file:") => {
            // file:///C:/x/y.txt -> ruta local, con las mismas reglas que una ruta escrita
            let rest = &u[5..];
            let path = rest.trim_start_matches('/').replace("%20", " ").replace('/', "\\");
            let path = if path.as_bytes().get(1) == Some(&b':') { path } else { format!("\\\\{path}") };
            let p = PathBuf::from(path);
            if p.exists() {
                open(&Link::File { path: p, line: None, col: None });
            }
        }
        Link::Url(u) if safe_url(u) => {
            let u = if u.to_ascii_lowercase().starts_with("www.") { format!("https://{u}") } else { u.clone() };
            shell_open(&u, None);
        }
        Link::Url(_) => {}
        Link::File { path, .. } if path.is_dir() => {
            shell_open(&path.display().to_string(), None);
        }
        Link::File { path, line, col } => {
            let file = path.display().to_string();
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if EXECUTABLE.contains(&ext.as_str()) {
                shell_open("explorer.exe", Some(&format!("/select,\"{file}\"")));
                return;
            }
            let (line, col) = (line.unwrap_or(1), col.unwrap_or(1));
            // LUCQA_EDITOR="code -g {file}:{line}:{col}"  (o notepad++ -n{line} {file}...)
            if let Ok(tpl) = std::env::var("LUCQA_EDITOR") {
                let cmd = tpl.replace("{file}", &file).replace("{line}", &line.to_string()).replace("{col}", &col.to_string());
                let cmd = cmd.trim();
                let (prog, args) = if let Some(rest) = cmd.strip_prefix('"') {
                    rest.split_once('"').map_or((rest, ""), |(p, a)| (p, a.trim()))
                } else {
                    cmd.split_once(' ').unwrap_or((cmd, ""))
                };
                if shell_open(prog, (!args.is_empty()).then_some(args)) {
                    return;
                }
            }
            if !BINARY.contains(&ext.as_str()) && has_vscode() {
                let url = format!("vscode://file/{}:{line}:{col}", file.replace('\\', "/").replace(' ', "%20"));
                if shell_open(&url, None) {
                    return;
                }
            }
            shell_open(&file, None);
        }
    }
}

/// macOS: lo que `open` ejecutaría (programas, scripts, instaladores) no se lanza nunca
/// con ⌘+clic: se muestra en el Finder. Igual con cualquier archivo con permiso de ejecución.
#[cfg(not(windows))]
const EXECUTABLE: &[&str] = &[
    "app", "command", "tool", "sh", "bash", "zsh", "fish", "csh", "pkg", "mpkg", "dmg", "terminal", "scpt",
    "scptd", "applescript", "workflow", "action", "jar", "py", "rb", "pl", "js", "webloc", "inetloc", "fileloc",
];

/// `open` de macOS (o `xdg-open` en Linux) con estos argumentos, sin shell de por medio.
#[cfg(not(windows))]
fn run_open(args: &[&str]) -> bool {
    let tool = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(tool).args(args).status().is_ok_and(|s| s.success())
}

#[cfg(not(windows))]
fn has_vscode() -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    ["/Applications/Visual Studio Code.app".to_string(), format!("{home}/Applications/Visual Studio Code.app")].iter().any(|p| Path::new(p).exists())
}

#[cfg(not(windows))]
pub fn open(link: &Link) {
    use std::os::unix::fs::PermissionsExt;
    match link {
        Link::Url(u) if u.to_ascii_lowercase().starts_with("file:") => {
            let p = PathBuf::from(u[5..].trim_start_matches("//").replace("%20", " "));
            if p.exists() {
                open(&Link::File { path: p, line: None, col: None });
            }
        }
        Link::Url(u) if safe_url(u) => {
            let u = if u.to_ascii_lowercase().starts_with("www.") { format!("https://{u}") } else { u.clone() };
            run_open(&[&u]);
        }
        Link::Url(_) => {}
        // Un paquete .app es una carpeta, pero `open` lo ejecutaría: se muestra.
        Link::File { path, .. } if path.is_dir() && path.extension().is_none_or(|e| e != "app") => {
            run_open(&[&path.display().to_string()]);
        }
        Link::File { path, line, col } => {
            let file = path.display().to_string();
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let runs = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
            if EXECUTABLE.contains(&ext.as_str()) || runs || path.is_dir() {
                run_open(&["-R", &file]); // mostrarlo en el Finder, sin abrirlo
                return;
            }
            let (line, col) = (line.unwrap_or(1), col.unwrap_or(1));
            // LUCQA_EDITOR="code -g {file}:{line}:{col}" (el programa y sus argumentos; sin shell)
            if let Ok(tpl) = std::env::var("LUCQA_EDITOR") {
                let cmd = tpl.replace("{file}", &file).replace("{line}", &line.to_string()).replace("{col}", &col.to_string());
                let mut parts = cmd.split_whitespace();
                if let Some(prog) = parts.next() {
                    if std::process::Command::new(prog).args(parts).spawn().is_ok() {
                        return;
                    }
                }
            }
            if !BINARY.contains(&ext.as_str()) && has_vscode() {
                let url = format!("vscode://file/{}:{line}:{col}", file.replace(' ', "%20"));
                if run_open(&[&url]) {
                    return;
                }
            }
            run_open(&[&file]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions() {
        assert_eq!(split_position("src\\main.rs:42:7"), ("src\\main.rs".into(), Some(42), Some(7)));
        assert_eq!(split_position("Program.cs(42,7):"), ("Program.cs".into(), Some(42), Some(7)));
        assert_eq!(split_position("C:\\x\\a.txt"), ("C:\\x\\a.txt".into(), None, None));
        assert_eq!(split_position("a.rs:9,"), ("a.rs".into(), Some(9), None));
    }

    #[test]
    fn unsafe_schemes() {
        assert!(safe_url("https://x.dev"));
        assert!(safe_url("www.x.dev"));
        assert!(!safe_url("ms-msdt:/id PCWDiagnostic"));
        assert!(!safe_url("search-ms:query=x"));
        assert!(!safe_url("javascript:alert(1)"));
    }

    #[test]
    fn urls() {
        let row: Vec<char> = "ver (https://svgl.app/x). fin".chars().collect();
        let (a, b, l) = find(&row, 10, None).unwrap();
        assert_eq!((a, b), (5, 23));
        assert!(matches!(l, Link::Url(u) if u == "https://svgl.app/x"));
    }
}
