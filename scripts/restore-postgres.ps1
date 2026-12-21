<#
.SYNOPSIS
    NEUROUTE PostgreSQL Restore Script for Windows PowerShell (FR-DEPLOY-005, AC-040).
.DESCRIPTION
    Verifies the accompanying .sha256 checksum (when present) and restores a custom-format
    PostgreSQL backup archive (.dump). Requires -ConfirmRestore to prevent accidental overwrites.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$BackupFile,
    [switch]$ConfirmRestore,
    [ValidateSet("auto", "native", "docker")]
    [string]$Mode = "auto",
    [string]$ComposeFile = "docker-compose.yml",
    [string]$ServiceName = "postgres",
    [string]$User = $(if ($env:POSTGRES_USER) { $env:POSTGRES_USER } else { "neuroute" }),
    [string]$TargetDatabase = $(if ($env:POSTGRES_DB) { $env:POSTGRES_DB } else { "neuroute" }),
    [switch]$CreateDatabase,
    [switch]$NoClean
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $BackupFile)) {
    throw "Backup file not found: $BackupFile"
}
if (-not $ConfirmRestore) {
    throw "Refused: pass -ConfirmRestore to acknowledge restoring into target database '$TargetDatabase'."
}

$resolvedBackup = (Resolve-Path -LiteralPath $BackupFile).Path
$shaFile = "$resolvedBackup.sha256"
if (Test-Path -LiteralPath $shaFile) {
    $expectedLine = (Get-Content -LiteralPath $shaFile -TotalCount 1).Trim()
    $expectedHash = ($expectedLine -split '\s+')[0].ToLowerInvariant()
    $actualHash = (Get-FileHash -LiteralPath $resolvedBackup -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expectedHash -ne $actualHash) {
        throw "SHA-256 checksum mismatch! expected=$expectedHash actual=$actualHash"
    }
    Write-Output "[neuroute-restore] SHA-256 checksum verified: $actualHash"
}

if ($Mode -eq "auto") {
    $hasNative = $null -ne (Get-Command pg_restore -ErrorAction SilentlyContinue)
    if ($hasNative -and -not [string]::IsNullOrWhiteSpace($env:DATABASE_URL)) {
        $Mode = "native"
    } else {
        $Mode = "docker"
    }
}

$restoreFlags = @("--no-owner", "--no-privileges", "--exit-on-error", "--single-transaction")
if (-not $NoClean) {
    $restoreFlags += @("--clean", "--if-exists")
}

Write-Output "[neuroute-restore] mode=$Mode archive=$resolvedBackup target_db=$TargetDatabase"

if ($Mode -eq "native") {
    if ([string]::IsNullOrWhiteSpace($env:DATABASE_URL)) {
        throw "DATABASE_URL environment variable is required when -Mode native is used."
    }
    & pg_restore @restoreFlags --dbname="$($env:DATABASE_URL)" "$resolvedBackup"
    if ($LASTEXITCODE -ne 0) { throw "pg_restore failed with exit code $LASTEXITCODE" }
} else {
    $timestamp = (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ")
    $tmpRemote = "/tmp/neuroute-restore-$timestamp.dump"

    if ($CreateDatabase) {
        & docker compose -f $ComposeFile exec -T $ServiceName `
            psql -U $User -d postgres -v ON_ERROR_STOP=1 `
            -c "CREATE DATABASE `"$TargetDatabase`";"
        if ($LASTEXITCODE -ne 0) { throw "CREATE DATABASE '$TargetDatabase' failed" }
    }

    & docker compose -f $ComposeFile cp "$resolvedBackup" "${ServiceName}:${tmpRemote}"
    if ($LASTEXITCODE -ne 0) { throw "docker compose cp failed with exit code $LASTEXITCODE" }

    & docker compose -f $ComposeFile exec -T $ServiceName `
        pg_restore @restoreFlags -U $User -d $TargetDatabase $tmpRemote
    $restoreCode = $LASTEXITCODE

    & docker compose -f $ComposeFile exec -T $ServiceName rm -f $tmpRemote
    if ($restoreCode -ne 0) { throw "docker pg_restore failed with exit code $restoreCode" }
}

Write-Output "[neuroute-restore] SUCCESS: database '$TargetDatabase' restored cleanly."
Write-Output "[neuroute-restore] REMINDER: Ensure matching NEUROUTE_MASTER_KEY_FILE is mounted to decrypt provider credentials."
