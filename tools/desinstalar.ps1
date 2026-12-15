# Quita lo que puso tools\instalar.ps1: la carpeta, la entrada del PATH y los accesos directos.
# No toca tu historial (%USERPROFILE%\.lucqa_history), tus carpetas de `z` ni tu .lucqarc.
$ErrorActionPreference = 'Stop'
$dst = Join-Path $env:LOCALAPPDATA 'Programs\lucqa'

if (Get-Process lucqa, lucqa-term -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dst\*" }) {
    throw "Cierra las ventanas de lucqa instaladas antes de desinstalar."
}

$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
$path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
$resto = ($path -split ';') | Where-Object { $_ -and $_ -ne $dst }
if (($path -split ';') -contains $dst) {
    $key.SetValue('Path', ($resto -join ';'), [Microsoft.Win32.RegistryValueKind]::ExpandString)
    Write-Host "Quitado del PATH del usuario"
}
$key.Close()

foreach ($lnk in (Join-Path ([Environment]::GetFolderPath('Programs')) 'lucqa.lnk'),
                 (Join-Path ([Environment]::GetFolderPath('Desktop')) 'lucqa.lnk'),
                 (Join-Path ([Environment]::GetFolderPath('Startup')) 'lucqa-quake.lnk')) {
    if (Test-Path $lnk) { Remove-Item $lnk; Write-Host "Borrado: $lnk" }
}
if (Test-Path $dst) { Remove-Item -Recurse -Force $dst; Write-Host "Borrado: $dst" }
Write-Host "lucqa desinstalado."
