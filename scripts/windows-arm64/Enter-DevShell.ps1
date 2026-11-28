<#
.SYNOPSIS
  Prepares the current PowerShell session for native Windows on Arm (ARM64) 46Hz development.

.DESCRIPTION
  Dot-source it:   . scripts/windows-arm64/Enter-DevShell.ps1

  - Puts llvm-mingw (aarch64 ucrt) on PATH so the default Rust toolchain
    `stable-aarch64-pc-windows-gnullvm` can link and the `cc` crate can compile
    bundled C (SQLite, ring) natively. No Windows SDK is required.
  - Puts cargo, the system-wide .NET SDK and the system-wide PostgreSQL client
    tools (Install-PostgresArm64.ps1) on PATH.
  - For .NET MAUI Android builds sets JAVA_HOME to the Microsoft Build of
    OpenJDK 21 (native ARM64; the version .NET 11 for Android uses) and
    ANDROID_HOME to the system-wide Android SDK. The SDK's platform-tools and
    build-tools are x64 binaries that run under Windows x64 emulation.
  - Verifies that rustc, Node.js, .NET and PostgreSQL all run as native ARM64
    and warns about anything emulated (x64 on ARM64 works, but is slower and is
    not what ships).
#>
[CmdletBinding()]
param(
    [string]$LlvmMingw = (Get-ChildItem (Join-Path $env:USERPROFILE '.local') -Directory -Filter 'llvm-mingw-*-ucrt-aarch64' -ErrorAction SilentlyContinue |
        Sort-Object Name | Select-Object -Last 1 -ExpandProperty FullName),
    [string]$PostgresBin = (Get-ChildItem (Join-Path $env:ProgramFiles 'PostgreSQL') -Directory -ErrorAction SilentlyContinue |
        Sort-Object { [int]($_.Name -replace '\D', '') } | Select-Object -Last 1 |
        ForEach-Object { Join-Path $_.FullName 'bin' }),
    [string]$Jdk = (Get-ChildItem (Join-Path $env:ProgramFiles 'Microsoft') -Directory -Filter 'jdk-21.*' -ErrorAction SilentlyContinue |
        Sort-Object { [version](($_.Name -replace '^jdk-' -replace '-hotspot$') -replace '[^0-9.]') } |
        Select-Object -Last 1 -ExpandProperty FullName),
    [string]$AndroidSdk = (Join-Path ${env:ProgramFiles(x86)} 'Android\android-sdk')
)

if ($env:PROCESSOR_ARCHITECTURE -ne 'ARM64') {
    Write-Warning "This helper targets Windows on Arm; host is $($env:PROCESSOR_ARCHITECTURE)."
}

function Get-PeArchitecture([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    switch ([BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3C) + 4)) {
        0xAA64 { 'arm64' } 0x8664 { 'x64' } 0x014C { 'x86' } default { 'unknown' }
    }
}

$prepend = @()
if ($LlvmMingw -and (Test-Path (Join-Path $LlvmMingw 'bin\aarch64-w64-mingw32-clang.exe'))) {
    $prepend += (Join-Path $LlvmMingw 'bin')
}
else {
    Write-Warning 'llvm-mingw (ucrt-aarch64) not found under ~/.local. Download it from https://github.com/mstorsjo/llvm-mingw/releases or use the MSVC toolchain with the ARM64 Windows SDK.'
}
$prepend += (Join-Path $env:USERPROFILE '.cargo\bin')
$systemDotnet = Join-Path $env:ProgramFiles 'dotnet'
if (Test-Path (Join-Path $systemDotnet 'dotnet.exe')) { $prepend += $systemDotnet }
if ($PostgresBin -and (Test-Path (Join-Path $PostgresBin 'psql.exe'))) { $prepend += $PostgresBin }
$env:PATH = (($prepend + ($env:PATH -split ';')) | Where-Object { $_ } | Select-Object -Unique) -join ';'
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
# libpq (psql) defaults to %APPDATA%\postgresql\pgpass.conf but sqlx looks for
# %APPDATA%\postgres\pgpass.conf on Windows; point both at the libpq file.
$pgpass = Join-Path $env:APPDATA 'postgresql\pgpass.conf'
if (Test-Path -LiteralPath $pgpass) { $env:PGPASSFILE = $pgpass }
if ($Jdk -and (Test-Path (Join-Path $Jdk 'bin\java.exe'))) { $env:JAVA_HOME = $Jdk }
if ($AndroidSdk -and (Test-Path (Join-Path $AndroidSdk 'platform-tools'))) { $env:ANDROID_HOME = $AndroidSdk }

$report = [ordered]@{}
$report['rustc host'] = (& rustc -vV 2>$null | Select-String '^host: (.+)$').Matches.Groups[1].Value
$report['node arch'] = (& node -p 'process.arch' 2>$null)
$report['dotnet RID'] = ((& dotnet --info 2>$null | Select-String '^\s*RID:\s*(.+)$').Matches.Groups[1].Value)
$psql = Get-Command psql -ErrorAction SilentlyContinue
$report['psql arch'] = if ($psql) { Get-PeArchitecture $psql.Source } else { '(not installed)' }
$report['java arch'] = if ($env:JAVA_HOME) { Get-PeArchitecture (Join-Path $env:JAVA_HOME 'bin\java.exe') } else { '(no JDK 21)' }
$report['android sdk'] = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { '(not installed)' }
$report.GetEnumerator() | ForEach-Object { Write-Host ('{0,-11} {1}' -f $_.Key, $_.Value) }

if ($report['rustc host'] -and $report['rustc host'] -notlike 'aarch64-*') { Write-Warning "rustc host is $($report['rustc host']) (emulated); install an aarch64 Windows toolchain." }
if ($report['node arch'] -and $report['node arch'] -ne 'arm64') { Write-Warning 'Node.js is not the native arm64 build.' }
if ($report['dotnet RID'] -and $report['dotnet RID'] -ne 'win-arm64') { Write-Warning '.NET SDK is not the native win-arm64 build.' }
if ($psql -and $report['psql arch'] -ne 'arm64') { Write-Warning 'PostgreSQL client tools are not native ARM64.' }
if ($env:JAVA_HOME -and $report['java arch'] -ne 'arm64') { Write-Warning 'JDK 21 is not the native ARM64 build.' }
