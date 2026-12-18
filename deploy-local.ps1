$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$rel = Join-Path $root 'target\release'
$dst = Join-Path $env:LOCALAPPDATA 'Programs\TerraStudio'

$running = Get-Process -Name 'TerraStudio' -ErrorAction SilentlyContinue
if ($running) {
    Write-Host "TerraStudio.exe is currently running (PID: $($running.Id -join ', ')). Close it before deploying." -ForegroundColor Yellow
    exit 1
}

if (-not (Test-Path $dst)) {
    New-Item -ItemType Directory -Path $dst -Force | Out-Null
}

foreach ($bin in @('TerraStudio.exe', 'TerraMCP.exe')) {
    $src = Join-Path $rel $bin
    if (-not (Test-Path $src)) {
        throw "Missing release binary: $src. Run 'cargo build --release --locked' first."
    }
    Copy-Item -Path $src -Destination (Join-Path $dst $bin) -Force
    Get-Item (Join-Path $dst $bin) | Select-Object FullName, Length, LastWriteTime
}
Write-Host "Deployed Terra Studio cleanly to $dst" -ForegroundColor Green
