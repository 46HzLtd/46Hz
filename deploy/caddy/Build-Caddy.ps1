<#
.SYNOPSIS
  Builds the Caddy that runs in front of hz-server on Windows: Caddy v2.11.9 with the Cloudflare DNS module and the
  46Hz TLS key exchange module (deploy/caddy/hztls).

.DESCRIPTION
  PowerShell 7. Needs Go (C:\Program Files\Go\bin or on PATH) and xcaddy v0.4.7 (the script refuses another one):
    go install github.com/caddyserver/xcaddy/cmd/xcaddy@v0.4.7
  xcaddy downloads Caddy and the Cloudflare module through the Go module proxy (checked against sum.golang.org) and
  builds with the local module folder. The build runs in its own environment: the local Go only
  (GOTOOLCHAIN=local), no user Go configuration file (GOENV=off), GOSUMDB=sum.golang.org, and none of the variables
  that skip or change checksum checks or the build (GOFLAGS, GONOSUMDB, GONOSUMCHECK, GOINSECURE, GOPRIVATE,
  GOEXPERIMENT, GOAMD64, GOARM64 and every XCADDY_* variable, XCADDY_GO_BUILD_FLAGS and XCADDY_DEBUG among them).
  The result is caddy.exe in -OutDir plus caddy.exe.sha256
  ("<sha256>  caddy.exe"). The script then prints `caddy version` and `caddy list-modules --skip-standard`, refuses a
  build that lacks dns.providers.cloudflare or http.handlers.hz_tls_info, and adapts deploy/windows/Caddyfile.example
  with the new binary (adapting reads the Caddyfile only; nothing is provisioned or started).

  A windows/amd64 caddy.exe (the production server) also runs on Windows on Arm (under emulation), so the checks work
  on either kind of PC. Keep -OutDir outside the repository: a binary is never committed.

.PARAMETER OutDir
  The folder caddy.exe and caddy.exe.sha256 are written to (created when missing; an existing caddy.exe is replaced).

.PARAMETER Arch
  amd64 (default, the production server) or arm64 (local tests on Windows on Arm).

.PARAMETER CaddyVersion
  The Caddy release (default v2.11.9, the one production runs).

.PARAMETER CloudflareVersion
  The github.com/caddy-dns/cloudflare release (default v0.2.4, the one production runs).

.PARAMETER Xcaddy
  The xcaddy executable (it must say v0.4.7). Default: xcaddy.exe in `go env GOPATH`\bin, else xcaddy on PATH.

.EXAMPLE
  .\deploy\caddy\Build-Caddy.ps1 -OutDir $env:USERPROFILE\caddy-hztls
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$OutDir,
    [ValidateSet('amd64', 'arm64')]
    [string]$Arch = 'amd64',
    [ValidatePattern('^v\d+\.\d+\.\d+$')]
    [string]$CaddyVersion = 'v2.11.9',
    [ValidatePattern('^v\d+\.\d+\.\d+$')]
    [string]$CloudflareVersion = 'v0.2.4',
    [string]$Xcaddy
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

$ModulePath = '46hz.kr/caddy/hztls'
$RequiredModules = @('dns.providers.cloudflare', 'http.handlers.hz_tls_info')
# The build tool is pinned: another xcaddy could build differently (flags, module steps) from the same inputs.
$XcaddyVersion = 'v0.4.7'
# Cleared for the build: they skip or weaken checksum checks, or change what is built and how.
$ClearedVariables = @('GOFLAGS', 'GONOSUMDB', 'GONOSUMCHECK', 'GOINSECURE', 'GOPRIVATE', 'GOEXPERIMENT', 'GOAMD64', 'GOARM64')

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).ProviderPath
$moduleDir = Join-Path $PSScriptRoot 'hztls'
$exampleCaddyfile = Join-Path $repoRoot 'deploy\windows\Caddyfile.example'

$go = Get-Command go -ErrorAction SilentlyContinue
if ($null -eq $go -and (Test-Path 'C:\Program Files\Go\bin\go.exe')) {
    $env:Path = "C:\Program Files\Go\bin;$env:Path"
    $go = Get-Command go -ErrorAction SilentlyContinue
}
if ($null -eq $go) {
    throw 'Go was not found (install it, or put C:\Program Files\Go\bin on PATH).'
}
if ([string]::IsNullOrWhiteSpace($Xcaddy)) {
    $candidate = Join-Path (& $go.Source env GOPATH) 'bin\xcaddy.exe'
    if (Test-Path -LiteralPath $candidate -PathType Leaf) {
        $Xcaddy = $candidate
    } else {
        $onPath = Get-Command xcaddy -ErrorAction SilentlyContinue
        if ($null -eq $onPath) {
            throw "xcaddy was not found: go install github.com/caddyserver/xcaddy/cmd/xcaddy@$XcaddyVersion"
        }
        $Xcaddy = $onPath.Source
    }
}
# `xcaddy version` prints "<version> <module sum>", e.g. "v0.4.7 h1:...".
$xcaddySays = ((& $Xcaddy version) -join ' ').Trim()
if ($LASTEXITCODE -ne 0 -or ($xcaddySays -split '\s+')[0] -ne $XcaddyVersion) {
    throw "Refused: $Xcaddy says '$xcaddySays'; this build needs xcaddy $XcaddyVersion (go install github.com/caddyserver/xcaddy/cmd/xcaddy@$XcaddyVersion)."
}

$outPath = [System.IO.Path]::GetFullPath($OutDir)
$relative = [System.IO.Path]::GetRelativePath($repoRoot, $outPath)
if (-not ($relative.StartsWith('..') -or [System.IO.Path]::IsPathRooted($relative))) {
    throw "Refused: $outPath is inside the repository; build into a folder outside it."
}
New-Item -ItemType Directory -Force -Path $outPath | Out-Null
$exe = Join-Path $outPath 'caddy.exe'

Write-Host "Go:      $(& $go.Source version)"
Write-Host "xcaddy:  $Xcaddy ($xcaddySays)"
Write-Host "Builds:  Caddy $CaddyVersion for windows/$Arch"
Write-Host "  with   github.com/caddy-dns/cloudflare@$CloudflareVersion"
Write-Host "  with   $ModulePath=$moduleDir"
Write-Host "Into:    $exe"

# The build's own environment: the local toolchain only (no automatic toolchain download), a static binary, no user
# Go configuration file (`go env -w` values would otherwise fill in the variables cleared here), checksums checked
# against sum.golang.org, and nothing that skips those checks or changes the build.
$saved = @{}
$buildEnv = @{
    GOOS = 'windows'; GOARCH = $Arch; CGO_ENABLED = '0'; GOTOOLCHAIN = 'local'; GOENV = 'off'; GOSUMDB = 'sum.golang.org'
}
foreach ($name in @($ClearedVariables) + @(Get-ChildItem env: | Where-Object { $_.Name -like 'XCADDY_*' } | ForEach-Object Name)) {
    $buildEnv[$name] = $null
}
foreach ($name in $buildEnv.Keys) {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name)
    [Environment]::SetEnvironmentVariable($name, $buildEnv[$name])
}
try {
    # What Go itself sees in this environment; refuse if a checksum bypass survived.
    # (With GOENV=off, `go env GOENV` itself prints nothing.)
    $goEnv = & $go.Source env -json GOSUMDB GOFLAGS GONOSUMDB GOINSECURE GOPRIVATE GOTOOLCHAIN GOENV | ConvertFrom-Json
    if ($goEnv.GOSUMDB -ne 'sum.golang.org' -or $goEnv.GOFLAGS -or $goEnv.GONOSUMDB -or $goEnv.GOINSECURE -or $goEnv.GOPRIVATE -or
        $goEnv.GOTOOLCHAIN -ne 'local' -or $goEnv.GOENV) {
        throw "Refused: the build environment is not clean: $($goEnv | ConvertTo-Json -Compress)"
    }
    Write-Host "Env:     GOSUMDB=$($goEnv.GOSUMDB) GOTOOLCHAIN=local GOENV=off; GOFLAGS, GONOSUMDB, GOINSECURE, GOPRIVATE, XCADDY_* empty"
    & $Xcaddy build $CaddyVersion `
        --with "github.com/caddy-dns/cloudflare@$CloudflareVersion" `
        --with "$ModulePath=$moduleDir" `
        --output $exe
    if ($LASTEXITCODE -ne 0) {
        throw "xcaddy build failed with exit code $LASTEXITCODE."
    }
} finally {
    foreach ($name in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($name, $saved[$name])
    }
}

# An amd64 Go program run under Windows on Arm's x64 emulation dies at start (0xC0000409) or hangs while Go's
# asynchronous preemption suspends threads (found 2026-11-22; a native x64 server is not affected). The checks
# below run the binary with that preemption off on such a PC; the built file is the same either way.
$hostArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
$savedGodebug = $env:GODEBUG
if ($Arch -eq 'amd64' -and $hostArch -eq 'Arm64') {
    $env:GODEBUG = 'asyncpreemptoff=1'
    Write-Host 'Checks run under x64 emulation with GODEBUG=asyncpreemptoff=1.'
}

$hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath "$exe.sha256" -Value "$hash  caddy.exe" -Encoding ascii -NoNewline

Write-Host ''
Write-Host "SHA256:  $hash"
Write-Host '> caddy version'
$version = (& $exe version) -join "`n"
if ($LASTEXITCODE -ne 0) {
    throw "caddy version failed with exit code $LASTEXITCODE."
}
Write-Host $version
if (-not $version.StartsWith($CaddyVersion)) {
    throw "Expected Caddy $CaddyVersion, the binary says: $version"
}

Write-Host '> caddy list-modules --skip-standard'
$modules = @(& $exe list-modules --skip-standard)
if ($LASTEXITCODE -ne 0) {
    throw "caddy list-modules failed with exit code $LASTEXITCODE."
}
$modules | ForEach-Object { Write-Host $_ }
foreach ($module in $RequiredModules) {
    if (-not ($modules | Where-Object { $_.Trim() -eq $module })) {
        throw "The build lacks $module."
    }
}

Write-Host "> caddy adapt --config $exampleCaddyfile"
$ErrorActionPreference = 'Continue'
$adapted = @(& $exe adapt --config $exampleCaddyfile --adapter caddyfile 2>&1)
$adaptExit = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
if ($adaptExit -ne 0) {
    $adapted | Where-Object { $_ -is [System.Management.Automation.ErrorRecord] } | ForEach-Object { Write-Host $_ }
    throw "The new caddy.exe cannot read $exampleCaddyfile (exit code $adaptExit)."
}
Write-Host 'Caddyfile.example adapts.'
$env:GODEBUG = $savedGodebug
Write-Host ''
Write-Host "Built $exe"
Write-Host "      $exe.sha256"
