//! Pseudoterminal: lanza la shell y conecta su entrada y su salida.
//! Windows: ConPTY (`pty/windows.rs`). Unix: forkpty (`pty/unix.rs`).

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
