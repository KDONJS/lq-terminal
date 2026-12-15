//! Estado de una pestaña a partir de su título, igual en Windows y en macOS: el símbolo con
//! el que los agentes (Claude Code, OpenCode…) empiezan el título y que animan mientras
//! trabajan.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Agent {
    No,      // no se ha visto un agente (o ya salió)
    Working, // el símbolo del título se anima
    Waiting, // pidió algo: campanita o notificación
    Done,    // el símbolo dejó de animarse
}

/// Sin que el símbolo cambie durante este tiempo, el agente ha parado.
pub const IDLE_AFTER: Duration = Duration::from_millis(2500);

/// El indicador de estado con el que empieza un título, si lo hay: la ruedita de Claude Code
/// (◐ ◓ ◑ ◒, ⠂ ⠐… mientras trabaja; ✳ al terminar) o lo que use otro agente: una primera
/// palabra de uno o dos símbolos que no son letras ni ASCII.
pub fn status_of(title: &str) -> Option<&str> {
    let tok = title.trim_start().split(' ').next()?;
    let n = tok.chars().count();
    (n > 0 && n <= 2 && tok.chars().all(|c| !c.is_ascii() && !c.is_alphanumeric())).then_some(tok)
}

/// El título sin su indicador de estado.
#[cfg_attr(not(windows), allow(dead_code))] // la ficha de la pestaña: aún solo en Windows
pub fn strip_status(title: &str) -> &str {
    match status_of(title) {
        Some(g) => title.trim_start()[g.len()..].trim_start(),
        None => title,
    }
}

/// Lo que se ve en la pestaña: el título sin el "lucqa" del principio (ya está el gatito).
pub fn tab_label(title: &str) -> &str {
    let t = title.trim();
    t.strip_prefix("lucqa").map(str::trim).filter(|r| !r.is_empty()).unwrap_or(t)
}


/// "hace 2 min", "hace 30 s"…
pub fn ago(t: Instant) -> String {
    let s = t.elapsed().as_secs();
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s / 60 % 60),
    }
}

// ---------------------------------------------------------------- procesos de una pestaña

pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub mem: u64,
}

/// Una foto de los procesos de una pestaña.
pub struct Stats {
    pub procs: Vec<Proc>,
    pub mem: u64,
    pub cpu: Option<f32>, // % de toda la máquina desde la foto anterior
    pub cpu_time: i64, // tiempo de CPU acumulado (en unidades de 100 ns)
    pub at: Instant,
}

impl Stats {
    /// Procesos que no son la shell: con la shell esperando órdenes, son los que quedaron
    /// vivos de lo que se ejecutó (servidores MCP, `npm run dev` olvidados…).
    pub fn others(&self, shell: u32) -> Vec<&Proc> {
        self.procs.iter().filter(|p| p.pid != shell).collect()
    }

    pub fn summary(&self) -> String {
        let n = self.procs.len();
        let mut s = format!("{} · {n} {}", mb(self.mem), if n == 1 { "proceso" } else { "procesos" });
        if let Some(c) = self.cpu {
            s += &format!(" · CPU {}", if c < 1.0 && c > 0.0 { "<1 %".into() } else { format!("{:.0} %", c) });
        }
        s
    }
}

pub fn mb(bytes: u64) -> String {
    let m = bytes as f64 / 1048576.0;
    if m >= 1024.0 { format!("{:.1} GB", m / 1024.0).replace('.', ",") } else { format!("{m:.0} MB") }
}
