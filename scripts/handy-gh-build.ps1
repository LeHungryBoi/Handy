<#
.SYNOPSIS
    List, request and install Handy builds produced by GitHub Actions.

.DESCRIPTION
    .github/workflows/commit-build.yml builds a Windows x64 handy.exe for one
    commit and uploads it as the artifact handy-win64-<short-sha> (kept 90
    days). This helper lists those builds, asks GitHub to build a commit, and
    swaps a chosen commit's handy.exe into the installed Handy
    (D:\Program Files\Handy).

    Commands:
      list            Recent builds (default)
      status          Which build is currently installed
      build <ref>     Ask GitHub to build <ref> and wait for it
      use <ref>       Install the build of <ref>, building it if needed

    <ref> is a commit SHA (short or full), branch or tag that exists on GitHub.

.PARAMETER Ref
    Commit, branch or tag for 'build' and 'use'.

.PARAMETER NoBuild
    With 'use': fail instead of requesting a build when <ref> has none yet.

.PARAMETER NoWait
    With 'build' or 'use': request the build and return without waiting.

.EXAMPLE
    scripts\handy-gh-build.ps1 list

.EXAMPLE
    scripts\handy-gh-build.ps1 use edd61dd9

.EXAMPLE
    scripts\handy-gh-build.ps1 build 61c3282f
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet('list', 'status', 'build', 'use')]
    [string]$Command = 'list',

    [Parameter(Position = 1)]
    [string]$Ref,

    [switch]$NoBuild,

    [switch]$NoWait
)

$ErrorActionPreference = 'Stop'

$Repo = 'LeHungryBoi/Handy'
$WorkflowFile = 'commit-build.yml'
$DispatchRef = 'debug-overlay'   # branch the workflow is dispatched from
$InstallDir = 'D:\Program Files\Handy'
$ExeName = 'handy.exe'
$InfoName = 'handy.exe.build-info.txt'
$CacheRoot = 'D:\BuildTools\Cache\handy-gh-builds'
$ArtifactPrefix = 'handy-win64-'
$RepoRoot = Split-Path -Parent $PSScriptRoot

function Read-BuildInfo([string]$path) {
    $info = @{}
    foreach ($line in Get-Content -Path $path) {
        $eq = $line.IndexOf('=')
        if ($eq -gt 0) { $info[$line.Substring(0, $eq)] = $line.Substring($eq + 1) }
    }
    return $info
}

function Resolve-CommitSha([string]$ref) {
    if ([string]::IsNullOrWhiteSpace($ref)) {
        throw "Missing <ref>: pass a commit SHA, branch or tag (e.g. 'use edd61dd9')."
    }
    $sha = & gh api "repos/$Repo/commits/$ref" --jq '.sha' 2>$null
    if ($LASTEXITCODE -eq 0 -and $sha) { return "$sha".Trim() }

    $local = & git -C $RepoRoot rev-parse --verify --quiet "$ref^{commit}" 2>$null
    if ($LASTEXITCODE -eq 0 -and $local) {
        throw "'$ref' ($($local.Trim().Substring(0, 7))) exists only locally; push it to GitHub before building it."
    }
    throw "'$ref' was not found on GitHub ($Repo)."
}

function Get-Artifact([string]$short) {
    $json = & gh api "repos/$Repo/actions/artifacts?name=$ArtifactPrefix$short&per_page=20" 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $json) { return $null }
    $artifacts = ($json | Out-String | ConvertFrom-Json).artifacts | Where-Object { -not $_.expired }
    if (-not $artifacts) { return $null }
    return ($artifacts | Sort-Object created_at -Descending | Select-Object -First 1)
}

function Get-ActiveRun([string]$sha) {
    $json = & gh run list -R $Repo -w $WorkflowFile -L 20 --json databaseId,displayTitle,status,conclusion,url | Out-String
    if ($LASTEXITCODE -ne 0) { throw "gh run list failed." }
    $runs = $json | ConvertFrom-Json
    return ($runs | Where-Object { $_.displayTitle -eq "Build $sha" -and $_.status -ne 'completed' } | Select-Object -First 1)
}

function Start-Build([string]$sha) {
    Write-Host "Requesting a GitHub build of $($sha.Substring(0, 7)) ..."
    & gh workflow run $WorkflowFile -R $Repo --ref $DispatchRef -f "ref=$sha"
    if ($LASTEXITCODE -ne 0) { throw "Could not dispatch $WorkflowFile on $DispatchRef." }
    for ($i = 0; $i -lt 30; $i++) {
        $run = Get-ActiveRun $sha
        if ($run) { return $run }
        Start-Sleep -Seconds 2
    }
    throw "The dispatched run did not show up; check https://github.com/$Repo/actions"
}

function Wait-Run($run) {
    & gh run watch $run.databaseId -R $Repo --exit-status --interval 15
    if ($LASTEXITCODE -ne 0) {
        throw "Build failed: $($run.url)  (logs: gh run view $($run.databaseId) -R $Repo --log-failed)"
    }
}

function Ensure-BuildDownloaded([string]$sha, [string]$short) {
    $dir = Join-Path $CacheRoot $sha
    $exe = Join-Path $dir 'handy.exe'
    $info = Join-Path $dir 'build-info.txt'
    if ((Test-Path $exe) -and (Test-Path $info)) { return $dir }

    $artifact = Get-Artifact $short
    if (-not $artifact) { throw "No artifact $ArtifactPrefix$short on GitHub." }

    $tmp = Join-Path $CacheRoot "tmp-$sha"
    if (Test-Path $tmp) { Remove-Item -Path $tmp -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null

    Write-Host "Downloading $ArtifactPrefix$short ..."
    & gh run download $artifact.workflow_run.id -R $Repo -n "$ArtifactPrefix$short" -D $tmp
    if ($LASTEXITCODE -ne 0) { throw "gh run download failed." }

    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Move-Item (Join-Path $tmp 'handy.exe') $exe -Force
    Move-Item (Join-Path $tmp 'build-info.txt') $info -Force
    Remove-Item -Path $tmp -Recurse -Force
    return $dir
}

function Install-Build([string]$dir) {
    $srcExe = Join-Path $dir 'handy.exe'
    $srcInfo = Join-Path $dir 'build-info.txt'
    $info = Read-BuildInfo $srcInfo
    $srcHash = (Get-FileHash $srcExe -Algorithm SHA256).Hash.ToLower()
    if ($info['exe_sha256'] -and ($info['exe_sha256'] -ne $srcHash)) {
        throw "Cached handy.exe in $dir does not match its build-info.txt; delete that folder and retry."
    }

    $dstExe = Join-Path $InstallDir $ExeName
    $dstInfo = Join-Path $InstallDir $InfoName
    $installedHash = $null
    if (Test-Path $dstExe) { $installedHash = (Get-FileHash $dstExe -Algorithm SHA256).Hash.ToLower() }

    if ($installedHash -eq $srcHash) {
        Write-Host "Already installed: $($info['commit'].Substring(0, 7)) $($info['subject'])"
        Copy-Item $srcInfo $dstInfo -Force
        return
    }

    $procs = Get-Process handy -ErrorAction SilentlyContinue
    if ($procs) {
        Write-Host "Stopping running Handy ..."
        $procs | Stop-Process -Force
        Start-Sleep -Milliseconds 1000
    }

    # Keep a backup of whatever was installed; handy.exe.bak is left untouched.
    if ($installedHash) {
        $backupDir = Join-Path $CacheRoot 'installed-backups'
        New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
        $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
        Copy-Item $dstExe (Join-Path $backupDir "handy-$stamp.exe") -Force
    }

    Copy-Item $srcExe $dstExe -Force
    Copy-Item $srcInfo $dstInfo -Force
    Write-Host ("Installed {0} {1}" -f $info['commit'].Substring(0, 7), $info['subject'])
    Write-Host ("  built {0}" -f $info['built_at'])
    Write-Host ("  {0}" -f $info['run'])
}

function Show-Status {
    $exe = Join-Path $InstallDir $ExeName
    if (-not (Test-Path $exe)) { Write-Host "No handy.exe at $InstallDir."; return }
    $hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
    $infoPath = Join-Path $InstallDir $InfoName
    if (Test-Path $infoPath) {
        $info = Read-BuildInfo $infoPath
        if ($info['exe_sha256'] -eq $hash) {
            Write-Host ("Installed: {0} {1}" -f $info['commit'].Substring(0, 7), $info['subject'])
            Write-Host ("  built {0}" -f $info['built_at'])
            Write-Host ("  {0}" -f $info['run'])
            return
        }
    }
    Write-Host "Installed handy.exe is not tracked by this script (sha256 $hash)."
}

function Show-List {
    $installedSha = $null
    $infoPath = Join-Path $InstallDir $InfoName
    $exe = Join-Path $InstallDir $ExeName
    if ((Test-Path $infoPath) -and (Test-Path $exe)) {
        $info = Read-BuildInfo $infoPath
        if ($info['exe_sha256'] -eq (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()) {
            $installedSha = $info['commit']
        }
    }

    $json = & gh run list -R $Repo -w $WorkflowFile -L 20 --json databaseId,displayTitle,status,conclusion,createdAt,url | Out-String
    if ($LASTEXITCODE -ne 0) { throw "gh run list failed." }
    $runs = $json | ConvertFrom-Json
    if (-not $runs) { Write-Host "No Commit Build runs yet."; return }

    Write-Host ("{0,-9} {1,-11} {2,-12} {3}" -f 'SHA', 'STATUS', 'BUILT', '')
    foreach ($run in $runs) {
        $label = $run.displayTitle -replace '^Build\s+', ''
        $short = if ($label.Length -gt 7) { $label.Substring(0, 7) } else { $label }
        $state = if ($run.status -ne 'completed') { $run.status } else { $run.conclusion }
        $when = ([datetime]$run.createdAt).ToLocalTime().ToString('MM-dd HH:mm')
        $mark = ''
        if ($installedSha -and $installedSha.StartsWith($label)) { $mark = '<- installed' }
        Write-Host ("{0,-9} {1,-11} {2,-12} {3}" -f $short, $state, $when, $mark)
    }
}

function Build-Commit([string]$ref) {
    $sha = Resolve-CommitSha $ref
    $short = $sha.Substring(0, 7)
    $artifact = Get-Artifact $short
    if ($artifact) {
        Write-Host "Already built: $short (https://github.com/$Repo/actions/runs/$($artifact.workflow_run.id))"
        Write-Host "Install it with: scripts\handy-gh-build.ps1 use $ref"
        return
    }
    $run = Get-ActiveRun $sha
    if (-not $run) { $run = Start-Build $sha }
    Write-Host "Build of ${short}: $($run.url)"
    if ($NoWait) { return }
    Wait-Run $run
    if (-not (Get-Artifact $short)) { throw "Build finished but artifact $ArtifactPrefix$short was not found." }
    Write-Host "Build of $short finished. Install it with: scripts\handy-gh-build.ps1 use $ref"
}

function Use-Build([string]$ref) {
    $sha = Resolve-CommitSha $ref
    $short = $sha.Substring(0, 7)
    $artifact = Get-Artifact $short
    if (-not $artifact) {
        if ($NoBuild) { throw "No build for $short on GitHub yet. Run: scripts\handy-gh-build.ps1 build $ref" }
        $run = Get-ActiveRun $sha
        if (-not $run) { $run = Start-Build $sha }
        Write-Host "Building $short on GitHub: $($run.url)"
        if ($NoWait) {
            Write-Host "Re-run 'use $ref' once it finishes (or watch: gh run watch $($run.databaseId) -R $Repo)."
            return
        }
        Wait-Run $run
        $artifact = Get-Artifact $short
        if (-not $artifact) { throw "Build finished but artifact $ArtifactPrefix$short was not found." }
    }
    $dir = Ensure-BuildDownloaded $sha $short
    Install-Build $dir
}

switch ($Command) {
    'list' { Show-List }
    'status' { Show-Status }
    'build' { Build-Commit $Ref }
    'use' { Use-Build $Ref }
}
