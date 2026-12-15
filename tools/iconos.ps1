# Regenera assets/icons/*.png (íconos del prompt) y assets/lucqa.ico (ícono de los .exe).
#  - Logos: se descargan de https://svgl.app (variante para fondo oscuro cuando existe).
#  - Propios: assets/icons-src/*.svg y assets/lucqa.svg (el gatito de la terminal).
# Se rasteriza con Edge o Chrome sin ventana: no hace falta instalar nada.
# Uso:  pwsh tools/iconos.ps1        (luego: cargo build --release)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$assets = Join-Path $root 'assets'
$out = Join-Path $assets 'icons'
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('lucqa-iconos-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $tmp, $out | Out-Null

$browser = @(
    "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe",
    "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe",
    "$env:ProgramFiles\Google\Chrome\Application\chrome.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $browser) { throw 'Hace falta Edge o Chrome para rasterizar los SVG.' }

# nombre en lucqa -> archivo en https://svgl.app/library/
$svgl = [ordered]@{
    rust = 'rust_dark'; nodejs = 'nodejs'; python = 'python'; go = 'golang_dark'; git = 'git'
    github = 'github_dark'; gitlab = 'gitlab'; docker = 'docker'; typescript = 'typescript'
    javascript = 'javascript'; deno = 'deno_dark'; bun = 'bun'; java = 'java'; csharp = 'csharp'
    php = 'php_dark'; ruby = 'ruby'; dart = 'dart'; flutter = 'flutter'; windows = 'windows'
    vite = 'vite'; react = 'react_dark'; nextjs = 'nextjs_icon_dark'; vue = 'vue'; svelte = 'svelte'
    angular = 'angular'; kotlin = 'kotlin'; swift = 'swift'; cpp = 'c-plusplus'
    powershell = 'powershell'; npm = 'npm'; pnpm = 'pnpm_dark'; yarn = 'yarn'
    html = 'html5'; css = 'css'; markdown = 'markdown-dark'; json = 'json'; sass = 'sass'; lua = 'lua'
    c = 'c'; sqlite = 'sqlite'; pdf = 'pdf'; tailwind = 'tailwindcss'; vscode = 'vscode'
}
$files = [ordered]@{}
foreach ($k in $svgl.Keys) {
    $dst = Join-Path $tmp "$k.svg"
    Invoke-WebRequest "https://svgl.app/library/$($svgl[$k]).svg" -OutFile $dst -UseBasicParsing
    $files[$k] = $dst
}
Get-ChildItem (Join-Path $assets 'icons-src') -Filter *.svg | ForEach-Object { $files[$_.BaseName] = $_.FullName }
$ox = Join-Path $assets 'lucqa.svg'   # ícono de los .exe (icons-src\lucqa.svg es el del prompt)

# Una página con todo colocado en posiciones conocidas; una sola captura y se recorta.
$cell = 80; $cols = 10; $i = 0; $pos = [ordered]@{}
$html = New-Object Text.StringBuilder
[void]$html.Append('<!DOCTYPE html><html><body style="margin:0;background:transparent">')
foreach ($k in $files.Keys) {
    $x = ($i % $cols) * $cell; $y = [math]::Floor($i / $cols) * $cell
    $pos[$k] = @($x, $y)
    [void]$html.Append("<img src='$(([uri]$files[$k]).AbsoluteUri)' style='position:absolute;left:${x}px;top:${y}px;width:64px;height:64px;object-fit:contain'>")
    $i++
}
$y0 = [math]::Ceiling($i / $cols) * $cell
$sizes = 16, 20, 24, 32, 40, 48, 64, 256; $x = 0; $icoPos = @{}
foreach ($s in $sizes) {
    [void]$html.Append("<img src='$(([uri]$ox).AbsoluteUri)' style='position:absolute;left:${x}px;top:${y0}px;width:${s}px;height:${s}px'>")
    $icoPos[$s] = @($x, $y0); $x += $s + 16
}
[void]$html.Append('</body></html>')
$page = Join-Path $tmp 'page.html'
Set-Content $page $html.ToString() -Encoding utf8
$shot = Join-Path $tmp 'shot.png'
$h = $y0 + 256 + 8
Start-Process $browser -Wait -WindowStyle Hidden -ArgumentList @(
    '--headless=new', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1',
    '--default-background-color=00000000', "--user-data-dir=$tmp\perfil",
    "--window-size=820,$h", "--screenshot=$shot", ([uri]$page).AbsoluteUri
)
if (-not (Test-Path $shot)) { throw 'El navegador no generó la captura.' }

Add-Type -AssemblyName System.Drawing
$bmp = [Drawing.Bitmap]::FromFile($shot)
function Get-Crop($x, $y, $w) {
    $bmp.Clone([Drawing.Rectangle]::new($x, $y, $w, $w), [Drawing.Imaging.PixelFormat]::Format32bppArgb)
}
foreach ($k in $pos.Keys) {
    $c = Get-Crop $pos[$k][0] $pos[$k][1] 64
    $c.Save((Join-Path $out "$k.png"), [Drawing.Imaging.ImageFormat]::Png); $c.Dispose()
}

# .ico con imágenes PNG (Windows Vista en adelante), una por tamaño.
$pngs = foreach ($s in $sizes) {
    $c = Get-Crop $icoPos[$s][0] $icoPos[$s][1] $s
    $ms = New-Object IO.MemoryStream; $c.Save($ms, [Drawing.Imaging.ImageFormat]::Png); $c.Dispose()
    , $ms.ToArray()
}
$bmp.Dispose()
$ico = New-Object IO.MemoryStream; $bw = New-Object IO.BinaryWriter($ico)
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($j = 0; $j -lt $sizes.Count; $j++) {
    $s = $sizes[$j]; $len = $pngs[$j].Length
    $bw.Write([byte]($s % 256)); $bw.Write([byte]($s % 256)); $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([uint16]1); $bw.Write([uint16]32); $bw.Write([uint32]$len); $bw.Write([uint32]$offset)
    $offset += $len
}
foreach ($p in $pngs) { $bw.Write($p) }
[IO.File]::WriteAllBytes((Join-Path $assets 'lucqa.ico'), $ico.ToArray())
Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
"{0} íconos en assets\icons y assets\lucqa.ico ({1:N0} bytes)" -f $pos.Count, (Get-Item (Join-Path $assets 'lucqa.ico')).Length
