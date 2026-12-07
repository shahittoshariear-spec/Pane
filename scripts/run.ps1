# Launch a debug build from the repo root so relative assets resolve.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\debug\pane.exe"
if (-not (Test-Path $exe)) {
    & (Join-Path $PSScriptRoot "build.ps1")
}
& $exe @args
