<#
.SYNOPSIS
  Keeps Caddy's default_bind on the server's current IPv4 address (HTTP/3 on a DHCP address).

.DESCRIPTION
  On Windows a QUIC socket listening on :: cannot tell which address a request arrived at, so Caddy serves HTTP/3
  for 46Hz only when it is bound to the server's exact address with the global option `default_bind <address>`
  (Caddyfile.example, HTTP/3). When that address comes from DHCP it can change, and Caddy bound to an address the PC
  no longer has cannot listen at all. This script fixes the Caddyfile when that happens:

  1. It reads the one active `default_bind` line of the Caddyfile (-CaddyfilePath). Without one there is nothing to
     watch and it stops (exit 0). The line keeps any other address on it (an IPv6 address, which must be static: it
     is not watched); exactly one plain IPv4 address on it is watched.
  2. When that address is still assigned to a non-overlay interface on this PC (or to -InterfaceAlias when given), it
     makes sure the Caddy service (-ServiceName) runs: a stopped service (after a restart that failed, for example) is
     started, and that start is logged. A disabled service, or one that is starting, stopping or paused, is left alone.
     Otherwise the current address is the IPv4 address of the network interface that holds the default route
     (-CurrentAddress overrides it). Overlay/VPN interfaces (ZeroTier, Tailscale, WireGuard, Wintun, WSL) and
     placeholder default routes (NextHop 25.255.255.254 or RouteMetric >= 9000) are ignored, and a public default_bind
     never switches to a private/non-public IPv4 address.
  3. It writes a candidate copy of the Caddyfile next to it with that one address changed and runs `caddy validate`
     on the copy. Validation runs with a fresh, private Caddy data folder next to the Caddyfile (deleted
     afterwards), so it never touches the certificates and keys of the running Caddy; its output is discarded (the
     Cloudflare module can print its API token).
  4. When validation fails, the copy is deleted: the Caddyfile was never changed and Caddy is left as it is. When
     it passes, the copy replaces the Caddyfile in one step ([IO.File]::Replace, which keeps the file's permissions)
     and the previous file is kept byte for byte as <Caddyfile>.bind-watch-backup. Then it restarts the Caddy
     service: the admin API is off, so a restart is the only way Caddy reads the file.

  Each attempted change or service start writes one line to -LogPath: the time (UTC), the addresses and the result.
  Nothing about visitors is read or written. Exit codes: 0 nothing to do, changed or started, 1 the change, the
  check or the start failed (validation, replacing the file, the restart or the start), 2 a configuration problem
  (no Caddyfile, caddy.exe or service, an unclear default_bind line, files other accounts can change), 3 no current
  address (the network is not up yet, or several addresses).

  -Check runs the same `caddy validate` (fresh data folder, output discarded) on the unchanged Caddyfile and logs one
  line with the result: exit 0 when it passes, 1 when it fails. It shows that SYSTEM can validate the file before an
  address change needs it.

  -Install registers two scheduled tasks that run this script as SYSTEM with the same -CaddyfilePath, -CaddyPath,
  -ServiceName and -LogPath: \46Hz\Caddy bind watch (-TaskPath, -TaskName) at startup and every 5 minutes, and
  \46Hz\Caddy bind watch check, which runs -Check at startup. It then runs the check task once and prints its result
  (LastTaskResult 0: SYSTEM can validate the Caddyfile; exit 1 when it cannot). -Uninstall removes both. Both need an
  elevated PowerShell; -WhatIf shows what would happen and changes nothing.

  Because SYSTEM runs the tasks and caddy.exe, the script refuses (at -Install, at -Check and before every change or
  start) when anyone but Administrators (the group and its members), SYSTEM, TrustedInstaller and the account
  running it owns or could change this script, caddy.exe, the Caddyfile or their folders: whoever can change what
  SYSTEM runs controls the PC. Lock C:\Caddy down first (CHECKLIST.md, section 4).

  Windows PowerShell 5.1 or PowerShell 7. ASCII only, like the other packaged scripts.

.PARAMETER CaddyfilePath
  The Caddyfile (default C:\Caddy\Caddyfile).

.PARAMETER CaddyPath
  caddy.exe (default: caddy.exe next to the Caddyfile).

.PARAMETER ServiceName
  The Caddy service (default caddy).

.PARAMETER LogPath
  The log file (default: bind-watch.log next to the Caddyfile).

.PARAMETER CurrentAddress
  Use this IPv4 address instead of the one of the default route's interface.

.PARAMETER InterfaceAlias
  Watch only this network interface (for example 'Ethernet'). Forwarded to the scheduled tasks by -Install. When
  omitted, overlay/VPN interfaces and placeholder default routes are ignored automatically.

.PARAMETER Check
  Only validate the unchanged Caddyfile and log the result.

.EXAMPLE
  .\Watch-CaddyBind.ps1 -WhatIf
  Shows whether default_bind would change, and to what.

.EXAMPLE
  .\Watch-CaddyBind.ps1 -Install
  Registers the tasks (at startup and every 5 minutes, as SYSTEM) and runs the check once.

.EXAMPLE
  Get-ScheduledTaskInfo -TaskPath '\46Hz\' -TaskName 'Caddy bind watch check'
  LastTaskResult is the exit code of the last check (0: SYSTEM can validate the Caddyfile).
#>
[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'Medium')]
param(
    [string]$CaddyfilePath = 'C:\Caddy\Caddyfile',
    [string]$CaddyPath,
    [ValidateNotNullOrEmpty()]
    [string]$ServiceName = 'caddy',
    [string]$LogPath,
    [string]$CurrentAddress,
    [ValidatePattern('^[^"`\r\n]*$')]
    [string]$InterfaceAlias,
    [ValidateNotNullOrEmpty()]
    [string]$TaskName = 'Caddy bind watch',
    [ValidatePattern('^\\([^\\]+\\)*$')]
    [string]$TaskPath = '\46Hz\',
    [string]$PowerShellPath,
    [switch]$Check,
    [switch]$Install,
    [switch]$Uninstall
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

if (@(@($Check.IsPresent, $Install.IsPresent, $Uninstall.IsPresent) | Where-Object { $_ }).Count -gt 1) {
    throw 'Use only one of -Check, -Install and -Uninstall.'
}

# Loaded up front: with -WhatIf, loading them on first use would print a line for each alias they define.
$savedWhatIf = $WhatIfPreference
$WhatIfPreference = $false
Import-Module CimCmdlets, NetTCPIP, ScheduledTasks -NoClobber -ErrorAction SilentlyContinue
$WhatIfPreference = $savedWhatIf

# Accounts allowed to change what SYSTEM runs: Administrators, SYSTEM, TrustedInstaller.
$TrustedSids = @(
    'S-1-5-32-544',
    'S-1-5-18',
    'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
)
# Rights that let a principal change a file, or add, replace or remove files in a folder, or take it over.
$WriteRights = [int64][System.Security.AccessControl.FileSystemRights]'WriteData, AppendData, Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership'
# GENERIC_ALL and GENERIC_WRITE, should an ACE carry them unmapped.
$GenericWriteRights = [int64]0x50000000
# Task Scheduler's LastTaskResult while a task is running, and before it ever ran.
$TaskRunning = 267009
$TaskNeverRan = 267011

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

# The principals other than $Trusted that own $Path or could change it.
function Get-UntrustedWriters([string]$Path, [string[]]$Trusted) {
    $acl = Get-Acl -LiteralPath $Path
    $found = @()
    $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    if ($Trusted -notcontains $owner) {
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
        if ($Trusted -contains $sid) {
            continue
        }
        $mask = [int64]$rule.FileSystemRights
        if ((($mask -band $WriteRights) -ne 0) -or (($mask -band $GenericWriteRights) -ne 0)) {
            $found += Get-AccountName $sid
        }
    }
    $found | Select-Object -Unique
}

# Lines naming who could change the files SYSTEM runs or rewrites, or nothing.
function Get-WriteProblems([string[]]$Paths) {
    $trusted = @($TrustedSids) + @(Get-LocalAdministratorSids)
    try {
        $trusted += [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    } catch {
        # No identity to add: only the accounts above are trusted.
    }
    foreach ($path in @($Paths | Where-Object { Test-Path -LiteralPath $_ })) {
        $writers = @(Get-UntrustedWriters $path $trusted)
        if ($writers.Count -gt 0) {
            "$path can be changed by: $($writers -join ', ')"
        }
    }
}

function ConvertTo-XmlText([string]$Value) {
    [System.Security.SecurityElement]::Escape($Value)
}

function Test-IPv4([string]$Text) {
    $parsed = $null
    ($Text -match '^\d{1,3}(\.\d{1,3}){3}$') -and [System.Net.IPAddress]::TryParse($Text, [ref]$parsed)
}

# Globally routable unicast IPv4 (excludes RFC 1918, CGNAT 100.64/10, loopback, link-local, 0/8, multicast/reserved).
# RFC 5737 documentation ranges remain allowed so tests using 198.51.100.x exercise the public-address path.
function Test-PublicIPv4([string]$Text) {
    $parsed = $null
    if (-not (Test-IPv4 $Text) -or -not [System.Net.IPAddress]::TryParse($Text, [ref]$parsed)) {
        return $false
    }
    $bytes = $parsed.GetAddressBytes()
    if ($bytes.Length -ne 4) {
        return $false
    }
    if ($bytes[0] -eq 0 -or $bytes[0] -eq 10 -or $bytes[0] -eq 127 -or $bytes[0] -ge 224) {
        return $false
    }
    if ($bytes[0] -eq 100 -and ($bytes[1] -band 0xC0) -eq 64) {
        return $false
    }
    if ($bytes[0] -eq 169 -and $bytes[1] -eq 254) {
        return $false
    }
    if ($bytes[0] -eq 172 -and ($bytes[1] -band 0xF0) -eq 16) {
        return $false
    }
    if ($bytes[0] -eq 192 -and $bytes[1] -eq 168) {
        return $false
    }
    $true
}

# Virtual overlay/VPN adapters must not hijack a server's public Caddy default_bind during a DHCP blip.
function Test-OverlayInterface([string]$Alias) {
    (-not [string]::IsNullOrWhiteSpace($Alias)) -and ($Alias -match '(?i)^(ZeroTier|Tailscale|WireGuard|Wintun|vEthernet \(WSL)')
}

# ZeroTier on Windows installs a placeholder 0.0.0.0/0 route (NextHop 25.255.255.254, RouteMetric 9999) for NLA.
function Test-UsableDefaultRoute($Route) {
    if ($null -eq $Route) {
        return $false
    }
    if ([string]$Route.NextHop -eq '25.255.255.254') {
        return $false
    }
    if ([int64]$Route.RouteMetric -ge 9000) {
        return $false
    }
    $true
}

function Select-InterfaceIPv4([int]$InterfaceIndex, [bool]$RequirePublic) {
    $addresses = @(Get-NetIPAddress -InterfaceIndex $InterfaceIndex -AddressFamily IPv4 -PolicyStore ActiveStore -ErrorAction SilentlyContinue |
            Where-Object {
                [string]$_.AddressState -eq 'Preferred' -and
                -not $_.IPAddress.StartsWith('169.254.') -and
                ((-not $RequirePublic) -or (Test-PublicIPv4 $_.IPAddress))
            })
    if ($addresses.Count -eq 1) {
        return $addresses[0].IPAddress
    }
    $dhcp = @($addresses | Where-Object { [string]$_.PrefixOrigin -eq 'Dhcp' })
    if ($dhcp.Count -eq 1) {
        return $dhcp[0].IPAddress
    }
    return $null
}

# The IPv4 address of the connected interface that holds the default route (lowest route plus interface metric),
# or of -InterfaceAlias when pinned, or $null when there is none or it has several usable addresses and none of them
# alone came from DHCP.
function Get-DefaultRouteAddress([bool]$RequirePublic, [string]$OnlyInterfaceAlias) {
    if (-not [string]::IsNullOrWhiteSpace($OnlyInterfaceAlias)) {
        $interface = Get-NetIPInterface -InterfaceAlias $OnlyInterfaceAlias -AddressFamily IPv4 -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($null -eq $interface -or [string]$interface.ConnectionState -ne 'Connected') {
            return $null
        }
        return Select-InterfaceIPv4 ([int]$interface.InterfaceIndex) $RequirePublic
    }
    $bestAddress = $null
    $bestMetric = [int64]::MaxValue
    foreach ($route in @(Get-NetRoute -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -PolicyStore ActiveStore -ErrorAction SilentlyContinue)) {
        if (-not (Test-UsableDefaultRoute $route)) {
            continue
        }
        $interface = Get-NetIPInterface -InterfaceIndex $route.InterfaceIndex -AddressFamily IPv4 -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($null -eq $interface -or [string]$interface.ConnectionState -ne 'Connected') {
            continue
        }
        if (Test-OverlayInterface ([string]$interface.InterfaceAlias)) {
            continue
        }
        $candidate = Select-InterfaceIPv4 ([int]$route.InterfaceIndex) $RequirePublic
        if ($null -eq $candidate) {
            continue
        }
        $metric = [int64]$route.RouteMetric + [int64]$interface.InterfaceMetric
        if ($metric -lt $bestMetric) {
            $bestAddress = $candidate
            $bestMetric = $metric
        }
    }
    return $bestAddress
}

function Test-AddressAssigned([string]$Address, [string]$OnlyInterfaceAlias) {
    $found = @(Get-NetIPAddress -AddressFamily IPv4 -IPAddress $Address -PolicyStore ActiveStore -ErrorAction SilentlyContinue |
            Where-Object {
                [string]$_.AddressState -eq 'Preferred' -and (
                    (-not [string]::IsNullOrWhiteSpace($OnlyInterfaceAlias) -and [string]$_.InterfaceAlias -eq $OnlyInterfaceAlias) -or
                    ([string]::IsNullOrWhiteSpace($OnlyInterfaceAlias) -and -not (Test-OverlayInterface ([string]$_.InterfaceAlias)))
                )
            })
    $found.Count -gt 0
}

function Write-WatchLog([string]$Message) {
    $line = "$([DateTime]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", [System.Globalization.CultureInfo]::InvariantCulture)) $Message"
    Write-Output $line
    try {
        [System.IO.File]::AppendAllText($script:logFile, $line + [Environment]::NewLine, (New-Object System.Text.UTF8Encoding($false)))
    } catch {
        Write-Warning "Cannot write $($script:logFile): $($_.Exception.Message)"
    }
}

# Runs `caddy validate` on $Path with a fresh, private data and config folder next to the Caddyfile (deleted
# afterwards) and returns its exit code (-1 when it could not run). caddy validate loads and provisions the whole
# file (the Cloudflare token included) without starting it; the keys it may create in that folder are thrown away
# with it. Its output is discarded: the Cloudflare module can print the API token.
function Invoke-CaddyValidate([string]$Path) {
    $dataDir = Join-Path $script:caddyFolder ('.bind-watch-' + [Guid]::NewGuid().ToString('N'))
    $exitCode = -1
    $savedData = $env:XDG_DATA_HOME
    $savedConfig = $env:XDG_CONFIG_HOME
    try {
        $null = New-Item -ItemType Directory -Path $dataDir
        $env:XDG_DATA_HOME = $dataDir
        $env:XDG_CONFIG_HOME = $dataDir
        # Windows PowerShell 5.1 turns a native program's stderr into errors, which 'Stop' would throw.
        $ErrorActionPreference = 'Continue'
        $null = & $script:caddyExe validate --config $Path --adapter caddyfile 2>&1
        $exitCode = $LASTEXITCODE
    } catch {
        $exitCode = -1
    } finally {
        $ErrorActionPreference = 'Stop'
        $env:XDG_DATA_HOME = $savedData
        $env:XDG_CONFIG_HOME = $savedConfig
        Remove-Item -LiteralPath $dataDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    $exitCode
}

# Removes what a run stopped half way (the tasks' 5-minute limit) left next to the Caddyfile: validation data
# folders and candidate copies older than 10 minutes, so never those of a run still going.
function Remove-BindWatchLeftovers {
    $cutoff = [DateTime]::UtcNow.AddMinutes(-10)
    foreach ($item in @(Get-ChildItem -LiteralPath $script:caddyFolder -Force -ErrorAction SilentlyContinue)) {
        $isData = $item.PSIsContainer -and $item.Name.StartsWith('.bind-watch-')
        $isCandidate = (-not $item.PSIsContainer) -and $item.Name.StartsWith($script:candidatePrefix) -and $item.Name.EndsWith('.new')
        if (($isData -or $isCandidate) -and $item.LastWriteTimeUtc -lt $cutoff) {
            Remove-Item -LiteralPath $item.FullName -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

# A scheduled task that runs this script as SYSTEM with $Arguments, stopped after 5 minutes.
function New-TaskXml([string]$Description, [string]$TriggersXml, [string]$Arguments) {
    @"
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>$(ConvertTo-XmlText $Description)</Description>
  </RegistrationInfo>
  <Triggers>
$TriggersXml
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
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT5M</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>$(ConvertTo-XmlText $PowerShellPath)</Command>
      <Arguments>$(ConvertTo-XmlText $Arguments)</Arguments>
      <WorkingDirectory>$(ConvertTo-XmlText $script:caddyFolder)</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"@
}

# --- Paths -------------------------------------------------------------------------------------------------------

$caddyfile = Resolve-FullPath $CaddyfilePath
$script:caddyFolder = Split-Path -Parent $caddyfile
if ([string]::IsNullOrWhiteSpace($CaddyPath)) {
    $CaddyPath = Join-Path $caddyFolder 'caddy.exe'
}
$script:caddyExe = Resolve-FullPath $CaddyPath
if ([string]::IsNullOrWhiteSpace($LogPath)) {
    $LogPath = Join-Path $caddyFolder 'bind-watch.log'
}
$script:logFile = Resolve-FullPath $LogPath
# A candidate copy is <Caddyfile>.bind-watch-<guid>.new; the previous file is kept as <Caddyfile>.bind-watch-backup.
$script:candidatePrefix = [System.IO.Path]::GetFileName($caddyfile) + '.bind-watch-'
$backupFile = "$caddyfile.bind-watch-backup"
$selfPath = $PSCommandPath
$taskFullName = "$TaskPath$TaskName"
$checkTaskName = "$TaskName check"
$checkFullName = "$TaskPath$checkTaskName"
# What SYSTEM runs or rewrites: this script, caddy.exe, the Caddyfile, their folders and the log's folder.
$guardedPaths = @($selfPath, (Split-Path -Parent $selfPath), $caddyExe, (Split-Path -Parent $caddyExe), $caddyfile, $caddyFolder, (Split-Path -Parent $script:logFile)) |
    Select-Object -Unique

# --- Uninstall ---------------------------------------------------------------------------------------------------

if ($Uninstall) {
    if (-not (Test-Elevated) -and -not $WhatIfPreference) {
        throw 'Removing a scheduled task needs an elevated PowerShell (Run as administrator).'
    }
    $found = 0
    foreach ($name in @($TaskName, $checkTaskName)) {
        $existing = Get-ScheduledTask -TaskPath $TaskPath -TaskName $name -ErrorAction SilentlyContinue
        if ($null -eq $existing) {
            continue
        }
        $found++
        if ($PSCmdlet.ShouldProcess("$TaskPath$name", 'Unregister the scheduled task')) {
            Unregister-ScheduledTask -TaskPath $TaskPath -TaskName $name -Confirm:$false
            Write-Host "Removed the scheduled task $TaskPath$name."
        }
    }
    if ($found -eq 0) {
        Write-Host "Neither $taskFullName nor $checkFullName is registered; nothing to remove."
    } else {
        Write-Host 'The Caddyfile was left as it is.'
    }
    return
}

# --- Install -----------------------------------------------------------------------------------------------------

if ($Install) {
    foreach ($required in @($caddyfile, $caddyExe)) {
        if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
            throw "$required does not exist (pass -CaddyfilePath / -CaddyPath)."
        }
    }
    if ([string]::IsNullOrWhiteSpace($PowerShellPath)) {
        $PowerShellPath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    }
    $PowerShellPath = Resolve-FullPath $PowerShellPath
    if (-not (Test-Path -LiteralPath $PowerShellPath -PathType Leaf)) {
        throw "PowerShell was not found at $PowerShellPath (pass -PowerShellPath)."
    }
    $taskArguments = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$selfPath`" -CaddyfilePath `"$caddyfile`" -CaddyPath `"$caddyExe`" -ServiceName `"$ServiceName`" -LogPath `"$($script:logFile)`""
    if (-not [string]::IsNullOrWhiteSpace($InterfaceAlias)) {
        $taskArguments += " -InterfaceAlias `"$InterfaceAlias`""
    }
    $checkArguments = "$taskArguments -Check"
    Write-Host '46Hz: keep Caddy''s default_bind on the current address'
    Write-Host "  Task:     $taskFullName"
    Write-Host '  Runs as:  SYSTEM, highest privileges'
    Write-Host '  When:     at startup (after 1 minute) and every 5 minutes; stopped after 5 minutes'
    Write-Host "  Runs:     `"$PowerShellPath`" $taskArguments"
    Write-Host "  Check:    $checkFullName runs it with -Check (caddy validate on the unchanged Caddyfile)"
    Write-Host '            at startup (after 2 minutes), and once right after registering'
    Write-Host "  Log:      $($script:logFile) (one line per change, start or check)"

    if (-not (Test-Elevated) -and -not $WhatIfPreference) {
        throw 'Registering a task that runs as SYSTEM needs an elevated PowerShell (Run as administrator). Add -WhatIf to only see what it would do.'
    }
    $problems = @(Get-WriteProblems $guardedPaths)
    if ($problems.Count -gt 0) {
        $nl = [Environment]::NewLine
        $message = "Refused: SYSTEM would run or rewrite files that other accounts can change:$nl$($problems -join $nl)${nl}Lock the Caddy folder down first (CHECKLIST.md, section 4), for example:$nl  icacls `"$caddyFolder`" /inheritance:r /grant:r `"*S-1-5-32-544:(OI)(CI)F`" `"*S-1-5-18:(OI)(CI)F`" `"*S-1-5-19:(OI)(CI)RX`""
        if ($WhatIfPreference) {
            Write-Warning $message
        } else {
            throw $message
        }
    }

    $start = (Get-Date).AddMinutes(1).ToString("yyyy-MM-dd'T'HH:mm:ss", [System.Globalization.CultureInfo]::InvariantCulture)
    $watchTriggers = @"
    <BootTrigger>
      <Enabled>true</Enabled>
      <Delay>PT1M</Delay>
    </BootTrigger>
    <TimeTrigger>
      <StartBoundary>$start</StartBoundary>
      <Enabled>true</Enabled>
      <Repetition>
        <Interval>PT5M</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>
    </TimeTrigger>
"@
    $checkTriggers = @"
    <BootTrigger>
      <Enabled>true</Enabled>
      <Delay>PT2M</Delay>
    </BootTrigger>
"@
    $watchXml = New-TaskXml 'Keeps default_bind in the Caddyfile on the current IPv4 address and restarts Caddy when it changes (registered by Watch-CaddyBind.ps1).' $watchTriggers $taskArguments
    $checkXml = New-TaskXml 'Checks that SYSTEM can validate the Caddyfile with caddy validate, so the bind watch can change it when the address changes (registered by Watch-CaddyBind.ps1).' $checkTriggers $checkArguments
    # The XML names SYSTEM by its SID; -User names it again in this PC's language (no password is involved).
    $systemAccount = (New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')).Translate([System.Security.Principal.NTAccount]).Value
    if ($PSCmdlet.ShouldProcess($taskFullName, 'Register a scheduled task that runs Watch-CaddyBind.ps1 as SYSTEM')) {
        $null = Register-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -Xml $watchXml -User $systemAccount -Force
        Write-Host "Registered $taskFullName."
    }
    if ($PSCmdlet.ShouldProcess($checkFullName, 'Register a scheduled task that runs Watch-CaddyBind.ps1 -Check as SYSTEM and run it once now')) {
        $null = Register-ScheduledTask -TaskPath $TaskPath -TaskName $checkTaskName -Xml $checkXml -User $systemAccount -Force
        Write-Host "Registered $checkFullName. Running the check once as SYSTEM..."
        $startedAt = (Get-Date).AddSeconds(-2)
        Start-ScheduledTask -TaskPath $TaskPath -TaskName $checkTaskName
        # The task stops itself after 5 minutes; caddy validate normally takes seconds.
        $deadline = (Get-Date).AddMinutes(6)
        $result = $null
        while ($null -eq $result -and (Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 2
            $state = [string](Get-ScheduledTask -TaskPath $TaskPath -TaskName $checkTaskName).State
            $info = Get-ScheduledTaskInfo -TaskPath $TaskPath -TaskName $checkTaskName
            $code = [int64]$info.LastTaskResult
            if ($state -ne 'Running' -and $info.LastRunTime -ge $startedAt -and $code -ne $TaskRunning -and $code -ne $TaskNeverRan) {
                $result = $code
            }
        }
        if ($null -eq $result) {
            Write-Warning "The check has not finished yet. Look at it later: Get-ScheduledTaskInfo -TaskPath '$TaskPath' -TaskName '$checkTaskName' (LastTaskResult 0 means it passed) and $($script:logFile)."
            exit 1
        }
        if ($result -ne 0) {
            Write-Warning "The check failed (LastTaskResult $result): SYSTEM cannot validate $caddyfile, so the watch could not change it when the address changes. See the last line of $($script:logFile), fix the Caddyfile or caddy.exe, then run the check again: Start-ScheduledTask -TaskPath '$TaskPath' -TaskName '$checkTaskName'"
            exit 1
        }
        Write-Host "The check passed (LastTaskResult 0): SYSTEM can validate $caddyfile."
        Write-Host 'Check the tasks later with:'
        Write-Host "  Get-ScheduledTaskInfo -TaskPath '$TaskPath' -TaskName '$TaskName' | Select-Object LastRunTime, LastTaskResult, NextRunTime"
        Write-Host "  Get-ScheduledTaskInfo -TaskPath '$TaskPath' -TaskName '$checkTaskName' | Select-Object LastRunTime, LastTaskResult"
    }
    return
}

# --- Check -------------------------------------------------------------------------------------------------------

if ($Check) {
    if (-not (Test-Path -LiteralPath $caddyfile -PathType Leaf)) {
        Write-WatchLog "check: refused, $caddyfile does not exist"
        exit 2
    }
    if (-not (Test-Path -LiteralPath $caddyExe -PathType Leaf)) {
        Write-WatchLog "check: refused, $caddyExe does not exist"
        exit 2
    }
    $problems = @(Get-WriteProblems $guardedPaths)
    if ($problems.Count -gt 0) {
        Write-WatchLog "check: refused, $($problems -join '; ')"
        exit 2
    }
    if (-not $PSCmdlet.ShouldProcess($caddyfile, 'Run caddy validate on the unchanged Caddyfile and log the result')) {
        exit 0
    }
    Remove-BindWatchLeftovers
    $validateExit = Invoke-CaddyValidate $caddyfile
    if ($validateExit -ne 0) {
        Write-WatchLog "check: caddy validate of the unchanged Caddyfile failed (exit $validateExit)"
        exit 1
    }
    Write-WatchLog 'check: caddy validate of the unchanged Caddyfile passed'
    exit 0
}

# --- Watch -------------------------------------------------------------------------------------------------------

if (-not (Test-Path -LiteralPath $caddyfile -PathType Leaf)) {
    Write-Output "$caddyfile does not exist."
    exit 2
}
$bytes = [System.IO.File]::ReadAllBytes($caddyfile)
$hasBom = $bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF
$offset = 0
if ($hasBom) {
    $offset = 3
}
$text = (New-Object System.Text.UTF8Encoding($false, $true)).GetString($bytes, $offset, $bytes.Length - $offset)

# Active (uncommented) default_bind lines; a trailing "# comment" is not part of the value.
$bindPattern = New-Object System.Text.RegularExpressions.Regex('(?m)^(?<lead>[ \t]*default_bind[ \t]+)(?<value>[^\r\n#]*?)(?<tail>[ \t]*(#[^\r\n]*)?)(?=\r?$)')
$bindMatches = $bindPattern.Matches($text)
if ($bindMatches.Count -eq 0) {
    Write-Verbose "No default_bind line in $caddyfile; nothing to watch."
    exit 0
}
if ($bindMatches.Count -gt 1) {
    Write-Output "$caddyfile has $($bindMatches.Count) default_bind lines; expected one."
    exit 2
}
$match = $bindMatches[0]
$tokens = @($match.Groups['value'].Value.Trim() -split '[ \t]+' | Where-Object { $_ -ne '' })
$ipv4 = @($tokens | Where-Object { Test-IPv4 $_ })
if ($ipv4.Count -ne 1) {
    Write-Output "The default_bind line of $caddyfile has $($ipv4.Count) plain IPv4 addresses; expected one."
    exit 2
}
$bound = $ipv4[0]

$assigned = $false
$current = $null
if ([string]::IsNullOrWhiteSpace($CurrentAddress)) {
    if (Test-AddressAssigned $bound $InterfaceAlias) {
        $assigned = $true
    } else {
        $requirePublic = Test-PublicIPv4 $bound
        $current = Get-DefaultRouteAddress $requirePublic $InterfaceAlias
        if ($null -eq $current) {
            Write-Output "No current IPv4 address: no usable connected default route, or several addresses on its interface."
            exit 3
        }
    }
} else {
    if (-not (Test-IPv4 $CurrentAddress)) {
        Write-Output "-CurrentAddress $CurrentAddress is not an IPv4 address."
        exit 2
    }
    $current = $CurrentAddress
    $assigned = $current -eq $bound
}

# The address is fine: Caddy should be running. Start it when it is stopped (a restart after an earlier change that
# failed, for example); leave a disabled service, or one that is starting, stopping or paused, alone.
if ($assigned) {
    $service = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
    if ($null -eq $service) {
        Write-Output "default_bind $bound is assigned, but there is no service named $ServiceName (pass -ServiceName)."
        exit 2
    }
    $status = [string]$service.Status
    if ($status -ne 'Stopped' -or [string]$service.StartType -eq 'Disabled') {
        Write-Verbose "default_bind $bound is assigned; $ServiceName is $status (start type $($service.StartType))."
        exit 0
    }
    $what = "default_bind $bound is assigned, $ServiceName was stopped"
    $problems = @(Get-WriteProblems $guardedPaths)
    if ($problems.Count -gt 0) {
        Write-WatchLog "${what}: not started, $($problems -join '; ')"
        exit 2
    }
    if (-not $PSCmdlet.ShouldProcess($ServiceName, "Start the stopped service ($what)")) {
        exit 0
    }
    try {
        Start-Service -Name $ServiceName -ErrorAction Stop
        # Caddy stops again within a moment when it cannot listen, so look a few seconds later.
        Start-Sleep -Seconds 5
        $status = [string](Get-Service -Name $ServiceName -ErrorAction Stop).Status
    } catch {
        Write-WatchLog "${what}: starting it failed: $($_.Exception.Message)"
        exit 1
    }
    if ($status -ne 'Running') {
        Write-WatchLog "${what}: started, but it is $status"
        exit 1
    }
    Write-WatchLog "${what}: started"
    exit 0
}
if ($current -eq $bound) {
    Write-Verbose "default_bind already names $current."
    exit 0
}

$change = "default_bind $bound -> $current"
if (-not (Test-Path -LiteralPath $caddyExe -PathType Leaf)) {
    Write-WatchLog "${change}: refused, $caddyExe does not exist"
    exit 2
}
$problems = @(Get-WriteProblems $guardedPaths)
if ($problems.Count -gt 0) {
    Write-WatchLog "${change}: refused, $($problems -join '; ')"
    exit 2
}
if (-not $PSCmdlet.ShouldProcess($caddyfile, "Rewrite $change, validate it and restart the $ServiceName service")) {
    exit 0
}
Remove-BindWatchLeftovers

$newValue = (@($tokens | ForEach-Object { if ($_ -eq $bound) { $current } else { $_ } })) -join ' '
$newText = $text.Substring(0, $match.Groups['value'].Index) + $newValue + $text.Substring($match.Groups['value'].Index + $match.Groups['value'].Length)
$newBody = (New-Object System.Text.UTF8Encoding($false)).GetBytes($newText)
if ($hasBom) {
    $newBytes = New-Object byte[] ($newBody.Length + 3)
    $newBytes[0] = 0xEF
    $newBytes[1] = 0xBB
    $newBytes[2] = 0xBF
    [System.Array]::Copy($newBody, 0, $newBytes, 3, $newBody.Length)
} else {
    $newBytes = $newBody
}

# The candidate sits next to the Caddyfile, so relative paths in it (an import, for example) mean the same, and
# [IO.File]::Replace can swap it in on the same volume. The live Caddyfile is not touched until it validated.
$candidate = Join-Path $caddyFolder ($script:candidatePrefix + [Guid]::NewGuid().ToString('N') + '.new')
try {
    [System.IO.File]::WriteAllBytes($candidate, $newBytes)
} catch {
    Remove-Item -LiteralPath $candidate -Force -ErrorAction SilentlyContinue
    Write-WatchLog "${change}: writing the candidate copy failed ($($_.Exception.Message)), Caddyfile unchanged, $ServiceName left as it was"
    exit 1
}
$validateExit = Invoke-CaddyValidate $candidate
if ($validateExit -ne 0) {
    Remove-Item -LiteralPath $candidate -Force -ErrorAction SilentlyContinue
    Write-WatchLog "${change}: caddy validate failed (exit $validateExit), Caddyfile unchanged, $ServiceName left as it was"
    exit 1
}
# Replace only the file that was read: someone may have edited it in the meantime.
if ([Convert]::ToBase64String([System.IO.File]::ReadAllBytes($caddyfile)) -cne [Convert]::ToBase64String($bytes)) {
    Remove-Item -LiteralPath $candidate -Force -ErrorAction SilentlyContinue
    Write-WatchLog "${change}: the Caddyfile changed during validation, left as it is, $ServiceName left as it was"
    exit 1
}
try {
    # One step: the Caddyfile becomes the validated copy (keeping its permissions), the previous file the backup.
    [System.IO.File]::Replace($candidate, $caddyfile, $backupFile)
} catch {
    $message = $_.Exception.Message
    if (-not (Test-Path -LiteralPath $caddyfile -PathType Leaf) -and (Test-Path -LiteralPath $backupFile -PathType Leaf)) {
        Copy-Item -LiteralPath $backupFile -Destination $caddyfile
    }
    Remove-Item -LiteralPath $candidate -Force -ErrorAction SilentlyContinue
    Write-WatchLog "${change}: validated, replacing the Caddyfile failed ($message), $ServiceName left as it was"
    exit 1
}

try {
    Restart-Service -Name $ServiceName -Force -ErrorAction Stop
    # Caddy stops again within a moment when it cannot listen, so look a few seconds later.
    Start-Sleep -Seconds 5
    $status = [string](Get-Service -Name $ServiceName -ErrorAction Stop).Status
} catch {
    Write-WatchLog "${change}: validated, restarting $ServiceName failed: $($_.Exception.Message)"
    exit 1
}
if ($status -ne 'Running') {
    Write-WatchLog "${change}: validated, $ServiceName restarted but is $status"
    exit 1
}
Write-WatchLog "${change}: validated, $ServiceName restarted"
exit 0
