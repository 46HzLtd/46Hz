<#
.SYNOPSIS
  Registers a monthly Windows scheduled task that refreshes the 46Hz offline IP-to-ASN table (Update-AsnData.ps1).

.DESCRIPTION
  hz-server looks up the network (ASN number and name) of a visitor's own connection in an offline table
  (HZ_ASN_DATA_PATH, an iptoasn.com TSV) only to show it to that visitor on /diagnosis; origin records store no
  network. The table is optional. This script registers a scheduled task that keeps it current:

  - Task \46Hz\ASN table update (-TaskPath, -TaskName), run as SYSTEM with highest privileges, on day -DayOfMonth
    of every month at -At local time (up to 30 minutes later at random). A start missed while the PC was off runs
    as soon as it is back; it runs only when a network is available and is stopped after 30 minutes.
  - The task runs Update-AsnData.ps1 (the copy next to this script) with Windows PowerShell, or with PowerShell 7
    when it is installed for all users:
      powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <Update-AsnData.ps1> -Path <table>
    Update-AsnData.ps1 downloads the table from iptoasn.com, checks every row and the row count, and replaces the
    file only when it checks out. A failed run leaves the current table in place (no table means /diagnosis shows
    an unknown network; submissions are never blocked). hz-server reads a changed file by itself.
  - The table is HZ_ASN_DATA_PATH from hz-server.env in the service folder (-InstallDir), resolved against that
    folder the way hz-server resolves it, or data\ip2asn-combined.tsv in that folder when the file does not set
    it. -AsnDataPath overrides both. The environment file is read for that one line only; nothing else from it is
    printed or kept.

  Everything the task will do is printed before anything changes; -WhatIf prints it and changes nothing (and
  needs no elevated prompt). Registering needs an elevated PowerShell. An existing task of the same name is
  replaced. -RunNow starts the task once right after registering (the first download). -Unregister removes it.

  Because SYSTEM runs the task, the script refuses when anyone but Administrators (the group and its members),
  SYSTEM, TrustedInstaller and the account running this script owns or could change Update-AsnData.ps1 or its
  folder, or (with service accounts also allowed) the folder the table is written to: whoever can change what
  SYSTEM runs or where it writes controls the PC. Lock the service folder down first (CHECKLIST.md, the service
  folder step).

  Check a run with:
    Get-ScheduledTaskInfo -TaskPath '\46Hz\' -TaskName 'ASN table update'   (LastTaskResult 0 = success)

.PARAMETER InstallDir
  The service folder (hz-server.exe, hz-server.env). Default: the folder of this script, which is the service
  folder when the release zip was unpacked there.

.PARAMETER EnvFile
  The service's environment file. Default: hz-server.env in -InstallDir.

.PARAMETER AsnDataPath
  The table to keep current. Default: see the description.

.PARAMETER DayOfMonth
  The day of the month the task runs (1 to 28, default 1).

.PARAMETER At
  The local time it runs, HH:mm (default 04:30).

.PARAMETER PowerShellPath
  The PowerShell that runs Update-AsnData.ps1. Default: PowerShell 7 under Program Files when present, otherwise
  Windows PowerShell.

.EXAMPLE
  .\Register-AsnUpdateTask.ps1 -WhatIf
  Shows the task it would register.

.EXAMPLE
  .\Register-AsnUpdateTask.ps1 -RunNow
  Registers the task and downloads the table once now.

.EXAMPLE
  .\Register-AsnUpdateTask.ps1 -Unregister
#>
[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'Medium')]
param(
    [string]$InstallDir,
    [string]$EnvFile,
    [string]$AsnDataPath,
    [ValidateRange(1, 28)]
    [int]$DayOfMonth = 1,
    [ValidatePattern('^([01][0-9]|2[0-3]):[0-5][0-9]$')]
    [string]$At = '04:30',
    [ValidateNotNullOrEmpty()]
    [string]$TaskName = 'ASN table update',
    [ValidatePattern('^\\([^\\]+\\)*$')]
    [string]$TaskPath = '\46Hz\',
    [string]$PowerShellPath,
    [switch]$RunNow,
    [switch]$Unregister
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

$DefaultAsnDataPath = 'data\ip2asn-combined.tsv'
$AsnSource = 'https://iptoasn.com/data/ip2asn-combined.tsv.gz'

# Accounts allowed to change what the task runs: Administrators, SYSTEM, TrustedInstaller.
$TrustedSids = @(
    'S-1-5-32-544',
    'S-1-5-18',
    'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
)
# Rights that let a principal change a file, or add, replace or remove files in a folder, or take it over.
$WriteRights = [int64][System.Security.AccessControl.FileSystemRights]'WriteData, AppendData, Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership'
# GENERIC_ALL and GENERIC_WRITE, should an ACE carry them unmapped.
$GenericWriteRights = [int64]0x50000000

function Resolve-FullPath([string]$Path) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
}

function Test-Elevated {
    try {
        $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = New-Object System.Security.Principal.WindowsPrincipal($identity)
        $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
    } catch {
        $false
    }
}

function Get-AccountName([string]$Sid) {
    try {
        (New-Object System.Security.Principal.SecurityIdentifier($Sid)).Translate([System.Security.Principal.NTAccount]).Value
    } catch {
        $Sid
    }
}

# The principals other than $Trusted (and service SIDs when $AllowServices) that own $Path or could change it.
function Get-UntrustedWriters([string]$Path, [string[]]$Trusted, [switch]$AllowServices) {
    $acl = Get-Acl -LiteralPath $Path
    $found = @()
    $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    $isTrusted = { param($sid) ($Trusted -contains $sid) -or ($AllowServices -and $sid.StartsWith('S-1-5-80-')) }
    if (-not (& $isTrusted $owner)) {
        $found += "$(Get-AccountName $owner) (owner)"
    }
    foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -ne [System.Security.AccessControl.AccessControlType]::Allow) {
            continue
        }
        # An inherit-only entry applies to what is inside a folder, not to the folder itself.
        if (([int]$rule.PropagationFlags -band [int][System.Security.AccessControl.PropagationFlags]::InheritOnly) -ne 0) {
            continue
        }
        $sid = $rule.IdentityReference.Value
        if (& $isTrusted $sid) {
            continue
        }
        $mask = [int64]$rule.FileSystemRights
        if ((($mask -band $WriteRights) -ne 0) -or (($mask -band $GenericWriteRights) -ne 0)) {
            $found += Get-AccountName $sid
        }
    }
    $found | Select-Object -Unique
}

# The value of KEY in an hz-server environment file (KEY=VALUE lines, # comments, one pair of quotes removed),
# or $null when it is not set. Only this key is read.
function Get-EnvFileValue([string]$Path, [string]$Key) {
    foreach ($raw in [System.IO.File]::ReadAllLines($Path)) {
        $line = $raw.Trim().TrimStart([char]0xFEFF)
        if ($line.Length -eq 0 -or $line.StartsWith('#')) {
            continue
        }
        $equals = $line.IndexOf('=')
        # hz-server matches keys case-sensitively.
        if ($equals -lt 1 -or $line.Substring(0, $equals).Trim() -cne $Key) {
            continue
        }
        $value = $line.Substring($equals + 1).Trim()
        if ($value.Length -ge 2 -and (($value.StartsWith('"') -and $value.EndsWith('"')) -or ($value.StartsWith("'") -and $value.EndsWith("'")))) {
            $value = $value.Substring(1, $value.Length - 2)
        }
        if ($value.Length -eq 0) {
            return $null
        }
        return $value
    }
    return $null
}

# The members of the local Administrators group (they can elevate anyway), or nothing when they cannot be read.
function Get-LocalAdministratorSids {
    try {
        $group = Get-CimInstance -ClassName Win32_Group -Filter "LocalAccount = TRUE AND SID = 'S-1-5-32-544'"
        if ($null -eq $group) {
            return
        }
        foreach ($member in @(Get-CimAssociatedInstance -InputObject $group -Association Win32_GroupUser -ErrorAction Stop)) {
            $sidProperty = $member.CimInstanceProperties['SID']
            if ($null -ne $sidProperty -and -not [string]::IsNullOrWhiteSpace([string]$sidProperty.Value)) {
                [string]$sidProperty.Value
            }
        }
    } catch {
        # Only the built-in accounts and the current account are trusted then.
    }
}

# A line naming who could change $Path, or nothing. Without an elevated prompt (-WhatIf) a permission that
# cannot be read is reported as a warning instead.
function Get-WriteProblem([string]$Path, [string[]]$Trusted, [switch]$AllowServices) {
    try {
        $writers = @(Get-UntrustedWriters $Path $Trusted -AllowServices:$AllowServices)
    } catch {
        if ($WhatIfPreference) {
            Write-Warning "Cannot read the permissions of $Path without an elevated prompt: $($_.Exception.Message)"
            return
        }
        throw
    }
    if ($writers.Count -gt 0) {
        "$Path can be changed by: $($writers -join ', ')"
    }
}

function ConvertTo-XmlText([string]$Value) {
    [System.Security.SecurityElement]::Escape($Value)
}

$elevated = Test-Elevated
$taskFullName = "$TaskPath$TaskName"

# --- Unregister --------------------------------------------------------------------------------------------------

if ($Unregister) {
    if (-not $elevated -and -not $WhatIfPreference) {
        throw 'Removing a scheduled task needs an elevated PowerShell (Run as administrator).'
    }
    $existing = Get-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -ErrorAction SilentlyContinue
    if ($null -eq $existing) {
        Write-Host "No scheduled task $taskFullName is registered; nothing to remove."
        return
    }
    if ($PSCmdlet.ShouldProcess($taskFullName, 'Unregister the scheduled task')) {
        Unregister-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -Confirm:$false
        Write-Host "Removed the scheduled task $taskFullName. The ASN table itself was left in place."
    }
    return
}

# --- What the task will run --------------------------------------------------------------------------------------

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $InstallDir = $PSScriptRoot
}
$installPath = (Resolve-FullPath $InstallDir).TrimEnd([char[]]'\/')
if (-not (Test-Path -LiteralPath $installPath -PathType Container)) {
    throw "The service folder $installPath does not exist (pass -InstallDir)."
}

$updateScript = Join-Path $PSScriptRoot 'Update-AsnData.ps1'
if (-not (Test-Path -LiteralPath $updateScript -PathType Leaf)) {
    throw "Update-AsnData.ps1 is not next to this script ($updateScript)."
}
$updateScript = (Resolve-Path -LiteralPath $updateScript).ProviderPath

if ([string]::IsNullOrWhiteSpace($EnvFile)) {
    $envPath = Join-Path $installPath 'hz-server.env'
} else {
    $envPath = Resolve-FullPath $EnvFile
}
$envFolder = Split-Path -Parent $envPath

$tableSource = ''
if (-not [string]::IsNullOrWhiteSpace($AsnDataPath)) {
    $tablePath = Resolve-FullPath $AsnDataPath
    $tableSource = '-AsnDataPath'
} else {
    $configured = $null
    if (Test-Path -LiteralPath $envPath -PathType Leaf) {
        try {
            $configured = Get-EnvFileValue $envPath 'HZ_ASN_DATA_PATH'
            if ($null -eq $configured) {
                $tableSource = "the default; $envPath does not set HZ_ASN_DATA_PATH"
            } else {
                $tableSource = "HZ_ASN_DATA_PATH in $envPath"
            }
        } catch {
            if (-not $WhatIfPreference) {
                throw "Cannot read $($envPath): $($_.Exception.Message) (run from an elevated PowerShell, or pass -AsnDataPath)."
            }
            Write-Warning "Cannot read $envPath without an elevated prompt; showing the default table path."
            $tableSource = "the default; $envPath could not be read"
        }
    } else {
        if (-not (Test-Path -LiteralPath (Join-Path $installPath 'hz-server.exe') -PathType Leaf)) {
            $message = "Neither hz-server.exe nor hz-server.env is in $($installPath): pass -InstallDir with the service folder (or -AsnDataPath)."
            if (-not $WhatIfPreference) {
                throw $message
            }
            Write-Warning "$message A folder only Administrators can open looks empty without an elevated prompt."
        }
        $tableSource = "the default; there is no $envPath"
    }
    if ($null -eq $configured) {
        $configured = $DefaultAsnDataPath
    }
    if ([System.IO.Path]::IsPathRooted($configured)) {
        $tablePath = [System.IO.Path]::GetFullPath($configured)
    } else {
        $tablePath = [System.IO.Path]::GetFullPath((Join-Path $envFolder $configured))
    }
}
$tableFolder = Split-Path -Parent $tablePath
if ([string]::IsNullOrWhiteSpace($tableFolder) -or [string]::IsNullOrWhiteSpace((Split-Path -Leaf $tablePath))) {
    throw "Invalid table path: $tablePath"
}

if ([string]::IsNullOrWhiteSpace($PowerShellPath)) {
    $pwsh7 = $null
    if ($env:ProgramFiles) {
        $pwsh7 = Join-Path $env:ProgramFiles 'PowerShell\7\pwsh.exe'
    }
    if ($null -ne $pwsh7 -and (Test-Path -LiteralPath $pwsh7 -PathType Leaf)) {
        $PowerShellPath = $pwsh7
    } else {
        $PowerShellPath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    }
}
$PowerShellPath = Resolve-FullPath $PowerShellPath
if (-not (Test-Path -LiteralPath $PowerShellPath -PathType Leaf)) {
    throw "PowerShell was not found at $PowerShellPath (pass -PowerShellPath)."
}

$taskArguments = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$updateScript`" -Path `"$tablePath`""
$hour = [int]$At.Substring(0, 2)
$minute = [int]$At.Substring(3, 2)
# The trigger takes its time of day from here; starting tomorrow, no run counts as missed at registration.
$startBoundary = (Get-Date).Date.AddDays(1).AddHours($hour).AddMinutes($minute).ToString("yyyy-MM-dd'T'HH:mm:ss", [System.Globalization.CultureInfo]::InvariantCulture)
$existing = Get-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -ErrorAction SilentlyContinue

Write-Host '46Hz: monthly update of the offline IP-to-ASN table'
if ($null -ne $existing) {
    Write-Host "  Task:     $taskFullName (replaces the task of that name)"
} else {
    Write-Host "  Task:     $taskFullName"
}
Write-Host '  Runs as:  SYSTEM, highest privileges'
Write-Host "  When:     day $DayOfMonth of every month at $At local time (up to 30 minutes later at random);"
Write-Host '            a missed start runs when the PC is back; only with a network; stopped after 30 minutes'
Write-Host "  Runs:     `"$PowerShellPath`" $taskArguments"
Write-Host "  In:       $installPath"
Write-Host "  Table:    $tablePath ($tableSource)"
Write-Host "  Source:   $AsnSource (the file is replaced only after every row checks out)"

# --- Refusals ----------------------------------------------------------------------------------------------------

if (-not $elevated -and -not $WhatIfPreference) {
    throw 'Registering a task that runs as SYSTEM needs an elevated PowerShell (Run as administrator). Add -WhatIf to only see what it would do.'
}

$trusted = @($TrustedSids) + @(Get-LocalAdministratorSids)
try {
    $trusted += [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
} catch {
    # No identity to add: only the accounts above are trusted.
}

$problems = @()
foreach ($path in @($updateScript, (Split-Path -Parent $updateScript))) {
    $problems += @(Get-WriteProblem $path $trusted)
}
# The folder the table is written to (or its nearest existing parent): a folder others can write lets them
# redirect what SYSTEM writes.
$checkFolder = $tableFolder
while (-not [string]::IsNullOrWhiteSpace($checkFolder) -and -not (Test-Path -LiteralPath $checkFolder -PathType Container)) {
    $checkFolder = Split-Path -Parent $checkFolder
}
if (-not [string]::IsNullOrWhiteSpace($checkFolder)) {
    $problems += @(Get-WriteProblem $checkFolder $trusted -AllowServices)
}
if ($problems.Count -gt 0) {
    $detail = $problems -join [Environment]::NewLine
    $message = "Refused: SYSTEM would run or write files that other accounts can change:$([Environment]::NewLine)$detail$([Environment]::NewLine)Lock the service folder down first (the service folder step of CHECKLIST.md), for example:$([Environment]::NewLine)  icacls `"$installPath`" /inheritance:r /grant:r `"*S-1-5-32-544:(OI)(CI)F`" `"*S-1-5-18:(OI)(CI)F`""
    if ($WhatIfPreference) {
        Write-Warning $message
    } else {
        throw $message
    }
}

$serviceDataFolder = Join-Path $installPath 'data'
if (-not [string]::Equals($tableFolder.TrimEnd([char[]]'\/'), $serviceDataFolder, [System.StringComparison]::OrdinalIgnoreCase)) {
    Write-Warning "The table is outside $($serviceDataFolder), where the service can read new files. Let the service read new files in its folder (a grant on the file alone is lost when the file is replaced):$([Environment]::NewLine)  icacls `"$tableFolder`" /grant `"NT SERVICE\hz-server:(OI)(RX)`""
}

# --- Register ----------------------------------------------------------------------------------------------------

$months = (@('January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December') |
        ForEach-Object { "<$_ />" }) -join ''
$description = 'Refreshes the offline IP-to-ASN table of 46Hz with Update-AsnData.ps1 (registered by Register-AsnUpdateTask.ps1). A failed run leaves the current table in place.'

$taskXml = @"
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>$(ConvertTo-XmlText $description)</Description>
  </RegistrationInfo>
  <Triggers>
    <CalendarTrigger>
      <StartBoundary>$startBoundary</StartBoundary>
      <Enabled>true</Enabled>
      <RandomDelay>PT30M</RandomDelay>
      <ScheduleByMonth>
        <DaysOfMonth>
          <Day>$DayOfMonth</Day>
        </DaysOfMonth>
        <Months>$months</Months>
      </ScheduleByMonth>
    </CalendarTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>S-1-5-18</UserId>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>true</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT30M</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>$(ConvertTo-XmlText $PowerShellPath)</Command>
      <Arguments>$(ConvertTo-XmlText $taskArguments)</Arguments>
      <WorkingDirectory>$(ConvertTo-XmlText $installPath)</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"@

if ($PSCmdlet.ShouldProcess($taskFullName, 'Register a monthly scheduled task that runs Update-AsnData.ps1 as SYSTEM')) {
    # The XML names SYSTEM by its SID; -User names it again in this PC's language (no password is involved).
    $systemAccount = (New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')).Translate([System.Security.Principal.NTAccount]).Value
    $null = Register-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -Xml $taskXml -User $systemAccount -Force
    Write-Host "Registered $taskFullName."
    if ($RunNow) {
        Start-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName
        Write-Host 'Started it once now. In a minute, check the result (LastTaskResult 0 = success):'
    } else {
        Write-Host 'Run it once now with Start-ScheduledTask, then check the result (LastTaskResult 0 = success):'
        Write-Host "  Start-ScheduledTask -TaskPath '$TaskPath' -TaskName '$TaskName'"
    }
    Write-Host "  Get-ScheduledTaskInfo -TaskPath '$TaskPath' -TaskName '$TaskName' | Select-Object LastRunTime, LastTaskResult, NextRunTime"
}
