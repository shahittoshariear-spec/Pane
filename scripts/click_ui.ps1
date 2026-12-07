param(
    [int]$X = 0,
    [int]$Y = 0,
    [int]$TargetX = 0,
    [int]$TargetY = 0,
    [string]$Text = '',
    [int]$Delta = -120,
    [ValidateSet('left', 'right', 'move', 'up', 'key-escape', 'drag', 'type', 'wheel')]
    [string]$Action = 'left',
    [int]$WaitMs = 500,
    [string]$OutDir = (Join-Path $PSScriptRoot '..\screenshots'),
    [string]$Capture = ''
)

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PaneClickDev {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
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
    public static void Post(int hwndInt, int x, int y, int message, int wparam) {
        IntPtr hwnd = new IntPtr(hwndInt);
        IntPtr position = (IntPtr)((y << 16) | (x & 0xFFFF));
        PostMessage(hwnd, (uint)message, (IntPtr)wparam, position);
    }
}
"@

Add-Type -AssemblyName System.Drawing
[PaneClickDev]::SetThreadDpiAwarenessContext([IntPtr](-4)) | Out-Null
[PaneClickDev]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
$proc = Get-Process -Name pane -ErrorAction SilentlyContinue | Select-Object -First 1
if ($null -eq $proc) { Write-Output 'NO PANE'; exit 1 }
$handle = [PaneClickDev]::FindMainWindow([uint32]$proc.Id)
if ($handle -eq [IntPtr]::Zero) { Write-Output 'NO WINDOW'; exit 1 }
$hwndInt = $handle.ToInt64()
$position = (($Y -band 0xFFFF) -shl 16) -bor ($X -band 0xFFFF)

switch ($Action) {
    'left' {
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0200, 0)
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0201, 1)
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0202, 0)
    }
    'right' {
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0200, 0)
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0204, 2)
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0205, 0)
    }
    'move' {
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0200, 0)
    }
    'up' {
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0202, 0)
    }
    'key-escape' {
        [PaneClickDev]::Post($hwndInt, 0, 0, 0x0100, 0x1B)
        [PaneClickDev]::Post($hwndInt, 0, 0, 0x0101, 0x1B)
    }
    'drag' {
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0200, 0)
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0201, 1)
        for ($i = 1; $i -le 12; $i++) {
            $mx = $X + [int](($TargetX - $X) * $i / 12)
            $my = $Y + [int](($TargetY - $Y) * $i / 12)
            [PaneClickDev]::Post($hwndInt, $mx, $my, 0x0200, 1)
            Start-Sleep -Milliseconds 16
        }
        [PaneClickDev]::Post($hwndInt, $TargetX, $TargetY, 0x0202, 0)
    }
    'type' {
        [PaneClickDev]::SetForegroundWindow($handle) | Out-Null
        Start-Sleep -Milliseconds 180
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0200, 0)
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0201, 1)
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0202, 0)
        Start-Sleep -Milliseconds 220
        Add-Type -AssemblyName System.Windows.Forms
        [System.Windows.Forms.SendKeys]::SendWait($Text)
    }
    'wheel' {
        [PaneClickDev]::SetForegroundWindow($handle) | Out-Null
        Start-Sleep -Milliseconds 160
        [PaneClickDev]::Post($hwndInt, $X, $Y, 0x0200, 0)
        $wheelDelta = ($Delta -band 0xFFFF) -shl 16
        [PaneClickDev]::PostMessage($handle, 0x020A, [IntPtr]$wheelDelta, [IntPtr]$position) | Out-Null
    }
}
Start-Sleep -Milliseconds $WaitMs
if ($Capture -ne '') {
    $rect = New-Object PaneClickDev+RECT
    [PaneClickDev]::GetWindowRect($handle, [ref]$rect) | Out-Null
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    $bitmap = New-Object System.Drawing.Bitmap $w, $h
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    $ok = [PaneClickDev]::PrintWindow($handle, $hdc, 2)
    $graphics.ReleaseHdc($hdc)
    $graphics.Dispose()
    $path = Join-Path $OutDir ($Capture + '.png')
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    Write-Output ("SAVED {0}" -f $path)
} else {
    Write-Output 'POSTED'
}
