[CmdletBinding()]
param(
    [switch]$SkipFrontendBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$npmPath = (Get-Command npm.cmd -ErrorAction Stop).Source
$cargoPath = (Get-Command cargo.exe -ErrorAction Stop).Source
if (-not $env:HARNESS_BIND) { $env:HARNESS_BIND = '127.0.0.1:3001' }
if (-not $env:HARNESS_DATA_DIR) { $env:HARNESS_DATA_DIR = Join-Path $projectRoot 'data' }
if (-not $env:HARNESS_STATIC_DIR) { $env:HARNESS_STATIC_DIR = Join-Path $projectRoot 'frontend/dist' }
$previousLocation = Get-Location

try {
    Set-Location -LiteralPath $projectRoot
    if (-not $SkipFrontendBuild) {
        & $npmPath --prefix frontend run build
        if ($LASTEXITCODE -ne 0) { throw 'Frontend build failed.' }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $projectRoot 'frontend/dist/index.html'))) {
        throw 'Frontend build missing. Run: npm.cmd --prefix frontend run build'
    }
    Write-Host "Application: http://$env:HARNESS_BIND"
    & $cargoPath run --manifest-path backend/Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw "Backend stopped (exit $LASTEXITCODE)." }
}
finally {
    Set-Location -LiteralPath $previousLocation
}
