param(
    [switch]$Release,
    [switch]$Test,
    [switch]$Run
)

$ErrorActionPreference = 'Stop'

# Ensure cargo and WinLibs MinGW (if installed via winget) are on PATH
$extraPaths = @(
    "$env:USERPROFILE\.cargo\bin"
)

$winlibsPkg = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*" -Directory -ErrorAction SilentlyContinue | Select-Object -First 1
if ($winlibsPkg) {
    $mingwBin = Join-Path $winlibsPkg.FullName "mingw64\bin"
    if (Test-Path $mingwBin) {
        $extraPaths += $mingwBin
    }
}

$env:PATH = ($extraPaths -join ';') + ';' + $env:PATH

if ($Test) {
    Write-Host "Fuehre Tests aus..." -ForegroundColor Cyan
    cargo test --locked --workspace
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$buildArgs = @('build', '--locked', '--workspace')
if ($Release) {
    $buildArgs += '--release'
}

Write-Host "Kompiliere Workspace ($($buildArgs -join ' '))..." -ForegroundColor Cyan
cargo @buildArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$profileDir = if ($Release) { 'release' } else { 'debug' }
$guiExe = Join-Path $PSScriptRoot "target\$profileDir\bootstick-gui.exe"
$agentExe = Join-Path $PSScriptRoot "target\$profileDir\bootstick-agent.exe"

Write-Host ""
Write-Host "Build erfolgreich!" -ForegroundColor Green
Write-Host "  GUI:   $guiExe"
Write-Host "  Agent: $agentExe"

if ($Run) {
    Start-Process -FilePath $guiExe
}
