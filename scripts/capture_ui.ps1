param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\debug\pane.exe'),
    [string]$OutDir = (Join-Path $PSScriptRoot '..\screenshots'),
    [string]$Name = 'ui',
    [double]$Scale = 0.6,
    [int]$X = 1940,
    [int]$Y = -20,
    [int]$Width = 840,
    [int]$Height = 1000,
    [int]$WaitMs = 2600
)

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PaneCaptureDev {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    public static IntPtr FindMainWindow(uint pid) {
        IntPtr best = IntPtr.Zero;
        long bestArea = 0;
        EnumWindows((hwnd, lparam) => {
            uint windowPid;
            GetWindowThreadProcessId(hwnd, out windowPid);
            if (windowPid != pid) { return true; }
            StringBuilder title = new StringBuilder(256);
            GetWindowText(hwnd, title, 256);
            if (title.ToString() != "Pane") { return true; }
            RECT rect;
            if (!GetWindowRect(hwnd, out rect)) { return true; }
            long area = (long)(rect.Right - rect.Left) * (rect.Bottom - rect.Top);
            if (area > bestArea) { bestArea = area; best = hwnd; }
            return true;
        }, IntPtr.Zero);
        return best;
    }
}
"@

[PaneCaptureDev]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
Get-Process -Name pane -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400
$env:SLINT_SCALE_FACTOR = $Scale.ToString([System.Globalization.CultureInfo]::InvariantCulture)
$stderrPath = Join-Path $OutDir 'pane-stderr.txt'
$proc = Start-Process -FilePath $Exe -ArgumentList @('--tab', $env:USERPROFILE) -WindowStyle Hidden -PassThru -RedirectStandardError $stderrPath -RedirectStandardOutput (Join-Path $OutDir 'pane-stdout.txt')
$handle = [IntPtr]::Zero
for ($i = 0; $i -lt 150; $i++) {
    Start-Sleep -Milliseconds 100
    $handle = [PaneCaptureDev]::FindMainWindow([uint32]$proc.Id)
    if ($handle -ne [IntPtr]::Zero) { break }
    if ($proc.HasExited) { Write-Output 'PROCESS EXITED'; exit 1 }
}
if ($handle -eq [IntPtr]::Zero) { Write-Output 'NO WINDOW'; exit 2 }
# Show on the LG without activating so the game on the primary keeps focus.
[PaneCaptureDev]::ShowWindow($handle, 4) | Out-Null
Start-Sleep -Milliseconds 400
[PaneCaptureDev]::SetWindowPos($handle, [IntPtr]::Zero, $X, $Y, $Width, $Height, 0x0014) | Out-Null
Start-Sleep -Milliseconds $WaitMs
$rect = New-Object PaneCaptureDev+RECT
[PaneCaptureDev]::GetWindowRect($handle, [ref]$rect) | Out-Null
$w = $rect.Right - $rect.Left
$h = $rect.Bottom - $rect.Top
$bitmap = New-Object System.Drawing.Bitmap $w, $h
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$hdc = $graphics.GetHdc()
$ok = [PaneCaptureDev]::PrintWindow($handle, $hdc, 2)
$graphics.ReleaseHdc($hdc)
$graphics.Dispose()
$path = Join-Path $OutDir ($Name + '.png')
$bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
$bitmap.Dispose()
Write-Output ("HWND {0} SIZE {1}x{2} PRINT {3} SAVED {4}" -f $handle, $w, $h, $ok, $path)
