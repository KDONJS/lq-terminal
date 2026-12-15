//! Estado del shell y ejecución de una línea.

use crate::exec;
use crate::parse::{self, lex, Conn, Tok};
use crate::term::paint;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use std::{fs, io};

#[derive(Default)]
pub struct Shell {
    pub aliases: BTreeMap<String, String>,
    pub last: i32,
    pub history: Vec<String>,
    /// Carpeta y resultado de cada entrada de `history` (mismo índice).
    pub hist_ctx: Vec<crate::history::Ctx>,
    /// Texto para la próxima línea (propuesta de la IA, para revisarla antes de ejecutar).
    pub prefill: Option<String>,
    /// Corrección de la última orden mal escrita (`gti` -> `git`): sugerencia en gris.
    pub fix: Option<String>,
    /// Última orden que falló: (orden, código, final de su salida), para `??`.
    pub last_fail: Option<(String, i32, String)>,
    pub prev_dir: Option<PathBuf>,
    pub dirstack: Vec<PathBuf>,
    pub title: Option<String>,
    pub exit: Option<i32>,
}

impl Shell {
    pub fn run_line(&mut self, line: &str) -> i32 {
        crate::term::clear_interrupt();
        // `@orden` de los .bat: el @ solo oculta el eco en cmd; aquí se ignora.
        let t = line.trim().trim_start_matches('@').trim_start();
        if t.is_empty() {
            return self.last;
        }
        // Comentarios de cmd: `rem ...` y `:: ...` (sin interpretar | > & dentro).
        let first = t.split_whitespace().next().unwrap_or("");
        if first.eq_ignore_ascii_case("rem") || t.starts_with("::") {
            return self.last;
        }
        // for/while/if de bash
        if let Some(c) = crate::script::run(self, t) {
            return c;
        }
        // Una carpeta sola entra en ella (como fish/zsh): `..`, `...` = ..\.., `src\`.
        if let Some(dir) = autocd_dir(t) {
            if !crate::editor::is_known(self, t) {
                return self.run_line(&format!("cd \"{dir}\""));
            }
        }
        // `time COMANDO` mide; `time /t` es el time de cmd.
        if let Some(rest) = t.strip_prefix("time ").filter(|r| !r.trim_start().starts_with('/')) {
            let start = Instant::now();
            let c = self.run_line(rest);
            eprintln!("{}", paint("2", &format!("tiempo: {:.3}s", start.elapsed().as_secs_f64())));
            return c;
        }
        let list = lex(t)
            .and_then(|tk| self.expand_aliases(tk, &mut Vec::new()))
            .and_then(parse::parse);
        let list = match list {
            Ok(l) => l,
            Err(e) => {
                eprintln!("lucqa: {e}");
                self.last = 2;
                return 2;
            }
        };
        for (conn, pl) in list {
            match conn {
                Conn::And if self.last != 0 => continue,
                Conn::Or if self.last == 0 => continue,
                _ => {}
            }
            self.last = exec::run_pipeline(self, &pl);
            if self.exit.is_some() {
                break;
            }
        }
        self.last
    }

    /// Sustituye alias en posición de comando. `seen` evita bucles (alias ls=ls -a).
    fn expand_aliases(&self, toks: Vec<Tok>, seen: &mut Vec<String>) -> Result<Vec<Tok>, String> {
        if self.aliases.is_empty() {
            return Ok(toks);
        }
        let mut out = Vec::with_capacity(toks.len());
        let mut at_cmd = true;
        for t in toks {
            if at_cmd {
                if let Some(key) = match &t {
                    Tok::Word(w) => w.plain().map(str::to_lowercase),
                    _ => None,
                } {
                    if let (false, Some(v)) = (seen.contains(&key), self.aliases.get(&key)) {
                        seen.push(key);
                        let sub = self.expand_aliases(lex(v)?, seen)?;
                        seen.pop();
                        out.extend(sub);
                        at_cmd = false;
                        continue;
                    }
                }
            }
            at_cmd = matches!(t, Tok::Pipe | Tok::And | Tok::Or | Tok::Semi);
            out.push(t);
        }
        Ok(out)
    }

    /// Ejecuta un archivo de comandos línea a línea (también el ~/.lucqarc).
    pub fn source(&mut self, path: &Path) -> io::Result<i32> {
        let bytes = fs::read(path)?;
        let text = String::from_utf8_lossy(&bytes);
        // Los bloques for/while/if pueden ocupar varias líneas: se juntan hasta cerrarse.
        let mut pending = String::new();
        for l in text.trim_start_matches('\u{feff}').lines() {
            if self.exit.is_some() {
                break;
            }
            if !pending.is_empty() {
                pending.push('\n');
            }
            pending.push_str(l);
            if crate::script::incomplete(&pending) {
                continue;
            }
            let block = std::mem::take(&mut pending);
            self.run_line(&block);
        }
        if !pending.is_empty() {
            self.run_line(&pending);
        }
        Ok(self.last)
    }
}

/// Si la línea es solo una carpeta (`src`, `src\`, `..`, `...`, `~\x`, `"mi carpeta\"`),
/// la ruta a la que entrar; si no, None.
pub fn autocd_dir(line: &str) -> Option<String> {
    let t = line.trim();
    let inner = t.strip_prefix('"').map(|s| s.strip_suffix('"').unwrap_or(s));
    let d = inner.unwrap_or(t);
    if d.is_empty() || (inner.is_none() && d.contains(char::is_whitespace)) || d.contains(['|', '&', ';', '<', '>', '*', '?', '$', '%', '"']) {
        return None;
    }
    let dir = if d.len() >= 3 && d.chars().all(|c| c == '.') {
        vec![".."; d.len() - 1].join(std::path::MAIN_SEPARATOR_STR)
    } else if let Some(rest) = d.strip_prefix('~') {
        format!("{}{rest}", crate::parse::home())
    } else {
        d.to_string()
    };
    std::path::Path::new(&dir).is_dir().then_some(dir)
}

#[cfg(test)]
mod autocd_tests {
    use super::autocd_dir;

    #[test]
    fn autocd() {
        assert_eq!(autocd_dir(".."), Some("..".into()));
        assert_eq!(autocd_dir("\"..\""), Some("..".into()));
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(autocd_dir("..."), Some(format!("..{sep}..")));
        assert_eq!(autocd_dir(&format!("src{sep}")), Some(format!("src{sep}")));
        assert_eq!(autocd_dir("ls -l"), None);
        assert_eq!(autocd_dir("no-existe-xyz"), None);
    }
}
