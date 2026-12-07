Add-Type -AssemblyName System.Drawing

$outdir = "C:\Users\Administrator\Desktop\larp\tools\coop-src\crates\coop-launcher\assets"

# 1. Create app icon (64x64) with GTA VI style - purple/gold gradient with "VI"
$iconPath = Join-Path $outdir "gta6_icon.png"
$bmp = New-Object System.Drawing.Bitmap(64, 64)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality

# Gradient background: Deep Royal Purple to Vibrant Purple
$brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
    [System.Drawing.Point]::new(0, 0),
    [System.Drawing.Point]::new(64, 64),
    [System.Drawing.Color]::FromArgb(0x5A, 0x13, 0x7E),
    [System.Drawing.Color]::FromArgb(0x7A, 0x24, 0x96)
)
$g.FillRectangle($brush, 0, 0, 64, 64)

# Draw "VI" in Acid Gold
$font = New-Object System.Drawing.Font("Arial", 32, [System.Drawing.FontStyle]::Bold)
$sf = New-Object System.Drawing.StringFormat
$sf.Alignment = [System.Drawing.StringAlignment]::Center
$sf.LineAlignment = [System.Drawing.StringAlignment]::Center
$g.DrawString("VI", $font, [System.Drawing.Brushes]::Gold, 32, 32, $sf)

$bmp.Save($iconPath, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose()
$bmp.Dispose()
Write-Host "Created: $iconPath"

# 2. Create banner image (1200x200) for header
$bannerPath = Join-Path $outdir "gta6_banner.png"
$bmp2 = New-Object System.Drawing.Bitmap(1200, 200)
$g2 = [System.Drawing.Graphics]::FromImage($bmp2)
$g2.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality

# Gradient background: Bright Lemon to Dusty Mauve-Tan to Orchid Purple
$brush2 = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
    [System.Drawing.Point]::new(0, 0),
    [System.Drawing.Point]::new(1200, 200),
    [System.Drawing.Color]::FromArgb(0xF2, 0xE2, 0x05),
    [System.Drawing.Color]::FromArgb(0x7E, 0x2C, 0x96)
)
$g2.FillRectangle($brush2, 0, 0, 1200, 200)

# Draw GTA VI text
$font2 = New-Object System.Drawing.Font("Arial Black", 48, [System.Drawing.FontStyle]::Bold)
$sf2 = New-Object System.Drawing.StringFormat
$sf2.Alignment = [System.Drawing.StringAlignment]::Center
$sf2.LineAlignment = [System.Drawing.StringAlignment]::Center
$g2.DrawString("GTA VI", $font2, [System.Drawing.Brushes]::White, 600, 100, $sf2)

$bmp2.Save($bannerPath, [System.Drawing.Imaging.ImageFormat]::Png)
$g2.Dispose()
$bmp2.Dispose()
Write-Host "Created: $bannerPath"

# 3. Create hero/background image (1200x800) - purple palm trees silhouette
$heroPath = Join-Path $outdir "gta6_hero.png"
$bmp3 = New-Object System.Drawing.Bitmap(1200, 800)
$g3 = [System.Drawing.Graphics]::FromImage($bmp3)
$g3.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality

# Gradient background
$brush3 = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
    [System.Drawing.Point]::new(0, 0),
    [System.Drawing.Point]::new(1200, 800),
    [System.Drawing.Color]::FromArgb(0x14, 0x12, 0x15),
    [System.Drawing.Color]::FromArgb(0x5A, 0x13, 0x7E)
)
$g3.FillRectangle($brush3, 0, 0, 1200, 800)

# Draw palm tree silhouettes in Vibrant Purple
$palmBrush = [System.Drawing.Brushes]::DarkViolet
for ($i = 0; $i -lt 8; $i++) {
    $x = $i * 150 + 50
    $y = 600 + ($i % 3) * 50
    $h = 300 + ($i % 2) * 100
    # Draw trunk
    $g3.FillRectangle([System.Drawing.Brushes]::Purple, $x + 40, $y, 10, $h)
    # Draw fronds (simplified)
    for ($a = 0; $a -lt 8; $a++) {
        $angle = $a * 45
        $rad = $angle * [Math]::PI / 180
        $endX = $x + 45 + [Math]::Cos($rad) * 60
        $endY = $y - [Math]::Sin($rad) * 60
        $g3.DrawLine([System.Drawing.Pens]::DarkViolet, $x + 45, $y, $endX, $endY)
    }
}

$bmp3.Save($heroPath, [System.Drawing.Imaging.ImageFormat]::Png)
$g3.Dispose()
$bmp3.Dispose()
Write-Host "Created: $heroPath"

Write-Host "`nAll assets created successfully in: $outdir"
