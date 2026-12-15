//! Historial persistente en %USERPROFILE%\.lucqa_history (una orden por línea).
//!
//! Cada línea guarda también dónde se ejecutó y cómo terminó, separados por el carácter
//! 0x1F (invisible): `orden␟código␟carpeta`. Las líneas antiguas, sin esos datos, se
//! siguen leyendo. Con eso las sugerencias prefieren lo que funcionó en esta carpeta.

use crate::parse::home;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

const KEEP: usize = 1000;
const SEP: char = '\u{1f}';

/// Contexto de una orden: carpeta (en minúsculas) y código de salida.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Ctx {
    pub dir: String,
    pub code: Option<i32>,
}

pub fn path() -> PathBuf {
    PathBuf::from(home()).join(".lucqa_history")
}

fn parse(l: &str) -> (String, Ctx) {
    let mut it = l.split(SEP);
    let cmd = it.next().unwrap_or("").to_string();
    let code = it.next().and_then(|c| c.parse().ok());
    let dir = it.next().unwrap_or("").to_string();
    (cmd, Ctx { dir, code })
}

/// Carga el historial; si el archivo crece demasiado lo recorta a las últimas KEEP líneas.
pub fn load() -> (Vec<String>, Vec<Ctx>) {
    let Ok(bytes) = fs::read(path()) else { return Default::default() };
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() > KEEP * 2 {
        lines.drain(..lines.len() - KEEP);
        let _ = fs::write(path(), lines.join("\n") + "\n");
    } else if lines.len() > KEEP {
        lines.drain(..lines.len() - KEEP);
    }
    lines.into_iter().map(parse).unzip()
}

/// Añade una orden al final del archivo al momento (combina varias sesiones abiertas).
pub fn append(line: &str, ctx: &Ctx) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path()) {
        let code = ctx.code.map(|c| c.to_string()).unwrap_or_default();
        let _ = writeln!(f, "{line}{SEP}{code}{SEP}{}", ctx.dir);
    }
}

/// ¿Parece llevar una contraseña o clave? Esas órdenes no se guardan (como HISTIGNORE).
/// Más palabras en LUCQA_HISTIGNORE, separadas por comas.
pub fn secret(line: &str) -> bool {
    let l = line.to_lowercase();
    const WORDS: &[&str] = &[
        "password", "passwd", "contraseña", "secret", "token", "api_key", "apikey", "api-key", "bearer ",
        "authorization:", "private_key", "client_secret", "--pass ", "-pass:",
    ];
    if WORDS.iter().any(|w| l.contains(w)) {
        return true;
    }
    if let Ok(extra) = std::env::var("LUCQA_HISTIGNORE") {
        if extra.split(',').map(str::trim).any(|w| !w.is_empty() && l.contains(&w.to_lowercase())) {
            return true;
        }
    }
    // Claves con formato conocido (OpenAI/Anthropic, GitHub, Slack, AWS).
    line.split(|c: char| c.is_whitespace() || "\"'=:".contains(c)).any(|w| {
        let long = w.len() >= 20;
        long && (w.starts_with("sk-")
            || w.starts_with("ghp_")
            || w.starts_with("gho_")
            || w.starts_with("github_pat_")
            || w.starts_with("xoxb-")
            || w.starts_with("xoxp-")
            || (w.starts_with("AKIA") && w.len() == 20 && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(parse("ls -l"), ("ls -l".into(), Ctx::default()));
        let (c, x) = parse("cargo build\u{1f}0\u{1f}c:\\cli-lucqa");
        assert_eq!(c, "cargo build");
        assert_eq!(x, Ctx { dir: "c:\\cli-lucqa".into(), code: Some(0) });
    }

    #[test]
    fn secrets() {
        assert!(secret("mysql --password=hola"));
        assert!(secret("set GITHUB_TOKEN=abc"));
        assert!(secret("curl -H \"Authorization: Bearer x\""));
        assert!(secret("export K=sk-ant-api03-aaaaaaaaaaaaaaaaaaaa"));
        assert!(secret("aws configure set aws_access_key_id AKIAIOSFODNN7EXAMPLE"));
        assert!(!secret("git push origin main"));
        assert!(!secret("cargo build --release"));
    }
}
