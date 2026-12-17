//! Sesión: al cerrar la ventana se guardan sus pestañas (carpeta, nombre y la orden que
//! vuelve a abrir su agente en su conversación) en ~/.lucqa_sesion, y al abrirla vuelven.
//! Igual en Windows y en macOS.

use crate::status::Proc;
use std::path::PathBuf;
use std::time::SystemTime;
use std::{env, fs};

pub struct Saved {
    pub cwd: String,
    pub name: Option<String>,
    pub run: Option<String>, // orden que vuelve a abrir su agente
    /// En la primera terminal de una pestaña con paneles: cómo se reparten. Las siguientes
    /// líneas (tantas como paneles menos una) son los demás paneles de esa pestaña. Una
    /// versión anterior de lucqa-term ignora este campo y abre cada panel como pestaña.
    pub layout: Option<String>,
}

/// La carpeta del usuario (en Windows %USERPROFILE%, en Unix $HOME).
fn home() -> PathBuf {
    let (var, fallback) = if cfg!(windows) { ("USERPROFILE", "C:\\") } else { ("HOME", "/") };
    PathBuf::from(env::var(var).unwrap_or_else(|_| fallback.into()))
}

fn session_path() -> PathBuf {
    home().join(".lucqa_sesion")
}

pub fn save(tabs: &[Saved], active: usize) {
    if tabs.is_empty() {
        let _ = fs::remove_file(session_path());
        return;
    }
    let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
    let mut out = String::from("# Pestañas de lucqa-term al cerrar la ventana; se vuelven a abrir al arrancar.\n");
    out += &format!("activa={active}\n");
    for t in tabs {
        out += &format!("pestaña={}\t{}\t{}", clean(&t.cwd), clean(t.name.as_deref().unwrap_or("")), clean(t.run.as_deref().unwrap_or("")));
        if let Some(l) = &t.layout {
            out += &format!("\t{}", clean(l));
        }
        out.push('\n');
    }
    // Atómico: primero un archivo aparte, forzado al disco (`sync_all`: si se va la luz, el
    // sistema podría tenerlo aún en caché), y luego se renombra. Así un corte nunca deja una
    // sesión a medias ni vacía: queda la anterior o la nueva, entera.
    let path = session_path();
    let tmp = path.with_extension("tmp");
    let written = fs::File::create(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(out.as_bytes())?;
        f.sync_all()
    });
    if written.is_ok() && fs::rename(&tmp, &path).is_ok() {
        // En Unix el renombrado vive en la carpeta: también se fuerza al disco.
        #[cfg(unix)]
        if let Some(dir) = path.parent().and_then(|d| fs::File::open(d).ok()) {
            let _ = dir.sync_all();
        }
    }
}

/// Cada cuánto se mira si la sesión cambió (para guardarla sin esperar a cerrar: si se va la
/// luz o el sistema se cuelga, al volver se recupera la última).
pub const AUTOSAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// Huella barata de las pestañas (sin lanzar nada): carpeta, título sin el símbolo animado,
/// nombre y si hay agente. Solo cuando cambia se hace el guardado completo, que es el que
/// busca la conversación de cada Claude Code.
pub fn signature<'a>(tabs: impl Iterator<Item = (Option<&'a str>, &'a str, Option<&'a str>, bool)>, active: usize) -> String {
    let mut s = format!("{active}");
    for (cwd, title, name, agent) in tabs {
        s += &format!("\n{}\t{}\t{}\t{agent}", cwd.unwrap_or(""), crate::status::strip_status(crate::status::tab_label(title)), name.unwrap_or(""));
    }
    s
}

pub fn load() -> Option<(Vec<Saved>, usize)> {
    let text = fs::read_to_string(session_path()).ok()?;
    let (mut tabs, mut active) = (Vec::new(), 0);
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("activa=") {
            active = n.trim().parse().unwrap_or(0);
        } else if let Some(t) = line.strip_prefix("pestaña=") {
            let mut it = t.split('\t');
            let opt = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
            let cwd = it.next().unwrap_or("").trim().to_string();
            let (name, run, layout) = (opt(it.next()), opt(it.next()), opt(it.next()));
            tabs.push(Saved { cwd, name, run, layout });
        }
    }
    (!tabs.is_empty()).then_some((tabs, active))
}

/// Qué agente corre en una pestaña, por el nombre de sus procesos.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Claude,
    OpenCode,
}

pub fn agent_kind(procs: &[Proc]) -> Option<Kind> {
    let has = |f: &dyn Fn(&str) -> bool| procs.iter().any(|p| f(&p.name.to_lowercase()));
    // En Windows claude.exe; en macOS y Linux el ejecutable nativo se llama claude.
    if has(&|n| n == "claude.exe" || n == "claude") {
        Some(Kind::Claude)
    } else if has(&|n| n.starts_with("opencode")) {
        Some(Kind::OpenCode)
    } else {
        None
    }
}

/// Conversaciones de Claude Code de una carpeta, de la más reciente a la más antigua.
/// Claude Code las guarda en ~/.claude/projects/<carpeta con lo que no es letra ni número
/// cambiado por '-'>/<id>.jsonl.
fn claude_sessions(cwd: &str) -> Vec<(String, PathBuf)> {
    let slug: String = cwd.trim_end_matches(['\\', '/']).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let root = home().join(".claude").join("projects");
    let Ok(dirs) = fs::read_dir(&root) else { return Vec::new() };
    let Some(dir) = dirs.flatten().find(|d| d.file_name().to_string_lossy().eq_ignore_ascii_case(&slug)) else { return Vec::new() };
    let mut v: Vec<(SystemTime, String, PathBuf)> = fs::read_dir(dir.path())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let id = p.file_name()?.to_str()?.strip_suffix(".jsonl")?.to_string();
            Some((e.metadata().ok()?.modified().ok()?, id, p))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(40).map(|(_, id, p)| (id, p)).collect()
}

/// ¿El título que Claude Code puso a esta conversación es `title`? Mira solo el final del
/// archivo (el título se repite a lo largo de la conversación).
fn has_title(path: &PathBuf, title: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = fs::File::open(path) else { return false };
    let len = f.metadata().map_or(0, |m| m.len());
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(512 * 1024)));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let needle = format!("\"aiTitle\":\"{}\"", title.replace('\\', "\\\\").replace('"', "\\\""));
    String::from_utf8_lossy(&buf).contains(&needle)
}

/// La orden que vuelve a abrir el agente de cada pestaña en su conversación: (carpeta,
/// título que puso el agente, agente) → orden. Las de Claude Code se buscan por el título;
/// las que no se encuentran se reparten las conversaciones más recientes de su carpeta.
pub fn resume_commands(tabs: &[(String, String, Option<Kind>)]) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; tabs.len()];
    let mut taken: Vec<String> = Vec::new();
    let mut pending = Vec::new();
    for (i, (cwd, title, kind)) in tabs.iter().enumerate() {
        match kind {
            Some(Kind::OpenCode) => out[i] = Some("opencode -c".into()),
            Some(Kind::Claude) => {
                let found = (!title.is_empty())
                    .then(|| claude_sessions(cwd).into_iter().find(|(id, p)| !taken.contains(id) && has_title(p, title)))
                    .flatten();
                match found {
                    Some((id, _)) => {
                        out[i] = Some(format!("claude --resume {id}"));
                        taken.push(id);
                    }
                    None => pending.push(i),
                }
            }
            None => {}
        }
    }
    for i in pending {
        let free = claude_sessions(&tabs[i].0).into_iter().find(|(id, _)| !taken.contains(id));
        out[i] = Some(match free {
            Some((id, _)) => {
                taken.push(id.clone());
                format!("claude --resume {id}")
            }
            None => "claude -c".into(),
        });
    }
    out
}
