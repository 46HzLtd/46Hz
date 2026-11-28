<#
.SYNOPSIS
Lets Git Bash fork on this PC: turns off "Force randomization for images" (Mandatory ASLR) for Git for
Windows' MSYS programs only, through Windows exploit protection's program settings.

.DESCRIPTION
Some PCs enforce Mandatory ASLR system-wide (Get-ProcessMitigation -System shows ASLR
ForceRelocateImages ON). It relocates msys-2.0.dll, which MSYS2 does not build for relocation, so every
fork child dies while its DLLs initialise (exit code 0xC0000142, "fork: Resource temporarily unavailable").
DEP is not the cause: 64-bit processes always run with DEP, and MSYS2 supports it.

This script adds one program setting per MSYS executable under <Git>\usr (by executable name, which is
how exploit protection keys program settings): ForceRelocateImages off, everything else as the system
says. Nine of those names also belong to Windows programs (bash.exe, find.exe, sort.exe, tar.exe, ...).
Windows programs are built with /DYNAMICBASE, so Mandatory ASLR changes nothing for them and the
exception leaves them as randomised as before. The system-wide settings are not touched.

Changing exploit protection is the PC owner's decision: run this yourself from an elevated PowerShell.
It first saves the current program settings to %LOCALAPPDATA%\46Hz\exploit-protection-<time>.xml.
Programs already running keep their old settings; open a new Git Bash afterwards.

.PARAMETER GitRoot
The Git for Windows folder (default: found from git.exe, else C:\Program Files\Git).

.PARAMETER Remove
Removes the exceptions this script adds (resets each of those program settings).

.EXAMPLE
.\scripts\windows-arm64\Add-GitBashAslrExceptions.ps1 -WhatIf
Lists what would change, changes nothing (no elevation needed).

.EXAMPLE
.\scripts\windows-arm64\Add-GitBashAslrExceptions.ps1
From an elevated PowerShell: adds the exceptions.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
  [string]$GitRoot,
  [switch]$Remove
)
$ErrorActionPreference = 'Stop'

if (-not $GitRoot) {
  $git = Get-Command git.exe -ErrorAction SilentlyContinue | Where-Object { $_.Source -like '*\cmd\git.exe' } | Select-Object -First 1
  $GitRoot = if ($git) { Split-Path (Split-Path $git.Source) } else { 'C:\Program Files\Git' }
}
$usr = Join-Path $GitRoot 'usr'
if (-not (Test-Path (Join-Path $usr 'bin\msys-2.0.dll'))) { throw "no MSYS runtime under $usr (pass -GitRoot)" }

# (.Name, not ForEach-Object Name: ForEach-Object -MemberName honours -WhatIf and would only pretend.)
$names = @(Get-ChildItem $usr -Recurse -Filter *.exe -File).Name | Sort-Object -Unique
$system = Get-ProcessMitigation -System
"Git for Windows: $GitRoot ($($names.Count) MSYS program names under usr)"
"System Mandatory ASLR (ForceRelocateImages): $($system.Aslr.ForceRelocateImages)"

$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $elevated -and -not $WhatIfPreference) { throw 'run this from an elevated PowerShell (or add -WhatIf to only list the changes)' }

if (-not $WhatIfPreference) {
  $dir = Join-Path $env:LOCALAPPDATA '46Hz'
  New-Item -ItemType Directory -Force $dir | Out-Null
  $backup = Join-Path $dir ("exploit-protection-{0:yyyyMMdd-HHmmss}.xml" -f (Get-Date))
  Get-ProcessMitigation -RegistryConfigFilePath $backup | Out-Null
  "saved the current program settings to $backup"
}

$changed = 0; $kept = 0
foreach ($n in $names) {
  $current = Get-ProcessMitigation -Name $n -ErrorAction SilentlyContinue
  $off = $current -and "$($current.Aslr.ForceRelocateImages)" -eq 'OFF'
  if ($Remove) {
    if (-not $off) { $kept++; continue }
    if ($PSCmdlet.ShouldProcess($n, 'reset the program setting (Mandatory ASLR back to the system default)')) { Set-ProcessMitigation -Name $n -Reset; $changed++ }
  } else {
    if ($off) { $kept++; continue }
    if ($PSCmdlet.ShouldProcess($n, 'turn off Force randomization for images (Mandatory ASLR)')) { Set-ProcessMitigation -Name $n -Disable ForceRelocateImages; $changed++ }
  }
}
if ($WhatIfPreference) { "would change $(@($names).Count - $kept) program setting(s); $kept already as wanted" }
else { "changed $changed program setting(s); $kept already as wanted. Open a new Git Bash to use them." }
