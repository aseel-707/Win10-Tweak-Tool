# Configure Git to use the versioned repository hooks in .githooks.
# Windows PowerShell 5.1 compatible.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Write-Host '==> Configuring Git core.hooksPath to .githooks' -ForegroundColor Cyan
git config core.hooksPath .githooks
if ($LASTEXITCODE -ne 0) {
    throw "Failed to set core.hooksPath (exit $LASTEXITCODE)"
}

$configured = (git config --get core.hooksPath).Trim()
if ($LASTEXITCODE -ne 0 -or $configured -ne '.githooks') {
    throw "Unexpected core.hooksPath value: '$configured'"
}

Write-Host "Git hooks enabled: core.hooksPath = $configured" -ForegroundColor Green
