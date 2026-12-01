# Repeatable release pipeline: lint, test, build, hash, read-only smoke tests.
# Never applies tweaks and never needs elevation. Windows PowerShell 5.1 compatible.
param([switch]$CopyToRoot)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    Write-Host "==> $Name" -ForegroundColor Cyan
    & $Body
    if ($LASTEXITCODE -ne 0) { throw "$Name failed (exit $LASTEXITCODE)" }
}

Invoke-Step 'cargo fmt --check' { cargo fmt --all -- --check }
Invoke-Step 'cargo clippy'      { cargo clippy --workspace --all-targets --locked -- -D warnings }
Invoke-Step 'cargo test'        { cargo test --workspace --locked }
Invoke-Step 'cargo build'       { cargo build --release --locked -p win-tweak-tool }

$exe = Join-Path $root 'target\release\win-tweak-tool.exe'
$hash = (Get-FileHash -Algorithm SHA256 $exe).Hash
Set-Content -Path "$exe.sha256" -Value "$hash  win-tweak-tool.exe" -Encoding ascii
Write-Host "SHA-256: $hash"

# --- Read-only smoke tests ---
$expectedVersion = (Select-String -Path 'crates\win-tweak-tool\Cargo.toml' -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

function Invoke-Exe([string[]]$ExeArgs) {
    $out = & $exe @ExeArgs 2>&1 | Out-String
    return @{ Out = $out; Code = $LASTEXITCODE }
}
function Assert-Smoke([bool]$Ok, [string]$What, [string]$Detail) {
    if (-not $Ok) { throw "Smoke test failed: $What`n$Detail" }
    Write-Host "  ok  $What" -ForegroundColor Green
}

Write-Host '==> smoke tests' -ForegroundColor Cyan
$r = Invoke-Exe @('--help')
Assert-Smoke ($r.Code -eq 0) '--help' $r.Out

$r = Invoke-Exe @('--version')
Assert-Smoke ($r.Code -eq 0 -and $r.Out -match [regex]::Escape($expectedVersion)) "--version = $expectedVersion" $r.Out

$r = Invoke-Exe @('--check', '--json')
Assert-Smoke ($r.Code -eq 0 -and ($r.Out | ConvertFrom-Json).Success -eq $true) '--check --json' $r.Out

$r = Invoke-Exe @('--hardware-diag', '--json')
Assert-Smoke ($r.Code -eq 0) '--hardware-diag --json' $r.Out

$r = Invoke-Exe @('--safe', '--plan', '--json')
Assert-Smoke ($r.Code -eq 0 -and $r.Out -match '"ReadOnly":\s*true') '--safe --plan --json is read-only' $r.Out

$r = Invoke-Exe @('--safe', '--plan', '--clean-caches', '--json')
Assert-Smoke ($r.Code -eq 2) '--plan rejects mutating action (exit 2)' $r.Out

if ($CopyToRoot) {
    $dest = Join-Path $root 'win-tweak-tool.exe'
    Copy-Item $exe $dest -Force
    $destHash = (Get-FileHash -Algorithm SHA256 $dest).Hash
    if ($destHash -ne $hash) { throw "Root copy hash mismatch: $destHash" }
    Write-Host "Copied to $dest (hash verified)"
}

Write-Host "Release OK: $expectedVersion  $hash" -ForegroundColor Green
