//! Progreso en el botón de la barra de tareas (ITaskbarList3), con COM a mano.
//! Solo se carga si una orden tarda o un programa informa de su progreso: las órdenes
//! rápidas no lo arrancan nunca.

use crate::win::HWND;
use std::ffi::c_void;
use std::ptr::null_mut;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const CLSID_TASKBARLIST: Guid = Guid(0x56FDF344, 0xFD6D, 0x11D0, [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90]);
const IID_ITASKBARLIST3: Guid = Guid(0xEA1AFB91, 0x9E28, 0x4B86, [0x90, 0xE9, 0x9E, 0x9F, 0x8A, 0x5E, 0xEF, 0xAF]);

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

/// Estados de SetProgressState.
pub const NONE: u32 = 0;
pub const BUSY: u32 = 1;
pub const NORMAL: u32 = 2;
pub const ERROR: u32 = 4;
pub const PAUSED: u32 = 8;

pub struct Taskbar(*mut *const usize); // objeto COM: puntero a su tabla de métodos

impl Taskbar {
    pub fn new() -> Option<Taskbar> {
        unsafe {
            CoInitializeEx(null_mut(), 2); // apartamento de un hilo
            let mut p: *mut c_void = null_mut();
            if CoCreateInstance(&CLSID_TASKBARLIST, null_mut(), 1, &IID_ITASKBARLIST3, &mut p) < 0 || p.is_null() {
                return None;
            }
            let tb = Taskbar(p.cast());
            let hr_init: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(tb.slot(3));
            hr_init(p);
            Some(tb)
        }
    }

    unsafe fn slot(&self, i: usize) -> usize {
        *(*self.0).add(i)
    }

    /// estado: NONE, BUSY (indeterminado), NORMAL, ERROR o PAUSED; `pct` para los que llevan barra.
    pub fn set(&self, hwnd: HWND, state: u32, pct: u8) {
        unsafe {
            let this = self.0 as *mut c_void;
            if matches!(state, NORMAL | ERROR | PAUSED) {
                let value: unsafe extern "system" fn(*mut c_void, HWND, u64, u64) -> i32 = std::mem::transmute(self.slot(9));
                value(this, hwnd, pct.max(1) as u64, 100);
            }
            let set_state: unsafe extern "system" fn(*mut c_void, HWND, u32) -> i32 = std::mem::transmute(self.slot(10));
            set_state(this, hwnd, state);
        }
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(self.slot(2));
            release(self.0.cast());
        }
    }
}
