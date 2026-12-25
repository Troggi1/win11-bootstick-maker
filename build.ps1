param(
    [switch]$Release,
    [switch]$Test,
    [switch]$Package,
    [switch]$Run
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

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

if ($Package) {
    $Release = $true
}

if ($Test) {
    Write-Host "Running workspace tests..." -ForegroundColor Cyan
    cargo test --locked --workspace
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$buildArgs = @('build', '--locked', '--workspace')
if ($Release) {
    $buildArgs += '--release'
}

Write-Host "Building workspace (cargo $($buildArgs -join ' '))..." -ForegroundColor Cyan
cargo @buildArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$profileDir = if ($Release) { 'release' } else { 'debug' }
# Set CARGO_TARGET_DIR to build while a BootstickMaker.exe from "target" is still open.
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
$guiExe = Join-Path $targetDir "$profileDir\BootstickMaker.exe"
$agentExe = Join-Path $targetDir "$profileDir\bootstick-agent.exe"

Write-Host ""
Write-Host "Build succeeded!" -ForegroundColor Green
Write-Host "  GUI:   $guiExe"
Write-Host "  Agent: $agentExe"

if ($Package) {
    $cargoToml = Get-Content (Join-Path $PSScriptRoot 'Cargo.toml') -Raw
    if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
        throw 'No version found in Cargo.toml'
    }
    $version = $Matches[1]

    $distDir = Join-Path $PSScriptRoot 'dist'
    $stageDir = Join-Path $distDir "Bootstick-v$version-win64"
    $zipPath = Join-Path $distDir "Bootstick-v$version-win64.zip"
    $sumsPath = Join-Path $distDir 'SHA256SUMS.txt'

    if (Test-Path $stageDir) { Remove-Item $stageDir -Recurse -Force }
    if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
    New-Item -ItemType Directory -Path $stageDir -Force | Out-Null

    Copy-Item $guiExe -Destination $stageDir
    # Only BootstickMaker.exe is at the top; everything else goes into "files" (see PACKAGED_AGENT).
    $filesDir = Join-Path $stageDir 'files'
    New-Item -ItemType Directory -Path $filesDir | Out-Null
    Copy-Item $agentExe -Destination (Join-Path $filesDir 'setup-helper.exe')
    Copy-Item (Join-Path $PSScriptRoot 'README.md') -Destination $filesDir
    Copy-Item (Join-Path $PSScriptRoot 'LICENSE') -Destination $filesDir

    # Not Compress-Archive: it writes folder names with "\", which some unzip programs can't read.
    & "$env:SystemRoot\System32\tar.exe" -a -c -f $zipPath -C $stageDir BootstickMaker.exe files
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Remove-Item $stageDir -Recurse -Force

    $zipHash = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $guiHash = (Get-FileHash $guiExe -Algorithm SHA256).Hash.ToLowerInvariant()
    $agentHash = (Get-FileHash $agentExe -Algorithm SHA256).Hash.ToLowerInvariant()

    @(
        "$zipHash  Bootstick-v$version-win64.zip"
        "$guiHash  BootstickMaker.exe"
        "$agentHash  files/setup-helper.exe"
    ) | Set-Content -Path $sumsPath -Encoding ascii

    Write-Host ""
    Write-Host "Release package ready!" -ForegroundColor Green
    Write-Host "  ZIP:    $zipPath"
    Write-Host "  Hashes: $sumsPath"
}

if ($Run) {
    Start-Process -FilePath $guiExe
}
