# Pane installer (portable by default).
#
# Builds/copies pane.exe and its icon assets into a self-contained folder,
# optionally creates Start Menu / Desktop shortcuts, and can register Pane as
# the current user's default handler for folders and drives.
#
# Defaults keep every build artifact inside the repository:
#   .\scripts\install_pane.ps1 -Build
#   .\scripts\install_pane.ps1 -Build -Shortcuts
#   .\scripts\install_pane.ps1 -Uninstall
#
# All registry writes are HKCU\Software\Classes and need no elevation.

param(
    [string]$InstallDir = (Join-Path (Split-Path -Parent $PSScriptRoot) ".local\install"),
    [switch]$Build,
    [switch]$Shortcuts,
    [switch]$NoDefaultManager,
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$env:CARGO_HOME = Join-Path $root ".cargo"
$env:CARGO_TARGET_DIR = Join-Path $root "target"
$tmp = Join-Path $root ".local\tmp"
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$env:TMP = $tmp
$env:TEMP = $tmp
Set-Location $root

$classes = @("Folder", "Directory", "Drive")
$startMenuLink = Join-Path ([Environment]::GetFolderPath("Programs")) "Pane.lnk"
$desktopLink = Join-Path ([Environment]::GetFolderPath("Desktop")) "Pane.lnk"

function Remove-DefaultManager {
    foreach ($class in $classes) {
        $path = "HKCU:\Software\Classes\$class\shell\open"
        if (Test-Path $path) {
            Remove-Item -LiteralPath $path -Recurse -Force
        }
    }
    Write-Output "Restored Windows File Explorer as the default handler."
}

function Register-DefaultManager([string]$exe) {
    $command = '"' + $exe + '" "%1"'
    foreach ($class in $classes) {
        $path = "HKCU:\Software\Classes\$class\shell\open\command"
        New-Item -Force -Path $path | Out-Null
        Set-Item -LiteralPath $path -Value $command
    }
    Write-Output "Registered Pane for folder, directory, and drive opens (HKCU only)."
}

if ($Uninstall) {
    Remove-DefaultManager
    foreach ($link in @($startMenuLink, $desktopLink)) {
        if (Test-Path $link) { Remove-Item -LiteralPath $link -Force }
    }
    if (Test-Path $InstallDir) {
        $resolvedRoot = (Resolve-Path $root).Path
        $resolvedInstall = (Resolve-Path $InstallDir).Path
        if ($resolvedInstall.StartsWith($resolvedRoot, [StringComparison]::OrdinalIgnoreCase)) {
            Remove-Item -LiteralPath $InstallDir -Recurse -Force
            Write-Output "Removed $InstallDir"
        } else {
            Write-Output "Left $InstallDir in place (outside the Pane workspace)."
        }
    }
    Write-Output "Uninstall complete."
    exit 0
}

$exe = Join-Path $root "target\release\pane.exe"
if ($Build -or -not (Test-Path $exe)) {
    Write-Output "Building release binary..."
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "release build failed" }
}
if (-not (Test-Path $exe)) { throw "missing $exe" }

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$installedExe = Join-Path $InstallDir "pane.exe"
Copy-Item -LiteralPath $exe -Destination $installedExe -Force

$assetTarget = Join-Path $InstallDir "assets\ico"
New-Item -ItemType Directory -Force -Path $assetTarget | Out-Null
Copy-Item -Path (Join-Path $root "assets\ico\*.ico") -Destination $assetTarget -Force
Write-Output "Installed Pane to $InstallDir"

if ($Shortcuts) {
    $shell = New-Object -ComObject WScript.Shell
    foreach ($link in @($startMenuLink, $desktopLink)) {
        $shortcut = $shell.CreateShortcut($link)
        $shortcut.TargetPath = $installedExe
        $shortcut.WorkingDirectory = $InstallDir
        $shortcut.IconLocation = "$installedExe,0"
        $shortcut.Description = "Pane - high-speed Windows file manager"
        $shortcut.Save()
    }
    Write-Output "Created Start Menu and Desktop shortcuts."
} else {
    Write-Output "Skipped shortcuts (pass -Shortcuts to create Start Menu + Desktop entries)."
}

if (-not $NoDefaultManager) {
    $answer = Read-Host "Set Pane as the default handler for folders and drives? [y/N]"
    if ($answer -match '^(y|yes)$') {
        Register-DefaultManager $installedExe
    } else {
        Write-Output "Kept the current Windows File Explorer defaults."
    }
}

Write-Output ""
Write-Output "Run: $installedExe"
Write-Output "Settings: $InstallDir\pane_settings.json (portable) or .local\pane_settings.json in the workspace"
Write-Output "Undo integration any time: .\scripts\install_pane.ps1 -Uninstall"
