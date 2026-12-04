#Requires -Version 5.1
<#
.SYNOPSIS
    Builds all native Windows binaries for VKtory (NVIDIA/Vulkan) into one output folder.
.DESCRIPTION
    Builds and copies:
      - victory.exe         (PE loader + HLE + victory-gpu bridge, profile diag, feature diagnostics)
      - vkback_unix.dll     (native Windows Vulkan backend + umem, loaded directly via LoadLibraryW)
      - vk-store.exe        (shader store warm/stat tool)
      - translate-dir.exe   (console ISA -> DXIL translator CLI)
      - rect-gs.exe         (rectangle-list geometry stage helper)
    If dxil-probe.exe + dxil-spirv-c-shared.dll exist in $DataDir\vkback (from tools/build-dxil-probe.ps1),
    copies them alongside the other binaries as well.
#>
param(
    [string]$OutDir = "",
    [int]$Jobs = 0,
    [switch]$Release,
    [switch]$NoLocalConfig
)

$ErrorActionPreference = "Stop"
foreach ($seg in (@([System.Environment]::GetEnvironmentVariable("Path", "Machine"), [System.Environment]::GetEnvironmentVariable("Path", "User")) -join ';').Split(';') | Where-Object { $_ -and $_.Trim() -ne "" }) {
    if ($seg -notin $env:Path.Split(';')) { $env:Path = "$env:Path;$seg" }
}

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$LocalConf = Join-Path $Root "vktory.local.ps1"
if (-not $NoLocalConfig -and (Test-Path $LocalConf)) { . $LocalConf }

$DataDir = if ($env:VKTORY_DATA) { $env:VKTORY_DATA } else { Join-Path $env:LOCALAPPDATA "victory" }
if (-not $OutDir) { $OutDir = if ($env:VKTORY_BIN) { $env:VKTORY_BIN } else { Join-Path $DataDir "bin" } }
if ($Jobs -le 0) { $Jobs = if ($env:VKTORY_JOBS) { [int]$env:VKTORY_JOBS } else { 6 } }

$LogDir = Join-Path $OutDir "build-logs"
New-Item -ItemType Directory -Force -Path $OutDir, $LogDir | Out-Null

function Invoke-BuildStep {
    param([string]$Name, [string]$WorkDir, [string[]]$CargoArgs)
    Write-Host "build: $Name"
    $LogFile = Join-Path $LogDir "$Name.log"
    Push-Location $WorkDir
    try {
        # PowerShell 5.1 promotes native stderr lines to terminating errors when redirected under ErrorActionPreference=Stop.
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        & cargo @CargoArgs -j $Jobs *> $LogFile
        $rc = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
        if ($rc -ne 0) {
            Get-Content $LogFile -Tail 40 | Write-Host
            throw "build: $Name failed with exit code $rc (log: $LogFile)"
        }
    } finally {
        Pop-Location
    }
}

$PeProfile = if ($Release) { "release" } else { "diag" }
$PeArgs = if ($Release) {
    @("build", "--release", "-p", "victory", "--features", "diagnostics")
} else {
    @("build", "--profile", "diag", "-p", "victory", "--features", "diagnostics")
}

Invoke-BuildStep "pe"        $Root                                 $PeArgs
Invoke-BuildStep "dll"       (Join-Path $Root "greenfield\wine")   @("build", "--release", "-p", "vkback-unix")
Invoke-BuildStep "vk-store"  (Join-Path $Root "greenfield\vkback") @("build", "--release", "--bin", "vk-store")
Invoke-BuildStep "translate" (Join-Path $Root "greenfield\vkback\translate") @("build", "--release", "--bins")

$Artifacts = @(
    (Join-Path $Root "target\$PeProfile\victory.exe"),
    (Join-Path $Root "greenfield\wine\target\release\vkback_unix.dll"),
    (Join-Path $Root "greenfield\target\release\vk-store.exe"),
    (Join-Path $Root "greenfield\vkback\translate\target\release\translate-dir.exe"),
    (Join-Path $Root "greenfield\vkback\translate\target\release\rect-gs.exe")
)
foreach ($a in $Artifacts) {
    if (-not (Test-Path $a)) { throw "Expected build output missing: $a" }
    Copy-Item -Force $a $OutDir
}

$ProbeDir = Join-Path $DataDir "vkback"
foreach ($name in @("dxil-probe.exe", "dxil-spirv-c-shared.dll")) {
    $src = Join-Path $ProbeDir $name
    if (Test-Path $src) { Copy-Item -Force $src $OutDir }
}

$Commit = "unknown"
try { $c = git -C $Root log --oneline -1 2>$null; if ($c) { $Commit = $c } } catch {}
Set-Content -Path (Join-Path $OutDir "commit.txt") -Value $Commit -Encoding UTF8

Write-Host "Built into $OutDir ($Commit)"
