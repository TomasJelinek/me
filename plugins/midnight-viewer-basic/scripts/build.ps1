param(
    [Parameter(Mandatory)][string]$SdkConfig,
    [Parameter(Mandatory)][string]$BuildRoot,
    [string]$OutputDirectory,
    [ValidateSet('debug', 'release')][string]$Profile = 'debug'
)
$ErrorActionPreference = 'Stop'
$pluginRoot = Split-Path -Parent $PSScriptRoot
# Generated output lies strictly below _build: for a path inside this plugin, or inside
# the repository that holds it in plugins/NAME, their own _build; otherwise the first
# _build of the path (a custom directory). That _build and every folder below it must
# not be a reparse point (symlink or junction); the checkout and the folders above it
# may be links, a subst drive or hidden folders such as AppData.
function Get-GeneratedOutputProblem([string]$Path) {
    $checkouts = @([IO.Path]::GetFullPath($pluginRoot).TrimEnd('\'))
    $plugins = Split-Path -Parent $checkouts[0]
    if ((Split-Path -Leaf $plugins) -eq 'plugins') { $checkouts += (Split-Path -Parent $plugins).TrimEnd('\') }
    $ancestors = @()
    $inside = $false
    for ($part = [IO.Path]::GetFullPath($Path).TrimEnd('\'); $part; $part = [IO.Path]::GetDirectoryName($part)) {
        # TrimEnd also matches a checkout at a drive root, such as a subst drive's M:\.
        if ($checkouts -contains $part.TrimEnd('\')) { $inside = $true; break }
        $ancestors += $part
    }
    $anchor = 0
    for ($index = $ancestors.Count - 1; $index -gt 0; $index--) {
        if ([IO.Path]::GetFileName($ancestors[$index]) -eq '_build') { $anchor = $index; break }
        if ($inside) { break }
    }
    if ($anchor -eq 0) { return "must be under _build: $Path" }
    foreach ($part in $ancestors[0..$anchor]) {
        $item = Get-Item -LiteralPath $part -Force -ErrorAction Ignore
        if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            return "must not traverse reparse points: $part"
        }
    }
    return $null
}
# Relative arguments follow the PowerShell location, not the process directory.
$SdkConfig = (Resolve-Path -LiteralPath $SdkConfig).Path
$BuildRoot = [IO.Path]::GetFullPath($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($BuildRoot))
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $BuildRoot 'package/midnight-viewer-basic' }
$OutputDirectory = [IO.Path]::GetFullPath($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory))
New-Item -ItemType Directory -Force $BuildRoot, $OutputDirectory | Out-Null
$nativeTarget = ((& rustc -vV | Select-String '^host: ').ToString() -replace '^host: ', '').Trim()
if ($LASTEXITCODE -ne 0) { throw 'rustc target discovery failed' }
if ($nativeTarget -match '-windows-') { $library = 'midnight_viewer_basic.dll' }
elseif ($nativeTarget -match '-linux-') { $library = 'libmidnight_viewer_basic.so' }
else { throw "Unsupported native target: $nativeTarget" }
$arguments = @('--config', $SdkConfig, 'build', '--manifest-path', (Join-Path $pluginRoot 'Cargo.toml'),
    '--target-dir', (Join-Path $BuildRoot 'target'), '--target', $nativeTarget, '--locked', '--offline')
if ($Profile -eq 'release') { $arguments += '--release' }
& cargo @arguments
if ($LASTEXITCODE -ne 0) { throw 'Plugin build failed' }
Copy-Item -LiteralPath (Join-Path $BuildRoot "target/$nativeTarget/$Profile/$library") `
    -Destination (Join-Path $OutputDirectory $library)
$manifest = Get-Content -LiteralPath (Join-Path $pluginRoot 'plugin.toml') -Raw
$manifest = $manifest -replace 'entry_library = "[^"]+"', "entry_library = `"$library`""
$manifest = $manifest -replace 'target = "[^"]+"', "target = `"$nativeTarget`""
[IO.File]::WriteAllText((Join-Path $OutputDirectory 'plugin.toml'), $manifest)
foreach ($notice in @('LICENSE', 'UNICODE-LICENSE.txt', 'README.md', 'THIRD-PARTY.md')) {
    Copy-Item -LiteralPath (Join-Path $pluginRoot $notice) -Destination $OutputDirectory
}
# Replace only notices that this script generated (they carry its marker) or that lie
# in a _build output tree, so a removed dependency's notice cannot survive a rebuild.
# The marker is never removed: an interrupted build is completed by the next one.
$notices = Join-Path $OutputDirectory 'notices'
$marker = Join-Path $notices '.midnight-generated'
$markerText = "midnight-viewer-basic notices`n"
if (Test-Path -LiteralPath $notices) {
    $pending = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
    $pending.Push([IO.DirectoryInfo]::new($notices))
    if (-not $pending.Peek().Exists -or ($pending.Peek().Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Package notices must be a directory, not a link'
    }
    while ($pending.Count -gt 0) {
        foreach ($entry in $pending.Pop().EnumerateFileSystemInfos()) {
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Package notices must not contain links: $($entry.FullName)"
            }
            if ($entry -is [IO.DirectoryInfo]) { $pending.Push($entry) }
        }
    }
    $generated = (Test-Path -LiteralPath $marker -PathType Leaf) -and [IO.File]::ReadAllText($marker) -ceq $markerText
    $underBuild = -not (Get-GeneratedOutputProblem $OutputDirectory)
    if (-not ($generated -or $underBuild)) {
        throw "Refusing to replace notices that this script did not generate: $notices"
    }
    Get-ChildItem -LiteralPath $notices -Force | Where-Object Name -cne '.midnight-generated' |
        Remove-Item -Recurse -Force
} else {
    New-Item -ItemType Directory -Path $notices | Out-Null
}
[IO.File]::WriteAllText($marker, $markerText)
Get-ChildItem -LiteralPath (Join-Path $pluginRoot 'notices') | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination $notices -Recurse -Force
}
# Restore each reviewed copy at its per-dependency package path.
$noticeCopies = Join-Path $pluginRoot 'shared-notice-files.tsv'
$noticePath = '^[a-zA-Z0-9][a-zA-Z0-9_.+-]*/[a-zA-Z0-9][a-zA-Z0-9_.+-]*$'
foreach ($line in (Get-Content -LiteralPath $noticeCopies)) {
    $target, $source, $expected = $line -split "`t"
    if ($target -notmatch $noticePath -or $source -notmatch $noticePath) {
        throw "Invalid reviewed notice copy: $target"
    }
    $source = Join-Path $notices $source
    $target = Join-Path $notices $target
    $parent = Split-Path -Parent $target
    $directory = Get-Item -LiteralPath $parent -Force -ErrorAction SilentlyContinue
    if (($directory -and ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) -or
        (Get-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue)) {
        throw "Invalid reviewed notice copy: $target"
    }
    # .NET hashing: Windows PowerShell started from pwsh inherits pwsh's module path
    # and cannot load Get-FileHash.
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try { $hash = [BitConverter]::ToString($sha256.ComputeHash([IO.File]::ReadAllBytes($source))) }
    finally { $sha256.Dispose() }
    if ($hash.Replace('-', '') -ne $expected) {
        throw "Notice checksum mismatch: $source"
    }
    [IO.Directory]::CreateDirectory($parent) | Out-Null
    [IO.File]::Copy($source, $target)
}
# Markdown names in a package are lowercase, with '-' for '_' (README.md is readme.md). A
# file that replaced an earlier build's copy keeps that copy's name, already lowercase.
foreach ($file in @(Get-ChildItem -LiteralPath $OutputDirectory -Recurse -File | Where-Object Extension -eq '.md')) {
    $name = $file.Name.ToLowerInvariant().Replace('_', '-')
    if ($name -cne $file.Name) { [IO.File]::Move($file.FullName, (Join-Path $file.DirectoryName $name)) }
}
Write-Output "Basic viewer package: $OutputDirectory"
