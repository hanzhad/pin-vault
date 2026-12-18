# Check for or install the latest pin-vault release on Windows without elevation.
# Pass -Check or --check to query the latest release tag and update update-check.json.
# Run without -Check to download, verify SHA-256, stop pin-vault-gui, and run install.ps1.

[CmdletBinding()]
param(
  [switch]$Check,
  [string]$InstallDir = "$env:LOCALAPPDATA\pin-vault\bin",
  [switch]$NoShortcut,
  [switch]$DesktopShortcut,
  [Parameter(ValueFromRemainingArguments = $true)]
  [string[]]$ExtraArgs = @()
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

foreach ($arg in $ExtraArgs) {
  if ($arg -eq '--check') {
    $Check = $true
  } else {
    throw "Unknown argument: $arg"
  }
}

$defaultApiUrl = 'https://api.github.com/repos/hanzhad/pin-vault/releases/latest'
$apiUrl = $env:PIN_VAULT_UPDATE_API_URL
if ([string]::IsNullOrWhiteSpace($apiUrl)) {
  $apiUrl = $defaultApiUrl
}

function Resolve-VaultHome {
  if (-not [string]::IsNullOrWhiteSpace($env:PIN_VAULT_HOME)) {
    return $env:PIN_VAULT_HOME
  }
  if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw 'LOCALAPPDATA is not set'
  }
  return (Join-Path $env:LOCALAPPDATA 'pin-vault')
}

function Write-UpdateCache([string]$LatestVersion) {
  $vaultHome = Resolve-VaultHome
  New-Item -ItemType Directory -Path $vaultHome -Force | Out-Null
  $cachePath = Join-Path $vaultHome 'update-check.json'
  $checkedAt = [int64][DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
  $payload = [ordered]@{
    checked_at = $checkedAt
    latest_version = $LatestVersion
  }
  $json = ($payload | ConvertTo-Json -Compress) + "`n"
  $tmpPath = Join-Path $vaultHome ('.update-check.' + [Guid]::NewGuid().ToString('N') + '.tmp')
  try {
    [System.IO.File]::WriteAllText($tmpPath, $json, (New-Object System.Text.UTF8Encoding($false)))
    Move-Item -LiteralPath $tmpPath -Destination $cachePath -Force
  } finally {
    if (Test-Path -LiteralPath $tmpPath -PathType Leaf) {
      Remove-Item -LiteralPath $tmpPath -Force -ErrorAction SilentlyContinue
    }
  }
  return $cachePath
}

function Get-ReleaseMetadata([string]$Url) {
  if ($Url.StartsWith('file://', [System.StringComparison]::OrdinalIgnoreCase)) {
    $localPath = ([Uri]$Url).LocalPath
    return (Get-Content -LiteralPath $localPath -Raw -Encoding UTF8 | ConvertFrom-Json)
  }
  $headers = @{
    'User-Agent' = 'pin-vault-updater'
    'Accept' = 'application/vnd.github+json'
  }
  return (Invoke-RestMethod -Uri $Url -Headers $headers)
}

function Get-AssetUrl($Release, [string]$Tag, [string]$AssetName) {
  if ($null -ne $Release.assets) {
    foreach ($asset in $Release.assets) {
      if ($asset.name -eq $AssetName -and -not [string]::IsNullOrWhiteSpace($asset.browser_download_url)) {
        return $asset.browser_download_url
      }
    }
  }
  return "https://github.com/hanzhad/pin-vault/releases/download/$Tag/$AssetName"
}

function Parse-Sha256Sums([string]$Content) {
  $map = @{}
  foreach ($rawLine in ($Content -split "`r?`n")) {
    $line = $rawLine.Trim()
    if ([string]::IsNullOrWhiteSpace($line)) {
      continue
    }
    if ($line -notmatch '^([0-9a-fA-F]{64})\s+\*?(\./)?(.+)$') {
      throw "Invalid SHA256SUMS.txt line: $line"
    }
    $hash = $Matches[1].ToLowerInvariant()
    $name = $Matches[3].Trim()
    $map[$name] = $hash
  }
  return $map
}

$release = Get-ReleaseMetadata $apiUrl
$tag = $release.tag_name
if ([string]::IsNullOrWhiteSpace($tag)) {
  throw 'Release metadata does not contain tag_name'
}

if ($Check) {
  Write-UpdateCache $tag | Out-Null
  Write-Output $tag
  exit 0
}

$assetName = "pin-vault-${tag}-x86_64-pc-windows-msvc.zip"
$assetUrl = Get-AssetUrl $release $tag $assetName
$sumsUrl = Get-AssetUrl $release $tag 'SHA256SUMS.txt'

$tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ('pin-vault-update-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempDir -Force | Out-Null

try {
  $zipPath = Join-Path $tempDir $assetName
  $sumsPath = Join-Path $tempDir 'SHA256SUMS.txt'
  $extractDir = Join-Path $tempDir 'extract'
  $headers = @{ 'User-Agent' = 'pin-vault-updater' }

  Write-Host "Downloading SHA256SUMS.txt for $tag..."
  Invoke-WebRequest -Uri $sumsUrl -Headers $headers -OutFile $sumsPath -UseBasicParsing

  Write-Host "Downloading $assetName..."
  Invoke-WebRequest -Uri $assetUrl -Headers $headers -OutFile $zipPath -UseBasicParsing

  $sums = Parse-Sha256Sums (Get-Content -LiteralPath $sumsPath -Raw -Encoding UTF8)
  if (-not $sums.ContainsKey($assetName)) {
    throw "SHA256SUMS.txt does not list $assetName"
  }
  $expectedHash = $sums[$assetName]
  $actualHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zipPath).Hash.ToLowerInvariant()
  if ($actualHash -ne $expectedHash) {
    throw "SHA-256 mismatch for ${assetName}: expected $expectedHash, got $actualHash"
  }

  Expand-Archive -LiteralPath $zipPath -DestinationPath $extractDir -Force
  $installScript = Get-ChildItem -LiteralPath $extractDir -Filter 'install.ps1' -Recurse -File |
    Select-Object -First 1 -ExpandProperty FullName
  if ([string]::IsNullOrWhiteSpace($installScript)) {
    throw "Archive $assetName does not contain install.ps1"
  }

  $guiProcs = @(Get-Process -Name 'pin-vault-gui' -ErrorAction SilentlyContinue)
  if ($guiProcs.Count -gt 0) {
    Write-Host 'Stopping pin-vault-gui...'
    Stop-Process -Name 'pin-vault-gui' -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
  }

  $sourceDir = Split-Path -Parent $installScript
  $installParams = @{
    InstallDir = $InstallDir
    SourceDir = $sourceDir
  }
  if ($NoShortcut) {
    $installParams['NoShortcut'] = $true
  }
  if ($DesktopShortcut) {
    $installParams['DesktopShortcut'] = $true
  }
  & $installScript @installParams

  Write-UpdateCache $tag | Out-Null
  Write-Host "pin-vault updated to $tag"
} finally {
  if (Test-Path -LiteralPath $tempDir -PathType Container) {
    Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
