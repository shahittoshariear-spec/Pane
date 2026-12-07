param(
    [int]$X = 1145,
    [int]$Y = 58,
    [int]$Frames = 8,
    [int]$IntervalMs = 70,
    [string]$OutDir = (Join-Path $PSScriptRoot '..\screenshots'),
    [string]$Prefix = 'ripple-probe'
)
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PaneRippleDev {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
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
Add-Type -AssemblyName System.Drawing
[PaneRippleDev]::SetThreadDpiAwarenessContext([IntPtr](-4)) | Out-Null
[PaneRippleDev]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
$proc = Get-Process -Name pane -ErrorAction SilentlyContinue | Select-Object -First 1
if ($null -eq $proc) { Write-Output 'NO PANE'; exit 1 }
$handle = [PaneRippleDev]::FindMainWindow([uint32]$proc.Id)
if ($handle -eq [IntPtr]::Zero) { Write-Output 'NO WINDOW'; exit 1 }
$rect = New-Object PaneRippleDev+RECT
[PaneRippleDev]::GetWindowRect($handle, [ref]$rect) | Out-Null
$w = $rect.Right - $rect.Left
$h = $rect.Bottom - $rect.Top
$position = (($Y -band 0xFFFF) -shl 16) -bor ($X -band 0xFFFF)
[PaneRippleDev]::PostMessage($handle, 0x0200, [IntPtr]::Zero, [IntPtr]$position) | Out-Null
[PaneRippleDev]::PostMessage($handle, 0x0201, [IntPtr]1, [IntPtr]$position) | Out-Null
[PaneRippleDev]::PostMessage($handle, 0x0202, [IntPtr]::Zero, [IntPtr]$position) | Out-Null
for ($i = 0; $i -lt $Frames; $i++) {
    Start-Sleep -Milliseconds $IntervalMs
    $bitmap = New-Object System.Drawing.Bitmap $w, $h
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    [PaneRippleDev]::PrintWindow($handle, $hdc, 2) | Out-Null
    $graphics.ReleaseHdc($hdc)
    $graphics.Dispose()
    $path = Join-Path $OutDir ('{0}-{1}.png' -f $Prefix, $i)
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    Write-Output ("SAVED {0}" -f $path)
}
