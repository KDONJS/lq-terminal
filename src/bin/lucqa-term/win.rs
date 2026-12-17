//! Declaraciones Win32 mínimas (user32, gdi32, kernel32, dwmapi). Sin crates.
#![allow(non_snake_case, clippy::upper_case_acronyms, dead_code)]

use std::ffi::c_void;

pub type HWND = isize;
pub type HANDLE = isize;
pub type WndProc = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct COORD {
    pub X: i16,
    pub Y: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: WndProc,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: isize,
    pub hIcon: isize,
    pub hCursor: isize,
    pub hbrBackground: isize,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: isize,
}

#[repr(C)]
#[derive(Default)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: usize,
    pub lParam: isize,
    pub time: u32,
    pub pt: POINT,
    pub lPrivate: u32,
}

#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: isize,
    pub fErase: i32,
    pub rcPaint: RECT,
    pub fRestore: i32,
    pub fIncUpdate: i32,
    pub rgbReserved: [u8; 32],
}

#[repr(C)]
#[derive(Default)]
pub struct TEXTMETRICW {
    pub tmHeight: i32,
    pub tmAscent: i32,
    pub tmDescent: i32,
    pub tmInternalLeading: i32,
    pub tmExternalLeading: i32,
    pub tmAveCharWidth: i32,
    pub tmMaxCharWidth: i32,
    pub tmWeight: i32,
    pub tmOverhang: i32,
    pub tmDigitizedAspectX: i32,
    pub tmDigitizedAspectY: i32,
    pub tmFirstChar: u16,
    pub tmLastChar: u16,
    pub tmDefaultChar: u16,
    pub tmBreakChar: u16,
    pub tmItalic: u8,
    pub tmUnderlined: u8,
    pub tmStruckOut: u8,
    pub tmPitchAndFamily: u8,
    pub tmCharSet: u8,
}

#[repr(C)]
pub struct STARTUPINFOW {
    pub cb: u32,
    pub lpReserved: *mut u16,
    pub lpDesktop: *mut u16,
    pub lpTitle: *mut u16,
    pub dwX: u32,
    pub dwY: u32,
    pub dwXSize: u32,
    pub dwYSize: u32,
    pub dwXCountChars: u32,
    pub dwYCountChars: u32,
    pub dwFillAttribute: u32,
    pub dwFlags: u32,
    pub wShowWindow: u16,
    pub cbReserved2: u16,
    pub lpReserved2: *mut u8,
    pub hStdInput: HANDLE,
    pub hStdOutput: HANDLE,
    pub hStdError: HANDLE,
}

#[repr(C)]
pub struct STARTUPINFOEXW {
    pub StartupInfo: STARTUPINFOW,
    pub lpAttributeList: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
pub struct PROCESS_INFORMATION {
    pub hProcess: HANDLE,
    pub hThread: HANDLE,
    pub dwProcessId: u32,
    pub dwThreadId: u32,
}

// Mensajes
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_APP: u32 = 0x8000;

pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;
pub const SW_SHOW: i32 = 5;
pub const SWP_NOMOVE: u32 = 0x2;
pub const SWP_NOSIZE: u32 = 0x1;
pub const SWP_NOZORDER: u32 = 0x4;
pub const SWP_NOACTIVATE: u32 = 0x10;
pub const SRCCOPY: u32 = 0x00CC_0020;
pub const ETO_OPAQUE: u32 = 0x2;
pub const ETO_CLIPPED: u32 = 0x4;
pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x2;
pub const IDC_IBEAM: usize = 32513;
pub const IMAGE_ICON: u32 = 1;
pub const LR_DEFAULTSIZE: u32 = 0x40;
pub const SM_CXSMICON: i32 = 49;
pub const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
pub const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
pub const INFINITE: u32 = 0xFFFF_FFFF;

pub const VK_BACK: usize = 0x08;
pub const VK_TAB: usize = 0x09;
pub const VK_SHIFT: i32 = 0x10;
pub const VK_CONTROL: i32 = 0x11;
pub const VK_MENU: i32 = 0x12;
pub const VK_PRIOR: usize = 0x21;
pub const VK_NEXT: usize = 0x22;
pub const VK_END: usize = 0x23;
pub const VK_HOME: usize = 0x24;
pub const VK_LEFT: usize = 0x25;
pub const VK_UP: usize = 0x26;
pub const VK_RIGHT: usize = 0x27;
pub const VK_DOWN: usize = 0x28;
pub const VK_INSERT: usize = 0x2D;
pub const VK_DELETE: usize = 0x2E;
pub const VK_F1: usize = 0x70;
pub const VK_F4: usize = 0x73;
pub const VK_F12: usize = 0x7B;
pub const VK_OEM_PLUS: usize = 0xBB;
pub const VK_OEM_COMMA: usize = 0xBC;
pub const VK_SPACE: usize = 0x20;
pub const VK_OEM_MINUS: usize = 0xBD;

#[link(name = "user32")]
extern "system" {
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(
        ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
        parent: HWND, menu: isize, inst: isize, param: *const c_void,
    ) -> HWND;
    pub fn DefWindowProcW(h: HWND, m: u32, w: usize, l: isize) -> isize;
    pub fn GetMessageW(msg: *mut MSG, h: HWND, min: u32, max: u32) -> i32;
    pub fn TranslateMessage(msg: *const MSG) -> i32;
    pub fn DispatchMessageW(msg: *const MSG) -> isize;
    pub fn PostMessageW(h: HWND, m: u32, w: usize, l: isize) -> i32;
    pub fn PostQuitMessage(code: i32);
    pub fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> isize;
    pub fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> i32;
    pub fn InvalidateRect(h: HWND, r: *const RECT, erase: i32) -> i32;
    pub fn GetClientRect(h: HWND, r: *mut RECT) -> i32;
    pub fn FillRect(dc: isize, r: *const RECT, brush: isize) -> i32;
    pub fn FrameRect(dc: isize, r: *const RECT, brush: isize) -> i32;
    pub fn MessageBeep(kind: u32) -> i32;
    pub fn LoadCursorW(inst: isize, name: usize) -> isize;
    pub fn LoadImageW(inst: isize, name: *const u16, kind: u32, w: i32, h: i32, flags: u32) -> isize;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn SetWindowTextW(h: HWND, s: *const u16) -> i32;
    pub fn ShowWindow(h: HWND, cmd: i32) -> i32;
    pub fn GetDC(h: HWND) -> isize;
    pub fn ReleaseDC(h: HWND, dc: isize) -> i32;
    pub fn SetProcessDpiAwarenessContext(ctx: isize) -> i32;
    pub fn GetDpiForWindow(h: HWND) -> u32;
    pub fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, h2: i32, flags: u32) -> i32;
    pub fn AdjustWindowRectExForDpi(r: *mut RECT, style: u32, menu: i32, ex: u32, dpi: u32) -> i32;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn OpenClipboard(h: HWND) -> i32;
    pub fn CloseClipboard() -> i32;
    pub fn EmptyClipboard() -> i32;
    pub fn GetClipboardData(fmt: u32) -> HANDLE;
    pub fn IsClipboardFormatAvailable(fmt: u32) -> i32;
    pub fn RegisterClipboardFormatW(name: *const u16) -> u32;
    pub fn SetClipboardData(fmt: u32, mem: HANDLE) -> HANDLE;
    pub fn SetCapture(h: HWND) -> HWND;
    pub fn ReleaseCapture() -> i32;
    pub fn MessageBoxW(h: HWND, text: *const u16, caption: *const u16, kind: u32) -> i32;
    pub fn PeekMessageW(msg: *mut MSG, h: HWND, min: u32, max: u32, remove: u32) -> i32;
}

#[repr(C)]
#[derive(Default)]
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
}

#[repr(C)]
pub struct FLASHWINFO {
    pub cbSize: u32,
    pub hwnd: HWND,
    pub dwFlags: u32,
    pub uCount: u32,
    pub dwTimeout: u32,
}

#[link(name = "user32")]
extern "system" {
    pub fn RegisterHotKey(h: HWND, id: i32, mods: u32, vk: u32) -> i32;
    pub fn UnregisterHotKey(h: HWND, id: i32) -> i32;
    pub fn GetForegroundWindow() -> HWND;
    pub fn SetForegroundWindow(h: HWND) -> i32;
    pub fn IsWindowVisible(h: HWND) -> i32;
    pub fn GetCursorPos(p: *mut POINT) -> i32;
    pub fn MonitorFromPoint(p: POINT, flags: u32) -> isize;
    pub fn GetMonitorInfoW(m: isize, info: *mut MONITORINFO) -> i32;
    pub fn FlashWindowEx(info: *const FLASHWINFO) -> i32;
    pub fn SetTimer(h: HWND, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(h: HWND, id: usize) -> i32;
    pub fn SetCursor(c: isize) -> isize;
    pub fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    pub fn DestroyWindow(h: HWND) -> i32;
    pub fn MapVirtualKeyW(code: u32, kind: u32) -> u32;
    pub fn VkKeyScanW(ch: u16) -> i16;
    pub fn ScreenToClient(h: HWND, p: *mut POINT) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    pub fn ShellExecuteW(h: HWND, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
    pub fn DragAcceptFiles(h: HWND, accept: i32);
    pub fn DragQueryFileW(drop: usize, i: u32, buf: *mut u16, n: u32) -> u32;
    pub fn DragFinish(drop: usize);
}

pub const WM_LBUTTONDBLCLK: u32 = 0x0203;

// Barra de título propia (las pestañas van en ella, como en Windows Terminal).
pub const WM_NCCALCSIZE: u32 = 0x0083;
pub const WM_NCHITTEST: u32 = 0x0084;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const HTCLIENT: isize = 1;
pub const HTCAPTION: isize = 2;
pub const HTTOP: isize = 12;
pub const HTTOPLEFT: isize = 13;
pub const HTTOPRIGHT: isize = 14;
pub const SM_CYFRAME: i32 = 33;
pub const SM_CXPADDEDBORDER: i32 = 92;
pub const TME_LEAVE: u32 = 2;
pub const TPM_RETURNCMD: u32 = 0x0100;
pub const TPM_RIGHTBUTTON: u32 = 0x0002;
pub const MF_SEPARATOR: u32 = 0x0800;
pub const MF_GRAYED: u32 = 0x0001;
pub const MF_POPUP: u32 = 0x0010;
pub const DT_CENTER: u32 = 0x0001;
pub const DT_RIGHT: u32 = 0x0002;
pub const DT_VCENTER: u32 = 0x0004;
pub const DT_WORDBREAK: u32 = 0x0010;
pub const DT_SINGLELINE: u32 = 0x0020;
pub const DT_NOPREFIX: u32 = 0x0800;
pub const DT_END_ELLIPSIS: u32 = 0x8000;
pub const SW_MINIMIZE: i32 = 6;
pub const SW_MAXIMIZE: i32 = 3;
pub const SW_RESTORE: i32 = 9;
pub const SWP_FRAMECHANGED: u32 = 0x0020;

#[repr(C)]
pub struct NcCalcSize {
    pub rgrc: [RECT; 3],
    pub pos: *mut c_void,
}

#[repr(C)]
pub struct TrackMouse {
    pub size: u32,
    pub flags: u32,
    pub hwnd: HWND,
    pub hover: u32,
}

#[link(name = "user32")]
extern "system" {
    pub fn DrawIconEx(dc: isize, x: i32, y: i32, icon: isize, w: i32, h: i32, step: u32, brush: isize, flags: u32) -> i32;
    pub fn DestroyIcon(icon: isize) -> i32;
    pub fn DrawTextW(dc: isize, s: *const u16, n: i32, r: *mut RECT, fmt: u32) -> i32;
    pub fn CreatePopupMenu() -> isize;
    pub fn AppendMenuW(menu: isize, flags: u32, id: usize, text: *const u16) -> i32;
    pub fn TrackPopupMenu(menu: isize, flags: u32, x: i32, y: i32, reserved: i32, h: HWND, r: *const RECT) -> i32;
    pub fn DestroyMenu(menu: isize) -> i32;
    pub fn TrackMouseEvent(t: *mut TrackMouse) -> i32;
    pub fn IsZoomed(h: HWND) -> i32;
    pub fn IsIconic(h: HWND) -> i32;
    pub fn GetSystemMetricsForDpi(i: i32, dpi: u32) -> i32;
    pub fn ClientToScreen(h: HWND, p: *mut POINT) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn LoadLibraryW(name: *const u16) -> isize;
    pub fn GetProcAddress(m: isize, name: *const u8) -> *mut c_void;
}
pub const WM_DROPFILES: u32 = 0x0233;
pub const CS_DBLCLKS: u32 = 0x0008;

pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_HOTKEY: u32 = 0x0312;
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_EX_TOOLWINDOW: u32 = 0x80;
pub const WS_EX_TOPMOST: u32 = 0x8;
pub const SW_HIDE: i32 = 0;
pub const IDC_ARROW: usize = 32512;
pub const IDC_HAND: usize = 32649;
pub const IDC_SIZEWE: usize = 32644;
pub const IDC_SIZENS: usize = 32645;
pub const VK_ADD: usize = 0x6B;
pub const VK_SUBTRACT: usize = 0x6D;
pub const HWND_TOPMOST: HWND = -1;
pub const SWP_SHOWWINDOW: u32 = 0x40;
pub const MK_CONTROL: usize = 0x8;
pub const FLASHW_TRAY: u32 = 0x2;
pub const FLASHW_TIMERNOFG: u32 = 0xC;
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;
pub const MOD_NOREPEAT: u32 = 0x4000;
pub const VK_ESCAPE: usize = 0x1B;
pub const VK_RETURN: usize = 0x0D;
pub const VK_F3: usize = 0x72;

pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const SC_KEYMENU: usize = 0xF100;
pub const PM_REMOVE: u32 = 1;

#[repr(C)]
#[derive(Default)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}

/// LOGFONTW: lo que se necesita para pedir la lista de fuentes y leer su nombre.
#[repr(C)]
#[derive(Default)]
pub struct LOGFONTW {
    pub lfHeight: i32,
    pub lfWidth: i32,
    pub lfEscapement: i32,
    pub lfOrientation: i32,
    pub lfWeight: i32,
    pub lfItalic: u8,
    pub lfUnderline: u8,
    pub lfStrikeOut: u8,
    pub lfCharSet: u8,
    pub lfOutPrecision: u8,
    pub lfClipPrecision: u8,
    pub lfQuality: u8,
    pub lfPitchAndFamily: u8,
    pub lfFaceName: [u16; 32],
}

pub type FontEnumProc = unsafe extern "system" fn(*const LOGFONTW, *const c_void, u32, isize) -> i32;

#[link(name = "gdi32")]
extern "system" {
    pub fn GetTextExtentPoint32W(dc: isize, s: *const u16, n: i32, size: *mut SIZE) -> i32;
    pub fn EnumFontFamiliesExW(dc: isize, lf: *const LOGFONTW, proc_: FontEnumProc, l: isize, flags: u32) -> i32;
    pub fn SetBkMode(dc: isize, mode: i32) -> i32;
    pub fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> isize;
    pub fn FillRgn(dc: isize, rgn: isize, brush: isize) -> i32;
    pub fn Ellipse(dc: isize, l: i32, t: i32, r: i32, b: i32) -> i32;
    pub fn CreatePen(style: i32, width: i32, color: u32) -> isize;
    pub fn Polygon(dc: isize, pts: *const POINT, n: i32) -> i32;
    pub fn Polyline(dc: isize, pts: *const POINT, n: i32) -> i32;
    pub fn Pie(dc: isize, l: i32, t: i32, r: i32, b: i32, x1: i32, y1: i32, x2: i32, y2: i32) -> i32;
    pub fn GetStockObject(i: i32) -> isize;
    pub fn GetGlyphIndicesW(dc: isize, s: *const u16, n: i32, out: *mut u16, flags: u32) -> u32;
    pub fn CreateFontW(
        h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strike: u32,
        charset: u32, out_prec: u32, clip_prec: u32, quality: u32, pitch: u32, face: *const u16,
    ) -> isize;
    pub fn SelectObject(dc: isize, obj: isize) -> isize;
    pub fn DeleteObject(obj: isize) -> i32;
    pub fn GetTextMetricsW(dc: isize, tm: *mut TEXTMETRICW) -> i32;
    pub fn GetTextFaceW(dc: isize, n: i32, out: *mut u16) -> i32;
    pub fn CreateCompatibleDC(dc: isize) -> isize;
    pub fn CreateCompatibleBitmap(dc: isize, w: i32, h: i32) -> isize;
    pub fn DeleteDC(dc: isize) -> i32;
    pub fn BitBlt(dst: isize, x: i32, y: i32, w: i32, h: i32, src: isize, sx: i32, sy: i32, rop: u32) -> i32;
    pub fn SetTextColor(dc: isize, c: u32) -> u32;
    pub fn SetBkColor(dc: isize, c: u32) -> u32;
    pub fn ExtTextOutW(dc: isize, x: i32, y: i32, opts: u32, r: *const RECT, s: *const u16, n: u32, dx: *const i32) -> i32;
    pub fn CreateSolidBrush(c: u32) -> isize;
}

pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MBUTTONDBLCLK: u32 = 0x0209;
pub const WM_RBUTTONDBLCLK: u32 = 0x0206;
pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
pub const WM_NCRBUTTONDOWN: u32 = 0x00A4;
pub const MK_SHIFT: usize = 0x4;
pub const SIZE_MINIMIZED: usize = 1;
pub const JOB_OBJECT_LIMIT_BREAKAWAY_OK: u32 = 0x800;
pub const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
pub const PSEUDOCONSOLE_PASSTHROUGH_MODE: u32 = 0x8;
pub const CREATE_SUSPENDED: u32 = 0x4;

/// JOBOBJECT_EXTENDED_LIMIT_INFORMATION (x64).
#[repr(C)]
#[derive(Default)]
pub struct JobLimits {
    pub per_process_time: i64,
    pub per_job_time: i64,
    pub limit_flags: u32,
    pub min_ws: usize,
    pub max_ws: usize,
    pub active_processes: u32,
    pub affinity: usize,
    pub priority: u32,
    pub scheduling: u32,
    pub io: [u64; 6],
    pub process_memory: usize,
    pub job_memory: usize,
    pub peak_process_memory: usize,
    pub peak_job_memory: usize,
}

#[repr(C)]
pub struct PowerThrottling {
    pub version: u32,
    pub control_mask: u32,
    pub state_mask: u32,
}

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateJobObjectW(sa: *const c_void, name: *const u16) -> HANDLE;
    pub fn SetInformationJobObject(job: HANDLE, class: u32, info: *const c_void, len: u32) -> i32;
    pub fn AssignProcessToJobObject(job: HANDLE, process: HANDLE) -> i32;
    pub fn ResumeThread(thread: HANDLE) -> u32;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn SetProcessInformation(process: HANDLE, class: u32, info: *const c_void, len: u32) -> i32;
    pub fn K32EmptyWorkingSet(process: HANDLE) -> i32;
    pub fn CreatePipe(read: *mut HANDLE, write: *mut HANDLE, sa: *const c_void, size: u32) -> i32;
    pub fn CreatePseudoConsole(size: COORD, input: HANDLE, output: HANDLE, flags: u32, pc: *mut HANDLE) -> i32;
    pub fn ResizePseudoConsole(pc: HANDLE, size: COORD) -> i32;
    pub fn ClosePseudoConsole(pc: HANDLE);
    pub fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    pub fn UpdateProcThreadAttribute(
        list: *mut c_void, flags: u32, attr: usize, value: *const c_void, size: usize, prev: *mut c_void,
        ret: *const usize,
    ) -> i32;
    pub fn CreateProcessW(
        app: *const u16, cmd: *mut u16, pa: *const c_void, ta: *const c_void, inherit: i32, flags: u32,
        env: *const c_void, cwd: *const u16, si: *const STARTUPINFOW, pi: *mut PROCESS_INFORMATION,
    ) -> i32;
    pub fn ReadFile(h: HANDLE, buf: *mut u8, n: u32, read: *mut u32, ov: *mut c_void) -> i32;
    pub fn WriteFile(h: HANDLE, buf: *const u8, n: u32, written: *mut u32, ov: *mut c_void) -> i32;
    pub fn CloseHandle(h: HANDLE) -> i32;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn TerminateProcess(h: HANDLE, code: u32) -> i32;
    pub fn GetModuleHandleW(name: *const u16) -> isize;
    pub fn GlobalAlloc(flags: u32, size: usize) -> HANDLE;
    pub fn GlobalLock(h: HANDLE) -> *mut c_void;
    pub fn GlobalUnlock(h: HANDLE) -> i32;
    pub fn GlobalSize(h: HANDLE) -> usize;
    pub fn GetLocalTime(t: *mut SYSTEMTIME);
}

#[repr(C)]
#[derive(Default)]
pub struct SYSTEMTIME {
    pub year: u16,
    pub month: u16,
    pub weekday: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub ms: u16,
}

pub const CF_DIB: u32 = 8;
pub const CF_HDROP: u32 = 15;

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmSetWindowAttribute(h: HWND, attr: u32, value: *const c_void, size: u32) -> i32;
}

/// &str -> UTF-16 terminado en 0
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// 0xRRGGBB -> COLORREF (0x00BBGGRR)
pub const fn rgb(hex: u32) -> u32 {
    ((hex >> 16) & 0xFF) | (hex & 0xFF00) | ((hex & 0xFF) << 16)
}
