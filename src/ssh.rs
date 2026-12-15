//! Facilidades para el `ssh` de Windows (OpenSSH), sin cliente propio: los servidores
//! se leen de `~/.ssh/config` (con sus `Include`) y de `~/.ssh/known_hosts`, sin lanzar
//! nada. Lo comparten la shell (Tab, título, reconectar) y la terminal (menú SSH).

use std::path::{Path, PathBuf};
use std::fs;

/// La carpeta del usuario. Propia (no la de `parse`): este archivo lo incluye también
/// lucqa-term, que no tiene ese módulo.
fn home() -> String {
    let (var, fallback) = if cfg!(windows) { ("USERPROFILE", "C:\\") } else { ("HOME", "/") };
    std::env::var(var).unwrap_or_else(|_| fallback.into())
}

/// `~/.ssh` (en Windows `%USERPROFILE%\.ssh`)
pub fn dir() -> PathBuf {
    PathBuf::from(home()).join(".ssh")
}

/// Servidores con nombre de `~/.ssh/config`, en el orden del archivo (sin comodines).
pub fn config_hosts() -> Vec<String> {
    let mut v = Vec::new();
    read_config(&dir().join("config"), &mut v, 0);
    dedup(v)
}

/// Todos los servidores conocidos: los de `config` y los de `known_hosts`, ordenados.
pub fn hosts() -> Vec<String> {
    let mut v = config_hosts();
    if let Ok(text) = fs::read_to_string(dir().join("known_hosts")) {
        v.extend(known_hosts(&text));
    }
    let mut v = dedup(v);
    v.sort_by_key(|h| h.to_lowercase());
    v
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in v {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&h)) {
            out.push(h);
        }
    }
    out
}

fn read_config(path: &Path, v: &mut Vec<String>, depth: u8) {
    if depth > 4 {
        return; // Include que se incluye a sí mismo
    }
    let Ok(text) = fs::read_to_string(path) else { return };
    for line in text.lines() {
        let l = line.trim().trim_start_matches('\u{feff}');
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (key, rest) = match l.find(|c: char| c.is_whitespace() || c == '=') {
            Some(i) => (&l[..i], l[i..].trim_start_matches(|c: char| c.is_whitespace() || c == '=')),
            None => (l, ""),
        };
        if key.eq_ignore_ascii_case("host") {
            for h in rest.split_whitespace().map(|h| h.trim_matches('"')) {
                if !h.is_empty() && !h.contains(['*', '?', '!']) {
                    v.push(h.to_string());
                }
            }
        } else if key.eq_ignore_ascii_case("include") {
            for pat in rest.split_whitespace().map(|p| p.trim_matches('"')) {
                for p in expand_include(pat) {
                    read_config(&p, v, depth + 1);
                }
            }
        }
    }
}

/// `Include` admite `~`, rutas relativas a `~/.ssh` y comodines en el nombre del archivo.
fn expand_include(pat: &str) -> Vec<PathBuf> {
    let pat = match pat.strip_prefix('~') {
        Some(r) => format!("{}{r}", home()),
        None => pat.to_string(),
    };
    let p = PathBuf::from(&pat);
    let p = if p.is_absolute() { p } else { dir().join(p) };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![p];
    }
    let Some(parent) = p.parent() else { return Vec::new() };
    let Ok(rd) = fs::read_dir(parent) else { return Vec::new() };
    let mut v: Vec<PathBuf> =
        rd.flatten().filter(|e| wild(&name, &e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    v.sort();
    v
}

/// Comodines `*` y `?`, sin distinguir mayúsculas.
fn wild(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.to_lowercase().chars().collect(), s.to_lowercase().chars().collect());
    fn go(p: &[char], s: &[char]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some('*') => (0..=s.len()).any(|i| go(&p[1..], &s[i..])),
            Some('?') => !s.is_empty() && go(&p[1..], &s[1..]),
            Some(c) => s.first() == Some(c) && go(&p[1..], &s[1..]),
        }
    }
    go(&p, &s)
}

/// Nombres de `known_hosts`: `a,b tipo clave`, `[a]:2222`, `@marca a ...`. Los cifrados
/// (`|1|...`, HashKnownHosts) no se pueden leer y se saltan.
fn known_hosts(text: &str) -> Vec<String> {
    let mut v = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(mut first) = words.next() else { continue };
        if first.starts_with('@') {
            first = words.next().unwrap_or("");
        }
        if first.starts_with(['#', '|']) {
            continue;
        }
        for h in first.split(',') {
            let h = h.strip_prefix('[').and_then(|r| r.split_once(']')).map_or(h, |(name, _)| name);
            if !h.is_empty() && !h.contains(['*', '?', '!']) {
                v.push(h.to_string());
            }
        }
    }
    v
}

/// Opciones de ssh (y sftp, scp, mosh) que llevan un valor detrás: `-p 22`, `-i clave`…
pub fn takes_value(opt: &str) -> bool {
    matches!(
        opt,
        "-B" | "-b" | "-c" | "-D" | "-E" | "-e" | "-F" | "-I" | "-i" | "-J" | "-L" | "-l" | "-m" | "-O" | "-o" | "-P"
            | "-p" | "-Q" | "-R" | "-S" | "-W" | "-w" | "-s"
    )
}

/// ¿Es `ssh`, `mosh` o `sftp`? (programas cuyo primer argumento suelto es el servidor)
pub fn is_login(cmd: &str) -> bool {
    matches!(cmd.to_lowercase().trim_end_matches(".exe"), "ssh" | "mosh" | "sftp")
}

/// El servidor de una orden `ssh ...` (sin `usuario@`), para el título de la pestaña.
pub fn target(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    if !is_login(words.next()?) {
        return None;
    }
    let mut skip = false;
    for w in words {
        if skip {
            skip = false;
        } else if w.starts_with('-') {
            skip = takes_value(w);
        } else {
            let host = w.rsplit('@').next().unwrap_or(w);
            return (!host.is_empty()).then(|| host.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known() {
        let t = "a.com,10.0.0.1 ssh-ed25519 AAA\n[b.com]:2222 ssh-rsa AAA\n|1|xx= ssh-rsa A\n@cert-authority *.c.com ssh-rsa A\n";
        assert_eq!(known_hosts(t), ["a.com", "10.0.0.1", "b.com"]);
    }

    #[test]
    fn targets() {
        assert_eq!(target("ssh prod").as_deref(), Some("prod"));
        assert_eq!(target("ssh -p 2222 -i k root@web.local uptime").as_deref(), Some("web.local"));
        assert_eq!(target("ssh -v").as_deref(), None);
        assert_eq!(target("git status"), None);
    }

    #[test]
    fn wildcards() {
        assert!(wild("*.conf", "web.conf"));
        assert!(wild("srv?", "SRV1"));
        assert!(!wild("*.conf", "web.txt"));
    }
}
