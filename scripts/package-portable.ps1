# Run after building and smoke-testing the release-gui executable.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$BinaryPath,
    [Parameter(Mandatory = $true)][string]$OutputDir,
    [ValidateSet('x86_64-pc-windows-msvc')][string]$Target = 'x86_64-pc-windows-msvc'
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'file-sha256.ps1')
$root = Split-Path -Parent $PSScriptRoot
$versionMatch = Select-String -LiteralPath (Join-Path $root 'crates/win-tweak-tool/Cargo.toml') -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+)"$'
if (-not $versionMatch) { throw 'Could not determine package version.' }
$version = $versionMatch.Matches[0].Groups[1].Value

$binary = Get-Item -LiteralPath $BinaryPath
if ($binary.PSIsContainer -or $binary.Length -le 0) { throw 'Expected a non-empty release executable.' }
$source = (& git -C $root rev-parse HEAD | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or $source -notmatch '^[a-f0-9]{40}$') { throw 'Could not determine source revision.' }
& git -C $root diff --quiet HEAD --
if ($LASTEXITCODE -ne 0) { throw 'Package from a committed, clean source tree.' }

[void](New-Item -ItemType Directory -Path $OutputDir -Force)
$out = (Get-Item -LiteralPath $OutputDir).FullName
$zipName = "Win10-Tweak-Tool-$version-$Target-portable.zip"
$zip = Join-Path $out $zipName
$stage = Join-Path ([System.IO.Path]::GetTempPath()) ('WinTweakPortable-' + [guid]::NewGuid().ToString('N'))
$utf8 = New-Object System.Text.UTF8Encoding($false)

try {
    [void](New-Item -ItemType Directory -Path $stage)
    Copy-Item -LiteralPath $binary.FullName -Destination (Join-Path $stage 'win-tweak-tool.exe')
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $stage 'LICENSE')
    Copy-Item -LiteralPath (Join-Path $root 'docs/PORTABLE.md') -Destination (Join-Path $stage 'START-HERE.md')
    [System.IO.File]::WriteAllText((Join-Path $stage 'BUILD-INFO.txt'), "Version: $version`nTarget: $Target`nSource HEAD: $source`n", $utf8)
    $files = @(Get-ChildItem -LiteralPath $stage -File | ForEach-Object { $_.FullName })
    Compress-Archive -LiteralPath $files -DestinationPath $zip -Force

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
    try {
        if ($archive.Entries.Count -ne $files.Count) { throw 'Unexpected portable ZIP entries.' }
        foreach ($path in $files) {
            $entry = $archive.GetEntry([System.IO.Path]::GetFileName($path))
            if (-not $entry -or $entry.Length -ne (Get-Item -LiteralPath $path).Length) {
                throw "Missing or truncated portable ZIP entry: $path"
            }
        }
    } finally {
        $archive.Dispose()
    }

    $hash = Get-PortableFileSha256 -LiteralPath $zip
    [System.IO.File]::WriteAllText("$zip.sha256", "$hash  $zipName`n", $utf8)
    Write-Output $zip
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
