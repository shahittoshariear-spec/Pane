Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class PaneScreensDpi {
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
}
"@
[PaneScreensDpi]::SetThreadDpiAwarenessContext([IntPtr](-4)) | Out-Null
Add-Type -AssemblyName System.Windows.Forms
$screens = [System.Windows.Forms.Screen]::AllScreens
Write-Output ("COUNT {0}" -f $screens.Count)
foreach ($screen in $screens) {
    $bounds = $screen.Bounds
    Write-Output ("{0} primary={1} {2},{3} {4}x{5}" -f $screen.DeviceName, $screen.Primary, $bounds.X, $bounds.Y, $bounds.Width, $bounds.Height)
}
