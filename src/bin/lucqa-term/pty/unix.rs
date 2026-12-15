//! Unix: pseudoterminal con forkpty. La shell es líder de su propia sesión (setsid lo hace
//! forkpty): al cerrarse el pty (salir de la app) el sistema le manda SIGHUP a ella y a lo suyo.

use std::ffi::CString;
use std::io;
use std::sync::atomic::{AtomicI32, Ordering};

#[repr(C)]
struct Winsize {
    rows: u16,
    cols: u16,
    x: u16,
    y: u16,
}

#[cfg(target_os = "macos")]
const TIOCSWINSZ: u64 = 0x8008_7467;
#[cfg(not(target_os = "macos"))]
const TIOCSWINSZ: u64 = 0x5414;
const SIGKILL: i32 = 9;
const EINTR: i32 = 4;

#[cfg_attr(not(target_os = "macos"), link(name = "util"))]
extern "C" {
    fn forkpty(master: *mut i32, name: *mut u8, termp: *const u8, winp: *const Winsize) -> i32;
}

extern "C" {
    fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
    #[link_name = "write"]
    fn write_fd(fd: i32, buf: *const u8, n: usize) -> isize;
    fn close(fd: i32) -> i32;
    fn ioctl(fd: i32, req: u64, ...) -> i32;
    fn waitpid(pid: i32, status: *mut i32, opts: i32) -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
    fn chdir(path: *const u8) -> i32;
    fn execvp(file: *const u8, argv: *const *const u8) -> i32;
    fn _exit(code: i32) -> !;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn tcgetpgrp(fd: i32) -> i32;
}

const F_SETFD: i32 = 2;
const FD_CLOEXEC: i32 = 1;

pub struct Pty {
    pub pid: i32,
    fd: i32,
    /// Código de salida de la shell, cuando ya se recogió (-1: sigue viva).
    status: AtomicI32,
}

impl Pty {
    /// Lanza `argv` en un pseudoterminal nuevo; `cwd`: carpeta inicial (None = la nuestra).
    /// El entorno (TERM, LUCQA_TERM…) lo hereda: se prepara antes en el proceso.
    pub fn spawn(argv: &[String], cols: u16, rows: u16, cwd: Option<&str>) -> io::Result<Pty> {
        // Todo lo que el hijo necesita se prepara antes del fork: entre fork y exec solo
        // se puede llamar a funciones seguras (nada de reservar memoria).
        let args: Vec<CString> = argv.iter().map(|a| CString::new(a.as_str())).collect::<Result<_, _>>().map_err(io::Error::other)?;
        let mut ptrs: Vec<*const u8> = args.iter().map(|a| a.as_ptr() as *const u8).collect();
        ptrs.push(std::ptr::null());
        let dir = cwd.filter(|d| std::path::Path::new(d).is_dir()).and_then(|d| CString::new(d).ok());
        let ws = Winsize { rows, cols, x: 0, y: 0 };
        let mut fd = -1;
        let pid = unsafe { forkpty(&mut fd, std::ptr::null_mut(), std::ptr::null(), &ws) };
        if pid < 0 {
            return Err(io::Error::last_os_error());
        }
        if pid == 0 {
            unsafe {
                if let Some(d) = &dir {
                    chdir(d.as_ptr() as *const u8);
                }
                execvp(ptrs[0], ptrs.as_ptr());
                _exit(127);
            }
        }
        // Que las shells de las pestañas siguientes (y lo que lancen) no hereden esta terminal:
        // al cerrar la pestaña, nadie más la tendría abierta y lo suyo recibe SIGHUP.
        unsafe { fcntl(fd, F_SETFD, FD_CLOEXEC) };
        Ok(Pty { pid, fd, status: AtomicI32::new(-1) })
    }

    pub fn write(&self, data: &[u8]) {
        let mut off = 0;
        while off < data.len() {
            let n = unsafe { write_fd(self.fd, data[off..].as_ptr(), data.len() - off) };
            if n < 0 && io::Error::last_os_error().raw_os_error() == Some(EINTR) {
                continue;
            }
            if n <= 0 {
                break;
            }
            off += n as usize;
        }
    }

    /// Lee la salida de la shell; devuelve 0 cuando ya no hay nadie al otro lado (EIO).
    pub fn read(&self, buf: &mut [u8]) -> usize {
        loop {
            let n = unsafe { read(self.fd, buf.as_mut_ptr(), buf.len()) };
            if n < 0 && io::Error::last_os_error().raw_os_error() == Some(EINTR) {
                continue;
            }
            return n.max(0) as usize;
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let ws = Winsize { rows, cols, x: 0, y: 0 };
        unsafe { ioctl(self.fd, TIOCSWINSZ, &ws as *const Winsize) };
    }

    /// Espera a que termine la shell y devuelve su código.
    pub fn wait_exit(&self) -> i32 {
        let mut st = 0;
        while unsafe { waitpid(self.pid, &mut st, 0) } < 0 {
            if io::Error::last_os_error().raw_os_error() != Some(EINTR) {
                break;
            }
        }
        let code = if st & 0x7f == 0 { (st >> 8) & 0xff } else { 128 + (st & 0x7f) };
        self.status.store(code, Ordering::Relaxed);
        code
    }

    /// ¿Tiene la terminal la propia shell (su grupo de procesos está en primer plano)? Con
    /// control de trabajos (zsh, bash), una orden en marcha tiene su propio grupo.
    pub fn shell_in_foreground(&self) -> bool {
        unsafe { tcgetpgrp(self.fd) == self.pid }
    }

    pub fn alive(&self) -> bool {
        self.status.load(Ordering::Relaxed) < 0 && unsafe { kill(self.pid, 0) } == 0
    }

    pub fn kill(&self) {
        unsafe { kill(-self.pid, SIGKILL) };
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        unsafe { close(self.fd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La terminal de una pestaña no se hereda en lo que lancen las demás (FD_CLOEXEC).
    #[test]
    fn master_closes_on_exec() {
        const F_GETFD: i32 = 1;
        let p = Pty::spawn(&["/bin/sh".into(), "-c".into(), "sleep 1".into()], 80, 24, None).unwrap();
        assert_eq!(unsafe { fcntl(p.fd, F_GETFD) } & FD_CLOEXEC, FD_CLOEXEC);
        p.kill();
        p.wait_exit();
    }
}
