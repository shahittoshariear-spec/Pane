# Self-contained build: cargo registry/cache and target live inside the repo.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$env:CARGO_HOME = Join-Path $root ".cargo"
$env:CARGO_TARGET_DIR = Join-Path $root "target"
$tmp = Join-Path $root ".local\tmp"
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$env:TMP = $tmp
$env:TEMP = $tmp
Set-Location $root
cargo build @args
