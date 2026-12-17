# Register the Windows logon task that unlocks pin-vault.
# Run this script in your own PowerShell session without elevation.
# Run again to update the task, or pass -Remove to unregister it.
#
# Modes:
#   Default (native): Runs pin-vault-gui.exe --unlock-on-logon without a console.
#   WSL (-Distro):    Runs wsl.exe to invoke pin-vault unlock --gui inside WSL.

[CmdletBinding()]
param(
  [string]$Distro = '',
  [string]$InstallDir = '',
  [string]$Vault = '',
  [ValidateSet('auto', 'native', 'wsl')]
  [string]$Mode = 'auto',
  [switch]$Native,
  [switch]$Remove
)

$ErrorActionPreference = 'Stop'
$taskName = 'pin-vault unlock'

if ($Remove) {
  if (Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue) {
    Unregister-ScheduledTask -TaskName $taskName -Confirm:$false
    Write-Host "removed: $taskName"
  }
  exit 0
}

if ($Native -and -not [string]::IsNullOrWhiteSpace($Distro)) {
  throw 'Cannot combine -Native with -Distro.'
}
if ($Mode -eq 'native' -and -not [string]::IsNullOrWhiteSpace($Distro)) {
  throw 'Cannot combine -Mode native with -Distro.'
}

$useWsl = $false
if ($Native -or $Mode -eq 'native') {
  $useWsl = $false
} elseif ($Mode -eq 'wsl' -or -not [string]::IsNullOrWhiteSpace($Distro)) {
  $useWsl = $true
}

function Quote-Arg([string]$value) {
  if ($value -match '[\s"]') {
    return '"' + ($value -replace '"', '\"') + '"'
  }
  return $value
}

$user = "$env:USERDOMAIN\$env:USERNAME"
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$common = @{
  AllowStartIfOnBatteries = $true
  DontStopIfGoingOnBatteries = $true
  ExecutionTimeLimit = [TimeSpan]::Zero
}

if (-not $useWsl) {
  $candidates = @()
  if (-not [string]::IsNullOrWhiteSpace($InstallDir)) {
    $candidates += (Join-Path $InstallDir 'pin-vault-gui.exe')
  }
  $candidates += (Join-Path $PSScriptRoot 'pin-vault-gui.exe')
  $repoRoot = Split-Path -Parent $PSScriptRoot
  $candidates += (Join-Path $repoRoot 'pin-vault-gui.exe')
  $candidates += (Join-Path $repoRoot 'target\release\pin-vault-gui.exe')
  $candidates += (Join-Path $repoRoot 'target\debug\pin-vault-gui.exe')

  $guiExe = $null
  foreach ($cand in $candidates) {
    if (Test-Path -LiteralPath $cand -PathType Leaf) {
      $guiExe = (Resolve-Path -LiteralPath $cand).Path
      break
    }
  }
  if (-not $guiExe) {
    $onPath = Get-Command 'pin-vault-gui.exe' -ErrorAction SilentlyContinue
    if ($onPath) {
      $guiExe = $onPath.Source
    }
  }
  if (-not $guiExe) {
    throw 'Cannot locate pin-vault-gui.exe. Build it or pass -InstallDir.'
  }

  $argList = @('--unlock-on-logon')
  if (-not [string]::IsNullOrWhiteSpace($Vault)) {
    $argList += '--vault'
    $argList += (Quote-Arg $Vault)
  }
  $argString = $argList -join ' '

  $action = New-ScheduledTaskAction -Execute $guiExe -Argument $argString
  $settings = New-ScheduledTaskSettingsSet @common
  Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings -RunLevel Limited -Force | Out-Null
  Write-Host "registered: $taskName  (native GUI, at logon of $user)"
} else {
  if ([string]::IsNullOrWhiteSpace($Distro)) {
    $Distro = 'Ubuntu-24.04'
  }

  $wslBin = ''
  if (-not [string]::IsNullOrWhiteSpace($InstallDir)) {
    $wslBin = "$InstallDir/pin-vault"
    & wsl.exe -d $Distro -- test -x $wslBin
    if ($LASTEXITCODE -ne 0) {
      throw "pin-vault is not executable inside ${Distro}: $wslBin"
    }
  } else {
    $resolved = (& wsl.exe -d $Distro -- sh -c 'command -v pin-vault 2>/dev/null || { [ -x "$HOME/.local/bin/pin-vault" ] && printf %s "$HOME/.local/bin/pin-vault"; } || { [ -x "$HOME/.cargo/bin/pin-vault" ] && printf %s "$HOME/.cargo/bin/pin-vault"; }') -replace "`0", ''
    $wslBin = ($resolved | Select-Object -First 1).Trim()
    if (-not $wslBin) {
      throw "Cannot locate pin-vault inside ${Distro}. Install it on PATH or pass -InstallDir."
    }
  }

  if ([string]::IsNullOrWhiteSpace($Vault)) {
    $wslArgs = "-d $Distro --exec $(Quote-Arg $wslBin) unlock --gui"
  } else {
    $wslArgs = "-d $Distro -- env $(Quote-Arg "PIN_VAULT_HOME=$Vault") $(Quote-Arg $wslBin) unlock --gui"
  }

  $action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\wsl.exe" -Argument $wslArgs
  $settings = New-ScheduledTaskSettingsSet @common
  Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings -RunLevel Limited -Force | Out-Null
  Write-Host "registered: $taskName  (WSL $Distro --gui, at logon of $user)"
}

Write-Host ''
Write-Host "test without rebooting:  Start-ScheduledTask -TaskName '$taskName'"
