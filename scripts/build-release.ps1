<#
.SYNOPSIS
    Builds and packages verified NEUROUTE release artifacts on Windows (AC-051, NR-SRS-001 §16.2).
.DESCRIPTION
    Compiles neuroute-server (--release --locked), builds the Admin Dashboard production bundle,
    packages SQL migrations, OpenAPI 3.1.0 specification, LICENSE, and CHANGELOG into
    dist/releases/v<Version>/, and generates SHA256SUMS.txt.
#>
[CmdletBinding()]
param(
    [string]$Version = "1.0.0",
    [string]$OutputRoot = ".\dist\releases"
)

$ErrorActionPreference = "Stop"

$releaseTag = "v$Version"
$releaseDir = Join-Path $OutputRoot $releaseTag
$stageDir = Join-Path $releaseDir "stage"

if (Test-Path -LiteralPath $releaseDir) {
    Remove-Item -LiteralPath $releaseDir -Recurse -Force
}
New-Item -ItemType Directory -Path $stageDir -Force | Out-Null

Write-Output "[neuroute-release] Building neuroute-server ($releaseTag, --release --locked)..."
& cargo build --release --locked --bin neuroute-server
if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed with exit code $LASTEXITCODE" }

Write-Output "[neuroute-release] Building Admin Dashboard ($releaseTag)..."
Push-Location "apps\dashboard"
try {
    & npm run build
    if ($LASTEXITCODE -ne 0) { throw "dashboard npm run build failed with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
}

$serverBin = "target\release\neuroute-server.exe"
if (-not (Test-Path -LiteralPath $serverBin)) {
    throw "Expected compiled binary at $serverBin"
}

# 1. Server binary archive (Windows x86_64)
$serverStage = Join-Path $stageDir "neuroute-server-$releaseTag-windows-x86_64"
New-Item -ItemType Directory -Path $serverStage -Force | Out-Null
Copy-Item -LiteralPath $serverBin -Destination $serverStage
Copy-Item -LiteralPath "LICENSE" -Destination $serverStage
Copy-Item -LiteralPath "CHANGELOG.md" -Destination $serverStage
Copy-Item -LiteralPath "config\neuroute.example.toml" -Destination $serverStage
Copy-Item -LiteralPath "migrations" -Destination (Join-Path $serverStage "migrations") -Recurse
$serverZip = Join-Path $releaseDir "neuroute-server-$releaseTag-windows-x86_64.zip"
Compress-Archive -Path "$serverStage\*" -DestinationPath $serverZip -Force

# 2. Admin Dashboard static bundle archive
$dashZip = Join-Path $releaseDir "neuroute-dashboard-$releaseTag-dist.zip"
Compress-Archive -Path "apps\dashboard\dist\*" -DestinationPath $dashZip -Force

# 3. OpenAPI 3.1.0 specification & release notes
$openapiCopy = Join-Path $releaseDir "neuroute-openapi-$releaseTag.yaml"
Copy-Item -LiteralPath "docs\api\openapi.yaml" -Destination $openapiCopy

# Clean staging folder
Remove-Item -LiteralPath $stageDir -Recurse -Force

# 4. Generate SHA256SUMS.txt
$checksumLines = @()
$artifacts = Get-ChildItem -LiteralPath $releaseDir -File | Where-Object { $_.Name -ne "SHA256SUMS.txt" } | Sort-Object Name
foreach ($art in $artifacts) {
    $hash = (Get-FileHash -LiteralPath $art.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksumLines += "$hash  $($art.Name)"
}
$shaFile = Join-Path $releaseDir "SHA256SUMS.txt"
$checksumLines | Set-Content -LiteralPath $shaFile -Encoding ascii

Write-Output "[neuroute-release] SUCCESS: release artifacts written to $releaseDir"
Get-Content -LiteralPath $shaFile
