Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PaneRectDev {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    public static void Dump(uint pid) {
        EnumWindows((hwnd, lparam) => {
            uint windowPid;
            GetWindowThreadProcessId(hwnd, out windowPid);
            if (windowPid != pid) { return true; }
            StringBuilder title = new StringBuilder(256);
            GetWindowText(hwnd, title, 256);
            RECT rect;
            GetWindowRect(hwnd, out rect);
            Console.WriteLine("HWND {0} visible={1} title='{2}' rect={3},{4} {5}x{6}", hwnd, IsWindowVisible(hwnd), title, rect.Left, rect.Top, rect.Right - rect.Left, rect.Bottom - rect.Top);
            return true;
        }, IntPtr.Zero);
    }
}
"@
[PaneRectDev]::SetThreadDpiAwarenessContext([IntPtr](-4)) | Out-Null
[PaneRectDev]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
$proc = Get-Process -Name pane -ErrorAction SilentlyContinue | Select-Object -First 1
if ($null -eq $proc) { Write-Output 'NO PANE'; exit 1 }
[PaneRectDev]::Dump([uint32]$proc.Id)
