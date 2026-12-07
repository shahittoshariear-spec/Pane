# Measures Pane's headless scanner and live window footprint.
# Everything (cargo cache, target, temp files) stays inside the repository.
param(
    [string]$Path = "C:\Windows\System32",
    [int]$Tabs = 1,
    [string]$Renderer = "default",
    [switch]$SkipBuild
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

if (-not $SkipBuild) {
    if ($Renderer -eq "software") {
        cargo build --release --features renderer-software
    } else {
        cargo build --release
    }
    if ($LASTEXITCODE -ne 0) { throw "release build failed" }
}

$exe = Join-Path $root "target\release\pane.exe"
if (-not (Test-Path $exe)) { throw "missing $exe" }

Write-Output "== Headless scanner =="
& $exe --bench $Path

$paths = @($Path)
if ($Tabs -gt 1) {
    $candidates = @($Path, "C:\Windows", "C:\Program Files", "$env:USERPROFILE")
    $paths = @()
    foreach ($candidate in $candidates) {
        if ($paths.Count -ge $Tabs) { break }
        if (Test-Path -LiteralPath $candidate -PathType Container) {
            $paths += $candidate
        }
    }
    while ($paths.Count -lt $Tabs) { $paths += $Path }
}

$arguments = @()
if ($Tabs -gt 1) {
    foreach ($tabPath in $paths) {
        $arguments += "--tab"
        $arguments += $tabPath
    }
} else {
    $arguments += $Path
}
if ($Renderer -ne "default") {
    $arguments += "--renderer"
    $arguments += $Renderer
}

$argumentLine = ($arguments | ForEach-Object {
    if ($_ -match '[\s"]') { '"' + $_.Replace('"', '\"') + '"' } else { $_ }
}) -join ' '

Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class PaneBench {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    public static IntPtr FindMain(uint target) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            uint pid; GetWindowThreadProcessId(h, out pid);
            if (pid != target || !IsWindowVisible(h)) { return true; }
            var cls = new StringBuilder(128);
            GetClassName(h, cls, 128);
            if (cls.ToString() != "Window Class") { return true; }
            RECT rect;
            GetWindowRect(h, out rect);
            if (rect.Right - rect.Left < 200 || rect.Bottom - rect.Top < 200) { return true; }
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
    }
}
"@

$stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
$proc = Start-Process -FilePath $exe -ArgumentList $argumentLine -PassThru -WorkingDirectory $root
$hwnd = [IntPtr]::Zero
$deadline = (Get-Date).AddSeconds(15)
while ((Get-Date) -lt $deadline) {
    $proc.Refresh()
    if ($proc.HasExited) { throw "Pane exited during startup (code $($proc.ExitCode))" }
    $hwnd = [PaneBench]::FindMain([uint32]$proc.Id)
    if ($hwnd -ne [IntPtr]::Zero) { break }
    Start-Sleep -Milliseconds 10
}
$stopwatch.Stop()
if ($hwnd -eq [IntPtr]::Zero) { throw "no Pane window appeared within 15 s" }

Start-Sleep -Milliseconds 2000
$proc.Refresh()
$earlyWs = $proc.WorkingSet64
Start-Sleep -Milliseconds 3000
$proc.Refresh()
$steadyWs = $proc.WorkingSet64
$privateBytes = $proc.PrivateMemorySize64
$perf = Get-CimInstance Win32_PerfRawData_PerfProc_Process -ErrorAction SilentlyContinue |
    Where-Object { $_.IDProcess -eq $proc.Id } |
    Select-Object -First 1
$privateWs = if ($null -ne $perf) { $perf.WorkingSetPrivate } else { 0 }

$rect = New-Object PaneBench+RECT
[PaneBench]::GetWindowRect($hwnd, [ref]$rect) | Out-Null

$explorerWs = (Get-Process explorer -ErrorAction SilentlyContinue | Measure-Object WorkingSet64 -Sum).Sum
$line = @(
    "",
    "== Live window ==",
    ("Renderer:          {0}" -f $Renderer),
    ("Tabs:              {0}" -f $Tabs),
    ("Cold launch:       {0} ms (process start -> visible window)" -f $stopwatch.ElapsedMilliseconds),
    ("Working set:       {0:N1} MB after 2 s, {1:N1} MB after 5 s" -f ($earlyWs / 1MB), ($steadyWs / 1MB)),
    ("Private WS:        {0:N1} MB (Task Manager memory)" -f ($privateWs / 1MB)),
    ("Private bytes:     {0:N1} MB" -f ($privateBytes / 1MB)),
    ("Window rect:       {0},{1} {2}x{3}" -f $rect.Left, $rect.Top, ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top)),
    ("Explorer WS:       {0:N1} MB (for reference)" -f ($explorerWs / 1MB))
)
$line | Write-Output
$line -join "`n" | Set-Content -Path (Join-Path $root "bench-results-ui.txt")

$proc.CloseMainWindow() | Out-Null
if (-not $proc.WaitForExit(5000)) {
    $proc.Kill()
    $proc.WaitForExit(3000) | Out-Null
}
