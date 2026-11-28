<#
.SYNOPSIS
  Manages the hz-storage PostgreSQL test database on the system-wide
  `postgresql-18` service installed by Install-PostgresArm64.ps1.

.DESCRIPTION
  init   - creates the `hz46` login role (random password, stored only in the
           current user's %APPDATA%\postgresql\pgpass.conf) and the `hz46_test`
           database it owns. Connects as `postgres` using pgpass.conf.
  drop   - drops `hz46_test` and the `hz46` role (and their pgpass entries).
  reset  - drops and recreates the database, owned by the role, and changes
           nothing else (no new password). Each Postgres test runs in its own
           `hz_test_<unix seconds>_<id>` schema; the harness drops schemas
           older than 3 hours (and old unstamped ones) at its first test, so
           the database holds only the runs of the last 3 hours. Reset empties
           it at once.
           CI on a self-hosted runner resets `hz46_ci` (-Database hz46_ci)
           before every PostgreSQL run.
  start  - starts the Windows service (Administrator).
  stop   - stops the Windows service (Administrator).
  status - service state, server version and the HZ_TEST_DATABASE_URL to export.

  The URL carries no password: psql and the hz-storage test harness (sqlx)
  read it from pgpass.conf. sqlx only finds the libpq file through
  PGPASSFILE, which Enter-DevShell.ps1 sets.

.EXAMPLE
  . scripts/windows-arm64/Enter-DevShell.ps1
  pwsh scripts/windows-arm64/TestPostgres.ps1 init
  $env:HZ_TEST_DATABASE_URL = 'postgres://hz46@localhost:5432/hz46_test'
  cargo test -p hz-storage
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('init', 'drop', 'reset', 'start', 'stop', 'status')]
    [string]$Action,
    [string]$Prefix = (Join-Path $env:ProgramFiles 'PostgreSQL\18'),
    [string]$ServiceName = 'postgresql-18',
    [int]$Port = 5432,
    [string]$Role = 'hz46',
    [string]$Database = 'hz46_test'
)

$ErrorActionPreference = 'Stop'
$psql = Join-Path $Prefix 'bin\psql.exe'
$pgpassFile = Join-Path $env:APPDATA 'postgresql\pgpass.conf'
$url = "postgres://$Role@localhost:$Port/$Database"

if (-not (Test-Path -LiteralPath $psql)) {
    throw "PostgreSQL client not found in $Prefix\bin. Run Install-PostgresArm64.ps1 first."
}

function Invoke-AsSuperuser([string]$Sql) {
    # SQL travels over stdin so secrets never appear on a command line.
    $Sql | & $psql -X -q -v ON_ERROR_STOP=1 -h localhost -p $Port -U postgres -d postgres -f -
    if ($LASTEXITCODE -ne 0) { throw 'psql failed (is the service running and is the postgres password in pgpass.conf?)' }
}

function Set-PgPassEntry([string]$User, [string]$Password) {
    New-Item -ItemType Directory -Force (Split-Path $pgpassFile) | Out-Null
    $kept = @()
    if (Test-Path -LiteralPath $pgpassFile) {
        $kept = Get-Content -LiteralPath $pgpassFile | Where-Object { $_ -notmatch "^(localhost|127\.0\.0\.1|::1):${Port}:\*:$([regex]::Escape($User)):" }
    }
    $added = if ($Password) { @('localhost', '127.0.0.1', '::1' | ForEach-Object { "${_}:${Port}:*:${User}:${Password}" }) } else { @() }
    Set-Content -LiteralPath $pgpassFile -Value ($kept + $added) -Encoding ascii
    icacls $pgpassFile /inheritance:r /grant:r "$($env:USERDOMAIN)\$($env:USERNAME):F" | Out-Null
}

switch ($Action) {
    'init' {
        $bytes = [byte[]]::new(32)
        [Security.Cryptography.RandomNumberGenerator]::Fill($bytes)
        $password = [Convert]::ToBase64String($bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_')
        Invoke-AsSuperuser @"
DO `$`$ BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '$Role') THEN
    ALTER ROLE $Role LOGIN PASSWORD '$password';
  ELSE
    CREATE ROLE $Role LOGIN PASSWORD '$password';
  END IF;
END `$`$;
"@
        $exists = 'SELECT 1 FROM pg_database WHERE datname = ''' + $Database + '''' | & $psql -X -tA -h localhost -p $Port -U postgres -d postgres -f -
        if (-not $exists) { Invoke-AsSuperuser "CREATE DATABASE $Database OWNER $Role ENCODING 'UTF8';" }
        Set-PgPassEntry $Role $password
        Write-Host "Test role '$Role' and database '$Database' are ready (password stored in $pgpassFile)."
        Write-Host "HZ_TEST_DATABASE_URL=$url"
        Write-Host "PGPASSFILE=$pgpassFile  (set by Enter-DevShell.ps1; sqlx needs it on Windows)"
    }
    'drop' {
        Invoke-AsSuperuser "DROP DATABASE IF EXISTS $Database WITH (FORCE); DROP ROLE IF EXISTS $Role;"
        Set-PgPassEntry $Role $null
        Write-Host "Dropped '$Database' and role '$Role'."
    }
    'reset' {
        Invoke-AsSuperuser "DROP DATABASE IF EXISTS $Database WITH (FORCE);"
        Invoke-AsSuperuser "CREATE DATABASE $Database OWNER $Role ENCODING 'UTF8';"
        Write-Host "Database '$Database' (owner '$Role') is empty."
        Write-Host "HZ_TEST_DATABASE_URL=$url"
    }
    'start' { Start-Service -Name $ServiceName; Get-Service -Name $ServiceName }
    'stop' { Stop-Service -Name $ServiceName; Get-Service -Name $ServiceName }
    'status' {
        Get-Service -Name $ServiceName | Format-Table -AutoSize Name, Status, StartType
        'SELECT version();' | & $psql -X -tA -h localhost -p $Port -U $Role -d $Database -f -
        Write-Host "HZ_TEST_DATABASE_URL=$url"
        Write-Host "PGPASSFILE=$pgpassFile  (set by Enter-DevShell.ps1; sqlx needs it on Windows)"
    }
}
