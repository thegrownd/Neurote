<#
.SYNOPSIS
    NEUROUTE PostgreSQL Backup Script for Windows PowerShell (FR-DEPLOY-005, AC-040).
.DESCRIPTION
    Creates a compressed custom-format PostgreSQL backup (.dump) and a SHA-256 checksum file
    (.dump.sha256). Uses bit-exact container file copy in Docker mode so PowerShell stdout encoding
    never corrupts binary archives. Never prints DATABASE_URL or passwords.
#>
[CmdletBinding()]
param(
    [string]$OutputDir = ".\backups",
    [ValidateSet("auto", "native", "docker")]
    [string]$Mode = "auto",
    [string]$ComposeFile = "docker-compose.yml",
    [string]$ServiceName = "postgres",
    [string]$User = $(if ($env:POSTGRES_USER) { $env:POSTGRES_USER } else { "neuroute" }),
    [string]$Database = $(if ($env:POSTGRES_DB) { $env:POSTGRES_DB } else { "neuroute" })
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $OutputDir)) {
    New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
}

$resolvedDir = (Resolve-Path -LiteralPath $OutputDir).Path
$timestamp = (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ")
$dumpFile = Join-Path $resolvedDir "neuroute-$Database-$timestamp.dump"
$shaFile = "$dumpFile.sha256"

if ($Mode -eq "auto") {
    $hasNative = $null -ne (Get-Command pg_dump -ErrorAction SilentlyContinue)
    if ($hasNative -and -not [string]::IsNullOrWhiteSpace($env:DATABASE_URL)) {
        $Mode = "native"
    } else {
        $Mode = "docker"
    }
}

Write-Output "[neuroute-backup] mode=$Mode target=$dumpFile"

if ($Mode -eq "native") {
    if ([string]::IsNullOrWhiteSpace($env:DATABASE_URL)) {
        throw "DATABASE_URL environment variable is required when -Mode native is used."
    }
    & pg_dump --format=custom --compress=6 --no-owner --no-privileges --dbname="$($env:DATABASE_URL)" --file="$dumpFile"
    if ($LASTEXITCODE -ne 0) { throw "pg_dump failed with exit code $LASTEXITCODE" }

    if ($null -ne (Get-Command pg_restore -ErrorAction SilentlyContinue)) {
        & pg_restore --list "$dumpFile" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "pg_restore --list verification failed" }
    }
} else {
    $tmpRemote = "/tmp/neuroute-backup-$timestamp.dump"
    & docker compose -f $ComposeFile exec -T $ServiceName `
        pg_dump --format=custom --compress=6 --no-owner --no-privileges `
        -U $User -d $Database -f $tmpRemote
    if ($LASTEXITCODE -ne 0) { throw "docker pg_dump failed with exit code $LASTEXITCODE" }

    & docker compose -f $ComposeFile exec -T $ServiceName pg_restore --list $tmpRemote | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "docker pg_restore --list verification failed" }

    & docker compose -f $ComposeFile cp "${ServiceName}:${tmpRemote}" "$dumpFile"
    if ($LASTEXITCODE -ne 0) { throw "docker compose cp failed with exit code $LASTEXITCODE" }

    & docker compose -f $ComposeFile exec -T $ServiceName rm -f $tmpRemote
}

$item = Get-Item -LiteralPath $dumpFile
if ($item.Length -le 0) {
    throw "Generated backup archive is empty: $dumpFile"
}

$hash = (Get-FileHash -LiteralPath $dumpFile -Algorithm SHA256).Hash.ToLowerInvariant()
$leafName = Split-Path -Leaf $dumpFile
"$hash  $leafName" | Set-Content -LiteralPath $shaFile -Encoding ascii

Write-Output "[neuroute-backup] SUCCESS: archive=$dumpFile bytes=$($item.Length) sha256=$hash"
Write-Output "[neuroute-backup] REMINDER: Back up NEUROUTE_MASTER_KEY_FILE separately in your secret manager."
