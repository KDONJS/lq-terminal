//! Sin dependencias:
//! 1. Tabla de íconos del prompt a partir de assets/icons/*.png (nombre -> PNG).
//! 2. Recurso de Windows (.res) con assets/lucqa.ico, para que los .exe lleven el gatito.
//!    El formato .res se escribe a mano: así no hace falta rc.exe ni ningún crate.
//! 3. Manifiesto: montón segmentado (menos RAM), rutas largas y UTF-8 como página ANSI.

use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=assets/icons");
    println!("cargo:rerun-if-changed=assets/lucqa.ico");

    icon_table(&root.join("assets").join("icons"), &out);

    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if let (true, Ok(ico)) = (msvc, fs::read(root.join("assets").join("lucqa.ico"))) {
        let res = out.join("lucqa.res");
        fs::write(&res, ico_to_res(&ico)).unwrap();
        // link.exe acepta archivos .res directamente como entrada.
        println!("cargo:rustc-link-arg-bins={}", res.display());
        // link.exe mezcla este manifiesto con el suyo (el de UAC) y lo incrusta.
        let manifest = out.join("lucqa.manifest");
        fs::write(&manifest, MANIFEST).unwrap();
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    }
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
      <heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>
    </windowsSettings>
  </application>
</assembly>
"#;

fn icon_table(dir: &Path, out: &Path) {
    let mut v: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "png"))
                .map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), p))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    let names: Vec<String> = v.iter().map(|(n, _)| format!("{n:?}")).collect();
    let pngs: Vec<String> = v.iter().map(|(_, p)| format!("include_bytes!({:?})", p.display().to_string())).collect();
    fs::write(out.join("icon_names.rs"), format!("pub const ICON_NAMES: &[&str] = &[{}];\n", names.join(", "))).unwrap();
    fs::write(out.join("icon_pngs.rs"), format!("pub const ICON_PNGS: &[&[u8]] = &[{}];\n", pngs.join(",\n"))).unwrap();
}

/// .ico -> .res con un RT_ICON por imagen y un RT_GROUP_ICON (id 1) que las agrupa.
fn ico_to_res(ico: &[u8]) -> Vec<u8> {
    let u16le = |o: usize| u16::from_le_bytes([ico[o], ico[o + 1]]);
    let u32le = |o: usize| u32::from_le_bytes([ico[o], ico[o + 1], ico[o + 2], ico[o + 3]]);
    let count = u16le(4) as usize;
    let mut res = Vec::new();
    entry(&mut res, 0, 0, 0, &[]); // entrada vacía obligatoria al principio
    let mut group = Vec::new();
    group.extend_from_slice(&[0, 0, 1, 0]);
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let e = 6 + 16 * i;
        let (len, off) = (u32le(e + 8) as usize, u32le(e + 12) as usize);
        let id = (i + 1) as u16;
        entry(&mut res, 3, id, 0x1010, &ico[off..off + len]);
        group.extend_from_slice(&ico[e..e + 12]); // ancho, alto, colores, reservado, planos, bits, tamaño
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(&mut res, 14, 1, 0x1030, &group);
    res
}

fn entry(res: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes()); // tamaño de la cabecera
    res.extend_from_slice(&[0xFF, 0xFF]);
    res.extend_from_slice(&kind.to_le_bytes());
    res.extend_from_slice(&[0xFF, 0xFF]);
    res.extend_from_slice(&id.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes()); // versión de datos
    res.extend_from_slice(&flags.to_le_bytes());
    res.extend_from_slice(&0u16.to_le_bytes()); // idioma neutro
    res.extend_from_slice(&0u32.to_le_bytes()); // versión
    res.extend_from_slice(&0u32.to_le_bytes()); // características
    res.extend_from_slice(data);
    while !res.len().is_multiple_of(4) {
        res.push(0);
    }
}
