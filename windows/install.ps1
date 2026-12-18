# Install or uninstall pin-vault binaries on Windows without elevation.
# Copy pin-vault.exe and pin-vault-gui.exe to -InstallDir, update user PATH,
# generate pin-vault.ico, and create a Start Menu shortcut for PinVault.
# Pass -DesktopShortcut to also add a Desktop shortcut.
# Pass -Uninstall to remove installed binaries, icon, user PATH entry, and shortcuts
# while keeping vault data under %LOCALAPPDATA%\pin-vault.

[CmdletBinding()]
param(
  [string]$InstallDir = "$env:LOCALAPPDATA\pin-vault\bin",
  [string]$SourceDir = '',
  [switch]$NoShortcut,
  [switch]$DesktopShortcut,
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

function Clamp01([double]$v) {
  if ($v -lt 0.0) { return 0.0 }
  if ($v -gt 1.0) { return 1.0 }
  return $v
}

function SmoothStep([double]$e0, [double]$e1, [double]$x) {
  $t = Clamp01 (($x - $e0) / ($e1 - $e0))
  return $t * $t * (3.0 - 2.0 * $t)
}

function BlendRgba([double[]]$dst, [double[]]$src) {
  $sa = $src[3]
  $da = $dst[3]
  $outA = $sa + $da * (1.0 - $sa)
  if ($outA -le 1e-6) {
    return @(0.0, 0.0, 0.0, 0.0)
  }
  $inv = 1.0 - $sa
  return @(
    (($src[0] * $sa + $dst[0] * $da * $inv) / $outA),
    (($src[1] * $sa + $dst[1] * $da * $inv) / $outA),
    (($src[2] * $sa + $dst[2] * $da * $inv) / $outA),
    $outA
  )
}

function SdRoundedBox([double]$px, [double]$py, [double]$bx, [double]$by, [double]$r) {
  $dx = [Math]::Abs($px) - ($bx - $r)
  $dy = [Math]::Abs($py) - ($by - $r)
  $ox = [Math]::Max($dx, 0.0)
  $oy = [Math]::Max($dy, 0.0)
  $outD = [Math]::Sqrt($ox * $ox + $oy * $oy)
  $inD = [Math]::Min([Math]::Max($dx, $dy), 0.0)
  return $outD + $inD - $r
}

function New-IconEntry([int]$size) {
  $inv = 2.0 / $size
  $aa = $inv * 0.9
  $xorLen = $size * $size * 4
  $andRow = [int]([Math]::Ceiling($size / 32.0) * 4)
  $andLen = $andRow * $size
  $buf = New-Object byte[] (40 + $xorLen + $andLen)

  $bw = New-Object System.IO.BinaryWriter (New-Object System.IO.MemoryStream -ArgumentList (,$buf))
  $bw.Write([int32]40)
  $bw.Write([int32]$size)
  $bw.Write([int32]($size * 2))
  $bw.Write([int16]1)
  $bw.Write([int16]32)
  $bw.Write([int32]0)
  $bw.Write([int32]$xorLen)
  $bw.Write([int32]0)
  $bw.Write([int32]0)
  $bw.Write([int32]0)
  $bw.Write([int32]0)
  $bw.Flush()

  $xorOffset = 40
  $andOffset = 40 + $xorLen
  for ($y = $size - 1; $y -ge 0; $y--) {
    $rowIndex = ($size - 1 - $y)
    for ($x = 0; $x -lt $size; $x++) {
      $nx = (($x + 0.5) * $inv) - 1.0
      $ny = (($y + 0.5) * $inv) - 1.0
      $col = @(0.0, 0.0, 0.0, 0.0)

      $base = SdRoundedBox $nx ($ny + 0.08) 0.72 0.70 0.18
      if ($ny -gt 0.05) {
        $halfW = [Math]::Max(0.72 - ($ny - 0.05) * 0.85, 0.04)
        $lower = [Math]::Max(([Math]::Abs($nx) - $halfW), ($ny - 0.82))
        $dShield = [Math]::Max($base, $lower)
      } else {
        $dShield = $base
      }

      $shieldCov = 1.0 - (SmoothStep (-$aa) $aa $dShield)
      if ($shieldCov -gt 0.0) {
        $grad = Clamp01 (($ny + 0.80) / 1.60)
        $r = (37.0 + (30.0 - 37.0) * $grad) / 255.0
        $g = (99.0 + (64.0 - 99.0) * $grad) / 255.0
        $b = (235.0 + (175.0 - 235.0) * $grad) / 255.0
        $col = BlendRgba $col @($r, $g, $b, $shieldCov)

        $rim = (SmoothStep (-0.10 - $aa) (-0.10 + $aa) $dShield) * $shieldCov
        if ($rim -gt 0.0) {
          $col = BlendRgba $col @(0.376, 0.647, 0.980, ($rim * 0.75))
        }
      }

      $dHead = [Math]::Sqrt($nx * $nx + ($ny + 0.14) * ($ny + 0.14)) - 0.21
      $stemHalf = 0.085 + (Clamp01 (($ny - 0.02) / 0.36)) * 0.04
      $dStem = SdRoundedBox $nx ($ny - 0.20) $stemHalf 0.24 0.04
      $keyCov = 1.0 - (SmoothStep (-$aa) $aa ([Math]::Min($dHead, $dStem)))
      if ($keyCov -gt 0.0) {
        $col = BlendRgba $col @(0.973, 0.980, 0.988, $keyCov)
      }

      $dxDot = $nx - 0.48
      $dyDot = $ny - 0.48
      $dDot = [Math]::Sqrt($dxDot * $dxDot + $dyDot * $dyDot)
      $ringCov = 1.0 - (SmoothStep (-$aa) $aa ($dDot - 0.24))
      if ($ringCov -gt 0.0) {
        $col = BlendRgba $col @(0.059, 0.090, 0.165, ($ringCov * 0.90))
      }
      $dotCov = 1.0 - (SmoothStep (-$aa) $aa ($dDot - 0.17))
      if ($dotCov -gt 0.0) {
        $col = BlendRgba $col @(0.063, 0.725, 0.506, $dotCov)
      }

      $pxIdx = $xorOffset + ($rowIndex * $size + $x) * 4
      $buf[$pxIdx] = [byte][Math]::Round((Clamp01 $col[2]) * 255.0)
      $buf[$pxIdx + 1] = [byte][Math]::Round((Clamp01 $col[1]) * 255.0)
      $buf[$pxIdx + 2] = [byte][Math]::Round((Clamp01 $col[0]) * 255.0)
      $aByte = [byte][Math]::Round((Clamp01 $col[3]) * 255.0)
      $buf[$pxIdx + 3] = $aByte

      if ($aByte -eq 0) {
        $maskIdx = $andOffset + $rowIndex * $andRow + [int][Math]::Floor($x / 8)
        $buf[$maskIdx] = $buf[$maskIdx] -bor (1 -shl (7 - ($x % 8)))
      }
    }
  }

  return $buf
}

function Write-PinVaultIco([string]$Path) {
  $sizes = @(16, 32)
  $entries = @()
  foreach ($s in $sizes) {
    $entries += ,@($s, (New-IconEntry $s))
  }

  $ms = New-Object System.IO.MemoryStream
  $bw = New-Object System.IO.BinaryWriter $ms
  $bw.Write([int16]0)
  $bw.Write([int16]1)
  $bw.Write([int16]$entries.Count)

  $offset = 6 + ($entries.Count * 16)
  foreach ($entry in $entries) {
    $sz = [int]$entry[0]
    $data = [byte[]]$entry[1]
    $bw.Write([byte]$sz)
    $bw.Write([byte]$sz)
    $bw.Write([byte]0)
    $bw.Write([byte]0)
    $bw.Write([int16]1)
    $bw.Write([int16]32)
    $bw.Write([int32]$data.Length)
    $bw.Write([int32]$offset)
    $offset += $data.Length
  }

  foreach ($entry in $entries) {
    $bw.Write([byte[]]$entry[1])
  }
  $bw.Flush()
  [System.IO.File]::WriteAllBytes($Path, $ms.ToArray())
}

function Set-PinVaultShortcut([string]$LinkPath, [string]$TargetPath, [string]$WorkingDir, [string]$IconPath) {
  $linkDir = Split-Path -Parent $LinkPath
  New-Item -ItemType Directory -Path $linkDir -Force | Out-Null
  $shell = New-Object -ComObject WScript.Shell
  $shortcut = $shell.CreateShortcut($LinkPath)
  $shortcut.TargetPath = $TargetPath
  $shortcut.WorkingDirectory = $WorkingDir
  $shortcut.IconLocation = "$IconPath,0"
  $shortcut.Description = 'PinVault local secret manager'
  $shortcut.Save()
}

$installRoot = [System.IO.Path]::GetFullPath($InstallDir)
$normalizedInstall = Normalize-PathEntry $installRoot
$shortcutPath = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\PinVault.lnk'
$desktopShortcutPath = Join-Path ([Environment]::GetFolderPath('Desktop')) 'PinVault.lnk'
$icoPath = Join-Path $installRoot 'pin-vault.ico'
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
  foreach ($lnk in @($shortcutPath, $desktopShortcutPath)) {
    if (Test-Path -LiteralPath $lnk -PathType Leaf) {
      Remove-Item -LiteralPath $lnk -Force
      Write-Host "removed shortcut: $lnk"
    }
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

  foreach ($item in @($binaries + 'pin-vault.ico' + 'pin-vault-update.ps1' + 'pin-vault-update.cmd')) {
    $targetPath = Join-Path $installRoot $item
    if (Test-Path -LiteralPath $targetPath -PathType Leaf) {
      Remove-Item -LiteralPath $targetPath -Force
      Write-Host "removed file: $targetPath"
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

$updaterSource = Join-Path $sourceRoot 'pin-vault-update.ps1'
if (-not (Test-Path -LiteralPath $updaterSource -PathType Leaf)) {
  $updaterSource = Join-Path $PSScriptRoot 'pin-vault-update.ps1'
}
if (Test-Path -LiteralPath $updaterSource -PathType Leaf) {
  $updaterTarget = Join-Path $installRoot 'pin-vault-update.ps1'
  if (-not [string]::Equals($updaterSource, $updaterTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
    Copy-Item -LiteralPath $updaterSource -Destination $updaterTarget -Force
  }
  Write-Host "installed: $updaterTarget"

  $shimPath = Join-Path $installRoot 'pin-vault-update.cmd'
  $shimContent = "@echo off`r`npowershell.exe -NoProfile -ExecutionPolicy Bypass -File `"%~dp0pin-vault-update.ps1`" %*`r`n"
  [System.IO.File]::WriteAllText($shimPath, $shimContent, (New-Object System.Text.UTF8Encoding($false)))
  Write-Host "installed: $shimPath"
}

Write-PinVaultIco $icoPath
Write-Host "installed icon: $icoPath"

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

$guiTarget = Join-Path $installRoot 'pin-vault-gui.exe'
if (-not $NoShortcut) {
  Set-PinVaultShortcut $shortcutPath $guiTarget $installRoot $icoPath
  Write-Host "created shortcut: $shortcutPath"
}

if ($DesktopShortcut) {
  Set-PinVaultShortcut $desktopShortcutPath $guiTarget $installRoot $icoPath
  Write-Host "created desktop shortcut: $desktopShortcutPath"
}

Write-Host 'install complete (open a new terminal to use updated PATH)'
