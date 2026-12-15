//! lucqa-term: terminal ligera con ventana propia, sin crates.
//!
//! Windows: Win32 + GDI + ConPTY (`app.rs`). macOS: AppKit + CoreText por el runtime de
//! Objective-C y un pty de Unix (`mac/`). El emulador (`vt.rs`) es el mismo en los dos.
//!
//! Pestañas (Ctrl+Mayús+T), modo Quake (`--quake`: baja desde arriba con Win+º),
//! Ctrl+clic en rutas y URLs, búsqueda en el historial (Ctrl+Mayús+F) y progreso en la
//! barra de tareas para las órdenes largas.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "../../glyphs.rs"]
mod glyphs;
mod pty;
mod vt;
#[path = "../../width.rs"]
mod width;

#[cfg(windows)]
mod agents;
#[cfg(windows)]
mod app;
#[cfg(windows)]
mod gdip;
#[cfg(windows)]
mod links;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod opts;
#[cfg(windows)]
#[path = "../../ssh.rs"]
#[allow(dead_code)] // la terminal solo usa los servidores de config
mod ssh;
#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod win;

#[cfg(target_os = "macos")]
mod mac;

fn main() {
    #[cfg(windows)]
    app::main();
    #[cfg(target_os = "macos")]
    mac::main();
}
