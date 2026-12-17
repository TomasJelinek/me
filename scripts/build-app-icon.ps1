# Optional Windows asset maintenance; normal builds use the committed PNG and ICO.
param(
    [ValidateSet('origami-trail', 'interleave', 'charcoal', 'porcelain')]
    [string]$Variant
)

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$assets = Join-Path $project 'assets/branding'
$icoSizes = @(16, 20, 24, 32, 40, 48, 64, 128, 256)
if ($Variant) {
    $assets = Join-Path $assets "variants/$Variant"
}
$uiDir = Join-Path $assets 'ui'

function Get-FramePath([int]$Size) {
    if ($Size -eq 256) { return Join-Path $assets 'midnight-explorer.png' }
    return Join-Path $uiDir "$Size.png"
}

# Charcoal and Porcelain use their checked-in window and UI PNGs as ICO frames.
if ($Variant -notin @('charcoal', 'porcelain')) {
    Add-Type -AssemblyName System.Drawing
    [void][IO.Directory]::CreateDirectory($uiDir)
    # Fit the sides to the antialiased artwork; retain the vertical taskbar margins.
    $crop = switch ($Variant) {
        'origami-trail' { [Drawing.Rectangle]::new(68, 184, 1118, 876) }
        'interleave'    { [Drawing.Rectangle]::new(165, 169, 928, 914) }
        default         { [Drawing.Rectangle]::new(94, 169, 1067, 900) }
    }
    $source = [Drawing.Image]::FromFile((Join-Path $assets 'master.png'))
    try {
        # The About icon also uses the 72, 96 and 144px UI sizes on scaled displays.
        foreach ($size in ($icoSizes + @(72, 96, 144))) {
            $bitmap = [Drawing.Bitmap]::new($size, $size, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
            $graphics = [Drawing.Graphics]::FromImage($bitmap)
            try {
                $graphics.CompositingMode = [Drawing.Drawing2D.CompositingMode]::SourceCopy
                $graphics.CompositingQuality = [Drawing.Drawing2D.CompositingQuality]::HighQuality
                $graphics.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                $graphics.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
                $destination = [Drawing.Rectangle]::new(0, 0, $size, $size)
                $graphics.DrawImage($source, $destination, $crop, [Drawing.GraphicsUnit]::Pixel)
                $bitmap.Save((Get-FramePath $size), [Drawing.Imaging.ImageFormat]::Png)
            } finally {
                $graphics.Dispose()
                $bitmap.Dispose()
            }
        }
    } finally {
        $source.Dispose()
    }
}

$frames = [Collections.Generic.List[byte[]]]::new()
foreach ($size in $icoSizes) {
    $frames.Add([IO.File]::ReadAllBytes((Get-FramePath $size)))
}
$stream = [IO.File]::Create((Join-Path $assets 'midnight-explorer.ico'))
$writer = [IO.BinaryWriter]::new($stream)
try {
    $writer.Write([uint16]0)
    $writer.Write([uint16]1)
    $writer.Write([uint16]$icoSizes.Count)
    $offset = 6 + 16 * $icoSizes.Count
    for ($index = 0; $index -lt $icoSizes.Count; $index++) {
        $dimension = if ($icoSizes[$index] -eq 256) { 0 } else { $icoSizes[$index] }
        $writer.Write([byte]$dimension)
        $writer.Write([byte]$dimension)
        $writer.Write([uint16]0)
        $writer.Write([uint16]1)
        $writer.Write([uint16]32)
        $writer.Write([uint32]$frames[$index].Length)
        $writer.Write([uint32]$offset)
        $offset += $frames[$index].Length
    }
    foreach ($frame in $frames) { $writer.Write($frame) }
} finally {
    $writer.Dispose()
    $stream.Dispose()
}
Write-Output "Packaged multi-resolution ICO in $assets"
