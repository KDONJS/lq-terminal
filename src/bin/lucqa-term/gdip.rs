//! GDI+ (viene con Windows, no es una dependencia): decodifica los PNG de los íconos y
//! dibuja con antialiasing los logos del prompt y los separadores powerline.
//! Se arranca solo la primera vez que aparece uno de esos caracteres en pantalla.

use crate::glyphs::icon_index;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;

include!(concat!(env!("OUT_DIR"), "/icon_pngs.rs"));

type Ptr = *mut c_void;

#[repr(C)]
struct StartupInput {
    version: u32,
    callback: Ptr,
    no_thread: i32,
    no_codecs: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PointF {
    x: f32,
    y: f32,
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

/// Codificador PNG de GDI+ ({557CF406-1A04-11D3-9A73-0000F81EF32E}).
const PNG_ENCODER: Guid = Guid(0x557C_F406, 0x1A04, 0x11D3, [0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E]);

const PARGB: i32 = 0x000E_200B; // PixelFormat32bppPARGB
const HIGH_QUALITY_BICUBIC: i32 = 7;
const ANTIALIAS: i32 = 4;
const PIXEL_OFFSET_HALF: i32 = 4;
const UNIT_PIXEL: i32 = 2;

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: Ptr) -> i32;
    fn GdipCreateBitmapFromStream(stream: Ptr, bmp: *mut Ptr) -> i32;
    fn GdipCreateBitmapFromScan0(w: i32, h: i32, stride: i32, format: i32, scan0: *mut u8, bmp: *mut Ptr) -> i32;
    fn GdipGetImageGraphicsContext(img: Ptr, g: *mut Ptr) -> i32;
    fn GdipCreateFromHDC(hdc: isize, g: *mut Ptr) -> i32;
    fn GdipDeleteGraphics(g: Ptr) -> i32;
    fn GdipDisposeImage(img: Ptr) -> i32;
    fn GdipSetInterpolationMode(g: Ptr, mode: i32) -> i32;
    fn GdipSetSmoothingMode(g: Ptr, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(g: Ptr, mode: i32) -> i32;
    fn GdipDrawImageRectI(g: Ptr, img: Ptr, x: i32, y: i32, w: i32, h: i32) -> i32;
    fn GdipCreateSolidFill(argb: u32, brush: *mut Ptr) -> i32;
    fn GdipDeleteBrush(b: Ptr) -> i32;
    fn GdipFillPolygon(g: Ptr, b: Ptr, pts: *const PointF, n: i32, mode: i32) -> i32;
    fn GdipFillPie(g: Ptr, b: Ptr, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipCreatePen1(argb: u32, width: f32, unit: i32, pen: *mut Ptr) -> i32;
    fn GdipDeletePen(p: Ptr) -> i32;
    fn GdipDrawLines(g: Ptr, p: Ptr, pts: *const PointF, n: i32) -> i32;
    fn GdipCreateBitmapFromGdiDib(info: *const u8, bits: *const u8, bmp: *mut Ptr) -> i32;
    fn GdipSaveImageToFile(img: Ptr, file: *const u16, encoder: *const Guid, params: Ptr) -> i32;
    fn GdipDrawArc(g: Ptr, p: Ptr, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
}

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(data: *const u8, len: u32) -> Ptr;
}

/// Un carácter que no se pinta con la fuente: posición en píxeles y colores (COLORREF).
pub struct Special {
    pub ch: char,
    pub x: i32,
    pub y: i32,
    pub fg: u32,
}

pub fn is_special(c: char) -> bool {
    icon_index(c).is_some() || crate::glyphs::is_powerline(c)
}

#[derive(Default)]
pub struct Gfx {
    state: Option<bool>, // None: sin arrancar; Some(false): GDI+ no disponible
    source: HashMap<usize, Ptr>,
    scaled: HashMap<(usize, i32), Ptr>,
}

impl Gfx {
    fn ready(&mut self) -> bool {
        *self.state.get_or_insert_with(|| unsafe {
            let input = StartupInput { version: 1, callback: null_mut(), no_thread: 0, no_codecs: 0 };
            let mut token = 0usize;
            GdiplusStartup(&mut token, &input, null_mut()) == 0
        })
    }

    /// Imagen del portapapeles en formato DIB (lo que dejan Recortes, Impr Pant, los
    /// navegadores…) -> archivo PNG.
    pub fn dib_to_png(&mut self, dib: &[u8], path: &std::path::Path) -> bool {
        if dib.len() < 40 || !self.ready() {
            return false;
        }
        let u32_at = |i: usize| u32::from_le_bytes([dib[i], dib[i + 1], dib[i + 2], dib[i + 3]]) as usize;
        let (header, bpp, compression, used) = (u32_at(0), u16::from_le_bytes([dib[14], dib[15]]), u32_at(16), u32_at(32));
        // Los píxeles van tras la cabecera, las máscaras de color (BI_BITFIELDS con la
        // cabecera corta) y la paleta.
        let masks = if compression == 3 && header == 40 { 12 } else { 0 };
        let palette = if bpp <= 8 && used == 0 { 1usize << bpp } else { used };
        let off = header + masks + palette * 4;
        if off >= dib.len() {
            return false;
        }
        let file: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
        unsafe {
            let mut bmp = null_mut();
            if GdipCreateBitmapFromGdiDib(dib.as_ptr(), dib[off..].as_ptr(), &mut bmp) != 0 || bmp.is_null() {
                return false;
            }
            let ok = GdipSaveImageToFile(bmp, file.as_ptr(), &PNG_ENCODER, null_mut()) == 0;
            GdipDisposeImage(bmp);
            ok
        }
    }

    /// PNG embebido -> mapa de bits propio (GDI+ exige que el stream viva tanto como la
    /// imagen, así que se copia y el stream se suelta enseguida).
    fn source(&mut self, i: usize) -> Option<Ptr> {
        if let Some(&p) = self.source.get(&i) {
            return Some(p);
        }
        let png = ICON_PNGS.get(i)?;
        unsafe {
            let stream = SHCreateMemStream(png.as_ptr(), png.len() as u32);
            if stream.is_null() {
                return None;
            }
            let mut decoded = null_mut();
            let ok = GdipCreateBitmapFromStream(stream, &mut decoded) == 0;
            let copy = if ok { draw_into(decoded, 64) } else { None };
            if ok {
                GdipDisposeImage(decoded);
            }
            release(stream);
            let copy = copy?;
            self.source.insert(i, copy);
            Some(copy)
        }
    }

    /// El ícono ya reducido al tamaño de la celda, con bicúbico de calidad (una vez por tamaño).
    fn scaled(&mut self, i: usize, side: i32) -> Option<Ptr> {
        if let Some(&p) = self.scaled.get(&(i, side)) {
            return Some(p);
        }
        let src = self.source(i)?;
        let p = unsafe { draw_into(src, side)? };
        self.scaled.insert((i, side), p);
        Some(p)
    }

    /// Dibuja los caracteres especiales de una pantalla sobre el DC del búfer.
    pub fn draw(&mut self, hdc: isize, list: &[Special], cw: i32, ch: i32) {
        if list.is_empty() || !self.ready() {
            return;
        }
        unsafe {
            let mut g = null_mut();
            if GdipCreateFromHDC(hdc, &mut g) != 0 {
                return;
            }
            GdipSetSmoothingMode(g, ANTIALIAS);
            GdipSetPixelOffsetMode(g, PIXEL_OFFSET_HALF);
            for s in list {
                if let Some(i) = icon_index(s.ch) {
                    // El logo ocupa su celda y la siguiente: un cuadrado centrado.
                    let side = ((2 * cw).min(ch) as f32 * 0.94) as i32;
                    if let Some(img) = self.scaled(i, side.max(4)) {
                        let x = s.x + (2 * cw - side) / 2;
                        let y = s.y + (ch - side) / 2;
                        GdipDrawImageRectI(g, img, x, y, side, side);
                    }
                } else {
                    powerline(g, s.ch, s.x as f32, s.y as f32, cw as f32, ch as f32, argb(s.fg));
                }
            }
            GdipDeleteGraphics(g);
        }
    }
}

unsafe fn draw_into(src: Ptr, side: i32) -> Option<Ptr> {
    let mut bmp = null_mut();
    if GdipCreateBitmapFromScan0(side, side, 0, PARGB, null_mut(), &mut bmp) != 0 {
        return None;
    }
    let mut g = null_mut();
    if GdipGetImageGraphicsContext(bmp, &mut g) != 0 {
        GdipDisposeImage(bmp);
        return None;
    }
    GdipSetInterpolationMode(g, HIGH_QUALITY_BICUBIC);
    GdipSetPixelOffsetMode(g, PIXEL_OFFSET_HALF);
    GdipDrawImageRectI(g, src, 0, 0, side, side);
    GdipDeleteGraphics(g);
    Some(bmp)
}

unsafe fn release(com: Ptr) {
    // IUnknown::Release es la tercera entrada de la tabla virtual.
    let vtbl = *(com as *const *const usize);
    let f: extern "system" fn(Ptr) -> u32 = std::mem::transmute(*vtbl.add(2));
    f(com);
}

fn argb(colorref: u32) -> u32 {
    let (r, g, b) = (colorref & 0xFF, (colorref >> 8) & 0xFF, (colorref >> 16) & 0xFF);
    0xFF00_0000 | r << 16 | g << 8 | b
}

/// Separadores powerline a la medida exacta de la celda (sin huecos ni dependencia de la fuente).
unsafe fn powerline(g: Ptr, c: char, x: f32, y: f32, w: f32, h: f32, color: u32) {
    let pt = |x, y| PointF { x, y };
    let (right, left) = ([pt(x, y), pt(x + w, y + h / 2.0), pt(x, y + h)], [pt(x + w, y), pt(x, y + h / 2.0), pt(x + w, y + h)]);
    let thin = (w / 8.0).max(1.0);
    match c as u32 {
        0xE0B0 | 0xE0B2 => {
            let mut b = null_mut();
            GdipCreateSolidFill(color, &mut b);
            // medio píxel de más hacia el segmento de origen: sin costuras
            let pts = if c as u32 == 0xE0B0 {
                [pt(x - 0.5, y), pt(x + w, y + h / 2.0), pt(x - 0.5, y + h)]
            } else {
                [pt(x + w + 0.5, y), pt(x, y + h / 2.0), pt(x + w + 0.5, y + h)]
            };
            GdipFillPolygon(g, b, pts.as_ptr(), 3, 0);
            GdipDeleteBrush(b);
        }
        0xE0B1 | 0xE0B3 => {
            let mut p = null_mut();
            GdipCreatePen1(color, thin, UNIT_PIXEL, &mut p);
            let pts = if c as u32 == 0xE0B1 { right } else { left };
            GdipDrawLines(g, p, pts.as_ptr(), 3);
            GdipDeletePen(p);
        }
        0xE0B4 | 0xE0B6 => {
            let mut b = null_mut();
            GdipCreateSolidFill(color, &mut b);
            if c as u32 == 0xE0B4 {
                GdipFillPie(g, b, x - w - 0.5, y, 2.0 * w + 0.5, h, -90.0, 180.0);
            } else {
                GdipFillPie(g, b, x, y, 2.0 * w + 0.5, h, 90.0, 180.0);
            }
            GdipDeleteBrush(b);
        }
        _ => {
            let mut p = null_mut();
            GdipCreatePen1(color, thin, UNIT_PIXEL, &mut p);
            if c as u32 == 0xE0B5 {
                GdipDrawArc(g, p, x - w, y + thin / 2.0, 2.0 * w - thin / 2.0, h - thin, -90.0, 180.0);
            } else {
                GdipDrawArc(g, p, x + thin / 2.0, y + thin / 2.0, 2.0 * w - thin / 2.0, h - thin, 90.0, 180.0);
            }
            GdipDeletePen(p);
        }
    }
}
