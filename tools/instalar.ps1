# Instala lucqa para el usuario actual, sin permisos de administrador:
#   - copia lucqa.exe y lucqa-term.exe a %LOCALAPPDATA%\Programs\lucqa
#   - añade esa carpeta al PATH del usuario (para escribir `lucqa` o `lucqa-term` en cualquier consola)
#   - crea el acceso directo "lucqa" en el menú Inicio
#
#   pwsh tools\instalar.ps1               instalar o actualizar (antes: cargo build --release)
#   pwsh .\instalar.ps1                   lo mismo desde el zip de una release, sin compilar
#   pwsh tools\instalar.ps1 -Escritorio   además, acceso directo en el escritorio
#   pwsh tools\instalar.ps1 -Quake        además, la terminal Quake (Win+º) al iniciar sesión
#   pwsh tools\desinstalar.ps1            lo quita todo
param([switch]$Escritorio, [switch]$Quake)
$ErrorActionPreference = 'Stop'

# Desde el zip de una release los .exe están junto a este script; desde el código, en target\release.
$src = if (Test-Path (Join-Path $PSScriptRoot 'lucqa-term.exe')) { $PSScriptRoot } else { Join-Path $PSScriptRoot '..\target\release' }
$dst = Join-Path $env:LOCALAPPDATA 'Programs\lucqa'
$exes = 'lucqa.exe', 'lucqa-term.exe'

foreach ($f in $exes) {
    if (-not (Test-Path (Join-Path $src $f))) { throw "Falta ${f}: compila antes con 'cargo build --release'." }
}
$abiertos = Get-Process lucqa, lucqa-term -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dst\*" }
if ($abiertos) { throw "Cierra las ventanas de lucqa instaladas antes de actualizar." }

New-Item -ItemType Directory -Force $dst | Out-Null
foreach ($f in $exes) { Copy-Item (Join-Path $src $f) $dst -Force }
Write-Host "Copiado en $dst"

# PATH del usuario, leído del registro SIN expandir: así no se estropean las entradas
# que usan %VARIABLES%. Se guarda una copia del valor anterior.
$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
$path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
if (($path -split ';') -notcontains $dst) {
    Set-Content -Path (Join-Path $dst 'path-anterior.txt') -Value $path -Encoding utf8
    $nuevo = if ($path) { $path.TrimEnd(';') + ';' + $dst } else { $dst }
    $key.SetValue('Path', $nuevo, [Microsoft.Win32.RegistryValueKind]::ExpandString)
    Write-Host "Añadido al PATH del usuario (las consolas nuevas ya lo verán)"
}
$key.Close()

# Avisar a Windows del cambio de variables, para que el Explorador y lo que se abra después lo vean.
Add-Type -Namespace Lucqa -Name Win -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, UIntPtr w, string l, uint flags, uint timeout, out UIntPtr result);
'@
$r = [UIntPtr]::Zero
[void][Lucqa.Win]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 2000, [ref]$r)

$shell = New-Object -ComObject WScript.Shell
function New-Acceso($lnkPath, $argumentos, $descripcion) {
    $l = $shell.CreateShortcut($lnkPath)
    $l.TargetPath = Join-Path $dst 'lucqa-term.exe'
    $l.Arguments = $argumentos
    $l.WorkingDirectory = $env:USERPROFILE
    $l.IconLocation = (Join-Path $dst 'lucqa-term.exe') + ',0'
    $l.Description = $descripcion
    $l.Save()
    Write-Host "Acceso directo: $lnkPath"
}
$programas = [Environment]::GetFolderPath('Programs')
New-Acceso (Join-Path $programas 'lucqa.lnk') '' 'Terminal lucqa'
if ($Escritorio) {
    New-Acceso (Join-Path ([Environment]::GetFolderPath('Desktop')) 'lucqa.lnk') '' 'Terminal lucqa'
}
if ($Quake) {
    New-Acceso (Join-Path ([Environment]::GetFolderPath('Startup')) 'lucqa-quake.lnk') '--quake' 'Terminal lucqa desplegable (Win+º)'
    Start-Process (Join-Path $dst 'lucqa-term.exe') '--quake'
}
Write-Host "Listo. Abre 'lucqa' desde el menú Inicio, o escribe lucqa-term en una consola nueva."
