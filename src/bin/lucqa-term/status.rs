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

/// La pestaña a la que lleva «Ir al agente que te necesita» (Ctrl+Mayús+A, ⌘⇧A), dado
/// `(estado, sin ver)` de cada una: la siguiente tras la de ahora cuyo agente pide algo; si
/// ninguna, la siguiente que terminó sin que se viera. La de ahora va la última, así que
/// pulsarlo una y otra vez recorre todas las que esperan.
pub fn next_needing(tabs: &[(Agent, bool)], active: usize) -> Option<usize> {
    let mut order = (1..=tabs.len()).map(|k| (active + k) % tabs.len());
    let waiting = |i: &usize| tabs[*i].0 == Agent::Waiting;
    let unseen = |i: &usize| tabs[*i] == (Agent::Done, true);
    order.clone().find(waiting).or_else(|| order.find(unseen))
}

/// Lo que el programa de una pestaña dice de sí mismo con OSC 7501 (ver `vt::Report`).
/// Mientras habla, manda sobre lo que se adivina del título: nada de mirar la ruedita.
#[derive(Default)]
pub struct Said {
    pub on: bool,            // el registro principal informó y no lo ha retirado
    pub app: Option<String>, // cómo se llama, si lo dijo
}

impl Said {
    /// Aplica un informe. Devuelve el estado de agente al que pasa la pestaña, si cambia algo.
    pub fn apply(&mut self, r: &crate::vt::Report) -> Option<Agent> {
        if !r.id.is_empty() {
            // Registros hijos: solo cuenta uno bloqueado (un diálogo de confianza antes de
            // que hable el principal), y solo si el principal no dice otra cosa (como herdr).
            return (!self.on && matches!(r.state, "blocked" | "error")).then_some(Agent::Waiting);
        }
        if r.state == "clear" {
            let was = std::mem::take(&mut self.on);
            self.app = None;
            return was.then_some(Agent::No);
        }
        self.on = true;
        if !r.app.is_empty() {
            self.app = Some(r.app.clone());
        }
        Some(match r.state {
            "working" => Agent::Working,
            "blocked" | "error" => Agent::Waiting,
            "done" => Agent::Done,
            _ => Agent::No, // idle
        })
    }

    /// El texto del aviso cuando pide algo: lo que dijo, o qué tipo de cosa pide.
    pub fn waiting_text(&self, r: &crate::vt::Report) -> String {
        let text = match (r.msg.as_str(), r.kind, r.state) {
            (m, _, _) if !m.is_empty() => m,
            (_, _, "error") => "Algo falló.",
            (_, "permission", _) => "Pide permiso.",
            (_, "question", _) => "Te hace una pregunta.",
            (_, "auth", _) => "Pide iniciar sesión.",
            _ => "Pide permiso o una respuesta.",
        };
        match &self.app {
            Some(app) => format!("{app}: {text}"),
            None => text.to_string(),
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vt::{status_report, Report};

    #[test]
    fn next_needing_order() {
        use Agent::*;
        let tabs = [(Working, false), (Done, true), (Waiting, true), (No, false), (Waiting, false)];
        assert_eq!(next_needing(&tabs, 0), Some(2), "primero los que piden algo");
        assert_eq!(next_needing(&tabs, 2), Some(4));
        assert_eq!(next_needing(&tabs, 4), Some(2), "da la vuelta");
        assert_eq!(next_needing(&[(Waiting, false)], 0), Some(0), "la de ahora, la última");
        assert_eq!(next_needing(&[(No, false), (Done, true), (Done, false)], 0), Some(1), "luego lo que terminó sin verse");
        assert_eq!(next_needing(&[(Working, false), (Done, false)], 1), None);
        assert_eq!(next_needing(&[], 0), None);
    }

    #[test]
    fn said_maps_7501_reports() {
        let r = |s: &str| status_report(s).unwrap();
        let mut said = Said::default();
        // Un hijo bloqueado antes de que hable el principal: pide algo.
        assert_eq!(said.apply(&r("state=blocked:id=startup/trust")), Some(Agent::Waiting));
        assert!(!said.on);
        assert_eq!(said.apply(&r("state=working:app=claude")), Some(Agent::Working));
        assert!(said.on);
        // Con el principal hablando, los hijos no cuentan.
        assert_eq!(said.apply(&r("state=blocked:id=sub")), None);
        let blocked = r("state=blocked:kind=permission");
        assert_eq!(said.apply(&blocked), Some(Agent::Waiting));
        assert_eq!(said.waiting_text(&blocked), "claude: Pide permiso.");
        assert_eq!(said.waiting_text(&r("state=blocked:msg=wr9Cb3JyYXIgdG9kbz8=")), "claude: ¿Borrar todo?");
        assert_eq!(said.apply(&r("state=done")), Some(Agent::Done));
        assert_eq!(said.apply(&r("state=idle")), Some(Agent::No));
        assert_eq!(said.apply(&Report { state: "clear", ..Report::default() }), Some(Agent::No));
        assert!(!said.on && said.app.is_none());
        assert_eq!(said.apply(&r("state=clear")), None, "nada que olvidar");
    }
}
