param(
    [string]$In = 'screenshots/ui-selection.png',
    [int]$X0 = 420,
    [int]$X1 = 470,
    [int]$Y0 = 100,
    [int]$Y1 = 210,
    [int]$Step = 5
)
Add-Type -AssemblyName System.Drawing
$img = [System.Drawing.Bitmap]::FromFile((Resolve-Path $In))
for ($y = $Y0; $y -le $Y1; $y += $Step) {
    $run = @()
    for ($x = $X0; $x -le $X1; $x++) {
        $c = $img.GetPixel($x, $y)
        if ($c.GetBrightness() -gt 0.13) {
            $run += ('{0}:{1:X2}{2:X2}{3:X2}' -f $x, $c.R, $c.G, $c.B)
        }
    }
    Write-Output ("y={0} {1}" -f $y, ($run -join ' '))
}
$img.Dispose()
