param(
    [int]$X = 1940,
    [int]$Y = -20,
    [int]$Width = 1050,
    [int]$Height = 1250,
    [string]$Capture = ''
)
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PanePlaceDev {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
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
[PanePlaceDev]::SetThreadDpiAwarenessContext([IntPtr](-4)) | Out-Null
[PanePlaceDev]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
Add-Type -AssemblyName System.Drawing
$proc = Get-Process -Name pane -ErrorAction SilentlyContinue | Select-Object -First 1
if ($null -eq $proc) { Write-Output 'NO PANE'; exit 1 }
$handle = [PanePlaceDev]::FindMainWindow([uint32]$proc.Id)
if ($handle -eq [IntPtr]::Zero) { Write-Output 'NO WINDOW'; exit 1 }
# Position first (even while minimized), then restore/show without jumping to
# the primary monitor, which the user may be gaming on.
[PanePlaceDev]::SetWindowPos($handle, [IntPtr]::Zero, $X, $Y, $Width, $Height, 0x0014) | Out-Null
Start-Sleep -Milliseconds 200
if ([PanePlaceDev]::IsIconic($handle)) {
    [PanePlaceDev]::ShowWindow($handle, 9) | Out-Null
} else {
    [PanePlaceDev]::ShowWindow($handle, 4) | Out-Null
}
Start-Sleep -Milliseconds 450
# Win32/winit may preserve the logical size across a monitor DPI change;
# re-apply once the window has settled on the target monitor.
[PanePlaceDev]::SetWindowPos($handle, [IntPtr]::Zero, $X, $Y, $Width, $Height, 0x0014) | Out-Null
Start-Sleep -Milliseconds 400
$rect = New-Object PanePlaceDev+RECT
[PanePlaceDev]::GetWindowRect($handle, [ref]$rect) | Out-Null
Write-Output ("RECT {0},{1} {2}x{3}" -f $rect.Left, $rect.Top, ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top))
if ($Capture -ne '') {
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    $bitmap = New-Object System.Drawing.Bitmap $w, $h
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    $ok = [PanePlaceDev]::PrintWindow($handle, $hdc, 2)
    $graphics.ReleaseHdc($hdc)
    $graphics.Dispose()
    $path = Join-Path $PSScriptRoot ('..\screenshots\' + $Capture + '.png')
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    Write-Output ("PRINT {0} SAVED {1}" -f $ok, $path)
}
