//! ps y kill: en Windows con la API Toolhelp (sin lanzar tasklist); en Unix con `ps` y kill(2).

use crate::builtins::{Io, R};
use crate::term::{self, sgr};

#[cfg(windows)]
type H = *mut std::ffi::c_void;

#[cfg(windows)]
#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    ppid: u32,
    prio: i32,
    flags: u32,
    exe: [u16; 260],
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct MemCounters {
    cb: u32,
    faults: u32,
    peak_ws: usize,
    ws: usize,
    qp: [usize; 4],
    private: usize,
    peak_private: usize,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> H;
    fn Process32FirstW(h: H, e: *mut ProcessEntry) -> i32;
    fn Process32NextW(h: H, e: *mut ProcessEntry) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> H;
    fn TerminateProcess(h: H, code: u32) -> i32;
    fn CloseHandle(h: H) -> i32;
    fn K32GetProcessMemoryInfo(h: H, c: *mut MemCounters, size: u32) -> i32;
}

struct Proc {
    pid: u32,
    ppid: u32,
    threads: u32,
    name: String,
    /// Memoria en KB si ya se conoce al listar (Unix: RSS).
    mem: Option<usize>,
}

/// Procesos según `ps` (POSIX: está en macOS y Linux). Hilos: 0 (ps no los da igual en ambos).
#[cfg(unix)]
fn list() -> Vec<Proc> {
    let Ok(o) = std::process::Command::new("ps").args(["-axo", "pid=,ppid=,rss=,comm="]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let (pid, ppid, rss) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok());
            let comm = it.collect::<Vec<_>>().join(" ");
            let name = comm.rsplit('/').next().unwrap_or(&comm).to_string();
            Some(Proc { pid, ppid, threads: 0, name, mem: rss })
        })
        .collect()
}

#[cfg(unix)]
fn memory(_pid: u32) -> Option<usize> {
    None
}

#[cfg(unix)]
extern "C" {
    #[link_name = "kill"]
    fn kill_pid(pid: i32, sig: i32) -> i32;
}

#[cfg(unix)]
fn terminate(pid: u32) -> bool {
    unsafe { kill_pid(pid as i32, 15 /* SIGTERM */) == 0 }
}

#[cfg(windows)]
fn terminate(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(0x0001 /* terminar */, 0, pid);
        let ok = !h.is_null() && TerminateProcess(h, 1) != 0;
        if !h.is_null() {
            CloseHandle(h);
        }
        ok
    }
}

#[cfg(windows)]
fn list() -> Vec<Proc> {
    let mut v = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(2 /* procesos */, 0);
        if snap as isize == -1 {
            return v;
        }
        let mut e: ProcessEntry = std::mem::zeroed();
        e.size = std::mem::size_of::<ProcessEntry>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.exe.iter().position(|&c| c == 0).unwrap_or(e.exe.len());
            v.push(Proc { pid: e.pid, ppid: e.ppid, threads: e.threads, name: String::from_utf16_lossy(&e.exe[..len]), mem: None });
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    v
}

#[cfg(windows)]
/// Memoria privada en KB (None si el proceso no deja consultarla, p. ej. del sistema).
fn memory(pid: u32) -> Option<usize> {
    unsafe {
        let h = OpenProcess(0x1000 /* consulta limitada */, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut c = MemCounters { cb: std::mem::size_of::<MemCounters>() as u32, ..Default::default() };
        let ok = K32GetProcessMemoryInfo(h, &mut c, c.cb);
        CloseHandle(h);
        (ok != 0).then_some(c.private / 1024)
    }
}

/// ps [filtro] — lista procesos (PID, padre, hilos, memoria privada, nombre).
pub fn ps(a: &[String], t: &mut Io) -> R {
    let filter = a.iter().find(|s| !s.starts_with('-')).map(|s| s.to_lowercase());
    let color = t.tty && term::color();
    let mut v = list();
    v.retain(|p| filter.as_ref().is_none_or(|f| p.name.to_lowercase().contains(f)));
    v.sort_by_key(|p| (p.name.to_lowercase(), p.pid));
    let _ = writeln!(t.out, "{}", sgr("1", &format!("{:>7} {:>7} {:>5} {:>10}  NOMBRE", "PID", "PPID", "HILOS", "MEMORIA"), color));
    for p in &v {
        let mem = p.mem.or_else(|| memory(p.pid)).map_or("-".to_string(), |k| format!("{:.1} MB", k as f64 / 1024.0));
        let _ = writeln!(t.out, "{:>7} {:>7} {:>5} {:>10}  {}", p.pid, p.ppid, p.threads, mem, p.name);
    }
    Ok(if v.is_empty() { 1 } else { 0 })
}

/// kill PID|nombre... — termina procesos (las señales -9, -15... se aceptan y se ignoran).
pub fn kill(a: &[String], t: &mut Io) -> R {
    let targets: Vec<&String> = a.iter().filter(|s| !s.starts_with('-')).collect();
    if targets.is_empty() {
        return Err("uso: kill PID|nombre...".into());
    }
    let me = std::process::id();
    let procs = list();
    let mut code = 0;
    for target in targets {
        let victims: Vec<&Proc> = match target.parse::<u32>() {
            Ok(pid) => procs.iter().filter(|p| p.pid == pid).collect(),
            Err(_) => {
                let n = target.to_lowercase();
                let n = n.strip_suffix(".exe").unwrap_or(&n);
                procs
                    .iter()
                    .filter(|p| p.pid != me && p.name.to_lowercase().strip_suffix(".exe").unwrap_or(&p.name.to_lowercase()) == n)
                    .collect()
            }
        };
        if victims.is_empty() {
            let _ = writeln!(t.err, "kill: {target}: no hay ningún proceso así");
            code = 1;
        }
        for p in victims {
            if terminate(p.pid) {
                let _ = writeln!(t.out, "terminado {} ({})", p.name, p.pid);
            } else {
                let _ = writeln!(t.err, "kill: {} ({}): acceso denegado", p.name, p.pid);
                code = 1;
            }
        }
    }
    Ok(code)
}
