//! `z`: salta a las carpetas que más usas, como zoxide, sin procesos ni servicios.
//!
//! Cada vez que la shell cambia de carpeta se suma un punto en %USERPROFILE%\.lucqa_dirs
//! (una línea por carpeta: "puntos<TAB>segundos<TAB>ruta"). `z palabras` elige la de más
//! "frecencia" (puntos × lo reciente que es) cuya ruta contiene las palabras en orden,
//! con la última en el nombre de la carpeta.

use crate::parse::home;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct Entry {
    score: f64,
    time: u64,
    path: String,
}

fn file() -> PathBuf {
    PathBuf::from(home()).join(".lucqa_dirs")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Lee el archivo sumando las líneas repetidas: cada visita se añade al final (así dos
/// shells abiertas a la vez no se pisan) y de vez en cuando se compacta.
/// Devuelve las entradas y cuántas líneas tenía.
fn load_raw() -> (Vec<Entry>, usize) {
    let Ok(text) = fs::read_to_string(file()) else { return (Vec::new(), 0) };
    let mut v: Vec<Entry> = Vec::new();
    let mut lines = 0;
    for l in text.lines() {
        lines += 1;
        let mut it = l.splitn(3, '\t');
        let (Some(score), Some(time), Some(path)) = (it.next(), it.next().and_then(|t| t.parse().ok()), it.next()) else {
            continue;
        };
        let pos = v.iter().position(|e| e.path.eq_ignore_ascii_case(path));
        if score == "x" {
            // carpeta olvidada
            if let Some(i) = pos {
                v.remove(i);
            }
            continue;
        }
        let Ok(score) = score.parse::<f64>() else { continue };
        match pos {
            Some(i) => {
                v[i].score += score;
                v[i].time = v[i].time.max(time);
            }
            None => v.push(Entry { score, time, path: path.to_string() }),
        }
    }
    (v, lines)
}

fn load() -> Vec<Entry> {
    load_raw().0
}

fn save(v: &[Entry]) {
    let text: String = v.iter().map(|e| format!("{:.2}\t{}\t{}\n", e.score, e.time, e.path)).collect();
    let _ = fs::write(file(), text);
}

fn add_line(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(file()) {
        let _ = writeln!(f, "{line}");
    }
}

/// Anota una visita a `dir` (no se anota la carpeta de usuario: a ella se llega con `cd`).
pub fn visit(dir: &Path) {
    let p = dir.display().to_string();
    if p.eq_ignore_ascii_case(&home()) {
        return;
    }
    add_line(&format!("1\t{}\t{p}", now()));
    // Compactar cuando sobran muchas líneas repetidas, y envejecer: el archivo nunca
    // crece sin límite y lo viejo pierde peso.
    let (mut v, lines) = load_raw();
    let total: f64 = v.iter().map(|e| e.score).sum();
    if lines > v.len() + 300 || total > 9000.0 {
        if total > 9000.0 {
            for e in &mut v {
                e.score *= 0.9;
            }
            v.retain(|e| e.score >= 1.0);
        }
        save(&v);
    }
}

/// Olvida una carpeta que ya no existe.
pub fn forget(path: &str) {
    add_line(&format!("x\t{}\t{path}", now()));
}

fn frecency(e: &Entry, now: u64) -> f64 {
    let age = now.saturating_sub(e.time);
    let k = match age {
        0..3600 => 4.0,
        3600..86400 => 2.0,
        86400..604800 => 0.5,
        _ => 0.25,
    };
    e.score * k
}

fn matches_words(path: &str, words: &[String]) -> bool {
    let mut from = 0;
    for w in words {
        match path[from..].find(w.as_str()) {
            Some(i) => from += i + w.len(),
            None => return false,
        }
    }
    let last_part = path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("");
    words.last().is_none_or(|w| last_part.contains(w.as_str()))
}

/// Carpetas que encajan con las palabras, de mejor a peor: (frecencia, ruta).
pub fn matches(words: &[String]) -> Vec<(f64, String)> {
    let now = now();
    let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let mut v: Vec<(f64, String)> = load()
        .into_iter()
        .filter(|e| matches_words(&e.path.to_lowercase(), &words))
        .map(|e| (frecency(&e, now), e.path))
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        let w = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(matches_words("c:\\cli-lucqa", &w(&["lucqa"])));
        assert!(matches_words("c:\\users\\yo\\proyectos\\web\\src", &w(&["proy", "src"])));
        assert!(!matches_words("c:\\cli-lucqa\\src", &w(&["lucqa"]))); // la última, en el final
        assert!(!matches_words("c:\\a\\b", &w(&["b", "a"])));
    }
}
