# Portar lq-terminal a macOS y Linux

Traspaso para empezar el trabajo en el Mac. Hoy todo el proyecto es **solo Windows**: compila
con `x86_64-pc-windows-msvc` y llama a la API de Windows a mano (FFI a `kernel32`, `user32`,
`gdi32`…), sin crates. La web ya anuncia "macOS y Linux, más adelante".

## Cómo empezar en el Mac

```sh
git clone https://github.com/KDONJS/lq-terminal && cd lq-terminal
git checkout port/mac-linux
cargo check --bin lucqa 2>&1 | head -80   # el primer mapa real de lo que falla
```

Rama de trabajo: `port/mac-linux`. A `master` solo se entra con *pull request*.

## Decisión pendiente (antes de la terminal)

La regla del proyecto es **cero dependencias** (`Cargo.toml`: "Ninguna a propósito").
Para la shell se puede mantener: basta con declarar a mano unas pocas funciones de libc
(`tcgetattr`, `tcsetattr`, `ioctl`, `kill`, `sigaction`…), igual que hoy con kernel32.

Para la **terminal con ventana** no es tan fácil: sin crates hay que hablar con AppKit por el
runtime de Objective‑C (`objc_msgSend`) y CoreText en macOS, y con X11 o Wayland en Linux.
Hay que elegir:

1. **Seguir sin crates**: más trabajo, binario mínimo, coherente con el proyecto.
2. **Permitir crates solo en la capa de ventana** (p. ej. `winit` + un renderizador): más
   rápido, pero rompe la promesa de "sin dependencias" y el tamaño.
3. **Solo la shell** en Mac/Linux por ahora: `lucqa` dentro de Terminal.app, iTerm, Ghostty…
   y la terminal propia más adelante.

Recomendación: empezar por la shell (no requiere decidir nada) y decidir lo de la ventana
cuando la shell funcione.

## Inventario

### Shell: `lucqa` (`src/`)

Portable casi tal cual (lógica pura): `parse.rs`, `arith.rs`, `regex.rs`, `script.rs`,
`theme.rs`, `prompt.rs`, `width.rs`, `glyphs.rs`, `complete.rs`, `history.rs`, `jump.rs`,
`unix.rs` (grep, head, tail, wc…; en Unix ya existen, pero sirven igual dentro de pipes).

Hay que portar:

| Archivo | Qué usa de Windows | Equivalente en Unix |
| --- | --- | --- |
| `term.rs` | API de consola de kernel32: modo crudo, `ReadConsoleInputW`, tamaño, título, Ctrl+C, portapapeles (`GlobalAlloc`) | termios (`tcgetattr`/`tcsetattr`), `ioctl(TIOCGWINSZ)`, `SIGINT`/`SIGWINCH`, leer bytes y decodificar secuencias de teclas, título con OSC 0, portapapeles con `pbcopy`/`pbpaste`, `wl-copy` o `xclip`, u OSC 52 |
| `editor.rs` | recibe eventos de tecla ya decodificados de `term.rs` | igual, si `term.rs` entrega los mismos eventos (ahí está el trabajo: parsear `ESC [ …`) |
| `exec.rs` | `PATHEXT` (`.exe`, `.cmd`), `ComSpec`/`cmd.exe` para lo que no es interno | buscar en `PATH` con permiso de ejecución; `/bin/sh -c` |
| `procs.rs` | Toolhelp, `OpenProcess`, `TerminateProcess` (`ps`, `kill`) | Linux: `/proc`; macOS: `libproc` (`proc_listallpids`, `proc_pidinfo`); `kill(2)` |
| `ai.rs` | Administrador de credenciales (`CredReadW`/`CredWriteW`) para la clave de la API | macOS: Llavero (`/usr/bin/security add-generic-password`); Linux: Secret Service (`secret-tool`) o un archivo con permisos `0600` |
| `builtins.rs` | `ShellExecuteW` y `explorer.exe` (`open`) | `open` (macOS), `xdg-open` (Linux) |
| `parse.rs`, `history.rs`, `jump.rs`, `ssh.rs`, opciones | `%USERPROFILE%`, `%TEMP%`, `\` como separador | `$HOME`, `$TMPDIR`; usar `Path`/`MAIN_SEPARATOR` |
| `guard.rs` | protege `C:\`, la carpeta de usuario y Windows | proteger `/`, `$HOME`, `/System`, `/usr`, `/etc` |
| `complete.rs`, `guard.rs`, `procs.rs` | recortan `.exe`/`.cmd` de los nombres | en Unix no hace falta (inofensivo) |
| `build.rs` | `.res` con el ícono y el manifiesto | ya va dentro de `if msvc`: en Unix no hace nada |

Los `#[link(name = "kernel32")]` y los `extern "system"` no tienen `cfg`: en Unix fallan al
enlazar. Primer paso: meter lo de Windows detrás de `#[cfg(windows)]`.

### Terminal: `lucqa-term` (`src/bin/lucqa-term/`)

| Archivo | Hoy | En Unix |
| --- | --- | --- |
| `vt.rs` | emulador VT (rejilla, historial, secuencias de escape) | **portable**: es el corazón y no toca Windows |
| `links.rs`, `opts.rs`, `menu.rs` | lógica + rutas Windows (`src\main.rs:42`, `Program.cs(42,7)`) | portables salvo rutas y dibujo |
| `pty.rs` | ConPTY + `CreateProcessW` + Job Object por pestaña | `posix_openpt`/`forkpty`, `setsid`, grupo de procesos |
| `agents.rs` | estado del agente por el título (portable) + RAM/CPU de los procesos del Job | procesos del grupo/sesión vía `/proc` o `libproc` |
| `win.rs`, `main.rs` | ventana Win32, GDI, DWM, mensajes | AppKit/CoreText (macOS), X11/Wayland (Linux); depende de la decisión de arriba |
| `gdip.rs` | GDI+ para PNG de íconos y antialiasing | CoreGraphics (macOS); en Linux, decodificar PNG a mano o con el renderizador elegido |
| `taskbar.rs` | progreso en la barra de tareas (COM) | macOS: insignia del Dock (`NSDockTile`); Linux: opcional |
| modo Quake | atajo global `RegisterHotKey` | macOS: `CGEventTap`/Carbon `RegisterEventHotKey`; Linux: depende del entorno |

### Instalación y publicación

`tools/*.ps1` son PowerShell solo para Windows. Hacen falta `instalar.sh`/`desinstalar.sh`
(copiar a `~/.local/bin`), y releases con zips por plataforma (`aarch64-apple-darwin`,
`x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`).

## Orden propuesto

1. `cargo check --bin lucqa` en el Mac y apuntar los errores.
2. Capa de sistema: `src/sys/{windows,unix}.rs` (o `cfg` por archivo) con la misma interfaz
   que hoy usa el resto (`term`, `procs`, credenciales, abrir, carpeta de usuario).
3. `term.rs` en Unix: modo crudo + decodificar teclas → los mismos eventos para `editor.rs`.
4. `exec.rs`: búsqueda en `PATH` y permisos de ejecución.
5. `procs`, `open`, `ai` (credenciales), rutas y `guard`.
6. Que pasen los `cargo test` (hoy hay pruebas que asumen rutas de Windows: marcarlas con
   `#[cfg(windows)]` o hacerlas neutrales).
7. Probar `lucqa` en Terminal.app/iTerm; luego en Linux (una VM o Docker basta para la shell).
8. Decidir lo de la ventana y empezar `lucqa-term` por `pty.rs` + `vt.rs`.

**Que Windows no se rompa:** cada paso debe seguir compilando en Windows. Hasta que haya CI,
comprobar con `cargo check --target x86_64-pc-windows-msvc` (añadiendo el target con
`rustup target add`; el check no necesita el enlazador de MSVC).

## Pruebas

`lucqa-term --test teclas.txt salida.txt` (ver el README, "Pruebas de punta a punta") es la
prueba de punta a punta, pero hoy depende de ConPTY. Cuando `pty.rs` funcione en Unix, el
mismo modo sirve en Mac y Linux. Mientras tanto: `cargo test` y probar a mano.
