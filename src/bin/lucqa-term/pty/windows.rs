//! Windows: pseudoconsola (ConPTY): lanza la shell y conecta sus tuberías de entrada y salida.

use crate::win::*;
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::Mutex;

pub struct Pty {
    pub pc: HANDLE,
    pub process: HANDLE,
    pub job: HANDLE,      // Job Object: al cerrar la pestaña mueren también los hijos

    pub output: HANDLE, // leemos lo que la shell pinta (VT)
    input: Mutex<HANDLE>, // escribimos las teclas (VT)
}

// Los HANDLE de Win32 se pueden usar desde cualquier hilo.
unsafe impl Send for Pty {}
unsafe impl Sync for Pty {}

fn check(ok: bool, what: &str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        let e = io::Error::last_os_error();
        Err(io::Error::new(e.kind(), format!("{what}: {e}")))
    }
}

impl Pty {
    /// Lanza `cmdline` en una pseudoconsola nueva; `cwd`: carpeta inicial (None = la nuestra).
    pub fn spawn(cmdline: &str, cols: i16, rows: i16, cwd: Option<&str>) -> io::Result<Pty> {
        unsafe {
            let (mut in_read, mut in_write, mut out_read, mut out_write) = (0, 0, 0, 0);
            check(CreatePipe(&mut in_read, &mut in_write, null(), 0) != 0, "CreatePipe")?;
            check(CreatePipe(&mut out_read, &mut out_write, null(), 0) != 0, "CreatePipe")?;

            let mut pc = 0;
            // LUCQA_PASSTHROUGH=1: conhost deja pasar la salida VT sin redibujarla (Windows 11
            // reciente, experimental). Si esta versión no lo admite, se crea la normal.
            let pass = std::env::var("LUCQA_PASSTHROUGH").is_ok_and(|v| v == "1");
            let size = COORD { X: cols, Y: rows };
            let mut hr = if pass { CreatePseudoConsole(size, in_read, out_write, PSEUDOCONSOLE_PASSTHROUGH_MODE, &mut pc) } else { -1 };
            if hr < 0 {
                hr = CreatePseudoConsole(size, in_read, out_write, 0, &mut pc);
            }
            // La pseudoconsola duplicó estos extremos: los nuestros ya no hacen falta.
            CloseHandle(in_read);
            CloseHandle(out_write);
            if hr < 0 {
                return Err(io::Error::other(format!("CreatePseudoConsole: HRESULT 0x{:08X}", hr as u32)));
            }

            // Lista de atributos con la pseudoconsola para CreateProcessW.
            let mut size = 0usize;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            let mut attrs = vec![0u8; size];
            let list = attrs.as_mut_ptr() as *mut c_void;
            check(InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0, "InitializeProcThreadAttributeList")?;
            check(
                UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                    pc as *const c_void,
                    std::mem::size_of::<HANDLE>(),
                    null_mut(),
                    null(),
                ) != 0,
                "UpdateProcThreadAttribute",
            )?;

            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            si.lpAttributeList = list;
            let mut pi = PROCESS_INFORMATION::default();
            let mut cmd = wide(cmdline);
            let dir = cwd.filter(|d| std::path::Path::new(d).is_dir()).map(wide);
            check(
                CreateProcessW(
                    null(),
                    cmd.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED,
                    null(),
                    dir.as_ref().map_or(null(), |d| d.as_ptr()),
                    &si.StartupInfo,
                    &mut pi,
                ) != 0,
                &format!("no se pudo iniciar «{cmdline}»"),
            )?;
            // La shell y todo lo que lance quedan en un Job Object que muere con la pestaña
            // (las apps de ventana salen de él: BREAKAWAY_OK). Se asigna antes de arrancar.
            let job = CreateJobObjectW(null(), null());
            if job != 0 {
                let lim = JobLimits {
                    limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK,
                    ..Default::default()
                };
                let ok = SetInformationJobObject(job, 9, &lim as *const _ as *const c_void, std::mem::size_of::<JobLimits>() as u32) != 0
                    && AssignProcessToJobObject(job, pi.hProcess) != 0;
                if !ok {
                    CloseHandle(job);
                }
                ResumeThread(pi.hThread);
                CloseHandle(pi.hThread);
                let job = if ok { job } else { 0 };
                return Ok(Pty { pc, process: pi.hProcess, job, output: out_read, input: Mutex::new(in_write) });
            }
            ResumeThread(pi.hThread);
            CloseHandle(pi.hThread);
            Ok(Pty { pc, process: pi.hProcess, job: 0, output: out_read, input: Mutex::new(in_write) })
        }
    }

    pub fn write(&self, data: &[u8]) {
        let h = self.input.lock().unwrap_or_else(|e| e.into_inner());
        let mut off = 0;
        while off < data.len() {
            let mut n = 0u32;
            let ok = unsafe { WriteFile(*h, data[off..].as_ptr(), (data.len() - off) as u32, &mut n, null_mut()) };
            if ok == 0 || n == 0 {
                break;
            }
            off += n as usize;
        }
    }

    /// Lee la salida de la shell; devuelve 0 cuando la pseudoconsola se cierra.
    pub fn read(&self, buf: &mut [u8]) -> usize {
        let mut n = 0u32;
        let ok = unsafe { ReadFile(self.output, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) };
        if ok == 0 {
            0
        } else {
            n as usize
        }
    }

    pub fn resize(&self, cols: i16, rows: i16) {
        unsafe { ResizePseudoConsole(self.pc, COORD { X: cols, Y: rows }) };
    }

    pub fn wait_exit(&self) {
        unsafe { WaitForSingleObject(self.process, INFINITE) };
    }

    /// Cierra la pseudoconsola (y su conhost). Puede esperar a que se lea lo pendiente.
    pub fn close(&self) {
        unsafe {
            // Primero mata lo que quede de la pestaña (compilaciones, servidores...).
            if self.job != 0 {
                CloseHandle(self.job);
            }
            ClosePseudoConsole(self.pc);
        }
    }

    pub fn kill(&self) {
        unsafe { TerminateProcess(self.process, 1) };
    }
}

// Las tuberías y el proceso se cierran cuando ya nadie usa la pseudoconsola (ni el hilo
// lector ni el que espera a que termine la shell): cerrarlos antes, con otro hilo dentro
// de ReadFile o WaitForSingleObject, sería un error.
impl Drop for Pty {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.process);
            CloseHandle(*self.input.lock().unwrap_or_else(|e| e.into_inner()));
            CloseHandle(self.output);
        }
    }
}
