<#
.SYNOPSIS
    1-Click Launcher for NEUROUTE (Intelligent AI Model Router & Gateway).
.DESCRIPTION
    Automatically bootstraps local encryption key and .env defaults (never overwriting existing
    secrets), starts NEUROUTE via Docker Compose or single-port local mode, waits for /ready,
    and opens the NEUROUTE application in a dedicated browser app window.
#>
param(
    [ValidateSet("auto", "docker", "local")]
    [string]$Mode = "auto",
    [switch]$NoBrowser
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

Write-Host ""
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "   NEUROUTE v1.1.0 — Intelligent AI Model Router & Gateway  " -ForegroundColor Cyan
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host ""

# 1. Ensure local AEAD master key exists (never overwrites an existing key)
$KeyDir = Join-Path $RepoRoot ".local"
$KeyFile = Join-Path $KeyDir "dev-master.key"
if (-not (Test-Path $KeyFile)) {
    New-Item -ItemType Directory -Force -Path $KeyDir | Out-Null
    $Bytes = New-Object byte[] 32
    $Rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $Rng.GetBytes($Bytes)
    $Rng.Dispose()
    [System.IO.File]::WriteAllText($KeyFile, [Convert]::ToBase64String($Bytes), [System.Text.UTF8Encoding]::new($false))
    Write-Host "[OK] Generated local 32-byte master key at .local/dev-master.key" -ForegroundColor Green
}

# 2. Ensure .env exists with safe local defaults (never overwrites existing .env)
$EnvFile = Join-Path $RepoRoot ".env"
if (-not (Test-Path $EnvFile)) {
    $DefaultEnv = @"
NEUROUTE_ENV=development
NEUROUTE_HOST=127.0.0.1
NEUROUTE_PORT=8080
DATABASE_URL=postgres://neuroute:neuroute_dev_password@127.0.0.1:5432/neuroute
NEUROUTE_LOG_LEVEL=info
NEUROUTE_MASTER_KEY_FILE=.local/dev-master.key
NEUROUTE_SSRF_ALLOW_HTTP=true
NEUROUTE_SSRF_ALLOW_PRIVATE_NETWORKS=true
NEUROUTE_DASHBOARD_DIR=apps/dashboard/dist
"@
    [System.IO.File]::WriteAllText($EnvFile, $DefaultEnv, [System.Text.UTF8Encoding]::new($false))
    Write-Host "[OK] Created default local .env (first-run admin setup happens inside the UI)" -ForegroundColor Green
}

function Open-NeurouteAppWindow([string]$Url) {
    if ($NoBrowser) { return }
    $Candidates = @(
        "$env:ProgramFiles(x86)\Microsoft\Edge\Application\msedge.exe",
        "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe",
        "$env:ProgramFiles\Google\Chrome\Application\chrome.exe",
        "$env:ProgramFiles(x86)\Google\Chrome\Application\chrome.exe"
    )
    foreach ($Exe in $Candidates) {
        if (Test-Path $Exe) {
            Start-Process -FilePath $Exe -ArgumentList "--app=$Url"
            Write-Host "[OK] Opened NEUROUTE application window at $Url" -ForegroundColor Green
            return
        }
    }
    Start-Process $Url
    Write-Host "[OK] Opened NEUROUTE in default browser at $Url" -ForegroundColor Green
}

function Wait-UntilReady([string]$ReadyUrl, [int]$TimeoutSeconds = 90) {
    $Deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $Deadline) {
        try {
            $Resp = Invoke-RestMethod -Uri $ReadyUrl -Method Get -TimeoutSec 3
            if ($Resp.status -eq "ready") {
                return $true
            }
        } catch {
            Start-Sleep -Milliseconds 1000
        }
    }
    return $false
}

# 3. Choose launch mode
$DockerAvailable = $false
if ($Mode -eq "auto" -or $Mode -eq "docker") {
    try {
        docker info *> $null
        if ($LASTEXITCODE -eq 0) { $DockerAvailable = $true }
    } catch {
        $DockerAvailable = $false
    }
}

if (($Mode -eq "docker") -or ($Mode -eq "auto" -and $DockerAvailable)) {
    Write-Host "[INFO] Starting NEUROUTE stack with Docker Compose..." -ForegroundColor Yellow
    docker compose -f "docker-compose.yml" up -d --build
    if ($LASTEXITCODE -ne 0) {
        throw "Docker Compose failed to start NEUROUTE."
    }
    Write-Host "[INFO] Waiting for NEUROUTE gateway readiness (http://127.0.0.1:8080/ready)..." -ForegroundColor Yellow
    if (-not (Wait-UntilReady -ReadyUrl "http://127.0.0.1:8080/ready" -TimeoutSeconds 120)) {
        throw "Timed out waiting for http://127.0.0.1:8080/ready."
    }
    Write-Host "[READY] NEUROUTE Gateway:   http://127.0.0.1:8080/v1" -ForegroundColor Green
    Write-Host "[READY] NEUROUTE Dashboard: http://127.0.0.1:3000" -ForegroundColor Green
    Open-NeurouteAppWindow "http://127.0.0.1:3000"
    Write-Host ""
    Write-Host "Tip: Stop NEUROUTE anytime with: docker compose down" -ForegroundColor DarkGray
    exit 0
}

# Local Single-Port App Mode (neuroute-server directly serves apps/dashboard/dist on port 8080!)
Write-Host "[INFO] Starting NEUROUTE in Single-Port Local App Mode..." -ForegroundColor Yellow

$DistIndex = Join-Path $RepoRoot "apps\dashboard\dist\index.html"
if (-not (Test-Path $DistIndex)) {
    Write-Host "[INFO] Building Dashboard UI (apps/dashboard)..." -ForegroundColor Yellow
    Push-Location (Join-Path $RepoRoot "apps\dashboard")
    try {
        if (-not (Test-Path "node_modules")) { npm ci }
        npm run build
        if ($LASTEXITCODE -ne 0) { throw "Dashboard build failed." }
    } finally {
        Pop-Location
    }
}

$ReleaseBin = Join-Path $RepoRoot "target\release\neuroute-server.exe"
$DebugBin = Join-Path $RepoRoot "target\debug\neuroute-server.exe"
$ServerBin = $null
if (Test-Path $ReleaseBin) {
    $ServerBin = $ReleaseBin
} elseif (Test-Path $DebugBin) {
    $ServerBin = $DebugBin
} else {
    Write-Host "[INFO] Compiling neuroute-server..." -ForegroundColor Yellow
    cargo build --bin neuroute-server
    if ($LASTEXITCODE -ne 0) { throw "cargo build --bin neuroute-server failed." }
    $ServerBin = $DebugBin
}

$env:NEUROUTE_DASHBOARD_DIR = Join-Path $RepoRoot "apps\dashboard\dist"
Write-Host "[INFO] Launching $ServerBin (Single-Port App + API on http://127.0.0.1:8080)..." -ForegroundColor Yellow
$Proc = Start-Process -FilePath $ServerBin -WorkingDirectory $RepoRoot -PassThru

if (Wait-UntilReady -ReadyUrl "http://127.0.0.1:8080/ready" -TimeoutSeconds 30) {
    Write-Host "[READY] NEUROUTE App & API: http://127.0.0.1:8080" -ForegroundColor Green
    Open-NeurouteAppWindow "http://127.0.0.1:8080"
    Write-Host "Press Ctrl+C or close the server window to stop NEUROUTE." -ForegroundColor DarkGray
    Wait-Process -Id $Proc.Id
} else {
    Write-Host "[WARN] Server did not become ready in time. Ensure PostgreSQL is running at DATABASE_URL in .env." -ForegroundColor Red
    if (-not $Proc.HasExited) { Stop-Process -Id $Proc.Id }
    exit 1
}
