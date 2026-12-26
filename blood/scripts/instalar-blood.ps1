param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\WhatfastBlood")
)

$ErrorActionPreference = "Stop"

$BloodRoot = Split-Path -Parent $PSScriptRoot
$RepoRoot = Split-Path -Parent $BloodRoot
$BuildDir = Join-Path $BloodRoot "build"

$AppExe = Join-Path $BuildDir "whatfast-blood.exe"
$BackendExe = Join-Path $BuildDir "whatfast-backend-blood.exe"
$LocalesSrc = Join-Path $BloodRoot "pkg\i18n\locales"
$IconPath = Join-Path $RepoRoot "assets\icons\icon.ico"

if (-not (Test-Path $AppExe)) { throw "Falta $AppExe (corre scripts\build-win.cmd --release all)" }
if (-not (Test-Path $BackendExe)) { throw "Falta $BackendExe (corre scripts\build-win.cmd --release all)" }

# Cerrar instancia previa de Whatfast Blood si esta abierta (no toca Whatfast Rust!)
Get-Process -Name "whatfast-blood", "whatfast-backend-blood" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$LocalesDst = Join-Path $InstallDir "locales"
New-Item -ItemType Directory -Force -Path $LocalesDst | Out-Null

Copy-Item -Force $AppExe (Join-Path $InstallDir "whatfast-blood.exe")
Copy-Item -Force $BackendExe (Join-Path $InstallDir "whatfast-backend-blood.exe")
foreach ($lang in @("en.json", "es.json", "zh.json")) {
    $src = Join-Path $LocalesSrc $lang
    if (Test-Path $src) {
        Copy-Item -Force $src (Join-Path $LocalesDst $lang)
    }
}

$InstalledExe = Join-Path $InstallDir "whatfast-blood.exe"
$WshShell = New-Object -ComObject WScript.Shell
$Shortcuts = @(
    (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Whatfast Blood.lnk"),
    (Join-Path ([Environment]::GetFolderPath("Desktop")) "Whatfast Blood.lnk")
)
foreach ($lnkPath in $Shortcuts) {
    $sc = $WshShell.CreateShortcut($lnkPath)
    $sc.TargetPath = $InstalledExe
    $sc.WorkingDirectory = $InstallDir
    $sc.Description = "Whatfast Blood (cliente nativo en Blood)"
    if (Test-Path $IconPath) {
        $sc.IconLocation = "$IconPath,0"
    }
    $sc.Save()
}

Write-Host "ok: instalado Whatfast Blood en $InstallDir"
Get-ChildItem $InstallDir -Recurse -File | Select-Object Name, Length | Format-Table -AutoSize
