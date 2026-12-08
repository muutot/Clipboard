<#
.SYNOPSIS
  Windows-only self-check for the Rune preview packaging chain.

.DESCRIPTION
  Closable locally (no CI credentials):
    1. an already-built release exe: rune/target/release/clipboard-rune.exe
    2. package_preview.py stages a deterministic zip + latest.json
    3. sha256 / size of the staged zip are re-verified independently here

  NOT closable locally (reported, never attempted by this script):
    - NSIS installer generation: needs makensis / NSIS on PATH
    - Authenticode signing: SignPath API token + maintainer approval
    - GitHub release upload, GitCode mirror, CDN publish: CI credentials

  This script never builds, never runs makensis, never creates an installer,
  and never modifies an existing script. It only reads files and, unless
  -CheckOnly is passed, writes into -OutDir.

.PARAMETER Version
  Preview version in X.Y.Z-rune.N form (e.g. 2.0.0-rune.1). Required for staging.

.PARAMETER Binary
  Already-built release exe. Default: <repo>/rune/target/release/clipboard-rune.exe

.PARAMETER OutDir
  Preview bundle directory. Default: <repo>/rune/target/package-preview/windows-x86_64

.PARAMETER BaseUrl
  https base URL embedded in latest.json. Local placeholder: https://example.invalid

.PARAMETER Python
  Python executable used to run package_preview.py. Default: python on PATH.

.PARAMETER CheckOnly
  Read-only mode: report tool availability + binary sha256, create nothing.

.PARAMETER RequireNSIS
  Fail when makensis is unavailable. Default: report it as a warning only.

.EXAMPLE
  .\check_windows_package.ps1 2.0.0-rune.1 -CheckOnly

.EXAMPLE
  .\check_windows_package.ps1 2.0.0-rune.1
#>
[CmdletBinding()]
param(
    [string] $Version = '',
    [string] $Binary = '',
    [string] $OutDir = '',
    [string] $BaseUrl = 'https://example.invalid',
    [string] $Python = '',
    [switch] $CheckOnly,
    [switch] $RequireNSIS
)

$ErrorActionPreference = 'Stop'

$RuneDir = Split-Path -Parent $PSScriptRoot
$RepoRoot = Split-Path -Parent $RuneDir
$Target = 'windows-x86_64'
$ArchiveName = 'clipboard-rune-' + $Version + '-' + $Target + '.zip'
$PackageScript = Join-Path $PSScriptRoot 'package_preview.py'

if (-not $Binary) { $Binary = Join-Path $RuneDir 'target\release\clipboard-rune.exe' }
if (-not $OutDir) { $OutDir = Join-Path $RuneDir 'target\package-preview\windows-x86_64' }

$problems = New-Object 'System.Collections.Generic.List[string]'

function Write-Section {
    param([string] $Title)
    Write-Host ''
    Write-Host ('== ' + $Title + ' ==') -ForegroundColor Cyan
}

function Fail-Check {
    param([string] $Message)
    $script:problems.Add($Message)
    Write-Host ('  FAIL  ' + $Message) -ForegroundColor Red
}

function Ok-Check {
    param([string] $Message)
    Write-Host ('  OK    ' + $Message) -ForegroundColor Green
}

function Warn-Check {
    param([string] $Message)
    Write-Host ('  WARN  ' + $Message) -ForegroundColor Yellow
}

Write-Section 'Environment'
Write-Host ('  repo root  : ' + $RepoRoot)
Write-Host ('  rune dir   : ' + $RuneDir)
Write-Host ('  PowerShell : ' + $PSVersionTable.PSVersion.ToString())
Write-Host ('  mode       : ' + $(if ($CheckOnly) { 'CheckOnly (read-only)' } else { 'stage preview bundle' }))

# --- Python interpreter -------------------------------------------------------
$pythonPath = ''
$pythonBaseArgs = @()
function Resolve-Python {
    param([string] $Name, [string[]] $PrefixArgs = @())
    $found = Get-Command $Name -ErrorAction SilentlyContinue -CommandType Application |
        Select-Object -First 1 -ExpandProperty Source
    if ($found) {
        $script:pythonPath = $found
        $script:pythonBaseArgs = $PrefixArgs
    }
}
if ($Python) {
    Resolve-Python -Name $Python
    if (-not $pythonPath) { Fail-Check ('python not found: ' + $Python) }
} elseif (Get-Command python -ErrorAction SilentlyContinue -CommandType Application) {
    Resolve-Python -Name 'python'
} elseif (Get-Command python3 -ErrorAction SilentlyContinue -CommandType Application) {
    Resolve-Python -Name 'python3'
} elseif (Get-Command py -ErrorAction SilentlyContinue -CommandType Application) {
    Resolve-Python -Name 'py' -PrefixArgs @('-3')
} else {
    Fail-Check 'no python interpreter on PATH (python / python3 / py -3)'
}
if ($pythonPath) { Ok-Check ('python: ' + $pythonPath) }

# --- Built release exe (read-only) -------------------------------------------
Write-Section 'Built release exe (read-only)'
if (Test-Path -LiteralPath $Binary -PathType Leaf) {
    $item = Get-Item -LiteralPath $Binary
    $exeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Binary).Hash.ToLowerInvariant()
    Ok-Check ('found: ' + $item.FullName)
    Write-Host ('  size      : {0:N0} bytes' -f $item.Length)
    Write-Host ('  sha256    : ' + $exeHash)
    Write-Host ('  modified  : ' + $item.LastWriteTime.ToString('s'))
} else {
    Fail-Check ('release exe not found: ' + $Binary)
    Write-Host '  build it first: cargo build --release --manifest-path rune/Cargo.toml -p clipboard-app'
}

# --- NSIS tool availability (read-only, never invoked) -----------------------
Write-Section 'NSIS tool availability (read-only; installer generation NOT attempted)'
$nsisPath = ''
$nsisCmd = Get-Command makensis -ErrorAction SilentlyContinue -CommandType Application
if ($nsisCmd) { $nsisPath = $nsisCmd.Source }

$nsisCandidates = @(
    (Join-Path $env:ProgramFiles 'NSIS\makensis.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'),
    (Join-Path $env:ProgramFiles 'NSIS\Bin\makensis.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'NSIS\Bin\makensis.exe')
)
if (-not $nsisPath) {
    foreach ($candidate in $nsisCandidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            $nsisPath = $candidate
            break
        }
    }
}

$nsisAvailable = [bool]$nsisPath
if ($nsisAvailable) {
    Ok-Check ('makensis available: ' + $nsisPath)
    Write-Host '  note: this script still does not run makensis or build an installer.'
} else {
    $nsisMessage = 'makensis NOT found on PATH or in standard NSIS install directories'
    if ($RequireNSIS) { Fail-Check $nsisMessage } else { Warn-Check $nsisMessage }
    Write-Host '  note: GitHub windows-latest runners provide NSIS; local install is optional'
    Write-Host '        for preview zip staging, but required for a local NSIS installer.'
}

# --- Preview version / URL ----------------------------------------------------
Write-Section 'Preview version and asset URL'
if ($CheckOnly) {
    Write-Host '  skipped (CheckOnly)'
} else {
    if ($Version -match '^\d+\.\d+\.\d+-rune\.\d+$') {
        Ok-Check ('version: ' + $Version)
    } else {
        Fail-Check ("version must match X.Y.Z-rune.N (got: '" + $Version + "')")
    }
    if ($BaseUrl -match '^https://') {
        Ok-Check ('base URL: ' + $BaseUrl)
        Write-Host '  note: https://example.invalid is a local placeholder; CI rewrites it.'
    } else {
        Fail-Check ('--base-url must start with https:// (got: ' + $BaseUrl + ')')
    }
}

# --- Stage bundle via the existing script (never modified) -------------------
Write-Section 'Stage preview bundle + latest.json'
if ($CheckOnly) {
    Write-Host '  skipped (CheckOnly)'
} elseif ($problems.Count -gt 0) {
    Write-Host '  skipped (preconditions failed above)'
} elseif (-not (Test-Path -LiteralPath $PackageScript -PathType Leaf)) {
    Fail-Check ('package_preview.py not found: ' + $PackageScript)
} else {
    $callArgs = @($pythonBaseArgs) + @($PackageScript, $Version, $Target, $Binary, $OutDir, '--base-url', $BaseUrl)
    Write-Host ('  running: python package_preview.py ' + $Version + ' ' + $Target + ' <binary> <out-dir> --base-url ' + $BaseUrl)
    try {
        & $pythonPath @callArgs
        if ($LASTEXITCODE -ne 0) {
            Fail-Check ('package_preview.py exited with code ' + $LASTEXITCODE)
        } else {
            Ok-Check 'package_preview.py staged the bundle and self-verified the manifest'
        }
    } catch {
        Fail-Check ('package_preview.py failed: ' + $_.Exception.Message)
    }
}

# --- Independent sha256 / size verification ----------------------------------
Write-Section 'Independent sha256 / size verification (PowerShell Get-FileHash)'
if ($CheckOnly -or $problems.Count -gt 0) {
    Write-Host '  skipped'
} else {
    $manifestPath = Join-Path $OutDir 'latest.json'
    $archivePath = Join-Path $OutDir $ArchiveName
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
        Fail-Check ('latest.json not found: ' + $manifestPath)
    } elseif (-not (Test-Path -LiteralPath $archivePath -PathType Leaf)) {
        Fail-Check ('archive not found: ' + $archivePath)
    } else {
        try {
            $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
            $asset = $null
            foreach ($entry in $manifest.assets) {
                if ($entry.target -eq $Target) { $asset = $entry; break }
            }
            if (-not $asset) {
                Fail-Check ('latest.json has no asset for target ' + $Target)
            } else {
                $zipHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $archivePath).Hash.ToLowerInvariant()
                $zipSize = (Get-Item -LiteralPath $archivePath).Length
                Write-Host ('  archive   : ' + $archivePath)
                Write-Host ('  sha256    : ' + $zipHash)
                Write-Host ('  size      : {0:N0} bytes' -f $zipSize)
                if ($zipHash -ne ([string]$asset.sha256).ToLowerInvariant()) {
                    Fail-Check ('sha256 mismatch: disk=' + $zipHash + ' manifest=' + $asset.sha256)
                } else {
                    Ok-Check 'archive sha256 matches latest.json'
                }
                if ($zipSize -ne [int64]$asset.size_bytes) {
                    Fail-Check ('size mismatch: disk=' + $zipSize + ' manifest=' + $asset.size_bytes)
                } else {
                    Ok-Check 'archive size matches latest.json'
                }
                $assetUrl = [string]$asset.url
                if (-not $assetUrl.StartsWith('https://')) {
                    Fail-Check ('asset URL is not https: ' + $assetUrl)
                } else {
                    Ok-Check ('asset URL is https (placeholder allowed for local check)')
                }
            }
        } catch {
            Fail-Check ('cannot verify manifest: ' + $_.Exception.Message)
        }
    }
}

# --- Summary ------------------------------------------------------------------
Write-Section 'Summary'
$chainState = if ($CheckOnly) { 'NOT RUN (CheckOnly)' } elseif ($problems.Count -eq 0) { 'PASS' } else { 'FAIL' }
$nsisState = if ($nsisAvailable) { 'AVAILABLE' } else { 'MISSING' }
Write-Host ('  local preview chain : ' + $chainState)
Write-Host ('  NSIS tool           : ' + $nsisState)
Write-Host '  CI-only steps       : NSIS installer build, SignPath Authenticode signing,'
Write-Host '                        GitHub release upload, GitCode mirror, CDN publish'
Write-Host '  not attempted       : build, makensis, installer generation, commit'

if ($problems.Count -gt 0) {
    Write-Host ''
    Write-Host 'Problems:' -ForegroundColor Red
    foreach ($problem in $problems) { Write-Host ('  - ' + $problem) -ForegroundColor Red }
    exit 1
}
exit 0
