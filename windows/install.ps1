# Install or uninstall pin-vault binaries on Windows without elevation.
# Copy pin-vault.exe and pin-vault-gui.exe to -InstallDir, update user PATH,
# and create a Start Menu shortcut for PinVault.
# Pass -Uninstall to remove installed binaries, user PATH entry, and shortcut
# while keeping vault data under %LOCALAPPDATA%\pin-vault.

[CmdletBinding()]
param(
  [string]$InstallDir = "$env:LOCALAPPDATA\pin-vault\bin",
  [string]$SourceDir = '',
  [switch]$NoShortcut,
  [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'

function Normalize-PathEntry([string]$entry) {
  if ([string]::IsNullOrWhiteSpace($entry)) {
    return ''
  }
  $expanded = [Environment]::ExpandEnvironmentVariables($entry.Trim())
  $trimmed = $expanded.TrimEnd('\', '/')
  if ($trimmed -match '^[A-Za-z]:$') {
    return $trimmed + '\'
  }
  return $trimmed
}

$installRoot = [System.IO.Path]::GetFullPath($InstallDir)
$normalizedInstall = Normalize-PathEntry $installRoot
$shortcutPath = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\PinVault.lnk'
$binaries = @('pin-vault.exe', 'pin-vault-gui.exe')

$currentUserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$pathEntries = @()
if (-not [string]::IsNullOrWhiteSpace($currentUserPath)) {
  $pathEntries = @(
    $currentUserPath -split ';' |
      ForEach-Object { $_.Trim() } |
      Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
  )
}

if ($Uninstall) {
  if (Test-Path -LiteralPath $shortcutPath -PathType Leaf) {
    Remove-Item -LiteralPath $shortcutPath -Force
    Write-Host "removed shortcut: $shortcutPath"
  }

  $keptEntries = @(
    $pathEntries | Where-Object {
      -not [string]::Equals((Normalize-PathEntry $_), $normalizedInstall, [System.StringComparison]::OrdinalIgnoreCase)
    }
  )
  if ($keptEntries.Count -ne $pathEntries.Count) {
    [Environment]::SetEnvironmentVariable('Path', ($keptEntries -join ';'), 'User')
    Write-Host "removed from user PATH: $installRoot"
  }

  foreach ($binary in $binaries) {
    $targetPath = Join-Path $installRoot $binary
    if (Test-Path -LiteralPath $targetPath -PathType Leaf) {
      Remove-Item -LiteralPath $targetPath -Force
      Write-Host "removed binary: $targetPath"
    }
  }

  if (Test-Path -LiteralPath $installRoot -PathType Container) {
    $remaining = @(Get-ChildItem -LiteralPath $installRoot -Force)
    if ($remaining.Count -eq 0) {
      Remove-Item -LiteralPath $installRoot -Force
    }
  }

  Write-Host "uninstall complete (vault data preserved under $env:LOCALAPPDATA\pin-vault)"
  exit 0
}

if ([string]::IsNullOrWhiteSpace($SourceDir)) {
  $SourceDir = $PSScriptRoot
}
$sourceRoot = [System.IO.Path]::GetFullPath($SourceDir)
foreach ($binary in $binaries) {
  $sourcePath = Join-Path $sourceRoot $binary
  if (-not (Test-Path -LiteralPath $sourcePath -PathType Leaf)) {
    throw "Required binary not found in ${sourceRoot}: $binary"
  }
}

New-Item -ItemType Directory -Path $installRoot -Force | Out-Null

foreach ($binary in $binaries) {
  $sourcePath = Join-Path $sourceRoot $binary
  $targetPath = Join-Path $installRoot $binary
  if (-not [string]::Equals($sourcePath, $targetPath, [System.StringComparison]::OrdinalIgnoreCase)) {
    Copy-Item -LiteralPath $sourcePath -Destination $targetPath -Force
  }
  Write-Host "installed: $targetPath"
}

$alreadyInPath = $false
foreach ($entry in $pathEntries) {
  if ([string]::Equals((Normalize-PathEntry $entry), $normalizedInstall, [System.StringComparison]::OrdinalIgnoreCase)) {
    $alreadyInPath = $true
    break
  }
}

if (-not $alreadyInPath) {
  $updatedEntries = @($pathEntries + $installRoot)
  [Environment]::SetEnvironmentVariable('Path', ($updatedEntries -join ';'), 'User')
  Write-Host "added to user PATH: $installRoot"
} else {
  Write-Host "already in user PATH: $installRoot"
}

if (-not $NoShortcut) {
  $shortcutDir = Split-Path -Parent $shortcutPath
  New-Item -ItemType Directory -Path $shortcutDir -Force | Out-Null
  $guiTarget = Join-Path $installRoot 'pin-vault-gui.exe'
  $shell = New-Object -ComObject WScript.Shell
  $shortcut = $shell.CreateShortcut($shortcutPath)
  $shortcut.TargetPath = $guiTarget
  $shortcut.WorkingDirectory = $installRoot
  $shortcut.IconLocation = "$guiTarget,0"
  $shortcut.Description = 'PinVault local secret manager'
  $shortcut.Save()
  Write-Host "created shortcut: $shortcutPath"
}

Write-Host 'install complete (open a new terminal to use updated PATH)'
