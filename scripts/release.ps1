# Repeatable local release dry-run pipeline: lint, test, build, stage into dist/, hash, read-only smoke tests.
# Never applies tweaks, never modifies the repository root, and never needs elevation. Windows PowerShell 5.1 compatible.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if ($env:WIN_TWEAK_ALLOW_MISSING_MANIFEST -eq '1') {
    throw 'Public release requires the Windows application manifest and icon. Clear WIN_TWEAK_ALLOW_MISSING_MANIFEST before building.'
}

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    Write-Host "==> $Name" -ForegroundColor Cyan
    & $Body
    if ($LASTEXITCODE -ne 0) { throw "$Name failed (exit $LASTEXITCODE)" }
}

Invoke-Step 'cargo fmt --check' { cargo fmt --all -- --check }
Invoke-Step 'cargo clippy'      { cargo clippy --workspace --all-targets --locked -- -D warnings }
Invoke-Step 'cargo test'        { cargo test --workspace --locked }
Invoke-Step 'build GUI release binaries' { cargo build --profile release-gui --locked -p win-tweak-tool -p win-tweak-gui }
Invoke-Step 'build standalone CLI' { cargo build --release --locked -p win-tweak-cli }
Invoke-Step 'verify GUI worker panic recovery' { cargo run --profile release-gui --locked -p win-tweak-gui --features worker-panic-smoke --example worker_panic_smoke }

$distDir = Join-Path $root 'dist'
if (Test-Path $distDir) {
    Remove-Item -Recurse -Force $distDir
}
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$binaries = @('win-tweak-tool.exe', 'win-tweak-cli.exe', 'win-tweak-gui.exe')
$sumLines = @()

Write-Host '==> staging binaries and generating SHA-256 checksums in dist/' -ForegroundColor Cyan
foreach ($binName in $binaries) {
    $profileDir = if ($binName -eq 'win-tweak-cli.exe') { 'target\release' } else { 'target\release-gui' }
    $src = Join-Path $root (Join-Path $profileDir $binName)
    if (-not (Test-Path $src)) {
        throw "Expected release binary not found: $src"
    }

    $staged = Join-Path $distDir $binName
    Copy-Item -Path $src -Destination $staged -Force

    $hash = (Get-FileHash -Algorithm SHA256 -Path $staged).Hash.ToLowerInvariant()
    $line = "$hash  $binName"
    $sumLines += $line

    $shaFile = Join-Path $distDir "$binName.sha256"
    [System.IO.File]::WriteAllText($shaFile, "$line`n", $utf8NoBom)
    Write-Host "  $binName  $hash"
}

$sumsPath = Join-Path $distDir 'SHA256SUMS.txt'
[System.IO.File]::WriteAllText($sumsPath, (($sumLines -join "`n") + "`n"), $utf8NoBom)

foreach ($entry in (Get-Content -Path $sumsPath)) {
    if ($entry -notmatch '^([0-9a-f]{64})  (.+)$') {
        throw "Malformed SHA256SUMS.txt line: $entry"
    }
    $expectedHash = $Matches[1]
    $fileName = $Matches[2]
    $actualHash = (Get-FileHash -Algorithm SHA256 -Path (Join-Path $distDir $fileName)).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "Checksum mismatch for ${fileName}: expected $expectedHash, got $actualHash"
    }
}

# --- Read-only smoke tests ---
$expectedVersion = (Select-String -Path 'crates\win-tweak-tool\Cargo.toml' -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

function Invoke-Exe([string]$ExePath, [string[]]$ExeArgs) {
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $out = & $ExePath @ExeArgs 2>&1 | Out-String
        return @{ Out = $out; Code = $LASTEXITCODE }
    } finally {
        $ErrorActionPreference = $prevPref
    }
}
function Assert-Smoke([bool]$Ok, [string]$What, [string]$Detail) {
    if (-not $Ok) { throw "Smoke test failed: $What`n$Detail" }
    Write-Host "  ok  $What" -ForegroundColor Green
}

Write-Host '==> smoke tests' -ForegroundColor Cyan
foreach ($binName in @('win-tweak-tool.exe', 'win-tweak-cli.exe')) {
    $exe = Join-Path $distDir $binName
    $r = Invoke-Exe $exe @('--help')
    Assert-Smoke ($r.Code -eq 0) "$binName --help" $r.Out

    $r = Invoke-Exe $exe @('--version')
    Assert-Smoke ($r.Code -eq 0 -and $r.Out -match [regex]::Escape($expectedVersion)) "$binName --version = $expectedVersion" $r.Out

    $r = Invoke-Exe $exe @('--check', '--json')
    Assert-Smoke ($r.Code -eq 0 -and ($r.Out | ConvertFrom-Json).Success -eq $true) "$binName --check --json" $r.Out

    $r = Invoke-Exe $exe @('--hardware-diag', '--json')
    Assert-Smoke ($r.Code -eq 0) "$binName --hardware-diag --json" $r.Out

    $r = Invoke-Exe $exe @('--safe', '--plan', '--json')
    Assert-Smoke ($r.Code -eq 0 -and $r.Out -match '"ReadOnly":\s*true') "$binName --safe --plan --json is read-only" $r.Out

    $r = Invoke-Exe $exe @('--safe', '--plan', '--clean-caches', '--json')
    Assert-Smoke ($r.Code -eq 2) "$binName --plan rejects mutating action (exit 2)" $r.Out
}

$guiExe = Join-Path $distDir 'win-tweak-gui.exe'
Assert-Smoke ((Test-Path $guiExe) -and (Get-Item $guiExe).Length -gt 0) 'win-tweak-gui.exe staged and non-empty' $guiExe

& (Join-Path $PSScriptRoot 'package-portable.ps1') -BinaryPath (Join-Path $distDir 'win-tweak-tool.exe') -OutputDir $distDir

Write-Host "Release dry-run OK: $expectedVersion (staged in $distDir)" -ForegroundColor Green
