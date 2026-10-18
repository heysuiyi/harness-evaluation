[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$npmPath = (Get-Command npm.cmd -ErrorAction Stop).Source
$cargoPath = (Get-Command cargo.exe -ErrorAction Stop).Source
if (-not $env:HARNESS_BIND) { $env:HARNESS_BIND = '127.0.0.1:3001' }
if (-not $env:HARNESS_DATA_DIR) { $env:HARNESS_DATA_DIR = Join-Path $projectRoot 'data' }
if (-not $env:HARNESS_STATIC_DIR) { $env:HARNESS_STATIC_DIR = Join-Path $projectRoot 'frontend/dist' }

if (-not (Test-Path -LiteralPath (Join-Path $projectRoot 'frontend/node_modules'))) {
    throw 'Frontend dependencies missing. Run: npm.cmd --prefix frontend ci'
}

$children = [System.Collections.Generic.List[System.Diagnostics.Process]]::new()
$previousLocation = Get-Location

try {
    Set-Location -LiteralPath $projectRoot
    # Both services inherit this console. No separate terminal window is created.
    $backendStart = [System.Diagnostics.ProcessStartInfo]::new()
    $backendStart.FileName = $cargoPath
    $backendStart.Arguments = 'run --manifest-path backend/Cargo.toml'
    $backendStart.WorkingDirectory = $projectRoot
    $backendStart.UseShellExecute = $false
    $backendStart.CreateNoWindow = $true
    $children.Add([System.Diagnostics.Process]::Start($backendStart))

    # npm.cmd is a batch entry point; execute it explicitly through cmd.exe.
    $frontendStart = [System.Diagnostics.ProcessStartInfo]::new()
    $frontendStart.FileName = $env:ComSpec
    $frontendStart.Arguments = '/d /s /c ""' + $npmPath + '" --prefix frontend run dev -- --host 127.0.0.1 --port 5173 --strictPort"'
    $frontendStart.WorkingDirectory = $projectRoot
    $frontendStart.UseShellExecute = $false
    $frontendStart.CreateNoWindow = $true
    $children.Add([System.Diagnostics.Process]::Start($frontendStart))

    Write-Host 'Frontend: http://127.0.0.1:5173'
    Write-Host "Backend: http://$env:HARNESS_BIND"
    Write-Host 'Press Ctrl+C to stop both services.'
    while ($true) {
        foreach ($child in $children) {
            if ($child.HasExited) {
                throw "A development service stopped (exit $($child.ExitCode))."
            }
        }
        Start-Sleep -Milliseconds 300
    }
}
finally {
    # Terminate the owned process trees, including the Node/Rust grandchildren.
    foreach ($child in $children) {
        if (-not $child.HasExited) {
            & taskkill.exe /PID $child.Id /T /F 2>$null | Out-Null
        }
        $child.Dispose()
    }
    Set-Location -LiteralPath $previousLocation
}
