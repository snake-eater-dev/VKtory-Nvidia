#Requires -Version 5.1
<#
.SYNOPSIS
    Warms the VKtory shader store natively on Windows using vk-store.exe.
#>
param(
    [string]$BinDir = "",
    [switch]$NoLocalConfig,
    [switch]$Progress
)

$ErrorActionPreference = "Stop"
$env:Path = [System.Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [System.Environment]::GetEnvironmentVariable("Path", "User")

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$LocalConf = Join-Path $Root "vktory.local.ps1"
if (-not $NoLocalConfig -and (Test-Path $LocalConf)) { . $LocalConf }

if ($env:STORE_WARM -eq "0") {
    Write-Host "store warm skipped (STORE_WARM=0)"
    exit 0
}

$DataDir = if ($env:VKTORY_DATA) { $env:VKTORY_DATA } else { Join-Path $env:LOCALAPPDATA "victory" }
if (-not $BinDir) { $BinDir = if ($env:VKTORY_BIN) { $env:VKTORY_BIN } else { Join-Path $DataDir "bin" } }

$VkStore = Join-Path $BinDir "vk-store.exe"
$TranslateDir = Join-Path $BinDir "translate-dir.exe"
$Probe = if ($env:VKB_DXIL_PROBE) { $env:VKB_DXIL_PROBE }
         elseif (Test-Path (Join-Path $BinDir "dxil-probe.exe")) { Join-Path $BinDir "dxil-probe.exe" }
         else { Join-Path $DataDir "vkback\dxil-probe.exe" }

foreach ($pair in @(@($VkStore, "tools/build.ps1"), @($TranslateDir, "tools/build.ps1"), @($Probe, "tools/build-dxil-probe.ps1"))) {
    if (-not (Test-Path $pair[0])) { throw "Missing $($pair[0]) (run $($pair[1]))" }
}

$env:VKB_TRANSLATE_DIR = $TranslateDir
$env:VKB_DXIL_PROBE = $Probe
if (-not $env:VICTORY_SHADER_LOOP_LIMIT) { $env:VICTORY_SHADER_LOOP_LIMIT = "4096" }
if (-not $env:VICTORY_HOST_GPU) { $env:VICTORY_HOST_GPU = "nvidia" }
if ($Progress) { $env:VKB_PROGRESS = "1" }

& $VkStore warm
exit $LASTEXITCODE
