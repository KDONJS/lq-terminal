//! Temas del prompt. Todo se calcula leyendo unos pocos archivos (sin lanzar git ni
//! nada): microsegundos.
//!
//! "estelar" (por defecto), al estilo de Starship: texto con color, sin fondos.
//!
//!   🐱  lucqa\src on  main is 📦 v0.1.0 via 🦀 rust took 3.2s
//!   ❯
//!
//! "tundra": segmentos powerline al estilo Oh My Posh, con la paleta del buey almizclero.
//!
//!   ◖🐱 ▶ 🏠 ~  proyectos  lucqa ▶ 🐙 main ▶ 🦀 lucqa 0.1.0 ▶ ⏱ 3.2s ▶ × 1 ◗
//!   ❯

use crate::glyphs;
use crate::prompt::{git_info, repo_root, short_cwd, GitHost};
use crate::term::sgr;
use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

type Rgb = (u8, u8, u8);

const OX: (Rgb, Rgb) = ((0x3b, 0x2a, 0x20), (0xf1, 0xe5, 0xcc));
const PATH: (Rgb, Rgb) = ((0x1f, 0x4e, 0x6b), (0xe6, 0xf2, 0xf8));
const PATH_DIM: Rgb = (0x9c, 0xc3, 0xd8);
const GIT: (Rgb, Rgb) = ((0x2f, 0x6b, 0x4f), (0xea, 0xf5, 0xee));
const PROJECT: (Rgb, Rgb) = ((0x45, 0x38, 0x6b), (0xef, 0xea, 0xff));
const PROJECT_DIM: Rgb = (0xc9, 0xbf, 0xef);
const TIME: (Rgb, Rgb) = ((0x7a, 0x5a, 0x1e), (0xff, 0xf4, 0xd6));
const ERROR: (Rgb, Rgb) = ((0x8c, 0x2f, 0x39), (0xff, 0xe9, 0xec));
const ARROW_OK: Rgb = (0xe8, 0xd8, 0xb8);
const ARROW_ERR: Rgb = (0xff, 0x6b, 0x7a);

#[derive(PartialEq, Clone, Copy)]
enum Icons {
    Color, // logos de svgl dibujados por lucqa-term
    Nerd,  // glifos de una Nerd Font
    Emoji, // como Starship por defecto (Windows Terminal los pinta en color)
    None,
}

struct Caps {
    icons: Icons,
    powerline: bool, // la fuente trae los separadores powerline y ❯
}

/// `emoji`: si en Windows Terminal (sin lucqa-term) se usan emoji en lugar de nada.
fn caps(emoji: bool) -> Caps {
    let in_term = env::var_os("LUCQA_TERM").is_some();
    let in_wt = env::var_os("WT_SESSION").is_some();
    let icons = match env::var("LUCQA_ICONS").unwrap_or_default().to_ascii_lowercase().as_str() {
        "color" => Icons::Color,
        "nerd" => Icons::Nerd,
        "emoji" => Icons::Emoji,
        "none" | "no" | "0" => Icons::None,
        _ if in_term => Icons::Color,
        _ if in_wt && emoji => Icons::Emoji,
        _ => Icons::None,
    };
    // Windows Terminal (Cascadia) y las Nerd Fonts traen los separadores powerline.
    let powerline = match env::var("LUCQA_POWERLINE").as_deref() {
        Ok("0") => false,
        Ok(_) => true,
        Err(_) => in_term || in_wt || matches!(icons, Icons::Nerd | Icons::Color),
    };
    Caps { icons, powerline }
}

pub fn render(theme: &str, last: i32, took: Option<Duration>, fresh: bool) -> String {
    match theme {
        "tundra" | "powerline" => tundra(last, took),
        _ => estelar(last, took, fresh),
    }
}

struct Seg {
    bg: Rgb,
    fg: Rgb,
    text: String,
}

fn fg(c: Rgb) -> String {
    format!("\x1b[38;2;{};{};{}m", c.0, c.1, c.2)
}

fn bg(c: Rgb) -> String {
    format!("\x1b[48;2;{};{};{}m", c.0, c.1, c.2)
}

/// Ícono seguido del espacio que ocupa la segunda mitad del dibujo y uno de aire.
fn icon(caps: &Caps, name: &str) -> String {
    match caps.icons {
        Icons::Color => glyphs::icon(name).map(|c| format!("{c}  ")).unwrap_or_default(),
        Icons::Nerd => nerd(name).map(|c| format!("{c} ")).unwrap_or_default(),
        Icons::Emoji => emoji(name).map(|c| format!("{c} ")).unwrap_or_default(),
        Icons::None => String::new(),
    }
}

/// Los emoji que usa Starship por defecto (solo los de ancho 2 seguro).
fn emoji(name: &str) -> Option<char> {
    Some(match name {
        "lucqa" => '🐱',
        "rust" => '🦀',
        "python" => '🐍',
        "go" => '🐹',
        "docker" => '🐳',
        "package" => '📦',
        "ruby" => '💎',
        "php" => '🐘',
        "swift" => '🐦',
        "dart" | "flutter" => '🎯',
        "deno" => '🦕',
        "bun" => '🥟',
        _ => return None,
    })
}

fn nerd(name: &str) -> Option<char> {
    Some(match name {
        "lucqa" => '\u{e795}',
        "package" => '\u{f487}',
        "folder" => '\u{f07b}',
        "home" => '\u{f015}',
        "clock" => '\u{f017}',
        "rust" => '\u{e7a8}',
        "nodejs" | "npm" | "pnpm" | "yarn" | "bun" | "vite" | "nextjs" | "vue" | "svelte" | "angular" | "deno" => '\u{e718}',
        "react" => '\u{e7ba}',
        "python" => '\u{e73c}',
        "go" => '\u{e627}',
        "git" => '\u{e702}',
        "github" => '\u{f09b}',
        "gitlab" => '\u{f296}',
        "docker" => '\u{f308}',
        "typescript" => '\u{e628}',
        "javascript" => '\u{e74e}',
        "java" | "kotlin" => '\u{e738}',
        "csharp" => '\u{e77f}',
        "php" => '\u{e73d}',
        "ruby" => '\u{e739}',
        "dart" | "flutter" => '\u{e798}',
        "windows" | "powershell" => '\u{f17a}',
        "file" => '\u{f15b}',
        "text" | "markdown" => '\u{f15c}',
        "image" => '\u{f1c5}',
        "archive" => '\u{f1c6}',
        "media" => '\u{f1c8}',
        "pdf" => '\u{f1c1}',
        "config" => '\u{f013}',
        "lock" => '\u{f023}',
        "json" => '\u{e60b}',
        "html" => '\u{e736}',
        "css" | "sass" | "tailwind" => '\u{e749}',
        "c" | "cpp" => '\u{e61e}',
        "lua" => '\u{e620}',
        "sqlite" => '\u{f1c0}',
        "vscode" => '\u{e70c}',
        "swift" => '\u{e755}',
        _ => return None,
    })
}

// ---------------------------------------------------------------- ls y tree

/// Íconos por tipo de archivo para `ls` y `tree`: logos en lucqa-term, glifos si se usa
/// una Nerd Font (LUCQA_ICONS=nerd). Los emoji no: en una lista larga molestan.
pub struct FileIcons(Icons);

impl FileIcons {
    pub fn new() -> Option<FileIcons> {
        match caps(false).icons {
            i @ (Icons::Color | Icons::Nerd) => Some(FileIcons(i)),
            _ => None,
        }
    }

    /// Ícono y espacio, listo para ir delante del nombre (3 columnas con logos, 2 con glifos).
    pub fn get(&self, name: &str, dir: bool) -> String {
        let kind = file_kind(name, dir);
        let caps = Caps { icons: self.0, powerline: false };
        let s = icon(&caps, kind);
        if s.is_empty() {
            icon(&caps, if dir { "folder" } else { "file" })
        } else {
            s
        }
    }
}

/// Qué ícono le toca a un nombre de archivo o carpeta.
pub fn file_kind(name: &str, dir: bool) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if dir {
        return match lower.as_str() {
            ".git" => "git",
            ".github" => "github",
            ".gitlab" => "gitlab",
            ".vscode" => "vscode",
            "node_modules" => "nodejs",
            _ => "folder",
        };
    }
    let by_name = match lower.as_str() {
        "cargo.toml" => "rust",
        "package.json" => "npm",
        "dockerfile" | ".dockerignore" | "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml" => "docker",
        "go.mod" | "go.sum" => "go",
        "deno.json" | "deno.jsonc" | "deno.lock" => "deno",
        "bun.lockb" | "bun.lock" | "bunfig.toml" => "bun",
        "pnpm-lock.yaml" | "pnpm-workspace.yaml" => "pnpm",
        "yarn.lock" | ".yarnrc" | ".yarnrc.yml" => "yarn",
        "pubspec.yaml" | "pubspec.lock" => "flutter",
        "gemfile" | "gemfile.lock" | "rakefile" => "ruby",
        "composer.json" | "composer.lock" => "php",
        "package.swift" => "swift",
        "cmakelists.txt" | "makefile" => "cpp",
        ".gitignore" | ".gitattributes" | ".gitmodules" => "git",
        "angular.json" => "angular",
        "license" | "licence" | "license.txt" | "readme" | "authors" => "text",
        _ if lower.starts_with("tailwind.config") => "tailwind",
        _ if lower.starts_with("vite.config") => "vite",
        _ if lower.starts_with("next.config") => "nextjs",
        _ if lower.starts_with("svelte.config") => "svelte",
        _ if lower.starts_with(".env") => "config",
        _ => "",
    };
    if !by_name.is_empty() {
        return by_name;
    }
    let ext = lower.rsplit_once('.').map_or("", |x| x.1);
    match ext {
        "rs" => "rust",
        "py" | "pyw" | "pyi" | "ipynb" => "python",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "jsx" | "tsx" => "react",
        "go" => "go",
        "java" | "jar" | "class" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "dart" => "dart",
        "php" => "php",
        "rb" | "erb" | "gemspec" => "ruby",
        "cs" | "csproj" | "sln" | "fs" | "fsproj" => "csharp",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "vue" => "vue",
        "svelte" => "svelte",
        "lua" => "lua",
        "ps1" | "psm1" | "psd1" => "powershell",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" | "sass" | "less" => "sass",
        "md" | "markdown" | "mdx" => "markdown",
        "json" | "jsonc" | "json5" => "json",
        "db" | "sqlite" | "sqlite3" | "sql" => "sqlite",
        "pdf" => "pdf",
        "exe" | "msi" | "bat" | "cmd" | "com" | "dll" | "lnk" | "sys" => "windows",
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico" | "svg" | "webp" | "avif" | "tif" | "tiff" | "psd" => "image",
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" | "iso" => "archive",
        "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "config" | "xml" | "properties" | "editorconfig" | "reg" => "config",
        "lock" => "lock",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" => "media",
        "txt" | "log" | "rtf" | "doc" | "docx" | "csv" | "tsv" | "odt" => "text",
        _ => "file",
    }
}

// ---------------------------------------------------------------- estelar

/// Al estilo de Starship: una línea de módulos con color unidos por "on", "is", "via" y
/// "took", y debajo el carácter ❯ (verde si todo fue bien, rojo si falló). Una línea en
/// blanco separa cada orden de la anterior. Los emoji de Starship son aquí logos de svgl.
fn estelar(last: i32, took: Option<Duration>, fresh: bool) -> String {
    let caps = caps(true);
    let paint = |code: &str, s: &str| sgr(code, s, true);
    let mut out = String::new();
    if !fresh {
        out.push('\n');
    }
    out += &icon(&caps, "lucqa");
    out += &paint("1;36", &starship_dir());
    if let Some((branch, host)) = git_info() {
        let logo = match host {
            GitHost::GitHub => "github",
            GitHost::GitLab => "gitlab",
            GitHost::Other => "git",
        };
        out += &format!(" on {}{}", icon(&caps, logo), paint("1;35", &branch));
    }
    if let Some(p) = project() {
        if let Some(v) = &p.version {
            let v = if v.starts_with(|c: char| c.is_ascii_digit()) { format!("v{v}") } else { v.clone() };
            out += &format!(" is {}{}", icon(&caps, "package"), paint("1;38;5;208", &v));
        }
        let (label, color) = language(p.icon);
        out += &format!(" via {}{}", icon(&caps, p.icon), paint(color, label));
        for extra in p.extras {
            let (label, color) = language(extra);
            out += &format!(" via {}{}", icon(&caps, extra), paint(color, label));
        }
    }
    if let Some(d) = took.filter(|d| d.as_secs_f64() >= 2.0) {
        out += &format!(" took {}", paint("1;33", &human(d)));
    }
    if last != 0 {
        out += &format!(" {}", paint("1;31", &format!("× {last}")));
    }
    let arrow = if caps.powerline { "❯" } else { ">" };
    out += &format!("\n{} ", paint(if last == 0 { "1;32" } else { "1;31" }, arrow));
    out
}

/// Como el módulo `directory` de Starship: dentro de un repo, la ruta empieza en la carpeta
/// del repo; fuera, en ~. Como mucho las 3 últimas carpetas.
fn starship_dir() -> String {
    let cwd = env::current_dir().unwrap_or_default();
    let shown = match repo_root().and_then(|root| {
        let rel = cwd.strip_prefix(&root).ok()?.to_path_buf();
        Some(Path::new(root.file_name()?).join(rel).display().to_string())
    }) {
        Some(s) => s.trim_end_matches(std::path::MAIN_SEPARATOR).to_string(),
        None => short_cwd(),
    };
    let parts: Vec<&str> = shown.split(std::path::MAIN_SEPARATOR).filter(|s| !s.is_empty()).collect();
    if parts.len() > 3 {
        format!("…{}{}", std::path::MAIN_SEPARATOR, parts[parts.len() - 3..].join(std::path::MAIN_SEPARATOR_STR))
    } else {
        shown
    }
}

/// Nombre y color de cada lenguaje, como los módulos de Starship.
fn language(key: &str) -> (&'static str, &'static str) {
    match key {
        "rust" => ("rust", "1;31"),
        "nodejs" => ("node", "1;32"),
        "bun" => ("bun", "1;31"),
        "deno" => ("deno", "1;32"),
        "nextjs" => ("next", "1;37"),
        "react" => ("react", "1;36"),
        "vue" => ("vue", "1;32"),
        "svelte" => ("svelte", "1;38;5;202"),
        "angular" => ("angular", "1;31"),
        "vite" => ("vite", "1;35"),
        "typescript" => ("typescript", "1;34"),
        "python" => ("python", "1;33"),
        "go" => ("go", "1;36"),
        "dart" => ("dart", "1;34"),
        "flutter" => ("flutter", "1;34"),
        "kotlin" => ("kotlin", "1;34"),
        "java" => ("java", "1;31"),
        "csharp" => (".net", "1;34"),
        "php" => ("php", "1;38;5;147"),
        "ruby" => ("ruby", "1;31"),
        "swift" => ("swift", "1;38;5;202"),
        "cpp" => ("c++", "1;34"),
        "docker" => ("docker", "1;34"),
        _ => ("", "0"),
    }
}

// ---------------------------------------------------------------- tundra

fn tundra(last: i32, took: Option<Duration>) -> String {
    let caps = caps(false);
    let mut segs = vec![Seg {
        bg: OX.0,
        fg: OX.1,
        text: match caps.icons {
            Icons::None => "lucqa".into(),
            _ => icon(&caps, "lucqa").trim_end().to_string() + " ",
        },
    }];
    segs.push(path_seg(&caps));
    if let Some((branch, host)) = git_info() {
        let name = match host {
            GitHost::GitHub => "github",
            GitHost::GitLab => "gitlab",
            GitHost::Other => "git",
        };
        segs.push(Seg { bg: GIT.0, fg: GIT.1, text: format!("{}{branch}", icon(&caps, name)) });
    }
    if let Some(p) = project() {
        let mut t = format!("{}{}", icon(&caps, p.icon), p.name);
        if let Some(v) = p.version {
            t += &format!(" {}{v}{}", fg(PROJECT_DIM), fg(PROJECT.1));
        }
        for extra in p.extras {
            t += &format!(" {}", icon(&caps, extra).trim_end());
        }
        segs.push(Seg { bg: PROJECT.0, fg: PROJECT.1, text: t.trim_end().to_string() });
    }
    if let Some(d) = took.filter(|d| d.as_secs_f64() >= 2.0) {
        segs.push(Seg { bg: TIME.0, fg: TIME.1, text: format!("{}{}", icon(&caps, "clock"), human(d)) });
    }
    if last != 0 {
        segs.push(Seg { bg: ERROR.0, fg: ERROR.1, text: format!("× {last}") });
    }

    let mut out = String::new();
    if caps.powerline {
        out += &format!("{}\u{e0b6}", fg(segs[0].bg));
    }
    for (i, s) in segs.iter().enumerate() {
        out += &format!("{}{} {} ", bg(s.bg), fg(s.fg), s.text);
        if caps.powerline {
            match segs.get(i + 1) {
                Some(n) => out += &format!("{}{}\u{e0b0}", bg(n.bg), fg(s.bg)),
                None => out += &format!("\x1b[49m{}\u{e0b4}", fg(s.bg)),
            }
        }
    }
    let arrow = if caps.powerline { '❯' } else { '>' };
    let color = if last == 0 { ARROW_OK } else { ARROW_ERR };
    out += &format!("\x1b[0m\n{}\x1b[1m{arrow}\x1b[0m ", fg(color));
    out
}

/// Ruta como en el estilo "agnoster" de Oh My Posh: ícono de casa o carpeta, carpetas
/// separadas por  y la última resaltada. Si es muy larga, se acorta por el medio.
fn path_seg(caps: &Caps) -> Seg {
    let cwd = short_cwd();
    let (lead, rest) = match cwd.strip_prefix('~') {
        Some(r) => ("home", r.trim_start_matches(std::path::MAIN_SEPARATOR).to_string()),
        None => ("folder", cwd.clone()),
    };
    let mut parts: Vec<String> = rest.split(std::path::MAIN_SEPARATOR).filter(|s| !s.is_empty()).map(String::from).collect();
    if lead == "home" {
        parts.insert(0, "~".into());
    }
    if parts.len() > 5 {
        let tail = parts.split_off(parts.len() - 3);
        parts.truncate(1);
        parts.push("…".into());
        parts.extend(tail);
    }
    let sep = if caps.powerline { " \u{e0b1} " } else { " › " };
    let n = parts.len();
    let mut text = icon(caps, lead);
    for (i, p) in parts.iter().enumerate() {
        if i + 1 == n {
            text += &format!("{}\x1b[1m{p}\x1b[22m", fg(PATH.1));
        } else {
            text += &format!("{}{p}{sep}", fg(PATH_DIM));
        }
    }
    Seg { bg: PATH.0, fg: PATH.1, text }
}

fn human(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 60.0 {
        format!("{s:.1}s")
    } else if s < 3600.0 {
        format!("{}m {:02}s", s as u64 / 60, s as u64 % 60)
    } else {
        format!("{}h {:02}m", s as u64 / 3600, s as u64 % 3600 / 60)
    }
}

// ---------------------------------------------------------------- proyecto

struct Project {
    icon: &'static str,
    name: String,
    version: Option<String>,
    extras: Vec<&'static str>,
}

/// Busca el proyecto subiendo desde la carpeta actual (hasta la raíz del repo o 6 niveles).
fn project() -> Option<Project> {
    let mut d = env::current_dir().ok()?;
    let home = PathBuf::from(crate::parse::home());
    for _ in 0..6 {
        if d == home {
            return None;
        }
        if let Some(p) = detect(&d) {
            return Some(p);
        }
        if d.join(".git").exists() || !d.pop() {
            return None;
        }
    }
    None
}

fn detect(d: &Path) -> Option<Project> {
    let has = |f: &str| d.join(f).exists();
    let read = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
    let dir_name = || d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut extras = Vec::new();
    if has("Dockerfile") || has("compose.yaml") || has("docker-compose.yml") || has("compose.yml") {
        extras.push("docker");
    }
    let mk = |icon, name: Option<String>, version: Option<String>, extras| {
        Some(Project { icon, name: name.filter(|n| !n.is_empty()).unwrap_or_else(dir_name), version, extras })
    };

    if has("Cargo.toml") {
        let t = read("Cargo.toml");
        return mk("rust", toml_key(&t, "package", "name"), toml_key(&t, "package", "version"), extras);
    }
    if has("deno.json") || has("deno.jsonc") {
        let t = read("deno.json");
        return mk("deno", json_key(&t, "name"), json_key(&t, "version"), extras);
    }
    if has("package.json") {
        let t = read("package.json");
        let dep = |n: &str| t.contains(&format!("\"{n}\""));
        let any = |fs: &[&str]| fs.iter().any(|f| has(f));
        let icon = if any(&["bun.lockb", "bun.lock"]) {
            "bun"
        } else if any(&["next.config.js", "next.config.mjs", "next.config.ts"]) {
            "nextjs"
        } else if has("angular.json") {
            "angular"
        } else if any(&["svelte.config.js", "svelte.config.ts"]) {
            "svelte"
        } else if dep("vue") {
            "vue"
        } else if dep("react") {
            "react"
        } else if any(&["vite.config.js", "vite.config.ts", "vite.config.mjs"]) {
            "vite"
        } else if has("tsconfig.json") {
            "typescript"
        } else {
            "nodejs"
        };
        return mk(icon, json_key(&t, "name"), json_key(&t, "version"), extras);
    }
    if has("pyproject.toml") || has("requirements.txt") || has("setup.py") {
        let t = read("pyproject.toml");
        let name = toml_key(&t, "project", "name").or_else(|| toml_key(&t, "tool.poetry", "name"));
        let ver = toml_key(&t, "project", "version").or_else(|| toml_key(&t, "tool.poetry", "version"));
        return mk("python", name, ver, extras);
    }
    if has("go.mod") {
        let t = read("go.mod");
        let module = t.lines().find_map(|l| l.strip_prefix("module ")).map(|m| m.trim().rsplit('/').next().unwrap_or("").to_string());
        let go = t.lines().find_map(|l| l.strip_prefix("go ")).map(|v| format!("go{}", v.trim()));
        return mk("go", module, go, extras);
    }
    if has("pubspec.yaml") {
        let t = read("pubspec.yaml");
        let icon = if t.contains("flutter:") { "flutter" } else { "dart" };
        return mk(icon, yaml_key(&t, "name"), yaml_key(&t, "version"), extras);
    }
    if has("build.gradle.kts") {
        return mk("kotlin", None, None, extras);
    }
    if has("pom.xml") || has("build.gradle") {
        return mk("java", None, None, extras);
    }
    if let Some(proj) = first_with_ext(d, &["csproj", "sln", "fsproj"]) {
        return mk("csharp", Some(proj), None, extras);
    }
    if has("composer.json") {
        let t = read("composer.json");
        return mk("php", json_key(&t, "name"), json_key(&t, "version"), extras);
    }
    if has("Gemfile") {
        return mk("ruby", None, None, extras);
    }
    if has("Package.swift") {
        return mk("swift", None, None, extras);
    }
    if has("CMakeLists.txt") {
        return mk("cpp", None, None, extras);
    }
    if !extras.is_empty() {
        return mk("docker", None, None, Vec::new());
    }
    None
}

fn first_with_ext(d: &Path, exts: &[&str]) -> Option<String> {
    std::fs::read_dir(d).ok()?.flatten().find_map(|e| {
        let p = e.path();
        let ext = p.extension()?.to_string_lossy().to_lowercase();
        exts.contains(&ext.as_str()).then(|| p.file_stem().unwrap().to_string_lossy().into_owned())
    })
}

/// `clave = "valor"` dentro de la sección [tabla] de un TOML (lo justo para Cargo/pyproject).
fn toml_key(t: &str, table: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for l in t.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            inside = l.trim_matches(['[', ']']).trim() == table;
            continue;
        }
        if inside {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim() == key {
                    let v = v.trim();
                    return v.strip_prefix('"').and_then(|v| v.split('"').next()).map(String::from);
                }
            }
        }
    }
    None
}

/// Primer `"clave": "valor"` de un JSON (name/version están arriba en package.json).
fn json_key(t: &str, key: &str) -> Option<String> {
    let i = t.find(&format!("\"{key}\""))?;
    let rest = t[i + key.len() + 2..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest.split('"').next()?.to_string())
}

fn yaml_key(t: &str, key: &str) -> Option<String> {
    t.lines().find_map(|l| l.strip_prefix(&format!("{key}:"))).map(|v| v.trim().trim_matches(['"', '\'']).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests() {
        let cargo = "[package]\nname = \"lucqa\"\nversion = \"0.1.0\"\n[dependencies]\nname = \"x\"\n";
        assert_eq!(toml_key(cargo, "package", "name").as_deref(), Some("lucqa"));
        assert_eq!(toml_key(cargo, "package", "version").as_deref(), Some("0.1.0"));
        let pkg = "{\n  \"name\": \"web\",\n  \"version\" : \"2.3.4\"\n}";
        assert_eq!(json_key(pkg, "name").as_deref(), Some("web"));
        assert_eq!(json_key(pkg, "version").as_deref(), Some("2.3.4"));
        assert_eq!(human(Duration::from_millis(3200)), "3.2s");
        assert_eq!(human(Duration::from_secs(65)), "1m 05s");
    }
}
