//! Lo que la terminal sabe de cada pestaña además del texto:
//!
//! - **En qué está su agente** (Claude Code, OpenCode…): no hace falta que el programa avise
//!   de nada especial. Los agentes animan un símbolo al principio del título mientras
//!   trabajan (◐ ◓ ◑ ◒, ⠂ ⠐…) y lo dejan quieto al parar; una campanita o una notificación
//!   (OSC 9 / OSC 777) es que piden algo.
//! - **Cuánta memoria y CPU usan sus procesos**: cada pestaña es un Job Object, así que basta
//!   con preguntarle a Windows por los procesos de ese Job.
//! - **Los avisos de Windows** (un globo del área de notificación, que en Windows 10 y 11 sale
//!   como notificación): al pulsarlo se va a la pestaña.
//! - **La sesión**: al cerrar la ventana se guardan sus pestañas (carpeta, nombre y el agente
//!   con su conversación) en `%USERPROFILE%\.lucqa_sesion`, y al abrirla se recuperan.

use crate::win::*;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant, SystemTime};
use std::{env, fs};

// ---------------------------------------------------------------- estado del agente

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Agent {
    No,      // no se ha visto un agente (o ya salió)
    Working, // el símbolo del título se anima
    Waiting, // pidió algo: campanita o notificación
    Done,    // el símbolo dejó de animarse
}

/// Sin que el símbolo cambie durante este tiempo, el agente ha parado.
pub const IDLE_AFTER: Duration = Duration::from_millis(2500);

/// Qué dice una notificación de un programa: OSC 9;texto (la de iTerm2; las de ConEmu,
/// 9;número;…, no lo son) u OSC 777;notify;título;texto.
pub fn notification(code: &str, text: &str) -> Option<String> {
    match code {
        "9" => {
            let first = text.split(';').next().unwrap_or("");
            (!text.is_empty() && first.parse::<u32>().is_err()).then(|| text.to_string())
        }
        "777" => {
            let mut it = text.splitn(3, ';');
            (it.next() == Some("notify")).then(|| {
                let (title, body) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                if body.is_empty() { title.to_string() } else { body.to_string() }
            })
        }
        _ => None,
    }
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

#[repr(C)]
#[derive(Default)]
struct MemCounters {
    cb: u32,
    faults: u32,
    peak_ws: usize,
    ws: usize,
    quota: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
    private_ws: usize, // PROCESS_MEMORY_COUNTERS_EX2 (Windows 10 1809+): lo que enseña el Administrador de tareas
    shared_commit: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn QueryInformationJobObject(job: HANDLE, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    fn QueryFullProcessImageNameW(h: HANDLE, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn K32GetProcessMemoryInfo(h: HANDLE, c: *mut MemCounters, size: u32) -> i32;
    fn GetProcessId(h: HANDLE) -> u32;
}

const QUERY_LIMITED: u32 = 0x1000;
const VM_READ: u32 = 0x0010;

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
    cpu_time: i64,
    at: Instant,
}

pub fn pid_of(process: HANDLE) -> u32 {
    unsafe { GetProcessId(process) }
}

fn job_pids(job: HANDLE) -> Vec<u32> {
    if job == 0 {
        return Vec::new();
    }
    // JOBOBJECT_BASIC_PROCESS_ID_LIST: dos DWORD y la lista de ULONG_PTR.
    let mut buf = vec![0usize; 1 + 1024];
    let ok = unsafe { QueryInformationJobObject(job, 3, buf.as_mut_ptr().cast(), (buf.len() * size_of::<usize>()) as u32, null_mut()) };
    if ok == 0 {
        return Vec::new();
    }
    let n = unsafe { *(buf.as_ptr() as *const u32).add(1) } as usize;
    let off = 8 / size_of::<usize>();
    buf[off..(off + n).min(buf.len())].iter().map(|&p| p as u32).collect()
}

/// Tiempo de CPU (en unidades de 100 ns) de todo lo que pasó por el Job.
fn job_cpu_time(job: HANDLE) -> i64 {
    let mut info = [0i64; 6]; // JOBOBJECT_BASIC_ACCOUNTING_INFORMATION: 4 LARGE_INTEGER y 4 DWORD
    let ok = unsafe { QueryInformationJobObject(job, 1, info.as_mut_ptr().cast(), size_of_val(&info) as u32, null_mut()) };
    if ok == 0 { 0 } else { info[0] + info[1] }
}

fn proc_info(pid: u32) -> Option<Proc> {
    unsafe {
        let h = OpenProcess(QUERY_LIMITED | VM_READ, 0, pid);
        if h == 0 {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let name = if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0 {
            let full = String::from_utf16_lossy(&buf[..n as usize]);
            full.rsplit('\\').next().unwrap_or(&full).to_string()
        } else {
            "?".into()
        };
        let mut mc = MemCounters { cb: size_of::<MemCounters>() as u32, ..Default::default() };
        let mem = if K32GetProcessMemoryInfo(h, &mut mc, mc.cb) != 0 {
            mc.private_ws
        } else {
            // Windows anterior a 1809: sin el conjunto de trabajo privado.
            let cb = (size_of::<MemCounters>() - 2 * size_of::<usize>()) as u32;
            mc.cb = cb;
            if K32GetProcessMemoryInfo(h, &mut mc, cb) != 0 { mc.ws } else { 0 }
        };
        CloseHandle(h);
        Some(Proc { pid, name, mem: mem as u64 })
    }
}

/// Los procesos de la pestaña, su memoria y (con una foto anterior) su CPU.
pub fn stats(job: HANDLE, prev: Option<&Stats>) -> Stats {
    let mut procs: Vec<Proc> = job_pids(job).into_iter().filter_map(proc_info).collect();
    procs.sort_by(|a, b| b.mem.cmp(&a.mem));
    let mem = procs.iter().map(|p| p.mem).sum();
    let cpu_time = job_cpu_time(job);
    let at = Instant::now();
    let cpu = prev.and_then(|p| {
        let dt = at.duration_since(p.at).as_nanos() as f64 / 100.0;
        let n = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        (dt > 2_000_000.0).then(|| ((cpu_time - p.cpu_time).max(0) as f64 / (dt * n) * 100.0) as f32)
    });
    Stats { procs, mem, cpu, cpu_time, at }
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

/// Termina procesos de una pestaña (pedido desde su menú).
pub fn kill(pids: &[u32]) {
    for &pid in pids {
        unsafe {
            let h = OpenProcess(0x0001 /* PROCESS_TERMINATE */, 0, pid);
            if h != 0 {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }
}

// ---------------------------------------------------------------- avisos de Windows

#[repr(C)]
struct NotifyIconData {
    cb: u32,
    hwnd: HWND,
    id: u32,
    flags: u32,
    callback: u32,
    icon: isize,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    timeout: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u32; 4],
    balloon_icon: isize,
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(msg: u32, data: *const NotifyIconData) -> i32;
}

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_INFO: u32 = 0x10;
const NIIF_USER: u32 = 4;
const NIIF_LARGE_ICON: u32 = 0x20;
pub const NIN_BALLOONTIMEOUT: u32 = 0x404;
pub const NIN_BALLOONUSERCLICK: u32 = 0x405;

fn copy(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n)) {
        *d = c;
    }
}

/// El ícono del área de notificación: solo está mientras hay un aviso pendiente.
pub struct Tray {
    hwnd: HWND,
    msg: u32,
    shown: bool,
    icon: isize,
    big: isize,
    pub tab: Option<usize>, // id de la pestaña del último aviso
}

impl Tray {
    pub fn new(hwnd: HWND, msg: u32) -> Tray {
        let load = |w: i32| unsafe { LoadImageW(GetModuleHandleW(null()), std::ptr::without_provenance(1), IMAGE_ICON, w, w, 0) };
        let small = unsafe { GetSystemMetrics(SM_CXSMICON) };
        Tray { hwnd, msg, shown: false, icon: load(small), big: load(small * 2), tab: None }
    }

    fn data(&self) -> NotifyIconData {
        let mut d: NotifyIconData = unsafe { std::mem::zeroed() };
        d.cb = size_of::<NotifyIconData>() as u32;
        d.hwnd = self.hwnd;
        d.id = 1;
        d
    }

    pub fn notify(&mut self, tab: usize, title: &str, body: &str) {
        let mut d = self.data();
        d.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO;
        d.callback = self.msg;
        d.icon = self.icon;
        d.balloon_icon = self.big;
        copy(&mut d.tip, "lucqa-term");
        copy(&mut d.info_title, title);
        copy(&mut d.info, if body.is_empty() { " " } else { body });
        d.info_flags = NIIF_USER | if self.big != 0 { NIIF_LARGE_ICON } else { 0 };
        let ok = unsafe { Shell_NotifyIconW(if self.shown { NIM_MODIFY } else { NIM_ADD }, &d) } != 0;
        self.shown |= ok;
        self.tab = Some(tab);
    }

    pub fn remove(&mut self) {
        if self.shown {
            let d = self.data();
            unsafe { Shell_NotifyIconW(NIM_DELETE, &d) };
            self.shown = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

// ---------------------------------------------------------------- sesión

pub struct Saved {
    pub cwd: String,
    pub name: Option<String>,
    pub run: Option<String>, // orden que vuelve a abrir su agente
}

fn session_path() -> PathBuf {
    PathBuf::from(env::var("USERPROFILE").unwrap_or_default()).join(".lucqa_sesion")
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
        out += &format!("pestaña={}\t{}\t{}\n", clean(&t.cwd), clean(t.name.as_deref().unwrap_or("")), clean(t.run.as_deref().unwrap_or("")));
    }
    let _ = fs::write(session_path(), out);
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
            tabs.push(Saved { cwd, name: opt(it.next()), run: opt(it.next()) });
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
    if has(&|n| n == "claude.exe") {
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
    let slug: String = cwd.trim_end_matches('\\').chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let root = PathBuf::from(env::var("USERPROFILE").unwrap_or_default()).join(".claude").join("projects");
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
