param([string]$In = 'screenshots/ui-finish-settings.png')
Add-Type -AssemblyName System.Drawing
$img = [System.Drawing.Image]::FromFile((Resolve-Path $In))
Write-Output ("{0}x{1}" -f $img.Width, $img.Height)
$img.Dispose()
