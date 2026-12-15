//! Lo de macOS que va más allá de la ventana, como en Windows: avisos cuando un agente de
//! otra pestaña termina o pide algo, el aviso de procesos que quedaron vivos, la insignia
//! del Dock, la sesión (pestañas y agentes al cerrar y al abrir) y el modo Quake.

use super::*;
use crate::session;

// ---------------------------------------------------------------- avisos y Dock

/// Tras recoger lo nuevo de las pestañas: avisos, rebote del Dock, procesos que quedaron
/// vivos e insignia.
pub(super) fn after_update(u: &mut Ui) {
    let active_app = unsafe { msg![bool; msg![Id; cls("NSApplication"), "sharedApplication"], "isActive"] };
    let mut tells = Vec::new();
    for i in 0..u.tabs.len() {
        let t = &mut u.tabs[i];
        if let Some((what, body)) = t.tell.take() {
            tells.push((t.sh.id, format!("{} {what}", t.label()), body));
        }
        // Una orden larga terminó (lucqa suena) sin mirar: el Dock rebota una vez.
        if std::mem::take(&mut t.attention) && !active_app {
            bounce(false);
        }
        // El agente salió hace un momento: ¿dejó procesos vivos (servidores MCP, `npm run dev`…)?
        if t.left_check.is_some_and(|at| at.elapsed() >= Duration::from_secs(2)) {
            t.left_check = None;
            let (st, left) = u.leftovers(i);
            if !left.is_empty() {
                let mem: u64 = st.procs.iter().filter(|p| left.contains(&p.pid)).map(|p| p.mem).sum();
                let t = &u.tabs[i];
                let body = format!("{} siguen vivos ({}). Clic derecho en la pestaña → Terminar los que quedaron vivos.", left.len(), mb(mem));
                tells.push((t.sh.id, format!("{} dejó procesos vivos", t.label()), body));
            }
        }
    }
    for (id, title, body) in tells {
        notify(&title, &body);
        u.pending = Some(id);
    }
    update_badge(u);
}

/// Aviso de macOS (como el de Windows). Sin paquete .app firmado no hay
/// UNUserNotificationCenter: se pide a `osascript`, y al volver a lucqa-term se va a la
/// pestaña que avisó (`app_active`).
// ponytail: al pulsar el aviso se abre el Editor de scripts, no lucqa-term; con el paquete
// .app firmado, UNUserNotificationCenter llevaría directo a la pestaña.
fn notify(title: &str, body: &str) {
    if env::var("LUCQA_AGENT_NOTIFY").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let body = if body.is_empty() { " " } else { body };
    let script = format!("display notification \"{}\" with title \"lucqa-term\" subtitle \"{}\"", q(body), q(title));
    let _ = std::process::Command::new("osascript").arg("-e").arg(script).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    bounce(false);
}

/// El ícono del Dock rebota (una vez; `critical`: hasta que se mire).
fn bounce(critical: bool) {
    unsafe { msg![isize; msg![Id; cls("NSApplication"), "sharedApplication"], "requestUserAttention:", if critical { 0isize } else { 10 }; isize] };
}

/// Al volver a lucqa-term: a la pestaña que avisó (como pulsar el aviso en Windows).
pub(super) extern "C" fn app_active(_: Id, _: Sel, _note: Id) {
    with_ui(|u| {
        if let Some(i) = u.pending.take().and_then(|id| u.index_of(id)) {
            u.select(i);
        }
    });
}

/// La insignia del Dock dice en qué está la pestaña activa (como el botón de la barra de
/// tareas en Windows): ! te necesita, ✕ falló, 42% progreso, … ocupada.
pub(super) fn update_badge(u: &mut Ui) {
    let t = &u.tabs[u.active];
    let label = match (t.agent, t.progress) {
        (Agent::Waiting, _) => "!".to_string(),
        (_, (2, _)) => "✕".to_string(),
        (Agent::Working, _) => "…".to_string(),
        (_, (1, p)) => format!("{p}%"),
        (_, (3, _)) if t.busy_since.elapsed() >= BUSY_DELAY => "…".to_string(),
        _ => String::new(),
    };
    if label == u.badge {
        return;
    }
    unsafe {
        let tile = msg![Id; msg![Id; cls("NSApplication"), "sharedApplication"], "dockTile"];
        let s = if label.is_empty() { NIL } else { ns(&label) };
        msg![(); tile, "setBadgeLabel:", s; Id];
        release(s);
    }
    u.badge = label;
}

// ---------------------------------------------------------------- sesión

/// Al cerrar la ventana (o salir con ⌘Q): sus pestañas, para abrirlas igual la próxima vez.
/// Solo con lucqa como shell y fuera del modo Quake, como en Windows.
pub(super) fn save_session(u: &mut Ui) {
    write_session(u);
    u.session_saved = true;
}

/// Mientras se trabaja, cada pocos segundos: si las pestañas cambiaron, se guarda la sesión
/// ya. Así, si se va la luz o el Mac se cuelga, al volver vuelven las pestañas y cada agente
/// en su conversación.
pub(super) fn autosave(u: &mut Ui) {
    if u.session_saved || u.session_at.elapsed() < session::AUTOSAVE_EVERY {
        return;
    }
    u.session_at = Instant::now();
    let sig = session::signature(u.tabs.iter().map(|t| (t.cwd.as_deref(), t.title.as_str(), t.name.as_deref(), t.agent != Agent::No)), u.active);
    if sig != u.session_sig {
        u.session_sig = sig;
        write_session(u);
    }
}

fn write_session(u: &mut Ui) {
    if u.session_saved || u.quake || !shell_argv(&[])[0].ends_with("lucqa") {
        return;
    }
    let info: Vec<(String, String, Option<session::Kind>)> = u
        .tabs
        .iter()
        .map(|t| {
            let st = tab_stats(t.sh.pty.pid as u32, None);
            (t.cwd.clone().unwrap_or_default(), strip_status(tab_label(&t.title)).to_string(), session::agent_kind(&st.procs))
        })
        .collect();
    let runs = session::resume_commands(&info);
    let saved: Vec<session::Saved> =
        u.tabs.iter().zip(info.into_iter().zip(runs)).map(|(t, ((cwd, _, _), run))| session::Saved { cwd, name: t.name.clone(), run }).collect();
    session::save(&saved, u.active);
}

/// Al abrir: las pestañas de la última vez (Opciones → «Al abrir, restaurar»). Devuelve si
/// abrió alguna.
pub(super) fn restore_session(u: &mut Ui) -> bool {
    let mode = env::var("LUCQA_RESTORE").unwrap_or_default();
    if mode.trim() == "0" {
        return false;
    }
    let Some((saved, active)) = session::load() else { return false };
    let argv = shell_argv(&[]);
    for s in saved {
        let cwd = (!s.cwd.is_empty() && std::path::Path::new(&s.cwd).is_dir()).then_some(s.cwd);
        // El agente vuelve en su conversación: lucqa lo ejecuta como su primera orden.
        let run = if mode.trim().is_empty() { s.run.as_deref() } else { None };
        if let Some(r) = run {
            env::set_var("LUCQA_RUN", r);
        }
        let ok = u.open(&argv, cwd.as_deref());
        env::remove_var("LUCQA_RUN");
        if ok {
            if let Some(t) = u.tabs.last_mut() {
                t.name = s.name;
            }
        }
    }
    if u.tabs.is_empty() {
        return false;
    }
    u.select(active.min(u.tabs.len() - 1));
    true
}

// ---------------------------------------------------------------- modo Quake

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn GetApplicationEventTarget() -> Id;
    fn RegisterEventHotKey(code: u32, mods: u32, id: HotKeyId, target: Id, opts: u32, out: *mut Id) -> i32;
    fn InstallEventHandler(target: Id, handler: extern "C" fn(Id, Id, *mut c_void) -> i32, n: u32, list: *const EventTypeSpec, user: *mut c_void, out: *mut Id) -> i32;
}

/// Teclas de LUCQA_QUAKE_KEY («ctrl+º», «ctrl+alt+t», «cmd+f12», «f12», «ctrl+space»…) →
/// (códigos de tecla, modificadores de Carbon). «º» es la tecla de debajo de Esc: según el
/// teclado es la 10 (ISO, como el español) o la 50 (EE. UU.); se registran las dos.
fn parse_key(s: &str) -> Option<(Vec<u32>, u32)> {
    let mut mods = 0;
    let mut codes = Vec::new();
    for part in s.to_lowercase().split('+').map(str::trim) {
        match part {
            "ctrl" | "control" => mods |= 0x1000,
            "alt" | "opt" | "option" => mods |= 0x800,
            "cmd" | "command" | "win" => mods |= 0x100,
            "shift" => mods |= 0x200,
            "º" | "`" | "§" | "ª" => codes = vec![10, 50],
            "space" | "espacio" => codes = vec![49],
            k if k.len() > 1 && k.starts_with('f') => {
                const F: [u32; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
                codes = vec![*F.get(k[1..].parse::<usize>().ok()?.checked_sub(1)?)?];
            }
            k if k.chars().count() == 1 => {
                const KEYS: &str = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.";
                let i = KEYS.find(k.chars().next()?)?;
                codes = vec![i as u32];
            }
            _ => return None,
        }
    }
    (!codes.is_empty()).then_some((codes, mods))
}

extern "C" fn on_hotkey(_next: Id, _event: Id, _user: *mut c_void) -> i32 {
    toggle_quake();
    0
}

/// Registra el atajo global (sin permisos de accesibilidad: es el de Carbon).
pub(super) fn register_quake_key() -> Result<(), String> {
    let key = env::var("LUCQA_QUAKE_KEY").ok().filter(|k| !k.trim().is_empty()).unwrap_or_else(|| "ctrl+º".into());
    let (codes, mods) = parse_key(&key).ok_or_else(|| format!("LUCQA_QUAKE_KEY no válido: {key}"))?;
    unsafe {
        let spec = EventTypeSpec { class: u32::from_be_bytes(*b"keyb"), kind: 5 /* tecla global pulsada */ };
        InstallEventHandler(GetApplicationEventTarget(), on_hotkey, 1, &spec, std::ptr::null_mut(), std::ptr::null_mut());
        for (i, code) in codes.into_iter().enumerate() {
            let mut r = NIL;
            RegisterEventHotKey(code, mods, HotKeyId { signature: u32::from_be_bytes(*b"lqqk"), id: i as u32 + 1 }, GetApplicationEventTarget(), 0, &mut r);
        }
    }
    Ok(())
}

/// Dónde va la ventana Quake: arriba, a lo ancho de la pantalla, LUCQA_QUAKE_HEIGHT % de alto.
pub(super) fn quake_frame() -> Rect {
    let pct = env::var("LUCQA_QUAKE_HEIGHT").ok().and_then(|v| v.trim().trim_end_matches('%').trim().parse::<f64>().ok()).unwrap_or(45.0).clamp(15.0, 100.0);
    unsafe {
        let screen = msg![Id; cls("NSScreen"), "mainScreen"];
        let vf = msg![Rect; screen, "visibleFrame"];
        let h = (vf.s.h * pct / 100.0).round();
        rect(vf.o.x, vf.o.y + vf.s.h - h, vf.s.w, h)
    }
}

/// Baja (o sube) la ventana Quake con una animación corta.
fn toggle_quake() {
    let Some(win) = with_ui_raw(|u| u.win) else { return };
    unsafe {
        let app = msg![Id; cls("NSApplication"), "sharedApplication"];
        let shown = msg![bool; win, "isVisible"] && msg![bool; app, "isActive"];
        let target = quake_frame();
        let above = rect(target.o.x, target.o.y + target.s.h, target.s.w, target.s.h);
        if shown {
            msg![(); win, "setFrame:display:animate:", above; Rect, true; bool, true; bool];
            msg![(); win, "orderOut:", NIL; Id];
            msg![(); app, "hide:", NIL; Id]; // el foco vuelve a la app de antes
        } else {
            msg![(); win, "setFrame:display:", above; Rect, false; bool];
            msg![(); app, "activateIgnoringOtherApps:", true; bool];
            msg![(); win, "makeKeyAndOrderFront:", NIL; Id];
            msg![(); win, "setFrame:display:animate:", target; Rect, true; bool, true; bool];
        }
    }
}

/// La clase de la ventana Quake: sin borde, pero puede tener el foco (una ventana sin borde
/// no lo acepta por defecto).
pub(super) fn quake_window_class() -> Id {
    unsafe {
        let c = objc_allocateClassPair(cls("NSWindow"), b"LucqaQuakeWindow\0".as_ptr(), 0);
        add_method(c, "canBecomeKeyWindow", yes as *const c_void, "B@:");
        add_method(c, "canBecomeMainWindow", yes as *const c_void, "B@:");
        objc_registerClassPair(c);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los atajos del modo Quake se entienden como en Windows (y los de macOS).
    #[test]
    fn quake_keys() {
        assert_eq!(parse_key("ctrl+º"), Some((vec![10, 50], 0x1000)));
        assert_eq!(parse_key("ctrl+alt+t"), Some((vec![17], 0x1800)));
        assert_eq!(parse_key("cmd+f12"), Some((vec![111], 0x100)));
        assert_eq!(parse_key("ctrl+space"), Some((vec![49], 0x1000)));
        assert_eq!(parse_key("f1"), Some((vec![122], 0)));
        assert_eq!(parse_key("ctrl+nada"), None);
    }
}
