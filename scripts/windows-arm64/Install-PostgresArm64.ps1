<#
.SYNOPSIS
  Installs native Windows on Arm (ARM64) PostgreSQL system-wide, laid out like
  the official EnterpriseDB installer (binaries + cluster + Windows service).

.DESCRIPTION
  There is no official PostgreSQL installer for Windows ARM64: EnterpriseDB,
  the distributor linked from postgresql.org, only ships Windows x86-64, which
  runs under emulation on Windows on Arm. This script instead installs MSYS2's
  native `clangarm64` build of the official PostgreSQL source:

    1. downloads the clangarm64 repository database and resolves the package's
       runtime dependency closure (honouring virtual PROVIDES such as
       cc-libs -> libc++, skipping MSYS-only console shims such as winpty),
    2. downloads every package and verifies its SHA-256 against the database,
    3. unpacks them into -Prefix (default C:\Program Files\PostgreSQL\18),
    4. verifies every .exe/.dll is a native ARM64 PE image (machine 0xAA64) and
       that all DLL imports of the server and client tools resolve,
    5. unless -BinariesOnly: initializes the cluster in <Prefix>\data (UTF-8,
       SCRAM-SHA-256, listen on localhost only), grants it to
       NT AUTHORITY\NetworkService, registers and starts an auto-start Windows
       service, and stores the generated `postgres` superuser password ONLY in
       the current user's libpq password file (%APPDATA%\postgresql\pgpass.conf).

  Re-running with -BinariesOnly upgrades the binaries in place (the service is
  stopped and restarted). -Uninstall removes the service and binaries and keeps
  the data directory unless -RemoveData is also given.

  Requires an elevated (Administrator) PowerShell for system-wide installs.

.EXAMPLE
  pwsh scripts/windows-arm64/Install-PostgresArm64.ps1
  pwsh scripts/windows-arm64/Install-PostgresArm64.ps1 -BinariesOnly
  pwsh scripts/windows-arm64/Install-PostgresArm64.ps1 -Uninstall
#>
[CmdletBinding()]
param(
    [string]$Prefix = (Join-Path $env:ProgramFiles 'PostgreSQL\18'),
    [string]$DataDir,
    [string]$ServiceName = 'postgresql-18',
    [int]$Port = 5432,
    [string]$ServiceAccount = 'NT AUTHORITY\NetworkService',
    [string]$CacheDir = (Join-Path ([IO.Path]::GetTempPath()) 'hz46-msys2-clangarm64'),
    [string]$Package = 'mingw-w64-clang-aarch64-postgresql',
    [string]$Mirror = 'https://repo.msys2.org/mingw/clangarm64',
    [switch]$BinariesOnly,
    [switch]$KeepCache,
    [switch]$Uninstall,
    [switch]$RemoveData
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if (-not $DataDir) { $DataDir = Join-Path $Prefix 'data' }
$bin = Join-Path $Prefix 'bin'
$pgCtl = Join-Path $bin 'pg_ctl.exe'

# Packages from the MSYS (POSIX) environment that the native server never loads.
$IgnoredDependencies = @('winpty')

function Assert-Administrator {
    $principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Run this script from an elevated (Administrator) PowerShell.'
    }
}

function Get-PeMachine([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    return [BitConverter]::ToUInt16($bytes, $peOffset + 4)
}

function New-Secret {
    $bytes = [byte[]]::new(32)
    [Security.Cryptography.RandomNumberGenerator]::Fill($bytes)
    return [Convert]::ToBase64String($bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_')
}

function Read-RepoDatabase([string]$DatabaseFile, [string]$WorkDir) {
    tar -xf $DatabaseFile -C $WorkDir
    if ($LASTEXITCODE -ne 0) { throw "Failed to unpack $DatabaseFile (bsdtar with zstd support is required)." }
    $packages = @{}
    $providers = @{}
    foreach ($dir in Get-ChildItem $WorkDir -Directory) {
        $text = [IO.File]::ReadAllText((Join-Path $dir.FullName 'desc'))
        $sections = @{}
        foreach ($m in [regex]::Matches($text, '%([A-Z0-9]+)%\n((?:[^\n]+\n?)+)')) {
            $sections[$m.Groups[1].Value] = @($m.Groups[2].Value.Trim() -split "`n")
        }
        $name = $sections['NAME'][0]
        $packages[$name] = [pscustomobject]@{
            Name    = $name
            File    = $sections['FILENAME'][0]
            Sha256  = $sections['SHA256SUM'][0]
            Depends = @($sections['DEPENDS'] | Where-Object { $_ })
        }
        foreach ($provided in @($sections['PROVIDES'] | Where-Object { $_ })) {
            $providers[($provided -split '[<>=]')[0]] = $name
        }
    }
    return @{ Packages = $packages; Providers = $providers }
}

function Resolve-Closure($Repo, [string]$Root) {
    $queue = [System.Collections.Generic.Queue[string]]::new()
    $queue.Enqueue($Root)
    $resolved = [ordered]@{}
    while ($queue.Count -gt 0) {
        $name = ($queue.Dequeue() -split '[<>=]')[0]
        if ($IgnoredDependencies -contains $name) { continue }
        if (-not $Repo.Packages.ContainsKey($name) -and $Repo.Providers.ContainsKey($name)) {
            $name = $Repo.Providers[$name]
        }
        if ($resolved.Contains($name)) { continue }
        if (-not $Repo.Packages.ContainsKey($name)) { throw "Dependency '$name' is not available in $Mirror." }
        $pkg = $Repo.Packages[$name]
        $resolved[$name] = $pkg
        foreach ($dep in $pkg.Depends) { $queue.Enqueue($dep) }
    }
    return $resolved.Values
}

function Install-Binaries {
    New-Item -ItemType Directory -Force $CacheDir, $Prefix | Out-Null
    $work = Join-Path ([IO.Path]::GetTempPath()) ('hz46-msys2-db-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force $work | Out-Null
    try {
        $dbFile = Join-Path $CacheDir 'clangarm64.db'
        Write-Host "Fetching $Mirror/clangarm64.db"
        Invoke-WebRequest -Uri "$Mirror/clangarm64.db" -OutFile $dbFile -UseBasicParsing
        $repo = Read-RepoDatabase $dbFile $work
        $closure = @(Resolve-Closure $repo $Package)
        Write-Host ('Resolved {0} packages for {1}' -f $closure.Count, $Package)
        foreach ($pkg in $closure) {
            $archive = Join-Path $CacheDir $pkg.File
            $expected = $pkg.Sha256.ToUpperInvariant()
            if (-not (Test-Path -LiteralPath $archive) -or (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) {
                Write-Host "  downloading $($pkg.File)"
                Invoke-WebRequest -Uri "$Mirror/$($pkg.File)" -OutFile $archive -UseBasicParsing
            }
            $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
            if ($actual -ne $expected) { throw "SHA-256 mismatch for $($pkg.File): expected $expected, got $actual" }
            tar -xf $archive -C $Prefix --strip-components=1 'clangarm64/*'
            if ($LASTEXITCODE -ne 0) { throw "Failed to unpack $($pkg.File)" }
            Write-Host "  ok  $($pkg.File)"
        }
    }
    finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
        if (-not $KeepCache) { Remove-Item -LiteralPath $CacheDir -Recurse -Force -ErrorAction SilentlyContinue }
    }

    $nonArm = Get-ChildItem $bin -Include *.exe, *.dll -Recurse | Where-Object { (Get-PeMachine $_.FullName) -ne 0xAA64 }
    if ($nonArm) { throw "Non-ARM64 images found: $($nonArm.Name -join ', ')" }

    $objdump = Get-Command llvm-objdump -ErrorAction SilentlyContinue
    if ($objdump) {
        $queue = [System.Collections.Generic.Queue[string]]::new()
        'postgres.exe', 'initdb.exe', 'pg_ctl.exe', 'psql.exe', 'pg_dump.exe' | ForEach-Object { $queue.Enqueue($_) }
        $seen = @{}
        $missing = @()
        while ($queue.Count -gt 0) {
            $image = $queue.Dequeue()
            if ($seen.ContainsKey($image.ToLowerInvariant())) { continue }
            $seen[$image.ToLowerInvariant()] = $true
            $local = Join-Path $bin $image
            if (Test-Path -LiteralPath $local) {
                & $objdump.Source -p $local 2>$null | Select-String 'DLL Name: (.+)$' |
                    ForEach-Object { $queue.Enqueue($_.Matches[0].Groups[1].Value.Trim()) }
            }
            elseif ($image -notmatch '^api-ms-win-' -and -not (Test-Path (Join-Path $env:WINDIR "System32\$image"))) {
                $missing += $image
            }
        }
        if ($missing) { throw "Unresolved DLL imports: $($missing -join ', ')" }
        Write-Host ('DLL closure verified ({0} images, all ARM64).' -f $seen.Count)
    }
    else {
        Write-Warning 'llvm-objdump not on PATH (dot-source Enter-DevShell.ps1 first) - skipped DLL import verification.'
    }
}

function Set-UserPgPass([string]$User, [string]$Password) {
    # libpq password file: hostname:port:database:username:password
    $dir = Join-Path $env:APPDATA 'postgresql'
    $file = Join-Path $dir 'pgpass.conf'
    New-Item -ItemType Directory -Force $dir | Out-Null
    $kept = @()
    if (Test-Path -LiteralPath $file) {
        $kept = Get-Content -LiteralPath $file | Where-Object { $_ -notmatch "^(localhost|127\.0\.0\.1|::1):${Port}:\*:$([regex]::Escape($User)):" }
    }
    $lines = $kept + @('localhost', '127.0.0.1', '::1' | ForEach-Object { "${_}:${Port}:*:${User}:${Password}" })
    Set-Content -LiteralPath $file -Value $lines -Encoding ascii
    # Readable by the current user only.
    icacls $file /inheritance:r /grant:r "$($env:USERDOMAIN)\$($env:USERNAME):F" | Out-Null
    return $file
}

function Wait-Ready {
    $deadline = (Get-Date).AddSeconds(60)
    do {
        Start-Sleep -Milliseconds 500
        & (Join-Path $bin 'pg_isready.exe') -h localhost -p $Port -q
        $ready = $LASTEXITCODE -eq 0
    } until ($ready -or (Get-Date) -gt $deadline)
    if (-not $ready) { throw "PostgreSQL did not accept connections on localhost:$Port within 60s (see $DataDir\log)." }
}

function Initialize-ClusterAndService {
    if (Test-Path -LiteralPath (Join-Path $DataDir 'PG_VERSION')) {
        throw "A cluster already exists in $DataDir. Use -BinariesOnly to upgrade binaries, or -Uninstall -RemoveData first."
    }
    if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
        throw "Service '$ServiceName' already exists. Use -BinariesOnly, or -Uninstall first."
    }
    New-Item -ItemType Directory -Force $DataDir | Out-Null
    # initdb/pg_ctl drop Administrator rights (PostgreSQL refuses to run
    # elevated), so the de-elevated user needs explicit rights on a directory
    # created under Program Files. Revoked again once the service owns it.
    $installer = "$($env:USERDOMAIN)\$($env:USERNAME)"
    icacls $DataDir /grant "${installer}:(OI)(CI)F" /Q | Out-Null
    $password = New-Secret
    $pwFile = Join-Path ([IO.Path]::GetTempPath()) ('hz46-pg-' + [guid]::NewGuid().ToString('N'))
    Set-Content -LiteralPath $pwFile -Value $password -NoNewline -Encoding ascii
    try {
        & (Join-Path $bin 'initdb.exe') -D $DataDir -U postgres "--pwfile=$pwFile" -A scram-sha-256 -E UTF8 `
            --locale=C --locale-provider=builtin --builtin-locale=C.UTF-8 `
            -c "listen_addresses=localhost" -c "port=$Port" -c "logging_collector=on"
        if ($LASTEXITCODE -ne 0) { throw 'initdb failed' }
    }
    finally {
        Remove-Item -LiteralPath $pwFile -Force -ErrorAction SilentlyContinue
    }

    # The service account owns the cluster (same model as the EDB installer);
    # the installing user keeps access only through Administrators.
    icacls $DataDir /grant "${ServiceAccount}:(OI)(CI)F" /T /Q | Out-Null
    icacls $DataDir /remove:g $installer /T /Q | Out-Null
    & $pgCtl register -N $ServiceName -U $ServiceAccount -D $DataDir -S auto -w
    if ($LASTEXITCODE -ne 0) { throw "pg_ctl register failed for service '$ServiceName'" }
    Set-Service -Name $ServiceName -Description "PostgreSQL 18 (native ARM64) - $DataDir"
    Start-Service -Name $ServiceName
    Wait-Ready

    $pgpass = Set-UserPgPass 'postgres' $password
    Write-Host "Service '$ServiceName' is running on localhost:$Port (superuser 'postgres')."
    Write-Host "The superuser password was generated and stored only in $pgpass."
}

Assert-Administrator

if ($Uninstall) {
    if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
        Stop-Service -Name $ServiceName -ErrorAction SilentlyContinue
        & $pgCtl unregister -N $ServiceName
        Write-Host "Unregistered service '$ServiceName'."
    }
    if (Test-Path -LiteralPath $Prefix) {
        $keepData = -not $RemoveData -and (Test-Path -LiteralPath $DataDir) -and ($DataDir.StartsWith($Prefix, [StringComparison]::OrdinalIgnoreCase))
        Get-ChildItem -LiteralPath $Prefix -Force | Where-Object { -not ($keepData -and $_.FullName -eq (Resolve-Path $DataDir).Path) } |
            Remove-Item -Recurse -Force
        if ($RemoveData) { Remove-Item -LiteralPath $Prefix -Recurse -Force -ErrorAction SilentlyContinue }
        Write-Host ($(if ($keepData) { "Removed binaries; kept data in $DataDir." } else { "Removed $Prefix." }))
    }
    return
}

$wasRunning = $false
$service = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if ($BinariesOnly -and $service -and $service.Status -eq 'Running') {
    Stop-Service -Name $ServiceName
    $wasRunning = $true
}

Install-Binaries

if ($BinariesOnly) {
    if ($wasRunning) { Start-Service -Name $ServiceName; Wait-Ready }
}
else {
    Initialize-ClusterAndService
}

$version = & (Join-Path $bin 'postgres.exe') --version
Write-Host "Installed $version (native ARM64) in $Prefix"
