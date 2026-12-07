param([string]$Name = 'lg-screen')
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class PaneMon2Dev {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
}
"@
[PaneMon2Dev]::SetThreadDpiAwarenessContext([IntPtr](-4)) | Out-Null
[PaneMon2Dev]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$screens = [System.Windows.Forms.Screen]::AllScreens
foreach ($s in $screens) { $b = $s.Bounds; Write-Output ("{0} {1},{2} {3}x{4} primary={5}" -f $s.DeviceName, $b.X, $b.Y, $b.Width, $b.Height, $s.Primary) }
$screen = $screens[1]
$b = $screen.Bounds
$bitmap = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.CopyFromScreen($b.X, $b.Y, 0, 0, $bitmap.Size)
$path = Join-Path $PSScriptRoot ('..\screenshots\' + $Name + '.png')
$bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
$graphics.Dispose()
$bitmap.Dispose()
Write-Output ("SAVED {0}" -f $path)
