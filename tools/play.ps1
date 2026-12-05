#Requires -Version 5.1
<#
.SYNOPSIS
    Runs the title natively on Windows using VKtory's direct Vulkan backend (NVIDIA/Windows, no Wine).
.DESCRIPTION
    Creates a timestamped run folder under VKTORY_RUNS with log.txt (PE/HLE side), vk.log (vkback),
    and shot-* outputs (press F9 in the game window to capture a marker + screenshot).
#>
param(
    [string]$BinDir = "",
    [string]$TitleExe = "",
    [int]$RunSecs = 0,
    [ValidateSet("", "series-x", "series-s")]
    [string]$Console = "",
    [ValidateSet("", "on", "off")]
    [string]$RayTracing = "",
    [ValidateSet("", "off", "quality", "balanced", "performance", "ultraperformance", "dlaa")]
    [string]$Dlss = "",
    [string]$Sharpen = "",
    [ValidateSet("", "trap", "zero")]
    [string]$Unimplemented = "",
    [switch]$Strict,
    [string[]]$TitleArgs = @(),
    [switch]$NoLocalConfig,
    [switch]$NoStoreWarm,
    [switch]$NoAutoPress,
    [switch]$NoMenu,
    [switch]$ClearShaders,
    [switch]$Preload,
    [switch]$DebugUtils,
    [ValidateSet("", "standard", "sync")]
    [string]$Validate = "",
    [switch]$RenderDoc,
    [switch]$Nsight,
    [switch]$Nsys
)

$ErrorActionPreference = "Stop"
if ($Nsight -and $Nsys) {
    throw "Cannot combine -Nsight and -Nsys in the same run."
}
foreach ($seg in (@([System.Environment]::GetEnvironmentVariable("Path", "Machine"), [System.Environment]::GetEnvironmentVariable("Path", "User")) -join ';').Split(';') | Where-Object { $_ -and $_.Trim() -ne "" }) {
    if ($seg -notin $env:Path.Split(';')) { $env:Path = "$env:Path;$seg" }
}

function Quote-WinArg([string]$a) {
    if ($null -eq $a -or $a -eq "") { return '""' }
    if ($a -notmatch '[\s"]') { return $a }
    $escaped = [regex]::Replace($a, '(\\*)"', '$1$1\"')
    $escaped = [regex]::Replace($escaped, '(\\*)$', '$1$1')
    return "`"$escaped`""
}

$SavedEnv = @{}
foreach ($item in (Get-ChildItem Env:)) { $SavedEnv[$item.Key] = $item.Value }
$AutoJob = $null
$Proc = $null
$ExitCode = 0
try {

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$LocalConf = Join-Path $Root "vktory.local.ps1"
if (-not $NoLocalConfig -and (Test-Path $LocalConf)) { . $LocalConf }

$DataDir = if ($env:VKTORY_DATA) { $env:VKTORY_DATA }
           elseif ($env:VICTORY_HOME) { $env:VICTORY_HOME }
           else { Join-Path $env:LOCALAPPDATA "victory" }
if (-not $BinDir) { $BinDir = if ($env:VKTORY_BIN) { $env:VKTORY_BIN } else { Join-Path $DataDir "bin" } }
$RunsDir = if ($env:VKTORY_RUNS) { $env:VKTORY_RUNS } else { Join-Path $DataDir "runs" }
$MenuFile = if ($env:VICTORY_MENU_FILE) { $env:VICTORY_MENU_FILE } else { Join-Path $DataDir "victory-settings.txt" }

if (-not $TitleExe) {
    if (-not $env:VKTORY_GAME_DIR -or -not $env:VKTORY_TITLE_EXE) {
        throw "Set VKTORY_GAME_DIR and VKTORY_TITLE_EXE in vktory.local.ps1 (see tools/vktory.example.ps1) or pass -TitleExe"
    }
    $TitleExe = Join-Path $env:VKTORY_GAME_DIR $env:VKTORY_TITLE_EXE
}

$VictoryExe   = Join-Path $BinDir "victory.exe"
$BackendDll   = Join-Path $BinDir "vkback_unix.dll"
$TranslateDir = Join-Path $BinDir "translate-dir.exe"
$RectGs       = Join-Path $BinDir "rect-gs.exe"
$Probe        = if ($env:VKB_DXIL_PROBE) { $env:VKB_DXIL_PROBE }
                elseif (Test-Path (Join-Path $BinDir "dxil-probe.exe")) { Join-Path $BinDir "dxil-probe.exe" }
                else { Join-Path $DataDir "vkback\dxil-probe.exe" }

foreach ($pair in @(
    @($VictoryExe,   "tools/build.ps1"),
    @($BackendDll,   "tools/build.ps1"),
    @($TranslateDir, "tools/build.ps1"),
    @($RectGs,       "tools/build.ps1"),
    @($Probe,        "tools/build-dxil-probe.ps1"),
    @($TitleExe,     "vktory.local.ps1 / -TitleExe")
)) {
    if (-not (Test-Path $pair[0])) { throw "Missing $($pair[0]) (see $($pair[1]))" }
}

if (-not $NoMenu -and (Test-Path -LiteralPath $MenuFile)) {
    foreach ($line in (Get-Content -LiteralPath $MenuFile -ErrorAction SilentlyContinue)) {
        $t = $line.Trim()
        if (-not $t -or $t.StartsWith("#")) { continue }
        $eq = $t.IndexOf("=")
        if ($eq -le 0) { continue }
        $k = $t.Substring(0, $eq).Trim()
        $v = $t.Substring($eq + 1).Trim()
        if ($k -notmatch '^(VICTORY|VKB|UMEM)_[A-Z0-9_]+$') { continue }
        if ($v -eq "") {
            if (Test-Path "Env:$k") { Remove-Item "Env:$k" }
        } else {
            Set-Item "Env:$k" $v
        }
    }
}

$ClearRequested = $ClearShaders -or ($env:VICTORY_CLEAR_SHADERS -eq "1")
if (Test-Path Env:VICTORY_CLEAR_SHADERS) { Remove-Item Env:VICTORY_CLEAR_SHADERS }
if ($ClearRequested) {
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & $VictoryExe clear-shaders
    $clearRc = $LASTEXITCODE
    $ErrorActionPreference = $prevEap
    if ($clearRc -ne 0) {
        Write-Warning "clear-shaders exited with code $clearRc"
    }
    $vkCacheDir = Join-Path $DataDir "vkback"
    if (Test-Path $vkCacheDir) {
        Get-ChildItem -Path $vkCacheDir -Filter "*.vkcache" -File -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
    }
}

$Stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$RunDir = Join-Path $RunsDir $Stamp
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$CommitFile = Join-Path $BinDir "commit.txt"
if (Test-Path $CommitFile) { Copy-Item -Force $CommitFile (Join-Path $RunDir "build.txt") }

if (-not $Console -and $env:VKTORY_CONSOLE) { $Console = $env:VKTORY_CONSOLE }
if ($Console -and $Console -notin @("series-x", "series-s")) {
    throw "Invalid VKTORY_CONSOLE / -Console value '$Console' (expected 'series-x' or 'series-s')"
}

$ResolvedRt = if ($RayTracing) { $RayTracing }
              elseif ($env:VICTORY_MENU_RT) { $env:VICTORY_MENU_RT.Trim().ToLowerInvariant() }
              else { "on" }
if ($ResolvedRt -in @("off", "0", "false")) {
    $env:VICTORY_MENU_RT = "off"
    $env:VKB_RT_OFF = "1"
    $env:VICTORY_BVH_MISS = "1"
    Remove-Item Env:VICTORY_BVH_BUILDER -ErrorAction SilentlyContinue
    if (-not $env:VICTORY_SHADOW_LIFT) { $env:VICTORY_SHADOW_LIFT = "25" }
} else {
    if (-not $env:VICTORY_MENU_RT) { $env:VICTORY_MENU_RT = "on" }
    $env:VICTORY_BVH_BUILDER = "1"
    Remove-Item Env:VKB_RT_OFF -ErrorAction SilentlyContinue
    Remove-Item Env:VICTORY_BVH_MISS -ErrorAction SilentlyContinue
}

$ResolvedDlss = if ($Dlss) { $Dlss.Trim().ToLowerInvariant() }
                elseif ($env:VICTORY_MENU_DLSS) { $env:VICTORY_MENU_DLSS.Trim().ToLowerInvariant() }
                else { "off" }
if ($ResolvedDlss -in @("", "off", "0")) {
    $env:VICTORY_MENU_DLSS = "off"
    Remove-Item Env:VICTORY_DLSS -ErrorAction SilentlyContinue
    Remove-Item Env:VICTORY_DLSS_MODE -ErrorAction SilentlyContinue
} else {
    $env:VICTORY_MENU_DLSS = $ResolvedDlss
    $env:VICTORY_DLSS = "1"
    $env:VICTORY_DLSS_MODE = $ResolvedDlss
    $defaultSl = Join-Path $DataDir "streamline\bin\x64"
    if (-not $env:VICTORY_STREAMLINE_DIR -and (Test-Path (Join-Path $defaultSl "sl.interposer.dll"))) {
        $env:VICTORY_STREAMLINE_DIR = $defaultSl
    }
}
if ($Sharpen) {
    $env:VICTORY_SHARPEN = $Sharpen
}

$PreloadRequested = $Preload -or ($env:VICTORY_PRELOAD_SHADERS -eq "1")
if (-not $PreloadRequested -and -not $NoStoreWarm -and $env:STORE_WARM -ne "0") {
    $WarmLog = Join-Path $RunDir "store-warm.txt"
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    # play.ps1 already loaded vktory.local.ps1 above (unless -NoLocalConfig), so don't let store-warm.ps1 re-apply it.
    & (Join-Path $PSScriptRoot "store-warm.ps1") -BinDir $BinDir -NoLocalConfig *> $WarmLog
    $warmRc = $LASTEXITCODE
    $ErrorActionPreference = $prevEap
    if ($warmRc -ne 0) {
        Write-Warning "store warm failed (see $WarmLog); shaders will translate on demand"
    }
}

$env:VICTORY_UMEM_SO = $BackendDll
$env:VKB_TRANSLATE_DIR = $TranslateDir
$env:VKB_DXIL_PROBE = $Probe
if (-not $env:VICTORY_SHADER_LOOP_LIMIT) { $env:VICTORY_SHADER_LOOP_LIMIT = "4096" }
if (-not $env:VICTORY_HOST_GPU) { $env:VICTORY_HOST_GPU = "nvidia" }
$env:VKB_LIVE_DIR  = Join-Path $RunDir "vk"
$env:VKB_LIVE_LOG  = Join-Path $RunDir "vk.log"
$env:VKB_LIVE_SHOT = Join-Path $RunDir "shot"
if (-not $env:VKB_STATS) { $env:VKB_STATS = "1" }

if ($DebugUtils -or $Validate -or $RenderDoc -or $Nsight -or $Nsys) {
    $env:VKB_DEBUG_UTILS = "1"
}
if ($RenderDoc) {
    $env:ENABLE_VULKAN_RENDERDOC_CAPTURE = "1"
}
if ($Validate) {
    $curLayers = @($env:VK_INSTANCE_LAYERS -split ';' | Where-Object { $_ -and $_.Trim() -ne "" })
    if ("VK_LAYER_KHRONOS_validation" -notin $curLayers) { $curLayers += "VK_LAYER_KHRONOS_validation" }
    $env:VK_INSTANCE_LAYERS = ($curLayers -join ';')
    $env:VK_KHRONOS_VALIDATION_DEBUG_ACTION = "VK_DBG_LAYER_ACTION_LOG_MSG"
    $env:VK_KHRONOS_VALIDATION_LOG_FILENAME = Join-Path $RunDir "vk-validation.log"
    $env:VK_KHRONOS_VALIDATION_REPORT_FLAGS = "error,warn"
    $env:VK_LAYER_DUPLICATE_MESSAGE_LIMIT = "10"
    if ($Validate -eq "sync") {
        $env:VK_KHRONOS_VALIDATION_VALIDATE_SYNC = "true"
        $curEnables = @($env:VK_LAYER_ENABLES -split ';' | Where-Object { $_ -and $_.Trim() -ne "" })
        if ("VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT" -notin $curEnables) {
            $curEnables += "VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT"
        }
        $env:VK_LAYER_ENABLES = ($curEnables -join ';')
    }
}

$KeysFile = Join-Path $RunDir "keys.txt"
if (-not $NoAutoPress -and $env:AUTOPRESS -ne "0") {
    Set-Content -Path $KeysFile -Value "" -Encoding ASCII
    $env:VICTORY_KEYS_FILE = $KeysFile
} elseif (Test-Path Env:VICTORY_KEYS_FILE) {
    Remove-Item Env:VICTORY_KEYS_FILE
}

$RawVictoryArgs = @("run", $TitleExe, "--execute")
if ($Preload) { $RawVictoryArgs += "--preload" }
if ($Console) { $RawVictoryArgs += @("--console", $Console) }
if ($RayTracing) { $RawVictoryArgs += @("--rt", $RayTracing) }
if ($Unimplemented) { $RawVictoryArgs += @("--unimplemented", $Unimplemented) }
if ($Strict) { $RawVictoryArgs += "--strict" }
$CleanTitleArgs = @($TitleArgs | Where-Object { $_ -ne $null -and $_ -ne "" })
if ($CleanTitleArgs.Count -gt 0) {
    $RawVictoryArgs += "--"
    $RawVictoryArgs += $CleanTitleArgs
}
$VictoryArgs = @($RawVictoryArgs | ForEach-Object { Quote-WinArg $_ })

function Quote-MenuArg([string]$val) {
    if ($null -eq $val) { return "''" }
    return "'" + ($val -replace "'", "''") + "'"
}
$MenuArgParts = New-Object System.Collections.Generic.List[string]
if ($NoLocalConfig) { $MenuArgParts.Add("-NoLocalConfig") }
$MenuArgParts.Add("-BinDir $(Quote-MenuArg $BinDir)")
$MenuArgParts.Add("-TitleExe $(Quote-MenuArg $TitleExe)")
if ($RunSecs -gt 0) { $MenuArgParts.Add("-RunSecs $RunSecs") }
if ($Console) { $MenuArgParts.Add("-Console $(Quote-MenuArg $Console)") }
if ($RayTracing) { $MenuArgParts.Add("-RayTracing $(Quote-MenuArg $RayTracing)") }
if ($Dlss)       { $MenuArgParts.Add("-Dlss $(Quote-MenuArg $Dlss)") }
if ($Sharpen)    { $MenuArgParts.Add("-Sharpen $(Quote-MenuArg $Sharpen)") }
if ($Unimplemented) { $MenuArgParts.Add("-Unimplemented $(Quote-MenuArg $Unimplemented)") }
if ($Strict) { $MenuArgParts.Add("-Strict") }
if ($NoStoreWarm) { $MenuArgParts.Add("-NoStoreWarm") }
if ($NoAutoPress) { $MenuArgParts.Add("-NoAutoPress") }
if ($DebugUtils)  { $MenuArgParts.Add("-DebugUtils") }
if ($Validate)    { $MenuArgParts.Add("-Validate $(Quote-MenuArg $Validate)") }
if ($RenderDoc)   { $MenuArgParts.Add("-RenderDoc") }
if ($Nsight)      { $MenuArgParts.Add("-Nsight") }
if ($Nsys)        { $MenuArgParts.Add("-Nsys") }
if ($CleanTitleArgs.Count -gt 0) {
    $quotedMenuTitleArgs = ($CleanTitleArgs | ForEach-Object { Quote-MenuArg $_ }) -join ", "
    $MenuArgParts.Add("-TitleArgs @($quotedMenuTitleArgs)")
}
$env:VICTORY_MENU_FILE = $MenuFile
$env:VICTORY_MENU_PLAY = $MyInvocation.MyCommand.Path
$env:VICTORY_MENU_CWD  = $Root
$env:VICTORY_MENU_ARGS = ($MenuArgParts -join " ")

$StartExe  = $VictoryExe
$StartArgs = $VictoryArgs
$NsysExe   = $null
$NsysOut   = $null
if ($Nsys) {
    $NsysExe = Get-Command nsys -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
    if (-not $NsysExe) {
        $NsysExe = Get-ChildItem "C:\Program Files\NVIDIA Corporation\Nsight Systems*\target-windows-x64\nsys.exe" -ErrorAction SilentlyContinue |
            Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
    }
    if (-not $NsysExe) {
        throw "Nsight Systems (nsys.exe) not found. Install NVIDIA Nsight Systems or add nsys.exe to PATH."
    }
    $NsysOut = Join-Path $RunDir "profile"
    $StartExe = $NsysExe
    $StartArgs = @("profile", "--trace=vulkan,osrt", "--sample=cpu", "--force-overwrite=true", "-o", "`"$NsysOut`"", "`"$VictoryExe`"") + $VictoryArgs
    Write-Host "Nsight Systems active: capturing Vulkan + OSRT timeline to $NsysOut.nsys-rep"
} elseif ($Nsight) {
    $NgfxExe = Get-ChildItem "C:\Program Files\NVIDIA Corporation\Nsight Graphics*\host\windows-desktop-nomad-x64\ngfx.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
    if (-not $NgfxExe) {
        throw "Nsight Graphics (ngfx.exe) not found under C:\Program Files\NVIDIA Corporation\Nsight Graphics*."
    }
    $rawTargetArgs = ($RawVictoryArgs | ForEach-Object { Quote-WinArg $_ }) -join " "
    $StartExe = $NgfxExe
    $StartArgs = @(
        "--activity", (Quote-WinArg "Graphics Capture"),
        "--platform", (Quote-WinArg "Windows (x86_64)"),
        "--output-dir", (Quote-WinArg $RunDir),
        "--hotkey-capture",
        "--exe", (Quote-WinArg $VictoryExe),
        "--dir", (Quote-WinArg $Root),
        "--args", (Quote-WinArg $rawTargetArgs)
    )
    Write-Host "Nsight Graphics active: press F11 in-game to capture a frame into $RunDir"
}

$LogPath = Join-Path $RunDir "log.txt"
Write-Host "Run folder: $RunDir"

$Proc = Start-Process -FilePath $StartExe `
    -ArgumentList $StartArgs `
    -RedirectStandardOutput $LogPath `
    -RedirectStandardError (Join-Path $RunDir "stderr.txt") `
    -PassThru

$AutoJob = $null
if (-not $NoAutoPress -and $env:AUTOPRESS -ne "0") {
    $AutoJob = Start-Job -ArgumentList $KeysFile, $LogPath, $Proc.Id -ScriptBlock {
        param($kfile, $lfile, $procId)
        Start-Sleep -Seconds 5
        while (Get-Process -Id $procId -ErrorAction SilentlyContinue) {
            Add-Content -Path $kfile -Value "Enter" -ErrorAction SilentlyContinue
            if (Test-Path $lfile) {
                $matches = Select-String -Path $lfile -Pattern " (\d+) draws/frame" -AllMatches -ErrorAction SilentlyContinue |
                    ForEach-Object { $_.Matches } | Select-Object -Last 3
                $high = @($matches | Where-Object { [int]$_.Groups[1].Value -ge 1000 })
                if ($high.Count -ge 3) { break }
            }
            Start-Sleep -Seconds 2
        }
    }
}

if ($RunSecs -gt 0) {
    if (-not $Proc.WaitForExit($RunSecs * 1000)) {
        & taskkill.exe /T /F /PID $($Proc.Id) 2>$null | Out-Null
        $Proc.WaitForExit(5000) | Out-Null
    }
} else {
    $Proc.WaitForExit()
}

if ($AutoJob) {
    Stop-Job $AutoJob -ErrorAction SilentlyContinue
    Remove-Job $AutoJob -Force -ErrorAction SilentlyContinue
}

$ExitCode = if ($Proc.HasExited) { $Proc.ExitCode } else { 124 }
Add-Content -Path $LogPath -Value "`nEXIT $ExitCode"
Write-Host "Exited with code $ExitCode (logs: $LogPath, $($env:VKB_LIVE_LOG))"

if ($Nsys -and $NsysExe -and $NsysOut -and (Test-Path "$NsysOut.nsys-rep")) {
    $NsysStatsPath = Join-Path $RunDir "nsys-stats.txt"
    Write-Host "Nsight Systems report: $NsysOut.nsys-rep (generating stats -> $NsysStatsPath)"
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & $NsysExe stats --report vulkan_api_sum,vulkan_gpu_marker_sum,osrt_sum "$NsysOut.nsys-rep" *> $NsysStatsPath
    $ErrorActionPreference = $prevEap
}

$LoudScript = Join-Path $Root "greenfield\tools\loud\loud-summary.py"
if (Test-Path $LoudScript) {
    $PyCmd = @("python", "python3", "py") | ForEach-Object { Get-Command $_ -ErrorAction SilentlyContinue } | Select-Object -First 1
    if ($PyCmd) {
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        $LoudArgs = if ($PyCmd.Name -eq "py.exe" -or $PyCmd.Name -eq "py") { @("-3", "-I", $LoudScript, $RunDir) } else { @("-I", $LoudScript, $RunDir) }
        if ($env:LOUD_ISSUES -and $env:LOUD_ISSUES -ne "0") { $LoudArgs += "--issues" }
        & $PyCmd.Source @LoudArgs
        $ErrorActionPreference = $prevEap
    }
}

} finally {
    if ($AutoJob) {
        Stop-Job $AutoJob -ErrorAction SilentlyContinue
        Remove-Job $AutoJob -Force -ErrorAction SilentlyContinue
    }
    if ($Proc) { $Proc.Dispose() }
    foreach ($curKey in @(Get-ChildItem Env: | ForEach-Object { $_.Key })) {
        if (-not $SavedEnv.ContainsKey($curKey)) {
            Remove-Item "Env:$curKey" -ErrorAction SilentlyContinue
        }
    }
    foreach ($kv in $SavedEnv.GetEnumerator()) {
        Set-Item "Env:$($kv.Key)" $kv.Value -ErrorAction SilentlyContinue
    }
}
exit $ExitCode
