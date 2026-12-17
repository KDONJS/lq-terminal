//! lucqa: una shell ligera para Windows, sin dependencias.

mod ai;
mod arith;
mod builtins;
mod glyphs;
mod complete;
mod editor;
mod exec;
mod guard;
mod history;
mod jump;
mod parse;
mod procs;
mod prompt;
mod regex;
mod script;
mod shell;
mod ssh;
mod term;
mod theme;
mod unix;
mod width;

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::{env, process};

const USAGE: &str = "\
uso: lucqa [opciones] [archivo]

  (sin argumentos)   sesión interactiva
  archivo            ejecuta un archivo de comandos
  -c COMANDO         ejecuta un comando y sale
  --norc             no carga %USERPROFILE%\\.lucqarc
  -V, --version      versión
  -h, --help         esta ayuda

Dentro de la shell escribe 'help' para ver los comandos.";

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    term::install_ctrl_handler();
    let mut sh = shell::Shell::default();
    let mut norc = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-c" => {
                term::init_color();
                sh.run_line(&args[i + 1..].join(" "));
                process::exit(sh.exit.unwrap_or(sh.last));
            }
            "--norc" => norc = true,
            "-h" | "--help" | "/?" => return println!("{USAGE}"),
            "-V" | "--version" => return println!("lucqa {}", env!("CARGO_PKG_VERSION")),
            file => {
                term::init_color();
                let code = sh.source(Path::new(file)).unwrap_or_else(|e| {
                    eprintln!("lucqa: {file}: {}", exec::msg(&e));
                    1
                });
                process::exit(sh.exit.unwrap_or(code));
            }
        }
        i += 1;
    }
    interactive(&mut sh, norc)
}

/// Progreso en la barra de tareas (OSC 9;4): 3 = ocupado, 0 = libre, 2 = error.
/// Al terminar una orden larga, BEL (bien) o estado de error (falló) para llamar la atención.
fn busy(on: bool, long: bool, code: i32) {
    let seq: &[u8] = match (on, long, code) {
        (true, _, _) => b"\x1b]9;4;3;0\x07",
        (false, true, 0) => b"\x1b]9;4;0;0\x07\x07",
        (false, true, _) => b"\x1b]9;4;2;100\x07",
        _ => b"\x1b]9;4;0;0\x07",
    };
    let mut so = io::stdout().lock();
    let _ = so.write_all(seq);
    let _ = so.flush();
}

fn interactive(sh: &mut shell::Shell, norc: bool) -> ! {
    let console = term::input_mode();
    term::init_color();
    // UTF-8 en la consola: los programas externos escriben tildes que se leen bien en
    // tuberías. Se restaura al salir (la consola puede ser la de otra shell).
    let old_cp = console.and_then(|_| term::utf8_console());
    if !norc {
        let rc = PathBuf::from(parse::home()).join(".lucqarc");
        if rc.is_file() {
            let _ = sh.source(&rc);
        }
    }

    (sh.history, sh.hist_ctx) = history::load();
    // Dentro de lucqa-term (o Windows Terminal) se avisa a la terminal de la carpeta
    // actual y de cuándo hay una orden en marcha (secuencias OSC 9;9 y 9;4).
    let in_term = env::var_os("LUCQA_TERM").is_some();
    let osc_cwd = in_term || env::var_os("WT_SESSION").is_some();
    let notify_after = env::var("LUCQA_NOTIFY").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(10.0);

    // Orden para la primera línea (la pestaña SSH de lucqa-term): se ejecuta como si se
    // hubiera escrito, así queda en el historial y al salir se sigue en la shell.
    let mut first = env::var("LUCQA_RUN").ok().filter(|c| !c.trim().is_empty());
    env::remove_var("LUCQA_RUN");

    let stdin = io::stdin();
    let mut took = None; // duración de la última orden, para el tema
    let mut fresh = true; // pantalla limpia: el prompt no lleva línea en blanco encima
    let quit = |code: i32| -> ! {
        term::restore_console_cp(old_cp);
        process::exit(code)
    };
    loop {
        if let Some(code) = sh.exit {
            quit(code);
        }
        let text = if let Some(mode) = console {
            // Por si el último programa dejó la consola en otro modo.
            term::set_input_mode(mode);
            term::enable_vt();
            let t_prompt = std::time::Instant::now();
            let (prompt, title) = prompt::render(sh.last, took, fresh);
            if t_prompt.elapsed() >= std::time::Duration::from_secs(1) {
                editor::log_wait(&format!("shell: dibujar el prompt tardó {:.1} s", t_prompt.elapsed().as_secs_f64()));
            }
            fresh = false;
            term::set_title(sh.title.as_deref().unwrap_or(&title));
            if osc_cwd {
                if let Ok(d) = env::current_dir() {
                    print!("\x1b]9;9;\"{}\"\x1b\\", d.display());
                }
            }
            // Marcas de integración (OSC 133, las de Windows Terminal y FinalTerm): la
            // terminal sabe dónde empieza cada prompt y la salida de cada orden.
            if osc_cwd {
                let body = prompt.trim_start_matches('\n');
                print!("{}\x1b]133;A\x07{body}\x1b]133;B\x07", &prompt[..prompt.len() - body.len()]);
            } else {
                print!("{prompt}");
            }
            let _ = io::stdout().flush();
            let init = sh.prefill.take().unwrap_or_default();
            let r = match first.take() {
                Some(cmd) => {
                    println!("{cmd}");
                    Ok(term::Line::Text(cmd))
                }
                None => editor::read_line(&prompt, sh, init),
            };
            sh.fix = None;
            match r {
                // Bloque for/while/if sin cerrar: se siguen pidiendo líneas, como bash.
                Ok(term::Line::Text(mut l)) => {
                    let more = term::paint("2", "… ");
                    while script::incomplete(&l) {
                        print!("{more}");
                        let _ = io::stdout().flush();
                        match editor::read_line(&more, sh, String::new()) {
                            Ok(term::Line::Text(x)) => {
                                l.push('\n');
                                l.push_str(&x);
                            }
                            _ => {
                                l.clear();
                                break;
                            }
                        }
                    }
                    l
                }
                Ok(term::Line::Interrupted) => continue,
                Ok(term::Line::Eof) => break,
                Err(_) => {
                    println!();
                    break;
                }
            }
        } else {
            // stdin redirigido: leer líneas sin prompt (útil para scripts y pruebas).
            let mut l = String::new();
            match stdin.lock().read_line(&mut l) {
                Ok(0) | Err(_) => break,
                Ok(_) => l.trim_end_matches(['\r', '\n']).to_string(),
            }
        };
        took = None;
        // Varias líneas (texto pegado y confirmado): una tras otra, como un script; los
        // bloques for/while/if de varias líneas van juntos (en el historial, con "; ").
        for line in script::logical_lines(&text) {
            if sh.exit.is_some() {
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            let line = line.replace('\n', "; ");
            let Some(line) = expand_bang(sh, &line) else { continue };
            let line = line.as_str();
            if console.is_some() && !confirm_danger(sh, line) {
                continue;
            }
            let t0 = std::time::Instant::now();
            let here = env::current_dir().ok();
            let row0 = term::screen().1 .1;
            if in_term {
                busy(true, false, 0);
            }
            if osc_cwd {
                print!("\x1b]133;C\x07");
                let _ = io::stdout().flush();
            }
            let trimmed = line.trim_start();
            // Varios servidores abiertos: cada pestaña dice a cuál está conectada.
            let ssh_host = if console.is_some() { ssh::target(trimmed) } else { None };
            if let Some(h) = &ssh_host {
                term::set_title(&format!("ssh {h}"));
            }
            if trimmed == "?" || trimmed.starts_with("? ") || trimmed.starts_with("??") {
                // Dentro de lucqa-term, la salida completa de la orden que falló (aunque ya
                // no quepa en la pantalla) la da la terminal, que guarda el historial.
                let fail = match (&sh.last_fail, in_term && trimmed.starts_with("??")) {
                    (Some((c, code, out)), true) => Some((c.clone(), *code, term_output().unwrap_or_else(|| out.clone()))),
                    (f, _) => f.clone(),
                };
                let (code, fill) = ai::command(trimmed, fail.as_ref());
                sh.last = code;
                sh.prefill = fill;
            } else {
                sh.run_line(line);
            }
            let elapsed = t0.elapsed();
            took = Some(elapsed);
            if osc_cwd {
                print!("\x1b]133;D;{}\x07", sh.last);
                let _ = io::stdout().flush();
            }
            if in_term {
                // Orden larga: la terminal avisa si no está a la vista (parpadeo o rojo).
                busy(false, elapsed.as_secs_f64() >= notify_after, sh.last);
            }
            let now = env::current_dir().ok();
            if let Some(now) = &now {
                if here.as_ref() != Some(now) {
                    jump::visit(now);
                }
            }
            remember(sh, line, here.as_deref());
            // ssh devuelve 255 cuando se cae o no se pudo conectar: la orden queda escrita
            // para reconectar con Enter (Esc la descarta).
            if let (Some(h), 255, false) = (&ssh_host, sh.last, term::interrupted()) {
                eprintln!("{}", term::paint("33", &format!("sin conexión con {h} (no se pudo conectar o se cortó): Enter para reintentar, Esc para dejarlo")));
                sh.prefill = Some(line.to_string());
                continue;
            }
            if sh.last != 0 && !term::interrupted() && !script::is_block(line) {
                if let Some(fix) = guard::did_you_mean(sh, line) {
                    eprintln!("{}", term::paint("33", &format!("¿quisiste decir «{fix}»? → para usarla")));
                    sh.fix = Some(fix);
                }
            }
            if sh.last != 0 && !term::interrupted() && !trimmed.starts_with('?') && console.is_some() {
                // Lo que salió en pantalla, por si se pide explicarlo con `??` o Alt+E.
                let row1 = term::screen().1 .1;
                let out = term::read_rows(row0.max(row1 - 60), row1);
                sh.last_fail = Some((line.to_string(), sh.last, out));
            }
            let cmd = line.trim().to_ascii_lowercase();
            fresh = cmd == "cls" || cmd == "clear";
        }
    }
    quit(sh.last)
}

/// `!!` (la orden anterior) y `!$` (su último argumento), como en bash. Fuera de comillas
/// simples. Si cambia, se muestra cómo quedó. None: no hay orden anterior.
fn expand_bang(sh: &shell::Shell, line: &str) -> Option<String> {
    if !line.contains("!!") && !line.contains("!$") {
        return Some(line.to_string());
    }
    let prev = sh.history.last()?;
    let last_arg = prev.split_whitespace().skip(1).last().unwrap_or("");
    let (mut out, mut q) = (String::new(), false);
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match (c, it.peek()) {
            ('\'', _) => {
                q = !q;
                out.push(c);
            }
            ('!', Some('!')) if !q => {
                it.next();
                out.push_str(prev);
            }
            ('!', Some('$')) if !q => {
                it.next();
                out.push_str(last_arg);
            }
            _ => out.push(c),
        }
    }
    if out != line {
        println!("{}", term::paint("2", &out));
    }
    Some(out)
}

/// Pide a lucqa-term la salida completa de la última orden que falló (OSC 133;X): la
/// escribe en un archivo temporal que se lee y se borra al momento.
fn term_output() -> Option<String> {
    let path = env::temp_dir().join(format!("lucqa-salida-{}.txt", process::id()));
    let _ = std::fs::remove_file(&path);
    print!("\x1b]133;X;{}\x07", path.display());
    let _ = io::stdout().flush();
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(15));
        if let Ok(text) = std::fs::read_to_string(&path) {
            let _ = std::fs::remove_file(&path);
            return Some(text);
        }
    }
    None
}

/// Guarda la orden en el historial con su carpeta y su resultado (salvo si empieza por
/// espacio, como en bash, o si parece llevar una clave).
fn remember(sh: &mut shell::Shell, line: &str, dir: Option<&Path>) {
    if line.starts_with(' ') {
        return;
    }
    if history::secret(line) {
        eprintln!("{}", term::paint("2", "(no se guarda en el historial: parece llevar una clave)"));
        return;
    }
    let ctx = history::Ctx {
        dir: dir.map(|d| d.display().to_string().to_lowercase()).unwrap_or_default(),
        code: Some(sh.last),
    };
    history::append(line, &ctx);
    if sh.history.last().map(String::as_str) == Some(line) {
        if let Some(c) = sh.hist_ctx.last_mut() {
            *c = ctx;
        }
    } else {
        sh.history.push(line.to_string());
        sh.hist_ctx.push(ctx);
    }
}

/// Órdenes que borrarían algo vital: se pide escribir "si" para seguir.
fn confirm_danger(sh: &shell::Shell, line: &str) -> bool {
    let Some(why) = guard::danger(line) else { return true };
    let prompt = term::paint("1;31", &format!("⚠ {why}. ¿Seguro? escribe «si» para continuar: "));
    print!("{prompt}");
    let _ = io::stdout().flush();
    let answer = match editor::ask(&prompt, sh) {
        Ok(term::Line::Text(a)) => a,
        _ => String::new(),
    };
    let ok = matches!(answer.trim().to_lowercase().as_str(), "si" | "sí" | "s" | "yes" | "y");
    if !ok {
        println!("{}", term::paint("2", "cancelado"));
    }
    ok
}
