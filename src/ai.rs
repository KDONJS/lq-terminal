//! IA bajo demanda, sin crates y sin nada cargado en reposo:
//!
//! - `? texto`  pide una orden en lenguaje natural; se deja escrita en el prompt para
//!   revisarla (nunca se ejecuta sola);
//! - `??` (o Alt+E) explica por qué falló la última orden y propone un arreglo;
//! - `? --clave` guarda la clave de la API en el Administrador de credenciales de Windows,
//!   `? --olvidar` la borra.
//!
//! HTTP con WinHTTP (viene con Windows), cargado con LoadLibrary solo al usarlo. Por
//! defecto usa la API de Claude; con LUCQA_AI=ollama, un modelo local de Ollama.
//! Antes de enviar se quitan rutas de usuario, nombres de usuario y equipo y lo que
//! parezca una clave.

use crate::term;
#[cfg(windows)]
use std::ffi::c_void;
use std::io::{self, Write};
use std::sync::mpsc;
use std::time::Duration;
use std::{env, thread};

const CRED_TARGET: &str = "lucqa/anthropic";
const DEFAULT_MODEL: &str = "claude-opus-5-5";

// ---------------------------------------------------------------- comandos

/// `?`, `? texto`, `? --clave`, `? --olvidar`, `??`. Devuelve el código de salida y,
/// si la IA propuso una orden, el texto para dejar en el prompt.
pub fn command(line: &str, last_fail: Option<&(String, i32, String)>) -> (i32, Option<String>) {
    let rest = line.trim_start_matches('?').trim();
    if line.trim_start().starts_with("??") {
        return explain(last_fail);
    }
    match rest {
        "" | "-h" | "--help" => {
            println!("{}", HELP);
            (0, None)
        }
        "--clave" | "--key" => (save_key(), None),
        "--olvidar" | "--forget" => {
            let ok = cred_delete();
            println!("{}", if ok { "clave borrada" } else { "no había clave guardada" });
            (0, None)
        }
        q => suggest(q),
    }
}

const HELP: &str = "\
? texto        pide una orden: ? comprime la carpeta src sin node_modules
??  (Alt+E)    explica por qué falló la última orden y propone un arreglo
? --clave      guarda la clave de la API de Claude (Administrador de credenciales)
? --olvidar    la borra

La orden propuesta queda escrita en el prompt: revísala y pulsa Enter.
Variables: LUCQA_AI_MODEL (modelo), LUCQA_AI=ollama (modelo local con Ollama,
LUCQA_AI_URL para otra dirección). También se lee ANTHROPIC_API_KEY.";

fn suggest(q: &str) -> (i32, Option<String>) {
    let cwd = env::current_dir().map(|d| redact(&d.display().to_string())).unwrap_or_default();
    let system = format!(
        "Eres el asistente de lucqa, una shell para Windows. Convierte la petición del usuario en UNA \
         sola orden para lucqa. lucqa entiende: los internos {} ; los operadores | > >> < 2> 2>&1 && || ; ; \
         variables $VAR y %VAR%; los programas del PATH; y los comandos internos de cmd (dir, start, \
         mklink, for...). Para PowerShell usa pwsh -c \"...\". Carpeta actual: {cwd}. \
         Responde solo con la orden, en una línea, sin explicación, sin comillas de código ni markdown. \
         Si no se puede hacer con una orden, responde una línea que empiece por # con el motivo.",
        crate::builtins::NAMES.join(" ")
    );
    let q = redact(q);
    match ask(&system, &q, "la petición y la carpeta actual") {
        Ok(text) => {
            let cmd = text
                .lines()
                .map(|l| l.trim().trim_matches('`').trim())
                .find(|l| !l.is_empty() && !l.starts_with("```"))
                .unwrap_or("")
                .to_string();
            if cmd.is_empty() || cmd.starts_with('#') {
                println!("{}", term::paint("33", cmd.trim_start_matches('#').trim()));
                return (1, None);
            }
            println!("{}", term::paint("2", "orden propuesta: revísala y pulsa Enter (Esc la borra)"));
            (0, Some(cmd))
        }
        Err(e) => {
            eprintln!("{}", term::paint("31", &format!("?: {e}")));
            (1, None)
        }
    }
}

fn explain(last_fail: Option<&(String, i32, String)>) -> (i32, Option<String>) {
    let Some((cmd, code, out)) = last_fail else {
        println!("no hay ninguna orden fallida que explicar");
        return (0, None);
    };
    let tail: Vec<&str> = out.lines().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect();
    let mut output = redact(&tail.join("\n"));
    if output.len() > 4000 {
        let cut = output.len() - 4000;
        let cut = (cut..output.len()).find(|&i| output.is_char_boundary(i)).unwrap_or(cut);
        output = output[cut..].to_string();
    }
    let system = "Eres el asistente de lucqa, una shell para Windows parecida a bash. Te dan una orden que \
                  falló, su código de salida y el final de su salida. Explica la causa en español, en una a \
                  tres frases cortas y concretas. Si hay un arreglo, termina con una línea que empiece por \
                  \"$ \" seguida de la orden que lo arregla, sin markdown.";
    let user = format!("Orden: {}\nCódigo de salida: {code}\nSalida:\n{output}", redact(cmd));
    let what = format!("la orden y {} líneas de su salida", tail.len());
    match ask(system, &user, &what) {
        Ok(text) => {
            let mut fix = None;
            for l in text.lines() {
                match l.trim().strip_prefix("$ ") {
                    Some(c) => fix = Some(c.trim().trim_matches('`').to_string()),
                    None if !l.trim().is_empty() => println!("{}", l.trim()),
                    None => {}
                }
            }
            if fix.is_some() {
                println!("{}", term::paint("2", "arreglo propuesto en el prompt: revísalo y pulsa Enter"));
            }
            (0, fix)
        }
        Err(e) => {
            eprintln!("{}", term::paint("31", &format!("??: {e}")));
            (1, None)
        }
    }
}

// ---------------------------------------------------------------- petición

enum Provider {
    Claude { auth: (String, String), model: String },
    Ollama { url: String, model: String },
}

fn provider() -> Result<Provider, String> {
    let model = env::var("LUCQA_AI_MODEL").ok().filter(|m| !m.is_empty());
    if env::var("LUCQA_AI").is_ok_and(|v| v.eq_ignore_ascii_case("ollama")) || env::var("LUCQA_AI_URL").is_ok() {
        let url = env::var("LUCQA_AI_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
        return Ok(Provider::Ollama { url, model: model.unwrap_or_else(|| "llama3.2".into()) });
    }
    let auth = if let Some(k) = env::var("ANTHROPIC_API_KEY").ok().filter(|k| !k.is_empty()) {
        ("x-api-key".to_string(), k)
    } else if let Some(t) = env::var("ANTHROPIC_AUTH_TOKEN").ok().filter(|k| !k.is_empty()) {
        ("Authorization".to_string(), format!("Bearer {t}"))
    } else if let Some(k) = cred_read() {
        ("x-api-key".to_string(), k)
    } else {
        return Err("falta la clave de la API: guárdala con `? --clave` (o usa LUCQA_AI=ollama)".into());
    };
    Ok(Provider::Claude { auth, model: model.unwrap_or_else(|| DEFAULT_MODEL.into()) })
}

/// Hace la petición en otro hilo para que Ctrl+C la pueda cancelar al momento.
fn ask(system: &str, user: &str, what: &str) -> Result<String, String> {
    let p = provider()?;
    let (url, headers, body, name) = match &p {
        Provider::Claude { auth, model } => {
            let body = format!(
                "{{\"model\":{},\"max_tokens\":4000,\"output_config\":{{\"effort\":\"low\"}},\"fallbacks\":\"default\",\
                 \"system\":{},\"messages\":[{{\"role\":\"user\",\"content\":{}}}]}}",
                json_str(model),
                json_str(system),
                json_str(user)
            );
            let headers = format!(
                "Content-Type: application/json\r\nanthropic-version: 2026-10-21\r\n\
                 anthropic-beta: server-side-fallback-2026-07-01\r\n{}: {}",
                auth.0, auth.1
            );
            ("https://api.anthropic.com/v1/messages".to_string(), headers, body, model.clone())
        }
        Provider::Ollama { url, model } => {
            let body = format!(
                "{{\"model\":{},\"stream\":false,\"messages\":[{{\"role\":\"system\",\"content\":{}}},{{\"role\":\"user\",\"content\":{}}}]}}",
                json_str(model),
                json_str(system),
                json_str(user)
            );
            (format!("{}/api/chat", url.trim_end_matches('/')), "Content-Type: application/json".into(), body, model.clone())
        }
    };
    eprint!("{}", term::paint("2", &format!("→ {name}: se envía {what} (sin rutas de usuario ni claves)… ")));
    let _ = io::stderr().flush();
    term::clear_interrupt();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(http_post(&url, &headers, body.as_bytes()));
    });
    let res = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(r) => break r,
            Err(mpsc::RecvTimeoutError::Timeout) if term::interrupted() => break Err("cancelado".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break Err("sin respuesta".into()),
        }
    };
    eprintln!();
    let (status, bytes) = res?;
    let text = String::from_utf8_lossy(&bytes);
    let v = Json::parse(&text).ok_or_else(|| format!("respuesta no válida (HTTP {status})"))?;
    if status >= 400 || v.get("error").is_some() {
        let msg = v.get("error").and_then(|e| e.get("message").or(Some(e))).and_then(Json::as_str).unwrap_or("error");
        return Err(match status {
            401 => "clave no válida: guárdala de nuevo con `? --clave`".into(),
            _ => format!("HTTP {status}: {msg}"),
        });
    }
    match p {
        Provider::Claude { .. } => {
            if v.get("stop_reason").and_then(Json::as_str) == Some("refusal") {
                return Err("el modelo no quiso responder a esto".into());
            }
            let blocks = v.get("content").map(Json::items).unwrap_or_default();
            let text: Vec<&str> = blocks
                .iter()
                .filter(|b| b.get("type").and_then(Json::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Json::as_str))
                .collect();
            if text.is_empty() {
                return Err("respuesta vacía".into());
            }
            Ok(text.join("\n"))
        }
        Provider::Ollama { .. } => v
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Json::as_str)
            .map(str::to_string)
            .ok_or_else(|| "respuesta vacía".into()),
    }
}

// ---------------------------------------------------------------- privacidad

/// Quita lo personal: carpeta de usuario -> ~, usuario y equipo, y valores que parecen claves.
pub fn redact(s: &str) -> String {
    let mut out = s.to_string();
    let home = crate::parse::home();
    if home.len() > 3 {
        out = replace_ci(&out, &home, "~");
    }
    for (var, rep) in [("USERNAME", "<usuario>"), ("COMPUTERNAME", "<equipo>"), ("USERDOMAIN", "<dominio>")] {
        if let Ok(v) = env::var(var) {
            if v.len() >= 3 {
                out = replace_ci(&out, &v, rep);
            }
        }
    }
    out.split_inclusive(|c: char| c.is_whitespace())
        .map(|tok| {
            let word = tok.trim_end();
            let ws = &tok[word.len()..];
            match word.split_once(['=', ':']) {
                Some((k, v)) if !v.is_empty() && crate::history::secret(k) => {
                    format!("{k}{}<oculto>{ws}", &word[k.len()..k.len() + 1])
                }
                _ if word.len() >= 20 && crate::history::secret(word) => format!("<oculto>{ws}"),
                _ => tok.to_string(),
            }
        })
        .collect()
}

fn replace_ci(s: &str, pat: &str, rep: &str) -> String {
    let (ls, lp) = (s.to_lowercase(), pat.to_lowercase());
    if ls.len() != s.len() || lp.is_empty() {
        return s.replace(pat, rep); // mayúsculas que cambian de longitud: solo exacto
    }
    let mut out = String::new();
    let mut i = 0;
    while let Some(j) = ls[i..].find(&lp) {
        out.push_str(&s[i..i + j]);
        out.push_str(rep);
        i += j + lp.len();
    }
    out.push_str(&s[i..]);
    out
}

// ---------------------------------------------------------------- clave

fn save_key() -> i32 {
    print!("Clave de la API de Claude (no se muestra; Enter para terminar): ");
    let _ = io::stdout().flush();
    let Some(key) = read_hidden() else {
        println!();
        return 1;
    };
    println!();
    let key = key.trim();
    if key.is_empty() {
        return 1;
    }
    if cred_write(key) {
        println!("guardada en el Administrador de credenciales de Windows ({CRED_TARGET})");
        0
    } else {
        eprintln!("no se pudo guardar: {}", io::Error::last_os_error());
        1
    }
}

fn read_hidden() -> Option<String> {
    let old = term::raw_input()?;
    let mut s = String::new();
    let r = loop {
        let Ok(k) = term::read_key() else { break None };
        match (k.vk, k.ch) {
            (0x0D, _) | (_, 0x0D) => break Some(s),
            (_, 0x03) | (0x1B, _) => break None,
            (0x08, _) => {
                if s.pop().is_some() {
                    term::out("\x08 \x08");
                }
            }
            (_, c) if c >= 0x20 => {
                if let Some(c) = char::from_u32(c as u32) {
                    s.push(c);
                    term::out("•");
                }
            }
            _ => {}
        }
    };
    term::set_input_mode(old);
    r
}

#[cfg(windows)]
#[repr(C)]
struct Credential {
    flags: u32,
    kind: u32,
    target: *const u16,
    comment: *const u16,
    last_written: [u32; 2],
    blob_size: u32,
    blob: *const u8,
    persist: u32,
    attr_count: u32,
    attrs: *const c_void,
    alias: *const u16,
    user: *const u16,
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn CredReadW(target: *const u16, kind: u32, flags: u32, out: *mut *mut Credential) -> i32;
    fn CredWriteW(c: *const Credential, flags: u32) -> i32;
    fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
    fn CredFree(p: *mut c_void);
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[cfg(windows)]
fn cred_read() -> Option<String> {
    let mut p = std::ptr::null_mut();
    unsafe {
        if CredReadW(wide(CRED_TARGET).as_ptr(), 1, 0, &mut p) == 0 {
            return None;
        }
        let c = &*p;
        let key = String::from_utf8_lossy(std::slice::from_raw_parts(c.blob, c.blob_size as usize)).into_owned();
        CredFree(p as *mut c_void);
        Some(key)
    }
}

#[cfg(windows)]
fn cred_write(key: &str) -> bool {
    let (target, user) = (wide(CRED_TARGET), wide("lucqa"));
    let c = Credential {
        flags: 0,
        kind: 1, // CRED_TYPE_GENERIC
        target: target.as_ptr(),
        comment: std::ptr::null(),
        last_written: [0, 0],
        blob_size: key.len() as u32,
        blob: key.as_ptr(),
        persist: 2, // CRED_PERSIST_LOCAL_MACHINE
        attr_count: 0,
        attrs: std::ptr::null(),
        alias: std::ptr::null(),
        user: user.as_ptr(),
    };
    unsafe { CredWriteW(&c, 0) != 0 }
}

#[cfg(windows)]
fn cred_delete() -> bool {
    unsafe { CredDeleteW(wide(CRED_TARGET).as_ptr(), 1, 0) != 0 }
}

// ---------------------------------------------------------------- WinHTTP

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(m: *mut c_void, name: *const u8) -> *mut c_void;
}

#[cfg(windows)]
type H = *mut c_void;

#[cfg(windows)]
/// POST con WinHTTP (cargado al momento). Devuelve (código HTTP, cuerpo).
fn http_post(url: &str, headers: &str, body: &[u8]) -> Result<(u32, Vec<u8>), String> {
    let (secure, rest) = match url.split_once("://") {
        Some(("https", r)) => (true, r),
        Some(("http", r)) => (false, r),
        _ => return Err(format!("dirección no válida: {url}")),
    };
    let (hostport, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "puerto no válido")?),
        None => (hostport, if secure { 443 } else { 80 }),
    };
    unsafe {
        let lib = LoadLibraryW(wide("winhttp.dll").as_ptr());
        if lib.is_null() {
            return Err("no se pudo cargar winhttp.dll".into());
        }
        macro_rules! f {
            ($name:literal, $t:ty) => {{
                let p = GetProcAddress(lib, concat!($name, "\0").as_ptr());
                if p.is_null() {
                    return Err(concat!("falta ", $name).into());
                }
                std::mem::transmute::<*mut c_void, $t>(p)
            }};
        }
        let open = f!("WinHttpOpen", unsafe extern "system" fn(*const u16, u32, *const u16, *const u16, u32) -> H);
        let timeouts = f!("WinHttpSetTimeouts", unsafe extern "system" fn(H, i32, i32, i32, i32) -> i32);
        let connect = f!("WinHttpConnect", unsafe extern "system" fn(H, *const u16, u16, u32) -> H);
        let open_req = f!(
            "WinHttpOpenRequest",
            unsafe extern "system" fn(H, *const u16, *const u16, *const u16, *const u16, *const *const u16, u32) -> H
        );
        let send = f!("WinHttpSendRequest", unsafe extern "system" fn(H, *const u16, u32, *const c_void, u32, u32, usize) -> i32);
        let receive = f!("WinHttpReceiveResponse", unsafe extern "system" fn(H, *mut c_void) -> i32);
        let query = f!("WinHttpQueryHeaders", unsafe extern "system" fn(H, u32, *const u16, *mut c_void, *mut u32, *mut u32) -> i32);
        let read = f!("WinHttpReadData", unsafe extern "system" fn(H, *mut c_void, u32, *mut u32) -> i32);
        let close = f!("WinHttpCloseHandle", unsafe extern "system" fn(H) -> i32);

        let err = |what: &str| format!("{what}: {}", io::Error::last_os_error());
        let s = open(wide("lucqa").as_ptr(), 4, std::ptr::null(), std::ptr::null(), 0); // proxy automático
        if s.is_null() {
            return Err(err("WinHttpOpen"));
        }
        timeouts(s, 10_000, 10_000, 30_000, 90_000);
        let c = connect(s, wide(host).as_ptr(), port, 0);
        let r = if c.is_null() {
            std::ptr::null_mut()
        } else {
            open_req(c, wide("POST").as_ptr(), wide(&path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if secure { 0x0080_0000 } else { 0 })
        };
        let result = (|| {
            if r.is_null() {
                return Err(err("no se pudo conectar"));
            }
            let h = wide(headers);
            if send(r, h.as_ptr(), u32::MAX, body.as_ptr() as *const c_void, body.len() as u32, body.len() as u32, 0) == 0 {
                return Err(err("no se pudo enviar"));
            }
            if receive(r, std::ptr::null_mut()) == 0 {
                return Err(err("sin respuesta"));
            }
            let (mut status, mut size) = (0u32, 4u32);
            query(r, 19 | 0x2000_0000, std::ptr::null(), &mut status as *mut u32 as *mut c_void, &mut size, std::ptr::null_mut());
            let mut out = Vec::new();
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                let mut n = 0u32;
                if read(r, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n) == 0 {
                    return Err(err("lectura"));
                }
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n as usize]);
            }
            Ok((status, out))
        })();
        for h in [r, c, s] {
            if !h.is_null() {
                close(h);
            }
        }
        result
    }
}

// ---------------------------------------------------------------- Unix

/// Clave en el Llavero de macOS (`security`). Por `security -i` (órdenes por la entrada
/// estándar) para que la clave no aparezca en la lista de procesos.
#[cfg(target_os = "macos")]
fn cred_read() -> Option<String> {
    let o = std::process::Command::new("security")
        .args(["find-generic-password", "-s", CRED_TARGET, "-a", "lucqa", "-w"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let k = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !k.is_empty()).then_some(k)
}

#[cfg(target_os = "macos")]
fn cred_write(key: &str) -> bool {
    if key.contains(['"', '\n', '\\']) {
        return false;
    }
    security_stdin(&format!("add-generic-password -U -s \"{CRED_TARGET}\" -a lucqa -w \"{key}\"\n"))
}

#[cfg(target_os = "macos")]
fn cred_delete() -> bool {
    std::process::Command::new("security")
        .args(["delete-generic-password", "-s", CRED_TARGET, "-a", "lucqa"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(target_os = "macos")]
fn security_stdin(cmds: &str) -> bool {
    let Ok(mut c) = std::process::Command::new("security")
        .arg("-i")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut i) = c.stdin.take() {
        let _ = i.write_all(cmds.as_bytes());
    }
    c.wait().is_ok_and(|s| s.success())
}

/// En Linux: un archivo legible solo por el usuario (~/.config/lucqa/clave, permisos 0600).
// ponytail: sin Secret Service (secret-tool); añadirlo si hace falta cifrado en reposo.
#[cfg(all(unix, not(target_os = "macos")))]
fn cred_file() -> std::path::PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME").map(Into::into).unwrap_or_else(|| std::path::Path::new(&crate::parse::home()).join(".config"));
    base.join("lucqa").join("clave")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn cred_read() -> Option<String> {
    let k = std::fs::read_to_string(cred_file()).ok()?.trim().to_string();
    (!k.is_empty()).then_some(k)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn cred_write(key: &str) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let p = cred_file();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::remove_file(&p); // los permisos solo se fijan al crear
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&p)
        .and_then(|mut f| f.write_all(key.as_bytes()))
        .is_ok()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn cred_delete() -> bool {
    std::fs::remove_file(cred_file()).is_ok()
}

/// POST con `curl` (viene con macOS y casi todo Linux). Todo va por un archivo de
/// configuración en la entrada estándar: así la clave no sale en la lista de procesos.
#[cfg(unix)]
fn http_post(url: &str, headers: &str, body: &[u8]) -> Result<(u32, Vec<u8>), String> {
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
    let mut cfg = format!("url = \"{}\"\n", q(url));
    for h in headers.split("\r\n").filter(|h| !h.is_empty()) {
        cfg += &format!("header = \"{}\"\n", q(h));
    }
    cfg += &format!("data-binary = \"{}\"\n", q(&String::from_utf8_lossy(body)));
    let mut c = std::process::Command::new("curl")
        .args(["-sS", "--connect-timeout", "10", "--max-time", "120", "-K", "-", "-w", "\n%{http_code}"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("no se pudo lanzar curl: {e}"))?;
    if let Some(mut i) = c.stdin.take() {
        i.write_all(cfg.as_bytes()).map_err(|e| e.to_string())?;
    }
    let o = c.wait_with_output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("curl: ").to_string());
    }
    let mut out = o.stdout;
    let nl = out.iter().rposition(|&b| b == b'\n').ok_or("respuesta vacía")?;
    let status = String::from_utf8_lossy(&out[nl + 1..]).trim().parse().map_err(|_| "respuesta sin código HTTP")?;
    out.truncate(nl);
    Ok((status, out))
}

// ---------------------------------------------------------------- JSON mínimo

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[derive(Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(s: &str) -> Option<Json> {
        let b = s.as_bytes();
        let mut i = 0;
        let v = value(b, &mut i)?;
        skip_ws(b, &mut i);
        (i == b.len()).then_some(v)
    }

    pub fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(kk, _)| kk == k).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn items(&self) -> Vec<&Json> {
        match self {
            Json::Arr(v) => v.iter().collect(),
            _ => Vec::new(),
        }
    }
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn value(b: &[u8], i: &mut usize) -> Option<Json> {
    skip_ws(b, i);
    match *b.get(*i)? {
        b'{' => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&b'}') {
                    *i += 1;
                    return Some(Json::Obj(v));
                }
                let Json::Str(k) = value(b, i)? else { return None };
                skip_ws(b, i);
                if b.get(*i) != Some(&b':') {
                    return None;
                }
                *i += 1;
                v.push((k, value(b, i)?));
                skip_ws(b, i);
                match b.get(*i)? {
                    b',' => *i += 1,
                    b'}' => {}
                    _ => return None,
                }
            }
        }
        b'[' => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&b']') {
                    *i += 1;
                    return Some(Json::Arr(v));
                }
                v.push(value(b, i)?);
                skip_ws(b, i);
                match b.get(*i)? {
                    b',' => *i += 1,
                    b']' => {}
                    _ => return None,
                }
            }
        }
        b'"' => {
            *i += 1;
            let mut out: Vec<u16> = Vec::new();
            let mut raw = Vec::new();
            let flush = |raw: &mut Vec<u8>, out: &mut Vec<u16>| {
                out.extend(String::from_utf8_lossy(raw).encode_utf16());
                raw.clear();
            };
            loop {
                let c = *b.get(*i)?;
                *i += 1;
                match c {
                    b'"' => {
                        flush(&mut raw, &mut out);
                        return Some(Json::Str(String::from_utf16_lossy(&out)));
                    }
                    b'\\' => {
                        flush(&mut raw, &mut out);
                        let e = *b.get(*i)?;
                        *i += 1;
                        match e {
                            b'n' => out.push(10),
                            b'r' => out.push(13),
                            b't' => out.push(9),
                            b'b' => out.push(8),
                            b'f' => out.push(12),
                            b'u' => {
                                let h = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
                                out.push(u16::from_str_radix(h, 16).ok()?);
                                *i += 4;
                            }
                            c => out.push(c as u16),
                        }
                    }
                    c => raw.push(c),
                }
            }
        }
        b't' if b[*i..].starts_with(b"true") => {
            *i += 4;
            Some(Json::Bool(true))
        }
        b'f' if b[*i..].starts_with(b"false") => {
            *i += 5;
            Some(Json::Bool(false))
        }
        b'n' if b[*i..].starts_with(b"null") => {
            *i += 4;
            Some(Json::Null)
        }
        _ => {
            let start = *i;
            while *i < b.len() && (b[*i].is_ascii_digit() || b"+-.eE".contains(&b[*i])) {
                *i += 1;
            }
            std::str::from_utf8(&b[start..*i]).ok()?.parse().ok().map(Json::Num)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_roundtrip() {
        let s = format!("{{\"a\":[1,2.5,true,null],\"t\":{}}}", json_str("dir \"C:\\x\"\nñ ☃ 😀"));
        let v = Json::parse(&s).unwrap();
        assert_eq!(v.get("t").and_then(Json::as_str), Some("dir \"C:\\x\"\nñ ☃ 😀"));
        assert_eq!(v.get("a").map(|a| a.items().len()), Some(4));
        let r = Json::parse(r#"{"content":[{"type":"thinking","thinking":""},{"type":"text","text":"ls \u00f1 \ud83d\ude00"}]}"#).unwrap();
        let blocks = r.get("content").unwrap().items();
        assert_eq!(blocks[1].get("text").and_then(Json::as_str), Some("ls ñ 😀"));
        assert!(Json::parse("{\"a\":}").is_none());
    }

    #[test]
    fn redaction() {
        let r = redact("curl -H token=abc123 x ghp_aaaaaaaaaaaaaaaaaaaaaaaa fin");
        assert!(r.contains("token=<oculto>"), "{r}");
        assert!(r.contains("<oculto> fin"), "{r}");
        let home = crate::parse::home();
        assert!(redact(&format!("{home}\\src\\main.rs")).starts_with("~\\src"));
    }
}
