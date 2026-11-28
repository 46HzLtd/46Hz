<#
.SYNOPSIS
  Downloads and updates the offline IP-to-ASN table (ip2asn-combined.tsv) for 46Hz.

.DESCRIPTION
  Fetches the combined IPv4 + IPv6 PDDL v1.0 ASN dataset from iptoasn.com,
  decompresses the gzip stream using .NET GZipStream, validates the row format
  and minimum row threshold, writes to a staging file in the destination folder,
  and atomically replaces the target file only after validation succeeds.

  Default destination comes from $env:HZ_ASN_DATA_PATH when set, otherwise
  `data/ip2asn-combined.tsv` relative to the current working directory.

  Windows Service note: the service must be able to read the file. In the
  service's data folder (the default data\ip2asn-combined.tsv) it can, also
  after an update. In any other folder, grant read access on the folder so it
  covers each new file (under PowerShell 7 the update is a new file that takes
  its folder's permissions, so a grant on the old file alone is lost):
    icacls <folder> /grant "NT SERVICE\hz-server:(OI)(RX)"

  Monthly updates: Register-AsnUpdateTask.ps1 (next to this script) registers a
  scheduled task that runs this script as SYSTEM.

.EXAMPLE
  pwsh scripts/windows/Update-AsnData.ps1

.EXAMPLE
  pwsh scripts/windows/Update-AsnData.ps1 -Path C:\46Hz\data\ip2asn-combined.tsv
#>
[CmdletBinding()]
param(
    [string]$Path = $(if ($env:HZ_ASN_DATA_PATH) { $env:HZ_ASN_DATA_PATH } else { 'data/ip2asn-combined.tsv' }),
    [string]$Url = 'https://iptoasn.com/data/ip2asn-combined.tsv.gz',
    [ValidateRange(1, [int]::MaxValue)]
    [int]$MinRows = 100000,
    [ValidateRange(5, 3600)]
    [int]$TimeoutSec = 120
)

$ErrorActionPreference = 'Stop'

$trimmedPath = $Path.Trim()
if ([string]::IsNullOrWhiteSpace($trimmedPath)) {
    throw 'Destination -Path (or HZ_ASN_DATA_PATH) must not be empty.'
}

$baseDir = $ExecutionContext.SessionState.Path.CurrentFileSystemLocation.ProviderPath
$destPath = if ([System.IO.Path]::IsPathRooted($trimmedPath)) {
    [System.IO.Path]::GetFullPath($trimmedPath)
} else {
    [System.IO.Path]::GetFullPath((Join-Path $baseDir $trimmedPath))
}

$destDir = [System.IO.Path]::GetDirectoryName($destPath)
$destName = [System.IO.Path]::GetFileName($destPath)
if ([string]::IsNullOrWhiteSpace($destDir) -or [string]::IsNullOrWhiteSpace($destName)) {
    throw "Invalid destination path: $destPath"
}

[System.IO.Directory]::CreateDirectory($destDir) | Out-Null

$stamp = [System.Guid]::NewGuid().ToString('N').Substring(0, 8)
$tmpGz = Join-Path $destDir ($destName + '.' + $PID + '.' + $stamp + '.tmp.gz')
$tmpTsv = Join-Path $destDir ($destName + '.' + $PID + '.' + $stamp + '.tmp')

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $prevProgress = $ProgressPreference
    $ProgressPreference = 'SilentlyContinue'
    try {
        Invoke-WebRequest -Uri $Url -OutFile $tmpGz -TimeoutSec $TimeoutSec -UseBasicParsing
    } finally {
        $ProgressPreference = $prevProgress
    }

    $validRows = 0
    $lineNumber = 0
    $utf8NoBom = [System.Text.UTF8Encoding]::new($false)
    $tabSplit = [char[]]@("`t")
    $parsedIp = [System.Net.IPAddress]::Any
    $parsedAsn = [uint32]0

    $inStream = [System.IO.File]::OpenRead($tmpGz)
    $gzipStream = $null
    $reader = $null
    $writer = $null
    try {
        $gzipStream = [System.IO.Compression.GZipStream]::new($inStream, [System.IO.Compression.CompressionMode]::Decompress)
        $reader = [System.IO.StreamReader]::new($gzipStream, $utf8NoBom)
        $writer = [System.IO.StreamWriter]::new($tmpTsv, $false, $utf8NoBom)
        $writer.NewLine = "`n"

        while ($null -ne ($line = $reader.ReadLine())) {
            $lineNumber += 1
            if ([string]::IsNullOrWhiteSpace($line) -or $line.StartsWith('#')) {
                continue
            }

            $cols = $line.Split($tabSplit, 5)
            if (
                $cols.Length -ne 5 -or
                -not [System.Net.IPAddress]::TryParse($cols[0].Trim(), [ref]$parsedIp) -or
                -not [System.Net.IPAddress]::TryParse($cols[1].Trim(), [ref]$parsedIp) -or
                -not [uint32]::TryParse($cols[2].Trim(), [ref]$parsedAsn)
            ) {
                throw "Malformed ASN record on line $lineNumber of $Url."
            }

            $writer.WriteLine($line)
            $validRows += 1
        }
    } finally {
        if ($null -ne $writer) { $writer.Dispose() }
        if ($null -ne $reader) { $reader.Dispose() }
        if ($null -ne $gzipStream) { $gzipStream.Dispose() }
        if ($null -ne $inStream) { $inStream.Dispose() }
    }

    if ($validRows -lt $MinRows) {
        throw "ASN table validation failed: expected at least $MinRows rows, got $validRows (live file left untouched)."
    }

    if ($PSVersionTable.PSEdition -eq 'Core') {
        [System.IO.File]::Move($tmpTsv, $destPath, $true)
    } elseif (Test-Path -LiteralPath $destPath) {
        [System.IO.File]::Replace($tmpTsv, $destPath, $null)
    } else {
        [System.IO.File]::Move($tmpTsv, $destPath)
    }

    Write-Host "Updated ASN table at $destPath ($validRows rows)."
} finally {
    if (Test-Path -LiteralPath $tmpGz) { Remove-Item -LiteralPath $tmpGz -Force -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $tmpTsv) { Remove-Item -LiteralPath $tmpTsv -Force -ErrorAction SilentlyContinue }
}
