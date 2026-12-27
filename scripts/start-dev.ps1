<#
.SYNOPSIS
Starts the PANTHEON API and frontend in two windows and prints a random API token.
.PARAMETER DbPath
SQLite file, PITHOS data directory or *.wal file. Default: E:\PITHOS\data, E:\PITHOS, then the built-in demo.
.PARAMETER PithosDemo
Creates and opens the sample PITHOS data directory. Ignored when DbPath is given.
.PARAMETER Lean
Uses less memory: one compiler job and a 1 GB Node.js heap.
#>
param([string]$DbPath, [switch]$PithosDemo, [switch]$Lean)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

foreach ($tool in 'cargo', 'node', 'npm') {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool was not found on PATH" }
}
foreach ($port in 8788, 3000) {
    if (Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction SilentlyContinue) { throw "Port $port is already in use" }
}

if (-not $DbPath -and $PithosDemo) {
    $DbPath = Join-Path $root 'data\pithos-demo'
    if (-not (Test-Path $DbPath)) {
        python (Join-Path $PSScriptRoot 'create_pithos_demo.py')
        if ($LASTEXITCODE -ne 0) { throw 'Could not create the PITHOS demo (Python 3 is required)' }
    }
}
if (-not $DbPath) {
    $DbPath = 'E:\PITHOS\data', 'E:\PITHOS' | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $DbPath) {
    $DbPath = Join-Path $root 'data\pantheon-demo.db'
    if (-not (Test-Path $DbPath)) {
        python (Join-Path $PSScriptRoot 'create_demo.py')
        if ($LASTEXITCODE -ne 0) { throw 'Could not create the demo database (Python 3 is required)' }
    }
}
$DbPath = (Resolve-Path $DbPath).ProviderPath

$frontend = Join-Path $root 'frontend'
if (-not (Test-Path (Join-Path $frontend 'node_modules\.bin\next.cmd'))) {
    Push-Location $frontend
    try { npm install; if ($LASTEXITCODE -ne 0) { throw 'npm install failed' } } finally { Pop-Location }
}

$bytes = New-Object byte[] 24
$random = [Security.Cryptography.RandomNumberGenerator]::Create()
$random.GetBytes($bytes)
$random.Dispose()
$token = -join ($bytes | ForEach-Object { $_.ToString('x2') })

# The new windows inherit these variables; the caller's own values are restored afterwards.
$variables = @{ PANTHEON_DB_PATH = $DbPath; PANTHEON_API_TOKEN = $token; PANTHEON_UI_ORIGIN = 'http://localhost:3000'; PANTHEON_API_BIND = '127.0.0.1:8788' }
if ($Lean) { $variables.CARGO_BUILD_JOBS = '1'; $variables.NODE_OPTIONS = '--max-old-space-size=1024' }
$previous = @{}
$shell = (Get-Process -Id $PID).Path
try {
    foreach ($name in $variables.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name)
        [Environment]::SetEnvironmentVariable($name, $variables[$name])
    }
    Start-Process $shell -WorkingDirectory (Join-Path $root 'backend') -ArgumentList '-NoExit', '-NoProfile', '-Command', 'cargo run'
    # 127.0.0.1 instead of localhost: Node may bind localhost to ::1 only, which some VPNs and firewalls block.
    Start-Process $shell -WorkingDirectory $frontend -ArgumentList '-NoExit', '-NoProfile', '-Command', 'npx next dev -H 127.0.0.1 -p 3000'
} finally {
    foreach ($name in $previous.Keys) { [Environment]::SetEnvironmentVariable($name, $previous[$name]) }
}

Write-Host "Database: $DbPath"
Write-Host 'UI:       http://localhost:3000'
Write-Host 'API:      http://127.0.0.1:8788'
Write-Host "Token:    $token"
