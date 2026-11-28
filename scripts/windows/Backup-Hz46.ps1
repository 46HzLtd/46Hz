<#
.SYNOPSIS
  Backs up the 46Hz embedded database with `hz-server backup` and deletes backups older than -KeepDays days.

.DESCRIPTION
  The embedded database runs SQLite in WAL mode, so copying 46hz.db (with or without its -wal file) is not a
  backup. This script runs

    hz-server.exe backup --out <OutDir> --env-file <EnvFile> --json

  which writes a consistent copy while the service keeps running (SQLite's VACUUM INTO, one read transaction),
  readable only by the account that runs it, Administrators and SYSTEM, and checked with PRAGMA integrity_check:

    <OutDir>\46hz-backup-<yyyymmddThhmmssZ>.db   and   <that file>.sha256

  The script then reads the copy back, checks its size and SHA-256 against the report and the .sha256 file, and
  only then deletes old backups: in <OutDir> only (no subfolders), files named exactly
  46hz-backup-<yyyymmddThhmmssZ>.db or 46hz-backup-<yyyymmddThhmmssZ>.db.sha256 whose time in the name is more
  than -KeepDays days ago (default: the server's backupRetentionDays, 30 unless an admin changed it). The newest
  -KeepCount backups (default 7) are never deleted, whatever their
  age: a clock that jumped ahead would otherwise make every earlier backup look old, and the last good backups
  before a long outage of the scheduled task are the ones worth keeping. Nothing else in the folder is touched,
  and nothing is deleted when the backup failed or did not check out.

  Why a short period: records the server deletes on schedule (expired origin records, letters people deleted) live
  on in a backup until the backup itself is deleted, so backups are kept no longer than the privacy policy states
  (backupRetentionDays, 30 days by default). A backup holds everything
  the database holds (letter text, sealed origins, credential digests): keep the folder as private as the
  database, preferably on another disk, and delete copies made elsewhere after 30 days as well.

  PostgreSQL (HZ_DB_ENGINE=postgres): hz-server refuses with exit code 2 and nothing is written or deleted; back
  PostgreSQL up with pg_dump.

  Run it from an elevated PowerShell (the service's hz-server.env is readable only by Administrators, SYSTEM and
  the service), or as a scheduled task that runs as SYSTEM (CHECKLIST.md shows one). The script prints paths,
  sizes and hashes only, never a value from the environment file.

  Exit codes:
    0  the backup was written and checked (and old backups were deleted)
    1  the backup failed or did not check out; nothing was deleted
    2  hz-server refused (usage, PostgreSQL, an unreadable environment file) or a path is wrong; nothing deleted
    3  the backup was written and checked, but an old backup could not be deleted

.PARAMETER OutDir
  The folder the backup is written to (created, private, when missing). Prefer another disk than the database's.
  A relative path means the current folder.

.PARAMETER KeepDays
  Backups whose name says they are older than this many days are deleted after a successful backup. Default: the
  backup retention the privacy policy states, read from the running server (`backupRetentionDays` in
  /api/v1/config/public at -ServerUrl), or 30 when the server cannot be asked. A value longer than the policy's
  draws a warning.

.PARAMETER ServerUrl
  Where the running hz-server answers on this machine, to read `backupRetentionDays`. Default: from HZ_BIND in the
  environment file (0.0.0.0 and [::] mean this machine), else http://127.0.0.1:4646.

.PARAMETER KeepCount
  The newest this many backups (the new one included) are kept even when they are older than -KeepDays (default
  7). With the daily scheduled task they are all younger anyway; this only matters after a clock jump or a long
  gap between backups.

.PARAMETER EnvFile
  The service's environment file. Default: hz-server.env next to hz-server.exe when it exists; otherwise
  hz-server reads its settings from this process's environment and the current folder.

.PARAMETER ServerExe
  hz-server.exe. Default: the one next to this script (the release zip puts both in the service folder).

.PARAMETER NoPrune
  Write the backup but delete nothing.

.EXAMPLE
  .\Backup-Hz46.ps1 -OutDir D:\46hz-backups

.EXAMPLE
  .\Backup-Hz46.ps1 -OutDir D:\46hz-backups -KeepDays 14 -WhatIf
  Shows what would be written and which backups would be deleted, and changes nothing.
#>
[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'Medium')]
param(
    [Parameter(Mandatory = $true)]
    [ValidateNotNullOrEmpty()]
    [string]$OutDir,
    [ValidateRange(1, 3650)]
    [int]$KeepDays,
    [ValidateRange(1, 365)]
    [int]$KeepCount = 7,
    [string]$EnvFile,
    [string]$ServerExe,
    [ValidateNotNullOrEmpty()]
    [string]$ServerUrl = 'http://127.0.0.1:4646',
    [switch]$NoPrune
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

# Used when -KeepDays is not given and the server does not state backupRetentionDays (its factory default).
$DefaultKeepDays = 30

# The names hz-server gives a backup and its checksum file (hz_storage::backup).
$BackupNamePattern = '^46hz-backup-(\d{8}T\d{6})Z\.db(\.sha256)?$'

function Stop-Backup([int]$Code, [string]$Message) {
    [Console]::Error.WriteLine("Backup-Hz46: $Message")
    exit $Code
}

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

# One argument quoted for a Windows command line (the rules Rust's std::env::args reads back).
function ConvertTo-CommandLineArgument([string]$Value) {
    if ($Value.Length -gt 0 -and $Value.IndexOfAny([char[]]" `t`"") -lt 0) {
        return $Value
    }
    $builder = New-Object System.Text.StringBuilder
    [void]$builder.Append([char]'"')
    $backslashes = 0
    foreach ($ch in $Value.ToCharArray()) {
        if ($ch -eq [char]'\') {
            $backslashes++
            continue
        }
        if ($ch -eq [char]'"') {
            [void]$builder.Append([char]'\', 2 * $backslashes + 1)
        } elseif ($backslashes -gt 0) {
            [void]$builder.Append([char]'\', $backslashes)
        }
        [void]$builder.Append($ch)
        $backslashes = 0
    }
    if ($backslashes -gt 0) {
        [void]$builder.Append([char]'\', 2 * $backslashes)
    }
    [void]$builder.Append([char]'"')
    $builder.ToString()
}

# Runs a program and returns its exit code, stdout and stderr (read concurrently, so neither pipe fills up).
# Works the same in Windows PowerShell 5.1 and PowerShell 7, where `2>&1` on a native command does not.
function Invoke-Captured([string]$FilePath, [string[]]$Arguments) {
    $startInfo = New-Object System.Diagnostics.ProcessStartInfo
    $startInfo.FileName = $FilePath
    $startInfo.Arguments = (@($Arguments | ForEach-Object { ConvertTo-CommandLineArgument $_ })) -join ' '
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $utf8 = [System.Text.UTF8Encoding]::new($false)
    $startInfo.StandardOutputEncoding = $utf8
    $startInfo.StandardErrorEncoding = $utf8
    $startInfo.WorkingDirectory = (Get-Location -PSProvider FileSystem).ProviderPath
    $process = [System.Diagnostics.Process]::Start($startInfo)
    try {
        $stderrTask = $process.StandardError.ReadToEndAsync()
        $stdout = $process.StandardOutput.ReadToEnd()
        $process.WaitForExit()
        $stderr = $stderrTask.Result
        New-Object PSObject -Property @{
            ExitCode = $process.ExitCode
            Stdout   = $stdout
            Stderr   = $stderr
        }
    } finally {
        $process.Dispose()
    }
}

function Get-Sha256Hex([string]$Path) {
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $sha = [System.Security.Cryptography.SHA256]::Create()
        try {
            $hash = $sha.ComputeHash($stream)
        } finally {
            $sha.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
    -join ($hash | ForEach-Object { $_.ToString('x2') })
}

function Get-NormalizedDirectory([string]$Path) {
    [System.IO.Path]::GetFullPath($Path).TrimEnd([char[]]'\/')
}

# Backups in $Directory (not below it) whose name says they were taken before $Cutoff (UTC), except $Keep and the
# newest $KeepNewest backups (by the time in their name; a backup and its .sha256 file count as one).
function Get-OldBackups([string]$Directory, [datetime]$Cutoff, [string[]]$Keep, [int]$KeepNewest) {
    if (-not (Test-Path -LiteralPath $Directory -PathType Container)) {
        return
    }
    $stamps = @(Get-ChildItem -LiteralPath $Directory -File -Force |
        ForEach-Object { [regex]::Match($_.Name, $BackupNamePattern) } |
        Where-Object { $_.Success } |
        ForEach-Object { $_.Groups[1].Value } |
        Sort-Object -Unique -Descending)
    $newest = @($stamps | Select-Object -First $KeepNewest)
    foreach ($item in @(Get-ChildItem -LiteralPath $Directory -File -Force)) {
        if (([int]$item.Attributes -band [int][System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            continue
        }
        $match = [regex]::Match($item.Name, $BackupNamePattern)
        if (-not $match.Success) {
            continue
        }
        if ($Keep -contains $item.Name -or $newest -contains $match.Groups[1].Value) {
            continue
        }
        try {
            $taken = [datetime]::ParseExact(
                $match.Groups[1].Value,
                "yyyyMMdd'T'HHmmss",
                [System.Globalization.CultureInfo]::InvariantCulture,
                [System.Globalization.DateTimeStyles]'AssumeUniversal, AdjustToUniversal')
        } catch {
            continue
        }
        if ($taken -lt $Cutoff) {
            $item
        }
    }
}

# --- Paths -------------------------------------------------------------------------------------------------------

if ([string]::IsNullOrWhiteSpace($ServerExe)) {
    $ServerExe = Join-Path $PSScriptRoot 'hz-server.exe'
}
$serverPath = Resolve-FullPath $ServerExe
if (-not (Test-Path -LiteralPath $serverPath -PathType Leaf)) {
    Stop-Backup 2 "hz-server.exe was not found at $($serverPath): run this script from the service folder (next to hz-server.exe) or pass -ServerExe."
}

$envPath = $null
if ($PSBoundParameters.ContainsKey('EnvFile') -and -not [string]::IsNullOrWhiteSpace($EnvFile)) {
    $envPath = Resolve-FullPath $EnvFile
    if (-not (Test-Path -LiteralPath $envPath -PathType Leaf)) {
        Stop-Backup 2 "the environment file $($envPath) does not exist."
    }
} else {
    $candidate = Join-Path (Split-Path -Parent $serverPath) 'hz-server.env'
    if (Test-Path -LiteralPath $candidate -PathType Leaf) {
        $envPath = $candidate
    }
}

$outPath = Resolve-FullPath $OutDir
if (Test-Path -LiteralPath $outPath -PathType Leaf) {
    Stop-Backup 2 "-OutDir $($outPath) is a file: name the folder the backup is written to."
}

# Where the running server answers: -ServerUrl, else the HZ_BIND of its environment file (only that line is read,
# never printed; 0.0.0.0 and [::] mean this machine), else the default loopback port.
if (-not $PSBoundParameters.ContainsKey('ServerUrl') -and $null -ne $envPath) {
    try {
        $bindLine = Get-Content -LiteralPath $envPath -ErrorAction Stop |
            Where-Object { $_ -match '^\s*HZ_BIND\s*=' } | Select-Object -Last 1
        if ($null -ne $bindLine -and $bindLine -match '=\s*(?:\[([^\]]+)\]|([^:\s]+)):(\d{1,5})\s*$') {
            $bindHost = if ($matches[1]) { $matches[1] } else { $matches[2] }
            $bindPort = $matches[3]
            if ($bindHost -eq '0.0.0.0' -or $bindHost -eq '::') { $bindHost = '127.0.0.1' }
            if ($bindHost.Contains(':')) { $bindHost = "[$bindHost]" }
            $ServerUrl = "http://$($bindHost):$bindPort"
        }
    } catch {
        # Not readable from this account: the default stays.
    }
}

# The period the privacy policy states: the running server's live backupRetentionDays (/api/v1/config/public).
$policyDays = $null
try {
    $config = Invoke-RestMethod -Uri ($ServerUrl.TrimEnd('/') + '/api/v1/config/public') -TimeoutSec 10 -UseBasicParsing
    $stated = 0
    if ($null -ne $config -and $null -ne $config.privacy -and
        [int]::TryParse([string]$config.privacy.backupRetentionDays, [ref]$stated) -and $stated -ge 1) {
        $policyDays = $stated
    }
} catch {
    $policyDays = $null
}
if (-not $PSBoundParameters.ContainsKey('KeepDays')) {
    if ($null -ne $policyDays) {
        $KeepDays = $policyDays
        Write-Host "Keeping backups $KeepDays days (backupRetentionDays of the server at $ServerUrl)."
    } else {
        $KeepDays = $DefaultKeepDays
        Write-Warning "The server at $ServerUrl did not state backupRetentionDays (not running, or an older version): keeping backups $KeepDays days. Check that the privacy policy states the same period, or pass -KeepDays."
    }
} elseif ($null -ne $policyDays -and $KeepDays -gt $policyDays) {
    Write-Warning "Backups are kept $KeepDays days, but the privacy policy states $policyDays (backupRetentionDays): records the server deletes on schedule stay in a backup until it is deleted."
} elseif ($null -eq $policyDays -and $KeepDays -gt $DefaultKeepDays) {
    Write-Warning "Backups are kept $KeepDays days: records the server deletes on schedule stay in a backup until it is deleted, so keep backups no longer than the privacy policy states (backupRetentionDays)."
}

$cutoff = [DateTime]::UtcNow.AddDays(-$KeepDays)
$arguments = @('backup', '--out', $outPath, '--json')
if ($null -ne $envPath) {
    $arguments += @('--env-file', $envPath)
}

# --- Backup ------------------------------------------------------------------------------------------------------

if (-not $PSCmdlet.ShouldProcess($outPath, 'Write a backup of the 46Hz embedded database (hz-server backup)')) {
    if ($WhatIfPreference -and -not $NoPrune) {
        # The backup this run would write is one of the newest -KeepCount, so one fewer older backup is kept.
        foreach ($old in @(Get-OldBackups $outPath $cutoff @() ([Math]::Max(0, $KeepCount - 1)))) {
            [void]$PSCmdlet.ShouldProcess($old.FullName, "Delete a backup older than $KeepDays days (only after a successful backup)")
        }
    }
    exit 0
}

if ($null -eq $envPath) {
    Write-Host "No hz-server.env next to hz-server.exe: hz-server reads its settings from this process's environment."
}

$result = Invoke-Captured $serverPath $arguments
if ($result.ExitCode -ne 0) {
    $message = ([string]$result.Stderr).Trim()
    if ($message.Length -eq 0) {
        $message = "hz-server backup exited with code $($result.ExitCode)."
    }
    foreach ($line in ($message -split "`r?`n")) {
        [Console]::Error.WriteLine($line)
    }
    if ($result.ExitCode -eq 2 -and $null -ne $envPath -and -not (Test-Elevated)) {
        [Console]::Error.WriteLine('Backup-Hz46: the environment file is readable only by Administrators, SYSTEM and the service: run this from an elevated PowerShell.')
    }
    $code = 1
    if ($result.ExitCode -eq 2) {
        $code = 2
    }
    Stop-Backup $code 'no backup was written, so no old backup was deleted.'
}

# --- Check what was written ----------------------------------------------------------------------------------------

try {
    $report = ([string]$result.Stdout) | ConvertFrom-Json
} catch {
    Stop-Backup 1 "hz-server printed no readable report ($($_.Exception.Message)); no old backup was deleted."
}
if ($null -eq $report) {
    Stop-Backup 1 'hz-server printed no report; no old backup was deleted.'
}
foreach ($field in @('engine', 'path', 'fileName', 'bytes', 'sha256', 'checksumPath', 'schemaVersion', 'createdAt', 'integrity', 'warnings')) {
    if ($null -eq $report.PSObject.Properties[$field]) {
        Stop-Backup 1 "the backup report has no `"$field`" field; no old backup was deleted."
    }
}

$copyPath = [string]$report.path
$checksumPath = [string]$report.checksumPath
$fileName = [string]$report.fileName
$sha256 = [string]$report.sha256

if ([string]$report.engine -ne 'embedded' -or [string]$report.integrity -ne 'ok') {
    Stop-Backup 1 "the backup report says engine `"$($report.engine)`", integrity `"$($report.integrity)`"; no old backup was deleted."
}
if (-not [regex]::IsMatch($fileName, $BackupNamePattern) -or $fileName.EndsWith('.sha256') -or
    [System.IO.Path]::GetFileName($copyPath) -ne $fileName) {
    Stop-Backup 1 "the backup report names an unexpected file ($($copyPath)); no old backup was deleted."
}
if (-not [string]::Equals((Get-NormalizedDirectory ([System.IO.Path]::GetDirectoryName($copyPath))), (Get-NormalizedDirectory $outPath), [System.StringComparison]::OrdinalIgnoreCase)) {
    Stop-Backup 1 "the backup was written to $($copyPath), outside $($outPath); no old backup was deleted."
}
if (-not [string]::Equals($checksumPath, $copyPath + '.sha256', [System.StringComparison]::OrdinalIgnoreCase)) {
    Stop-Backup 1 "the checksum file $($checksumPath) is not next to the backup; no old backup was deleted."
}
if (-not (Test-Path -LiteralPath $copyPath -PathType Leaf) -or -not (Test-Path -LiteralPath $checksumPath -PathType Leaf)) {
    Stop-Backup 1 "the backup or its checksum file is missing ($($copyPath)); no old backup was deleted."
}
$size = (Get-Item -LiteralPath $copyPath).Length
if ($size -ne [int64]$report.bytes) {
    Stop-Backup 1 "the backup is $size bytes, the report says $($report.bytes); no old backup was deleted."
}
if (-not [regex]::IsMatch($sha256, '^[0-9a-f]{64}$')) {
    Stop-Backup 1 'the backup report carries no valid SHA-256; no old backup was deleted.'
}
$actual = Get-Sha256Hex $copyPath
if ($actual -ne $sha256) {
    Stop-Backup 1 "the backup's SHA-256 is $actual, the report says $sha256; no old backup was deleted."
}
$checksumLine = ([System.IO.File]::ReadAllText($checksumPath)).Trim()
if ($checksumLine -cne "$sha256  $fileName") {
    Stop-Backup 1 "$($checksumPath) does not match the backup; no old backup was deleted."
}

Write-Host "Backup written: $copyPath"
Write-Host "  size:     $size bytes"
Write-Host "  sha256:   $sha256 (read back and checked)"
Write-Host "  checksum: $checksumPath"
Write-Host "  schema version $($report.schemaVersion), integrity check ok, taken $($report.createdAt)"
foreach ($warning in @($report.warnings)) {
    if (-not [string]::IsNullOrWhiteSpace([string]$warning)) {
        Write-Warning ([string]$warning)
    }
}

# --- Prune -------------------------------------------------------------------------------------------------------

if ($NoPrune) {
    Write-Host 'Old backups were left in place (-NoPrune).'
    exit 0
}

$keep = @($fileName, [System.IO.Path]::GetFileName($checksumPath))
$deleted = 0
$failed = 0
foreach ($old in @(Get-OldBackups $outPath $cutoff $keep $KeepCount)) {
    if ($PSCmdlet.ShouldProcess($old.FullName, "Delete a backup older than $KeepDays days")) {
        try {
            Remove-Item -LiteralPath $old.FullName -Force
            $deleted++
        } catch {
            [Console]::Error.WriteLine("Backup-Hz46: could not delete $($old.FullName): $($_.Exception.Message)")
            $failed++
        }
    }
}
Write-Host "Deleted $deleted backup file(s) older than $KeepDays days from $outPath."
if ($failed -gt 0) {
    Stop-Backup 3 "$failed old backup file(s) could not be deleted; the new backup is fine."
}
exit 0
