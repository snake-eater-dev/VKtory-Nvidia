#Requires -Version 5.1
<#
.SYNOPSIS
    Graphical launcher for VKtory (native Windows / NVIDIA Vulkan) exposing all predetermined launch settings.
#>
param(
    [switch]$SelfTest
)

$ErrorActionPreference = "Stop"

if (-not $SelfTest -and [System.Threading.Thread]::CurrentThread.ApartmentState -ne [System.Threading.ApartmentState]::STA) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = "powershell.exe"
    $psi.Arguments = "-NoProfile -ExecutionPolicy Bypass -STA -File `"$PSCommandPath`""
    $psi.UseShellExecute = $false
    [System.Diagnostics.Process]::Start($psi) | Out-Null
    exit 0
}

Add-Type -AssemblyName PresentationFramework
Add-Type -AssemblyName PresentationCore
Add-Type -AssemblyName WindowsBase
Add-Type -AssemblyName System.Windows.Forms

if (-not ("VktoryLauncher.ProcRunner" -as [type])) {
    Add-Type -Language CSharp -TypeDefinition @"
using System;
using System.Collections;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;

namespace VktoryLauncher {
    public sealed class ProcRunner {
        private Process _proc;
        private readonly ConcurrentQueue<string> _lines = new ConcurrentQueue<string>();
        private readonly object _sync = new object();

        public bool IsRunning {
            get {
                lock (_sync) {
                    if (_proc == null) return false;
                    try { return !_proc.HasExited; } catch { return false; }
                }
            }
        }

        public bool HasExited {
            get {
                lock (_sync) {
                    if (_proc == null) return false;
                    try { return _proc.HasExited; } catch { return true; }
                }
            }
        }

        public int ExitCode {
            get {
                lock (_sync) {
                    if (_proc == null) return -1;
                    try {
                        if (!_proc.HasExited) return -1;
                        try { _proc.WaitForExit(); } catch { }
                        return _proc.ExitCode;
                    } catch {
                        return -1;
                    }
                }
            }
        }

        public int Pid {
            get {
                lock (_sync) {
                    if (_proc == null) return 0;
                    try { return _proc.Id; } catch { return 0; }
                }
            }
        }

        public void Start(string fileName, string arguments, string workingDir, IDictionary envSet, IEnumerable envRemove) {
            lock (_sync) {
                if (_proc != null) {
                    try {
                        if (!_proc.HasExited) throw new InvalidOperationException("A process is already running.");
                    } catch (InvalidOperationException) {
                        throw;
                    } catch { }
                    _proc.Dispose();
                    _proc = null;
                }
                string dummy;
                while (_lines.TryDequeue(out dummy)) { }

                var psi = new ProcessStartInfo();
                psi.FileName = fileName;
                psi.Arguments = arguments ?? "";
                if (!string.IsNullOrEmpty(workingDir)) psi.WorkingDirectory = workingDir;
                psi.UseShellExecute = false;
                psi.CreateNoWindow = true;
                psi.RedirectStandardOutput = true;
                psi.RedirectStandardError = true;

                if (envRemove != null) {
                    foreach (object k in envRemove) {
                        if (k == null) continue;
                        string key = k.ToString();
                        if (psi.EnvironmentVariables.ContainsKey(key)) psi.EnvironmentVariables.Remove(key);
                    }
                }
                if (envSet != null) {
                    foreach (DictionaryEntry de in envSet) {
                        if (de.Key == null) continue;
                        string key = de.Key.ToString();
                        string val = de.Value == null ? "" : de.Value.ToString();
                        psi.EnvironmentVariables[key] = val;
                    }
                }

                var p = new Process();
                p.StartInfo = psi;
                p.EnableRaisingEvents = true;
                p.OutputDataReceived += delegate(object sender, DataReceivedEventArgs e) {
                    if (e.Data != null) _lines.Enqueue(e.Data);
                };
                p.ErrorDataReceived += delegate(object sender, DataReceivedEventArgs e) {
                    if (e.Data != null) _lines.Enqueue(e.Data);
                };
                if (!p.Start()) throw new InvalidOperationException("Failed to start process.");
                p.BeginOutputReadLine();
                p.BeginErrorReadLine();
                _proc = p;
            }
        }

        public string[] DrainLines() {
            var list = new List<string>();
            string line;
            while (_lines.TryDequeue(out line)) {
                list.Add(line);
            }
            return list.ToArray();
        }

        public void KillTree() {
            int pid = 0;
            Process p = null;
            lock (_sync) {
                p = _proc;
                if (p != null) {
                    try { pid = p.Id; } catch { pid = 0; }
                }
            }
            if (pid > 0) {
                try {
                    var tk = new ProcessStartInfo("taskkill.exe", "/T /F /PID " + pid);
                    tk.UseShellExecute = false;
                    tk.CreateNoWindow = true;
                    using (var kp = Process.Start(tk)) {
                        if (kp != null) kp.WaitForExit(5000);
                    }
                } catch { }
            }
            if (p != null) {
                try {
                    if (!p.HasExited) p.Kill();
                } catch { }
            }
        }
    }
}
"@
}

$ToolsDir       = $PSScriptRoot
$RootDir        = (Resolve-Path (Join-Path $ToolsDir "..")).Path
$LocalConfRoot  = Join-Path $RootDir "vktory.local.ps1"
$LocalConfTools = Join-Path $ToolsDir "vktory.local.ps1"
$DefaultDataDir = Join-Path $env:LOCALAPPDATA "victory"
$ConfigPath     = Join-Path $DefaultDataDir "launcher.json"

function Get-DefaultSettings {
    return [ordered]@{
        GameDir            = ""
        TitleExe           = ""
        BcpackTables       = ""
        BinDir             = ""
        DataDir            = ""
        VictoryHome        = ""
        RunsDir            = ""
        DxilProbe          = ""
        ShaderStore        = ""
        Console            = "series-x"
        RenderPatch        = "render-1080p"
        RayTracing         = "on"
        Dlss               = "off"
        Sharpen            = "0"
        Backend            = "vulkan"
        DarnerPath         = "F:\darner"
        DisplayMode        = ""
        WindowDisplay      = ""
        NativeSize         = ""
        NativeWide         = $false
        FrameIntervalMs    = ""
        FrameIntervalDraws = ""
        ShaderOverlay      = $true
        Controls           = ""
        MenuPad            = ""
        SkipBink           = ""
        Mnk                = $false
        NativeMouse        = $true
        MenuMouse          = $true
        VehicleAutoCenter  = $false
        Dualsense          = $false
        FullscreenBars     = $true
        Gamertag           = ""
        DspGain            = ""
        HostGpu            = "nvidia"
        Adapter            = ""
        LazyCommitMb       = "4"
        GttBudgetGb        = ""
        VramBudgetMb       = ""
        KeepRamGb          = ""
        LazyUnbind         = $false
        LazyUnbindMs       = "1000"
        PipeThreads        = ""
        RecThreads         = ""
        ShaderLoopLimit    = "4096"
        ShaderCacheDays    = ""
        LeaveOut           = ""
        KeepOldShaders     = $false
        BuildJobs          = "6"
        WarmStore          = $true
        AutoPress          = $false
        StrictHle          = $false
        AllowModded        = $false
        SkipFileCheck      = $false
        SkipArchiveCheck   = $false
        KeepTitleWatchdog  = $false
        RunSecs            = "0"
        Unimplemented      = "trap"
        TitleArgs          = ""
        VkbStats           = $true
        VkbStrict          = $false
        UmemStrict         = $false
        VkbSyncOps         = $false
        VkbSync            = $false
        VkbNoPipelineCache = $false
        VkbLat             = $false
        UmemMemreport      = $false
        VkbDebugUtils      = $false
        VkValidate         = ""
        CaptureTool        = ""
        RustLog            = ""
        ExtraEnv           = ""
    }
}

function Parse-EnvAssignmentValue([string]$raw) {
    $v = $raw.Trim()
    # Strip trailing inline comment outside quotes when formatted cleanly.
    if ($v -match '^Join-Path\s+\$env:LOCALAPPDATA\s+"([^"]*)"') {
        return (Join-Path $env:LOCALAPPDATA $Matches[1])
    }
    if ($v -match "^'((?:[^']|'')*)'(\s*#.*)?$") {
        return ($Matches[1] -replace "''", "'")
    }
    if ($v -match '^"((?:[^"`]|`.)*)"(\s*#.*)?$') {
        return ($Matches[1] -replace '`"', '"')
    }
    return $null
}

function Read-LocalConfEnv([string]$path) {
    $envMap = @{}
    if (-not $path -or -not (Test-Path $path)) { return $envMap }
    foreach ($line in (Get-Content -Path $path -Encoding UTF8)) {
        if ($line -match '^\s*#') { continue }
        if ($line -match '^\s*\$env:([A-Za-z0-9_]+)\s*=\s*(.+)$') {
            $name = $Matches[1]
            $parsed = Parse-EnvAssignmentValue $Matches[2]
            if ($null -ne $parsed) {
                $envMap[$name] = $parsed
            }
        }
    }
    return $envMap
}

function Apply-LocalConfToSettings([System.Collections.IDictionary]$s, [string]$path) {
    $envMap = Read-LocalConfEnv $path
    if ($envMap.Count -eq 0) { return $s }
    $known = @{}
    if ($envMap.ContainsKey("VKTORY_GAME_DIR"))        { $s.GameDir = $envMap["VKTORY_GAME_DIR"]; $known["VKTORY_GAME_DIR"] = $true }
    if ($envMap.ContainsKey("VKTORY_TITLE_EXE"))       { $s.TitleExe = $envMap["VKTORY_TITLE_EXE"]; $known["VKTORY_TITLE_EXE"] = $true }
    if ($envMap.ContainsKey("VICTORY_BCPACK_TABLES"))  { $s.BcpackTables = $envMap["VICTORY_BCPACK_TABLES"]; $known["VICTORY_BCPACK_TABLES"] = $true }
    if ($envMap.ContainsKey("VKTORY_BIN"))             { $s.BinDir = $envMap["VKTORY_BIN"]; $known["VKTORY_BIN"] = $true }
    if ($envMap.ContainsKey("VICTORY_HOME"))           { $s.VictoryHome = $envMap["VICTORY_HOME"]; $known["VICTORY_HOME"] = $true }
    if ($envMap.ContainsKey("VKTORY_DATA"))            { $s.DataDir = $envMap["VKTORY_DATA"]; $known["VKTORY_DATA"] = $true }
    if ($envMap.ContainsKey("VKTORY_RUNS"))            { $s.RunsDir = $envMap["VKTORY_RUNS"]; $known["VKTORY_RUNS"] = $true }
    if ($envMap.ContainsKey("VKB_DXIL_PROBE"))         { $s.DxilProbe = $envMap["VKB_DXIL_PROBE"]; $known["VKB_DXIL_PROBE"] = $true }
    if ($envMap.ContainsKey("VKB_SHADER_STORE"))       { $s.ShaderStore = $envMap["VKB_SHADER_STORE"]; $known["VKB_SHADER_STORE"] = $true }
    if ($envMap.ContainsKey("VKTORY_CONSOLE") -and $envMap["VKTORY_CONSOLE"] -in @("series-x", "series-s")) {
        $s.Console = $envMap["VKTORY_CONSOLE"]; $known["VKTORY_CONSOLE"] = $true
    }
    if ($envMap.ContainsKey("VICTORY_MENU_RT")) {
        $rtVal = $envMap["VICTORY_MENU_RT"].Trim().ToLowerInvariant()
        $s.RayTracing = if ($rtVal -in @("off", "0", "false")) { "off" } else { "on" }
        $known["VICTORY_MENU_RT"] = $true
    } elseif ($envMap.ContainsKey("VKB_RT_OFF") -and $envMap["VKB_RT_OFF"] -eq "1") {
        $s.RayTracing = "off"
        $known["VKB_RT_OFF"] = $true
    }
    if ($envMap.ContainsKey("VICTORY_MENU_DLSS")) { $s.Dlss = $envMap["VICTORY_MENU_DLSS"].Trim().ToLowerInvariant(); $known["VICTORY_MENU_DLSS"] = $true }
    if ($envMap.ContainsKey("VICTORY_SHARPEN"))   { $s.Sharpen = $envMap["VICTORY_SHARPEN"].Trim(); $known["VICTORY_SHARPEN"] = $true }
    if ($envMap.ContainsKey("VKTORY_BACKEND"))    { $s.Backend = $envMap["VKTORY_BACKEND"].Trim().ToLowerInvariant(); $known["VKTORY_BACKEND"] = $true }
    if ($envMap.ContainsKey("VKTORY_DARNER_PATH")) { $s.DarnerPath = $envMap["VKTORY_DARNER_PATH"].Trim(); $known["VKTORY_DARNER_PATH"] = $true }
    if ($envMap.ContainsKey("VICTORY_RENDER_1080P") -and $envMap["VICTORY_RENDER_1080P"] -eq "1") {
        $s.RenderPatch = "render-1080p"; $known["VICTORY_RENDER_1080P"] = $true
    } elseif ($envMap.ContainsKey("VICTORY_NATIVE_1440P") -and $envMap["VICTORY_NATIVE_1440P"] -eq "1") {
        $s.RenderPatch = "native-1440p"; $known["VICTORY_NATIVE_1440P"] = $true
    } elseif ($envMap.ContainsKey("VICTORY_RENDER_1080P") -or $envMap.ContainsKey("VICTORY_NATIVE_1440P")) {
        $s.RenderPatch = "default"
        $known["VICTORY_RENDER_1080P"] = $true; $known["VICTORY_NATIVE_1440P"] = $true
    }
    if ($envMap.ContainsKey("VICTORY_DISPLAY_MODE"))      { $s.DisplayMode = $envMap["VICTORY_DISPLAY_MODE"]; $known["VICTORY_DISPLAY_MODE"] = $true }
    if ($envMap.ContainsKey("VICTORY_DISPLAY")) {
        if ($envMap["VICTORY_DISPLAY"] -in @("borderless", "fullscreen")) {
            $s.WindowDisplay = $envMap["VICTORY_DISPLAY"]
        }
        $known["VICTORY_DISPLAY"] = $true
    }
    if ($envMap.ContainsKey("VICTORY_NATIVE_SIZE"))          { $s.NativeSize = $envMap["VICTORY_NATIVE_SIZE"]; $known["VICTORY_NATIVE_SIZE"] = $true }
    if ($envMap.ContainsKey("VICTORY_NATIVE_WIDE"))          { $s.NativeWide = ($envMap["VICTORY_NATIVE_WIDE"] -eq "1"); $known["VICTORY_NATIVE_WIDE"] = $true }
    if ($envMap.ContainsKey("VICTORY_FRAME_INTERVAL_MS"))    { $s.FrameIntervalMs = $envMap["VICTORY_FRAME_INTERVAL_MS"]; $known["VICTORY_FRAME_INTERVAL_MS"] = $true }
    if ($envMap.ContainsKey("VICTORY_FRAME_INTERVAL_DRAWS")) { $s.FrameIntervalDraws = $envMap["VICTORY_FRAME_INTERVAL_DRAWS"]; $known["VICTORY_FRAME_INTERVAL_DRAWS"] = $true }
    if ($envMap.ContainsKey("VKB_SHADER_OVERLAY"))           { $s.ShaderOverlay = ($envMap["VKB_SHADER_OVERLAY"] -ne "0"); $known["VKB_SHADER_OVERLAY"] = $true }
    if ($envMap.ContainsKey("VICTORY_CONTROLS") -and $envMap["VICTORY_CONTROLS"] -in @("keyboard", "gamepad", "dualsense")) {
        $s.Controls = $envMap["VICTORY_CONTROLS"]; $known["VICTORY_CONTROLS"] = $true
    } elseif ($envMap.ContainsKey("VICTORY_CONTROLS")) { $known["VICTORY_CONTROLS"] = $true }
    if ($envMap.ContainsKey("VICTORY_MENU_PAD") -and $envMap["VICTORY_MENU_PAD"] -in @("1", "menu")) {
        $s.MenuPad = $envMap["VICTORY_MENU_PAD"]; $known["VICTORY_MENU_PAD"] = $true
    } elseif ($envMap.ContainsKey("VICTORY_MENU_PAD")) { $known["VICTORY_MENU_PAD"] = $true }
    if ($envMap.ContainsKey("VICTORY_SKIP_BINK") -and $envMap["VICTORY_SKIP_BINK"] -in @("1", "all")) {
        $s.SkipBink = $envMap["VICTORY_SKIP_BINK"]; $known["VICTORY_SKIP_BINK"] = $true
    } elseif ($envMap.ContainsKey("VICTORY_SKIP_BINK")) { $known["VICTORY_SKIP_BINK"] = $true }
    if ($envMap.ContainsKey("VICTORY_MNK"))                  { $s.Mnk = ($envMap["VICTORY_MNK"] -eq "1"); $known["VICTORY_MNK"] = $true }
    if ($envMap.ContainsKey("VICTORY_NATIVE_MOUSE"))         { $s.NativeMouse = ($envMap["VICTORY_NATIVE_MOUSE"] -ne "0"); $known["VICTORY_NATIVE_MOUSE"] = $true }
    if ($envMap.ContainsKey("VICTORY_MENU_MOUSE"))           { $s.MenuMouse = ($envMap["VICTORY_MENU_MOUSE"] -ne "0"); $known["VICTORY_MENU_MOUSE"] = $true }
    if ($envMap.ContainsKey("VICTORY_VEHICLE_AUTO_CENTER"))  { $s.VehicleAutoCenter = ($envMap["VICTORY_VEHICLE_AUTO_CENTER"] -eq "1"); $known["VICTORY_VEHICLE_AUTO_CENTER"] = $true }
    if ($envMap.ContainsKey("VICTORY_DUALSENSE"))            { $s.Dualsense = ($envMap["VICTORY_DUALSENSE"] -eq "1"); $known["VICTORY_DUALSENSE"] = $true }
    if ($envMap.ContainsKey("VICTORY_FULLSCREEN_BARS"))      { $s.FullscreenBars = ($envMap["VICTORY_FULLSCREEN_BARS"] -ne "0"); $known["VICTORY_FULLSCREEN_BARS"] = $true }
    if ($envMap.ContainsKey("VICTORY_GAMERTAG"))             { $s.Gamertag = $envMap["VICTORY_GAMERTAG"]; $known["VICTORY_GAMERTAG"] = $true }
    if ($envMap.ContainsKey("VICTORY_DSP_GAIN"))             { $s.DspGain = $envMap["VICTORY_DSP_GAIN"]; $known["VICTORY_DSP_GAIN"] = $true }
    if ($envMap.ContainsKey("VICTORY_HOST_GPU") -and $envMap["VICTORY_HOST_GPU"] -in @("nvidia", "amd")) {
        $s.HostGpu = $envMap["VICTORY_HOST_GPU"]; $known["VICTORY_HOST_GPU"] = $true
    }
    if ($envMap.ContainsKey("VICTORY_ADAPTER"))              { $s.Adapter = $envMap["VICTORY_ADAPTER"]; $known["VICTORY_ADAPTER"] = $true }
    if ($envMap.ContainsKey("UMEM_LAZY_COMMIT_MB"))          { $s.LazyCommitMb = $envMap["UMEM_LAZY_COMMIT_MB"]; $known["UMEM_LAZY_COMMIT_MB"] = $true }
    if ($envMap.ContainsKey("VKB_GTT_BUDGET_GB"))            { $s.GttBudgetGb = $envMap["VKB_GTT_BUDGET_GB"]; $known["VKB_GTT_BUDGET_GB"] = $true }
    if ($envMap.ContainsKey("VICTORY_VRAM_BUDGET_MB"))       { $s.VramBudgetMb = $envMap["VICTORY_VRAM_BUDGET_MB"]; $known["VICTORY_VRAM_BUDGET_MB"] = $true }
    if ($envMap.ContainsKey("VICTORY_KEEP_RAM_GB"))          { $s.KeepRamGb = $envMap["VICTORY_KEEP_RAM_GB"]; $known["VICTORY_KEEP_RAM_GB"] = $true }
    if ($envMap.ContainsKey("UMEM_LAZY_UNBIND"))             { $s.LazyUnbind = ($envMap["UMEM_LAZY_UNBIND"] -eq "1"); $known["UMEM_LAZY_UNBIND"] = $true }
    if ($envMap.ContainsKey("UMEM_LAZY_UNBIND_MS"))          { $s.LazyUnbindMs = $envMap["UMEM_LAZY_UNBIND_MS"]; $known["UMEM_LAZY_UNBIND_MS"] = $true }
    if ($envMap.ContainsKey("VKB_PIPE_THREADS"))             { $s.PipeThreads = $envMap["VKB_PIPE_THREADS"]; $known["VKB_PIPE_THREADS"] = $true }
    if ($envMap.ContainsKey("VKB_REC_THREADS"))              { $s.RecThreads = $envMap["VKB_REC_THREADS"]; $known["VKB_REC_THREADS"] = $true }
    if ($envMap.ContainsKey("VICTORY_SHADER_LOOP_LIMIT"))    { $s.ShaderLoopLimit = $envMap["VICTORY_SHADER_LOOP_LIMIT"]; $known["VICTORY_SHADER_LOOP_LIMIT"] = $true }
    if ($envMap.ContainsKey("VICTORY_SHADER_CACHE_DAYS"))    { $s.ShaderCacheDays = $envMap["VICTORY_SHADER_CACHE_DAYS"]; $known["VICTORY_SHADER_CACHE_DAYS"] = $true }
    if ($envMap.ContainsKey("VICTORY_LEAVE_OUT"))            { $s.LeaveOut = $envMap["VICTORY_LEAVE_OUT"]; $known["VICTORY_LEAVE_OUT"] = $true }
    if ($envMap.ContainsKey("VICTORY_KEEP_OLD_SHADERS"))     { $s.KeepOldShaders = ($envMap["VICTORY_KEEP_OLD_SHADERS"] -eq "1"); $known["VICTORY_KEEP_OLD_SHADERS"] = $true }
    if ($envMap.ContainsKey("VICTORY_ALLOW_MODDED"))         { $s.AllowModded = ($envMap["VICTORY_ALLOW_MODDED"] -eq "1"); $known["VICTORY_ALLOW_MODDED"] = $true }
    if ($envMap.ContainsKey("VICTORY_SKIP_FILE_CHECK"))      { $s.SkipFileCheck = ($envMap["VICTORY_SKIP_FILE_CHECK"] -eq "1"); $known["VICTORY_SKIP_FILE_CHECK"] = $true }
    if ($envMap.ContainsKey("VICTORY_ARCHIVE_CHECK"))        { $s.SkipArchiveCheck = ($envMap["VICTORY_ARCHIVE_CHECK"] -eq "0"); $known["VICTORY_ARCHIVE_CHECK"] = $true }
    if ($envMap.ContainsKey("VICTORY_TITLE_WATCHDOG"))       { $s.KeepTitleWatchdog = ($envMap["VICTORY_TITLE_WATCHDOG"] -eq "1"); $known["VICTORY_TITLE_WATCHDOG"] = $true }
    if ($envMap.ContainsKey("VKTORY_JOBS"))                  { $s.BuildJobs = $envMap["VKTORY_JOBS"]; $known["VKTORY_JOBS"] = $true }
    if ($envMap.ContainsKey("STORE_WARM"))                { $s.WarmStore = ($envMap["STORE_WARM"] -ne "0"); $known["STORE_WARM"] = $true }
    if ($envMap.ContainsKey("AUTOPRESS"))                 { $s.AutoPress = ($envMap["AUTOPRESS"] -ne "0"); $known["AUTOPRESS"] = $true }
    if ($envMap.ContainsKey("VKB_STATS"))                 { $s.VkbStats = ($envMap["VKB_STATS"] -ne "0"); $known["VKB_STATS"] = $true }
    if ($envMap.ContainsKey("VKB_STRICT"))                { $s.VkbStrict = ($envMap["VKB_STRICT"] -eq "1"); $known["VKB_STRICT"] = $true }
    if ($envMap.ContainsKey("UMEM_STRICT"))               { $s.UmemStrict = ($envMap["UMEM_STRICT"] -eq "1"); $known["UMEM_STRICT"] = $true }
    if ($envMap.ContainsKey("VKB_SYNC_OPS"))              { $s.VkbSyncOps = ($envMap["VKB_SYNC_OPS"] -eq "1"); $known["VKB_SYNC_OPS"] = $true }
    if ($envMap.ContainsKey("VKB_SYNC"))                  { $s.VkbSync = ($envMap["VKB_SYNC"] -eq "1"); $known["VKB_SYNC"] = $true }
    if ($envMap.ContainsKey("VKB_NO_PIPELINE_CACHE"))     { $s.VkbNoPipelineCache = ($envMap["VKB_NO_PIPELINE_CACHE"] -eq "1"); $known["VKB_NO_PIPELINE_CACHE"] = $true }
    if ($envMap.ContainsKey("VKB_LAT"))                   { $s.VkbLat = ($envMap["VKB_LAT"] -eq "1"); $known["VKB_LAT"] = $true }
    if ($envMap.ContainsKey("UMEM_MEMREPORT"))            { $s.UmemMemreport = ($envMap["UMEM_MEMREPORT"] -eq "1"); $known["UMEM_MEMREPORT"] = $true }
    if ($envMap.ContainsKey("VKB_DEBUG_UTILS"))           { $s.VkbDebugUtils = ($envMap["VKB_DEBUG_UTILS"] -eq "1"); $known["VKB_DEBUG_UTILS"] = $true }
    if ($envMap.ContainsKey("ENABLE_VULKAN_RENDERDOC_CAPTURE")) {
        if ($envMap["ENABLE_VULKAN_RENDERDOC_CAPTURE"] -eq "1") { $s.CaptureTool = "renderdoc" }
        $known["ENABLE_VULKAN_RENDERDOC_CAPTURE"] = $true
    }
    if ($envMap.ContainsKey("VK_INSTANCE_LAYERS")) {
        if ($envMap["VK_INSTANCE_LAYERS"] -match 'VK_LAYER_KHRONOS_validation') {
            $s.VkValidate = if ($envMap["VK_KHRONOS_VALIDATION_VALIDATE_SYNC"] -eq "true") { "sync" } else { "standard" }
        }
        $known["VK_INSTANCE_LAYERS"] = $true
    }
    if ($envMap.ContainsKey("VK_KHRONOS_VALIDATION_VALIDATE_SYNC")) {
        if ($envMap["VK_KHRONOS_VALIDATION_VALIDATE_SYNC"] -eq "true") { $s.VkValidate = "sync" }
        $known["VK_KHRONOS_VALIDATION_VALIDATE_SYNC"] = $true
    }
    if ($envMap.ContainsKey("RUST_LOG"))                  { $s.RustLog = $envMap["RUST_LOG"]; $known["RUST_LOG"] = $true }

    $extras = New-Object System.Collections.Generic.List[string]
    foreach ($k in ($envMap.Keys | Sort-Object)) {
        if (-not $known.ContainsKey($k)) {
            $extras.Add("$k=$($envMap[$k])")
        }
    }
    if ($extras.Count -gt 0) {
        $s.ExtraEnv = ($extras -join [Environment]::NewLine)
    }
    return $s
}

function Find-LocalConfPath {
    if (Test-Path $LocalConfRoot) { return $LocalConfRoot }
    if (Test-Path $LocalConfTools) { return $LocalConfTools }
    return ""
}

function Save-SettingsJson([System.Collections.IDictionary]$s, [string]$path) {
    $dir = Split-Path $path -Parent
    if ($dir -and -not (Test-Path $dir)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    $json = ([pscustomobject]$s) | ConvertTo-Json -Depth 4
    $tmp = "$path.tmp." + [Guid]::NewGuid().ToString("N")
    try {
        Set-Content -Path $tmp -Value $json -Encoding UTF8
        Move-Item -Force -Path $tmp -Destination $path
    } finally {
        if (Test-Path $tmp) { Remove-Item -Force $tmp -ErrorAction SilentlyContinue }
    }
}

function Load-SettingsJson([string]$path, [System.Collections.IDictionary]$baseSettings) {
    if (-not (Test-Path $path)) { return $baseSettings }
    try {
        $raw = Get-Content -Path $path -Raw -Encoding UTF8
        if (-not $raw -or -not $raw.Trim()) { return $baseSettings }
        $obj = $raw | ConvertFrom-Json
        foreach ($prop in $obj.PSObject.Properties) {
            if ($baseSettings.Contains($prop.Name)) {
                $baseSettings[$prop.Name] = $prop.Value
            }
        }
    } catch {
        Write-Warning "Failed to parse launcher config '$path' (using defaults): $($_.Exception.Message)"
    }
    return $baseSettings
}

function Load-InitialSettings {
    $s = Get-DefaultSettings
    $local = Find-LocalConfPath
    if ($local) { $s = Apply-LocalConfToSettings $s $local }
    if (Test-Path $ConfigPath) { $s = Load-SettingsJson $ConfigPath $s }
    return $s
}

function Resolve-EffectivePaths([System.Collections.IDictionary]$s) {
    $homeDir = if ($s.VictoryHome -and $s.VictoryHome.Trim()) { $s.VictoryHome.Trim() } else { $DefaultDataDir }
    $dataDir = if ($s.DataDir -and $s.DataDir.Trim()) { $s.DataDir.Trim() } else { $homeDir }
    $binDir  = if ($s.BinDir  -and $s.BinDir.Trim())  { $s.BinDir.Trim()  } else { Join-Path $dataDir "bin" }
    $runsDir = if ($s.RunsDir -and $s.RunsDir.Trim()) { $s.RunsDir.Trim() } else { Join-Path $dataDir "runs" }
    $probe = if ($s.DxilProbe -and $s.DxilProbe.Trim()) {
        $s.DxilProbe.Trim()
    } elseif (Test-Path (Join-Path $binDir "dxil-probe.exe")) {
        Join-Path $binDir "dxil-probe.exe"
    } else {
        Join-Path $dataDir "vkback\dxil-probe.exe"
    }
    $titleExeInput = if ($s.TitleExe) { $s.TitleExe.Trim() } else { "" }
    $gameDirInput  = if ($s.GameDir)  { $s.GameDir.Trim()  } else { "" }
    $titlePath = ""
    if ($titleExeInput) {
        if ([System.IO.Path]::IsPathRooted($titleExeInput)) {
            $titlePath = $titleExeInput
        } elseif ($gameDirInput) {
            $titlePath = Join-Path $gameDirInput $titleExeInput
        } else {
            $titlePath = $titleExeInput
        }
    }
    return [ordered]@{
        DataDir   = $dataDir
        BinDir    = $binDir
        RunsDir   = $runsDir
        Probe     = $probe
        TitlePath = $titlePath
        Victory   = Join-Path $binDir "victory.exe"
        Backend   = Join-Path $binDir "vkback_unix.dll"
        Translate = Join-Path $binDir "translate-dir.exe"
        RectGs    = Join-Path $binDir "rect-gs.exe"
        VkStore   = Join-Path $binDir "vk-store.exe"
        Bcpack    = if ($s.BcpackTables) { $s.BcpackTables.Trim() } else { "" }
    }
}

function Get-PrereqStatus([System.Collections.IDictionary]$s) {
    $p = Resolve-EffectivePaths $s
    $items = @(
        [ordered]@{ Name = "victory.exe";       Path = $p.Victory;   Ok = (Test-Path $p.Victory);   Required = $true }
        [ordered]@{ Name = "vkback_unix.dll";   Path = $p.Backend;   Ok = (Test-Path $p.Backend);   Required = $true }
        [ordered]@{ Name = "translate-dir.exe"; Path = $p.Translate; Ok = (Test-Path $p.Translate); Required = $true }
        [ordered]@{ Name = "rect-gs.exe";       Path = $p.RectGs;    Ok = (Test-Path $p.RectGs);    Required = $true }
        [ordered]@{ Name = "dxil-probe.exe";    Path = $p.Probe;     Ok = (Test-Path $p.Probe);     Required = $true }
        [ordered]@{ Name = "Title executable";  Path = $p.TitlePath; Ok = ($p.TitlePath -and (Test-Path $p.TitlePath)); Required = $true }
        [ordered]@{ Name = "BCPack tables";     Path = $p.Bcpack;    Ok = ($p.Bcpack -and (Test-Path $p.Bcpack)); Required = $false }
    )
    return $items
}

function Split-TitleArgs([string]$text) {
    $res = New-Object System.Collections.Generic.List[string]
    if (-not $text -or -not $text.Trim()) { return @() }
    $sb = New-Object System.Text.StringBuilder
    $inQuotes = $false
    $hasToken = $false
    for ($i = 0; $i -lt $text.Length; $i++) {
        $ch = $text[$i]
        if ($ch -eq '"') {
            $inQuotes = -not $inQuotes
            $hasToken = $true
        } elseif ([char]::IsWhiteSpace($ch) -and -not $inQuotes) {
            if ($hasToken -or $sb.Length -gt 0) {
                $res.Add($sb.ToString())
                $sb.Length = 0
                $hasToken = $false
            }
        } else {
            [void]$sb.Append($ch)
            $hasToken = $true
        }
    }
    if ($hasToken -or $sb.Length -gt 0) {
        $res.Add($sb.ToString())
    }
    return $res.ToArray()
}

function Quote-PsSingle([string]$val) {
    if ($null -eq $val) { return "''" }
    return "'" + ($val -replace "'", "''") + "'"
}

function Build-PowerShellEncodedArgs([string]$scriptBlock) {
    $bytes = [System.Text.Encoding]::Unicode.GetBytes($scriptBlock)
    $b64 = [Convert]::ToBase64String($bytes)
    return "-NoProfile -ExecutionPolicy Bypass -EncodedCommand $b64"
}

function Build-LaunchSpec([System.Collections.IDictionary]$s) {
    $errors = New-Object System.Collections.Generic.List[string]
    $eff = Resolve-EffectivePaths $s

    if ($s.Console -eq "series-s" -and $s.RenderPatch -in @("render-1080p", "native-1440p")) {
        $errors.Add("1440p output patches require the Series X profile (victory.exe rejects Series S + 1440p).")
    }

    $runSecsInt = 0
    $runSecsText = if ($s.RunSecs) { $s.RunSecs.Trim() } else { "0" }
    if ($runSecsText -and -not [int]::TryParse($runSecsText, [ref]$runSecsInt)) {
        $errors.Add("Auto-Stop Seconds must be an integer (0 = unlimited).")
    } elseif ($runSecsInt -lt 0) {
        $errors.Add("Auto-Stop Seconds must be >= 0.")
    }

    $envSet = @{}
    $managedClear = @(
        "VKTORY_GAME_DIR", "VKTORY_TITLE_EXE", "VICTORY_BCPACK_TABLES", "VICTORY_HOME",
        "VKTORY_BIN", "VKTORY_DATA", "VKTORY_RUNS", "VKB_DXIL_PROBE", "VKB_SHADER_STORE",
        "VKTORY_CONSOLE", "VICTORY_MENU_RT", "VKB_RT_OFF", "VICTORY_BVH_MISS", "VICTORY_BVH_BUILDER",
        "VICTORY_RENDER_1080P", "VICTORY_NATIVE_1440P",
        "VICTORY_NATIVE_SIZE", "VICTORY_NATIVE_WIDE",
        "VICTORY_DISPLAY_MODE", "VICTORY_DISPLAY", "VICTORY_FRAME_INTERVAL_MS", "VICTORY_FRAME_INTERVAL_DRAWS",
        "VKB_SHADER_OVERLAY", "VICTORY_CONTROLS", "VICTORY_MENU_PAD", "VICTORY_SKIP_BINK",
        "VICTORY_MNK", "VICTORY_NATIVE_MOUSE", "VICTORY_MENU_MOUSE",
        "VICTORY_VEHICLE_AUTO_CENTER", "VICTORY_DUALSENSE", "VICTORY_FULLSCREEN_BARS",
        "VICTORY_GAMERTAG", "VICTORY_DSP_GAIN",
        "VICTORY_HOST_GPU", "VICTORY_ADAPTER",
        "UMEM_LAZY_COMMIT_MB", "VKB_GTT_BUDGET_GB", "VICTORY_VRAM_BUDGET_MB", "VICTORY_KEEP_RAM_GB",
        "UMEM_LAZY_UNBIND", "UMEM_LAZY_UNBIND_MS",
        "VKB_PIPE_THREADS", "VKB_REC_THREADS", "VICTORY_SHADER_LOOP_LIMIT",
        "VICTORY_SHADER_CACHE_DAYS", "VICTORY_LEAVE_OUT", "VICTORY_KEEP_OLD_SHADERS", "VKTORY_JOBS",
        "VICTORY_ALLOW_MODDED", "VICTORY_SKIP_FILE_CHECK", "VICTORY_ARCHIVE_CHECK", "VICTORY_TITLE_WATCHDOG",
        "STORE_WARM", "AUTOPRESS", "VKB_STATS", "VKB_STRICT", "UMEM_STRICT",
        "VKB_SYNC_OPS", "VKB_SYNC", "VKB_NO_PIPELINE_CACHE", "VKB_LAT", "UMEM_MEMREPORT",
        "VKB_DEBUG_UTILS", "ENABLE_VULKAN_RENDERDOC_CAPTURE", "VK_INSTANCE_LAYERS", "VK_LAYER_ENABLES",
        "VK_LAYER_DUPLICATE_MESSAGE_LIMIT", "VK_KHRONOS_VALIDATION_DEBUG_ACTION", "VK_KHRONOS_VALIDATION_LOG_FILENAME",
        "VK_KHRONOS_VALIDATION_REPORT_FLAGS", "VK_KHRONOS_VALIDATION_VALIDATE_SYNC",
        "RUST_LOG"
    )
    $envRemove = New-Object System.Collections.Generic.List[string]
    foreach ($k in $managedClear) { $envRemove.Add($k) }

    $setIfNonEmpty = {
        param([string]$k, [string]$v)
        if ($null -ne $v -and $v.Trim() -ne "") {
            $envSet[$k] = $v.Trim()
        }
    }

    & $setIfNonEmpty "VKTORY_GAME_DIR"       $s.GameDir
    & $setIfNonEmpty "VKTORY_TITLE_EXE"      $s.TitleExe
    & $setIfNonEmpty "VICTORY_BCPACK_TABLES" $s.BcpackTables
    & $setIfNonEmpty "VICTORY_HOME"          $s.VictoryHome
    & $setIfNonEmpty "VKTORY_BIN"            $s.BinDir
    & $setIfNonEmpty "VKTORY_DATA"           $s.DataDir
    & $setIfNonEmpty "VKTORY_RUNS"           $s.RunsDir
    & $setIfNonEmpty "VKB_DXIL_PROBE"        $s.DxilProbe
    & $setIfNonEmpty "VKB_SHADER_STORE"      $s.ShaderStore

    & $setIfNonEmpty "VKTORY_CONSOLE"        $s.Console
    $rtMode = if ($s.RayTracing -eq "off") { "off" } else { "on" }
    $envSet["VICTORY_MENU_RT"] = $rtMode
    if ($rtMode -eq "off") {
        $envSet["VKB_RT_OFF"] = "1"
        $envSet["VICTORY_BVH_MISS"] = "1"
    } else {
        $envSet["VICTORY_BVH_BUILDER"] = "1"
    }
    $dlssMode = if ($s.Dlss) { [string]$s.Dlss } else { "off" }
    $envSet["VICTORY_MENU_DLSS"] = $dlssMode
    if ($dlssMode -notin @("", "off", "0")) {
        $envSet["VICTORY_DLSS"] = "1"
        $envSet["VICTORY_DLSS_MODE"] = $dlssMode
    }
    & $setIfNonEmpty "VICTORY_SHARPEN" $s.Sharpen
    if ($s.RenderPatch -eq "render-1080p") {
        $envSet["VICTORY_RENDER_1080P"] = "1"
    } elseif ($s.RenderPatch -eq "native-1440p") {
        $envSet["VICTORY_NATIVE_1440P"] = "1"
    }
    & $setIfNonEmpty "VICTORY_NATIVE_SIZE"          $s.NativeSize
    if ([bool]$s.NativeWide) { $envSet["VICTORY_NATIVE_WIDE"] = "1" }
    & $setIfNonEmpty "VICTORY_DISPLAY_MODE"         $s.DisplayMode
    & $setIfNonEmpty "VICTORY_DISPLAY"              $s.WindowDisplay
    & $setIfNonEmpty "VICTORY_FRAME_INTERVAL_MS"    $s.FrameIntervalMs
    & $setIfNonEmpty "VICTORY_FRAME_INTERVAL_DRAWS" $s.FrameIntervalDraws
    if (-not [bool]$s.ShaderOverlay) {
        $envSet["VKB_SHADER_OVERLAY"] = "0"
    }
    & $setIfNonEmpty "VICTORY_CONTROLS"  $s.Controls
    & $setIfNonEmpty "VICTORY_MENU_PAD"  $s.MenuPad
    & $setIfNonEmpty "VICTORY_SKIP_BINK" $s.SkipBink
    if ([bool]$s.Mnk)                        { $envSet["VICTORY_MNK"] = "1" }
    if (-not [bool]$s.NativeMouse)           { $envSet["VICTORY_NATIVE_MOUSE"] = "0" }
    if (-not [bool]$s.MenuMouse)             { $envSet["VICTORY_MENU_MOUSE"] = "0" }
    if ([bool]$s.VehicleAutoCenter)          { $envSet["VICTORY_VEHICLE_AUTO_CENTER"] = "1" }
    if ([bool]$s.Dualsense)                  { $envSet["VICTORY_DUALSENSE"] = "1" }
    if (-not [bool]$s.FullscreenBars)        { $envSet["VICTORY_FULLSCREEN_BARS"] = "0" }
    & $setIfNonEmpty "VICTORY_GAMERTAG"             $s.Gamertag
    & $setIfNonEmpty "VICTORY_DSP_GAIN"             $s.DspGain

    & $setIfNonEmpty "VICTORY_HOST_GPU"             $s.HostGpu
    & $setIfNonEmpty "VICTORY_ADAPTER"              $s.Adapter
    & $setIfNonEmpty "UMEM_LAZY_COMMIT_MB"          $s.LazyCommitMb
    & $setIfNonEmpty "VKB_GTT_BUDGET_GB"            $s.GttBudgetGb
    & $setIfNonEmpty "VICTORY_VRAM_BUDGET_MB"       $s.VramBudgetMb
    & $setIfNonEmpty "VICTORY_KEEP_RAM_GB"          $s.KeepRamGb
    if ([bool]$s.LazyUnbind) {
        $envSet["UMEM_LAZY_UNBIND"] = "1"
        & $setIfNonEmpty "UMEM_LAZY_UNBIND_MS" $s.LazyUnbindMs
    }
    & $setIfNonEmpty "VKB_PIPE_THREADS"             $s.PipeThreads
    & $setIfNonEmpty "VKB_REC_THREADS"              $s.RecThreads
    & $setIfNonEmpty "VICTORY_SHADER_LOOP_LIMIT"    $s.ShaderLoopLimit
    & $setIfNonEmpty "VICTORY_SHADER_CACHE_DAYS"    $s.ShaderCacheDays
    & $setIfNonEmpty "VICTORY_LEAVE_OUT"            $s.LeaveOut
    if ([bool]$s.KeepOldShaders)    { $envSet["VICTORY_KEEP_OLD_SHADERS"] = "1" }
    if ([bool]$s.AllowModded)       { $envSet["VICTORY_ALLOW_MODDED"] = "1" }
    if ([bool]$s.SkipFileCheck)     { $envSet["VICTORY_SKIP_FILE_CHECK"] = "1" }
    if ([bool]$s.SkipArchiveCheck)  { $envSet["VICTORY_ARCHIVE_CHECK"] = "0" }
    if ([bool]$s.KeepTitleWatchdog) { $envSet["VICTORY_TITLE_WATCHDOG"] = "1" }
    & $setIfNonEmpty "VKTORY_JOBS"                  $s.BuildJobs

    $envSet["STORE_WARM"] = if ([bool]$s.WarmStore) { "1" } else { "0" }
    $envSet["AUTOPRESS"]  = if ([bool]$s.AutoPress) { "1" } else { "0" }
    $envSet["VKB_STATS"]  = if ([bool]$s.VkbStats)  { "1" } else { "0" }

    if ([bool]$s.VkbStrict)          { $envSet["VKB_STRICT"] = "1" }
    if ([bool]$s.UmemStrict)         { $envSet["UMEM_STRICT"] = "1" }
    if ([bool]$s.VkbSyncOps)         { $envSet["VKB_SYNC_OPS"] = "1" }
    if ([bool]$s.VkbSync)            { $envSet["VKB_SYNC"] = "1" }
    if ([bool]$s.VkbNoPipelineCache) { $envSet["VKB_NO_PIPELINE_CACHE"] = "1" }
    if ([bool]$s.VkbLat)             { $envSet["VKB_LAT"] = "1" }
    if ([bool]$s.UmemMemreport)      { $envSet["UMEM_MEMREPORT"] = "1" }
    if ([bool]$s.VkbDebugUtils)      { $envSet["VKB_DEBUG_UTILS"] = "1" }
    & $setIfNonEmpty "RUST_LOG" $s.RustLog

    if ($s.ExtraEnv) {
        foreach ($rawLine in ($s.ExtraEnv -split "`r?`n")) {
            $t = $rawLine.Trim()
            if (-not $t -or $t.StartsWith("#")) { continue }
            $eq = $t.IndexOf("=")
            if ($eq -le 0) {
                $errors.Add("Invalid Extra Env line (expected KEY=VALUE): '$t'")
                continue
            }
            $ek = $t.Substring(0, $eq).Trim()
            $ev = $t.Substring($eq + 1)
            $envSet[$ek] = $ev
        }
    }

    $useDarner = ($s.Backend -eq "darner-d3d12")
    $darnerDir = if ($s.DarnerPath) { [string]$s.DarnerPath } else { "F:\darner" }
    $playPath = Join-Path $ToolsDir "play.ps1"
    $parts = New-Object System.Collections.Generic.List[string]
    if ($useDarner) {
        $darnerPlay = Join-Path $darnerDir "scripts\play-nvidia.ps1"
        $darnerExe = Join-Path $darnerDir "target\release\darner.exe"
        $envSet["DARNER_MENU_CONSOLE"] = $(if ($s.Console) { [string]$s.Console } else { "series-x" })
        $envSet["DARNER_MENU_RT"]      = $rtMode
        $envSet["DARNER_MENU_DLSS"]    = $dlssMode
        if ($s.Sharpen) { $envSet["DARNER_SHARPEN"] = [string]$s.Sharpen }
        if (Test-Path $darnerPlay) {
            $parts.Add("& $(Quote-PsSingle $darnerPlay)")
            if ($eff.TitlePath) { $parts.Add($(Quote-PsSingle $eff.TitlePath)) }
        } else {
            $parts.Add("& $(Quote-PsSingle $darnerExe) play $(Quote-PsSingle $eff.TitlePath)")
        }
    } else {
        $parts.Add("& $(Quote-PsSingle $playPath)")
        $parts.Add("-NoLocalConfig")
        $parts.Add("-BinDir $(Quote-PsSingle $eff.BinDir)")
        if ($eff.TitlePath) {
            $parts.Add("-TitleExe $(Quote-PsSingle $eff.TitlePath)")
        }
        if ($runSecsInt -gt 0) {
            $parts.Add("-RunSecs $runSecsInt")
        }
        if ($s.Console) {
            $parts.Add("-Console $(Quote-PsSingle $s.Console)")
        }
        $parts.Add("-RayTracing $(Quote-PsSingle $(if ($s.RayTracing -eq 'off') { 'off' } else { 'on' }))")
        if ($dlssMode) {
            $parts.Add("-Dlss $(Quote-PsSingle $dlssMode)")
        }
        if ($s.Sharpen -and $s.Sharpen -ne "0") {
            $parts.Add("-Sharpen $(Quote-PsSingle $s.Sharpen)")
        }
        if ($s.Unimplemented) {
            $parts.Add("-Unimplemented $(Quote-PsSingle $s.Unimplemented)")
        }
        if ([bool]$s.StrictHle) {
            $parts.Add("-Strict")
        }
        if (-not [bool]$s.WarmStore) {
            $parts.Add("-NoStoreWarm")
        }
        if (-not [bool]$s.AutoPress) {
            $parts.Add("-NoAutoPress")
        }
        if ([bool]$s.VkbDebugUtils) {
            $parts.Add("-DebugUtils")
        }
        if ($s.VkValidate -in @("standard", "sync")) {
            $parts.Add("-Validate $(Quote-PsSingle $s.VkValidate)")
        }
        switch ($s.CaptureTool) {
            "renderdoc" { $parts.Add("-RenderDoc") }
            "nsight"    { $parts.Add("-Nsight") }
            "nsys"      { $parts.Add("-Nsys") }
        }
        $titleArgs = Split-TitleArgs $s.TitleArgs
        if ($titleArgs.Count -gt 0) {
            $quotedArgs = ($titleArgs | ForEach-Object { Quote-PsSingle $_ }) -join ", "
            $parts.Add("-TitleArgs @($quotedArgs)")
        }
    }

    $scriptCmd = ($parts -join " ") + "; exit `$LASTEXITCODE"
    return [ordered]@{
        Errors         = $errors.ToArray()
        EnvSet         = $envSet
        EnvRemove      = $envRemove.ToArray()
        CommandPreview = $scriptCmd
        EncodedArgs    = (Build-PowerShellEncodedArgs $scriptCmd)
        EffectivePaths = $eff
    }
}

function Format-LocalConfScript([System.Collections.IDictionary]$s) {
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("# Generated by VKtory Launcher (tools/launcher.ps1)")
    $lines.Add("# Used by tools/build.ps1, tools/play.ps1, tools/store-warm.ps1, and tools/build-dxil-probe.ps1.")
    $lines.Add("")
    $addVar = {
        param([string]$k, [string]$v)
        if ($k -match '^[A-Za-z_][A-Za-z0-9_]*$' -and $null -ne $v -and $v.Trim() -ne "") {
            $lines.Add("`$env:$k = $(Quote-PsSingle $v.Trim())")
        }
    }
    & $addVar "VKTORY_GAME_DIR"        $s.GameDir
    & $addVar "VKTORY_TITLE_EXE"       $s.TitleExe
    & $addVar "VICTORY_BCPACK_TABLES"  $s.BcpackTables
    & $addVar "VKTORY_BIN"             $s.BinDir
    & $addVar "VICTORY_HOME"           $s.VictoryHome
    & $addVar "VKTORY_DATA"            $s.DataDir
    & $addVar "VKTORY_RUNS"            $s.RunsDir
    & $addVar "VKB_DXIL_PROBE"         $s.DxilProbe
    & $addVar "VKB_SHADER_STORE"       $s.ShaderStore
    & $addVar "VKTORY_CONSOLE"         $s.Console
    & $addVar "VICTORY_MENU_RT"        $(if ($s.RayTracing -eq "off") { "off" } else { "on" })
    & $addVar "VICTORY_MENU_DLSS"      $s.Dlss
    & $addVar "VICTORY_SHARPEN"        $s.Sharpen
    & $addVar "VKTORY_BACKEND"         $s.Backend
    & $addVar "VKTORY_DARNER_PATH"     $s.DarnerPath
    if ($s.RenderPatch -eq "render-1080p") {
        & $addVar "VICTORY_RENDER_1080P" "1"
    } elseif ($s.RenderPatch -eq "native-1440p") {
        & $addVar "VICTORY_NATIVE_1440P" "1"
    }
    & $addVar "VICTORY_NATIVE_SIZE"          $s.NativeSize
    if ([bool]$s.NativeWide)                 { & $addVar "VICTORY_NATIVE_WIDE" "1" }
    & $addVar "VICTORY_DISPLAY_MODE"         $s.DisplayMode
    & $addVar "VICTORY_DISPLAY"              $s.WindowDisplay
    & $addVar "VICTORY_FRAME_INTERVAL_MS"    $s.FrameIntervalMs
    & $addVar "VICTORY_FRAME_INTERVAL_DRAWS" $s.FrameIntervalDraws
    if (-not [bool]$s.ShaderOverlay)         { & $addVar "VKB_SHADER_OVERLAY" "0" }
    & $addVar "VICTORY_CONTROLS"             $s.Controls
    & $addVar "VICTORY_MENU_PAD"             $s.MenuPad
    & $addVar "VICTORY_SKIP_BINK"            $s.SkipBink
    if ([bool]$s.Mnk)                        { & $addVar "VICTORY_MNK" "1" }
    if (-not [bool]$s.NativeMouse)           { & $addVar "VICTORY_NATIVE_MOUSE" "0" }
    if (-not [bool]$s.MenuMouse)             { & $addVar "VICTORY_MENU_MOUSE" "0" }
    if ([bool]$s.VehicleAutoCenter)          { & $addVar "VICTORY_VEHICLE_AUTO_CENTER" "1" }
    if ([bool]$s.Dualsense)                  { & $addVar "VICTORY_DUALSENSE" "1" }
    if (-not [bool]$s.FullscreenBars)        { & $addVar "VICTORY_FULLSCREEN_BARS" "0" }
    & $addVar "VICTORY_GAMERTAG"             $s.Gamertag
    & $addVar "VICTORY_DSP_GAIN"             $s.DspGain
    & $addVar "VICTORY_HOST_GPU"             $s.HostGpu
    & $addVar "VICTORY_ADAPTER"              $s.Adapter
    & $addVar "UMEM_LAZY_COMMIT_MB"          $s.LazyCommitMb
    & $addVar "VKB_GTT_BUDGET_GB"            $s.GttBudgetGb
    & $addVar "VICTORY_VRAM_BUDGET_MB"       $s.VramBudgetMb
    & $addVar "VICTORY_KEEP_RAM_GB"          $s.KeepRamGb
    if ([bool]$s.LazyUnbind) {
        & $addVar "UMEM_LAZY_UNBIND" "1"
        & $addVar "UMEM_LAZY_UNBIND_MS" $s.LazyUnbindMs
    }
    & $addVar "VKB_PIPE_THREADS"             $s.PipeThreads
    & $addVar "VKB_REC_THREADS"              $s.RecThreads
    & $addVar "VICTORY_SHADER_LOOP_LIMIT"    $s.ShaderLoopLimit
    & $addVar "VICTORY_SHADER_CACHE_DAYS"    $s.ShaderCacheDays
    & $addVar "VICTORY_LEAVE_OUT"            $s.LeaveOut
    if ([bool]$s.KeepOldShaders)             { & $addVar "VICTORY_KEEP_OLD_SHADERS" "1" }
    if ([bool]$s.AllowModded)                { & $addVar "VICTORY_ALLOW_MODDED" "1" }
    if ([bool]$s.SkipFileCheck)              { & $addVar "VICTORY_SKIP_FILE_CHECK" "1" }
    if ([bool]$s.SkipArchiveCheck)           { & $addVar "VICTORY_ARCHIVE_CHECK" "0" }
    if ([bool]$s.KeepTitleWatchdog)          { & $addVar "VICTORY_TITLE_WATCHDOG" "1" }
    & $addVar "VKTORY_JOBS"                  $s.BuildJobs
    if (-not [bool]$s.WarmStore)          { & $addVar "STORE_WARM" "0" }
    if (-not [bool]$s.AutoPress)          { & $addVar "AUTOPRESS"  "0" }
    if (-not [bool]$s.VkbStats)           { & $addVar "VKB_STATS"  "0" }
    if ([bool]$s.VkbStrict)               { & $addVar "VKB_STRICT" "1" }
    if ([bool]$s.UmemStrict)              { & $addVar "UMEM_STRICT" "1" }
    if ([bool]$s.VkbSyncOps)              { & $addVar "VKB_SYNC_OPS" "1" }
    if ([bool]$s.VkbSync)                 { & $addVar "VKB_SYNC" "1" }
    if ([bool]$s.VkbNoPipelineCache)      { & $addVar "VKB_NO_PIPELINE_CACHE" "1" }
    if ([bool]$s.VkbLat)                  { & $addVar "VKB_LAT" "1" }
    if ([bool]$s.UmemMemreport)           { & $addVar "UMEM_MEMREPORT" "1" }
    if ([bool]$s.VkbDebugUtils)           { & $addVar "VKB_DEBUG_UTILS" "1" }
    if ($s.VkValidate -in @("standard", "sync")) {
        & $addVar "VK_INSTANCE_LAYERS" "VK_LAYER_KHRONOS_validation"
        if ($s.VkValidate -eq "sync") {
            & $addVar "VK_KHRONOS_VALIDATION_VALIDATE_SYNC" "true"
        }
    }
    if ($s.CaptureTool -eq "renderdoc")   { & $addVar "ENABLE_VULKAN_RENDERDOC_CAPTURE" "1" }
    & $addVar "RUST_LOG"                  $s.RustLog
    if ($s.ExtraEnv) {
        foreach ($rawLine in ($s.ExtraEnv -split "`r?`n")) {
            $t = $rawLine.Trim()
            if (-not $t -or $t.StartsWith("#")) { continue }
            $eq = $t.IndexOf("=")
            if ($eq -gt 0) {
                & $addVar $t.Substring(0, $eq).Trim() $t.Substring($eq + 1)
            }
        }
    }
    return ($lines -join [Environment]::NewLine)
}

$WindowXaml = @"
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="VKtory Launcher — NVIDIA / Vulkan"
        Width="900" Height="740" MinWidth="820" MinHeight="660"
        WindowStartupLocation="CenterScreen"
        Background="#0F172A" Foreground="#E2E8F0" FontFamily="Segoe UI" FontSize="13">
    <Window.Resources>
        <Style TargetType="TextBlock">
            <Setter Property="Foreground" Value="#E2E8F0"/>
            <Setter Property="VerticalAlignment" Value="Center"/>
        </Style>
        <Style TargetType="Label">
            <Setter Property="Foreground" Value="#CBD5E1"/>
            <Setter Property="Padding" Value="0,2"/>
            <Setter Property="VerticalAlignment" Value="Center"/>
        </Style>
        <Style TargetType="TextBox">
            <Setter Property="Background" Value="#0B1220"/>
            <Setter Property="Foreground" Value="#F8FAFC"/>
            <Setter Property="CaretBrush" Value="#F8FAFC"/>
            <Setter Property="BorderBrush" Value="#334155"/>
            <Setter Property="BorderThickness" Value="1"/>
            <Setter Property="Padding" Value="6,4"/>
            <Setter Property="VerticalContentAlignment" Value="Center"/>
        </Style>
        <Style TargetType="ComboBox">
            <Setter Property="Background" Value="#F1F5F9"/>
            <Setter Property="Foreground" Value="#0F172A"/>
            <Setter Property="BorderBrush" Value="#475569"/>
            <Setter Property="BorderThickness" Value="1"/>
            <Setter Property="Padding" Value="6,4"/>
            <Setter Property="VerticalContentAlignment" Value="Center"/>
            <Setter Property="ItemContainerStyle">
                <Setter.Value>
                    <Style TargetType="ComboBoxItem">
                        <Setter Property="Background" Value="#F8FAFC"/>
                        <Setter Property="Foreground" Value="#0F172A"/>
                        <Setter Property="Padding" Value="8,4"/>
                        <Style.Triggers>
                            <Trigger Property="IsMouseOver" Value="True">
                                <Setter Property="Background" Value="#DBEAFE"/>
                            </Trigger>
                            <Trigger Property="IsSelected" Value="True">
                                <Setter Property="Background" Value="#BFDBFE"/>
                                <Setter Property="FontWeight" Value="SemiBold"/>
                            </Trigger>
                            <Trigger Property="IsEnabled" Value="False">
                                <Setter Property="Foreground" Value="#94A3B8"/>
                            </Trigger>
                        </Style.Triggers>
                    </Style>
                </Setter.Value>
            </Setter>
        </Style>
        <Style TargetType="CheckBox">
            <Setter Property="Foreground" Value="#E2E8F0"/>
            <Setter Property="VerticalAlignment" Value="Center"/>
            <Setter Property="Margin" Value="0,4"/>
        </Style>
        <Style TargetType="Button">
            <Setter Property="Background" Value="#1E293B"/>
            <Setter Property="Foreground" Value="#F1F5F9"/>
            <Setter Property="BorderBrush" Value="#475569"/>
            <Setter Property="BorderThickness" Value="1"/>
            <Setter Property="Padding" Value="12,5"/>
            <Setter Property="Cursor" Value="Hand"/>
            <Style.Triggers>
                <Trigger Property="IsMouseOver" Value="True">
                    <Setter Property="Background" Value="#334155"/>
                </Trigger>
                <Trigger Property="IsEnabled" Value="False">
                    <Setter Property="Opacity" Value="0.45"/>
                </Trigger>
            </Style.Triggers>
        </Style>
        <Style TargetType="TabControl">
            <Setter Property="Background" Value="#162032"/>
            <Setter Property="BorderBrush" Value="#334155"/>
            <Setter Property="BorderThickness" Value="1"/>
        </Style>
        <Style TargetType="TabItem">
            <Setter Property="Foreground" Value="#CBD5E1"/>
            <Setter Property="Background" Value="#1E293B"/>
            <Setter Property="Padding" Value="14,7"/>
            <Setter Property="Template">
                <Setter.Value>
                    <ControlTemplate TargetType="TabItem">
                        <Border Name="TabBd" Background="#1E293B" BorderBrush="#334155" BorderThickness="1,1,1,0" CornerRadius="4,4,0,0" Margin="0,0,4,0" Padding="{TemplateBinding Padding}">
                            <ContentPresenter ContentSource="Header" HorizontalAlignment="Center" VerticalAlignment="Center"/>
                        </Border>
                        <ControlTemplate.Triggers>
                            <Trigger Property="IsSelected" Value="True">
                                <Setter TargetName="TabBd" Property="Background" Value="#2563EB"/>
                                <Setter Property="Foreground" Value="#FFFFFF"/>
                                <Setter Property="FontWeight" Value="SemiBold"/>
                            </Trigger>
                            <Trigger Property="IsMouseOver" Value="True">
                                <Setter TargetName="TabBd" Property="Background" Value="#334155"/>
                            </Trigger>
                            <MultiTrigger>
                                <MultiTrigger.Conditions>
                                    <Condition Property="IsSelected" Value="True"/>
                                    <Condition Property="IsMouseOver" Value="True"/>
                                </MultiTrigger.Conditions>
                                <Setter TargetName="TabBd" Property="Background" Value="#1D4ED8"/>
                            </MultiTrigger>
                        </ControlTemplate.Triggers>
                    </ControlTemplate>
                </Setter.Value>
            </Setter>
        </Style>
        <Style TargetType="GroupBox">
            <Setter Property="BorderBrush" Value="#334155"/>
            <Setter Property="Foreground" Value="#93C5FD"/>
            <Setter Property="Margin" Value="0,6"/>
            <Setter Property="Padding" Value="10"/>
        </Style>
    </Window.Resources>

    <Grid Margin="14">
        <Grid.RowDefinitions>
            <RowDefinition Height="Auto"/>
            <RowDefinition Height="*"/>
            <RowDefinition Height="185"/>
            <RowDefinition Height="Auto"/>
        </Grid.RowDefinitions>

        <!-- Header -->
        <Border Grid.Row="0" Background="#162032" BorderBrush="#334155" BorderThickness="1" CornerRadius="6" Padding="12,10" Margin="0,0,0,10">
            <DockPanel LastChildFill="True">
                <StackPanel DockPanel.Dock="Right" Orientation="Horizontal" VerticalAlignment="Center">
                    <TextBlock x:Name="TxtPrereqSummary" Text="Checking binaries..." Foreground="#94A3B8" Margin="0,0,12,0" FontSize="12"/>
                    <Border x:Name="StatusPill" Background="#1E293B" BorderBrush="#475569" BorderThickness="1" CornerRadius="12" Padding="10,4">
                        <TextBlock x:Name="TxtStatus" Text="Idle" FontWeight="SemiBold" Foreground="#E2E8F0" FontSize="12"/>
                    </Border>
                </StackPanel>
                <StackPanel>
                    <TextBlock Text="VKtory Launcher — Native Windows / NVIDIA Vulkan" FontSize="17" FontWeight="Bold" Foreground="#F8FAFC"/>
                    <TextBlock x:Name="TxtConfigSource" Text="Settings: default" FontSize="11.5" Foreground="#94A3B8" Margin="0,2,0,0"/>
                </StackPanel>
            </DockPanel>
        </Border>

        <!-- Tabs -->
        <TabControl x:Name="MainTabs" Grid.Row="1">
            <!-- Tab 1: Paths & Setup -->
            <TabItem Header="Paths &amp; Setup">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="12">
                    <StackPanel>
                        <Grid>
                            <Grid.ColumnDefinitions>
                                <ColumnDefinition Width="210"/>
                                <ColumnDefinition Width="*"/>
                                <ColumnDefinition Width="Auto"/>
                            </Grid.ColumnDefinitions>
                            <Grid.RowDefinitions>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                            </Grid.RowDefinitions>

                            <Label Grid.Row="0" Grid.Column="0" Content="Game Folder (VKTORY_GAME_DIR)"/>
                            <TextBox x:Name="TxtGameDir" Grid.Row="0" Grid.Column="1" Margin="4"/>
                            <Button x:Name="BtnBrowseGameDir" Grid.Row="0" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="1" Grid.Column="0" Content="Title Executable (VKTORY_TITLE_EXE)"/>
                            <TextBox x:Name="TxtTitleExe" Grid.Row="1" Grid.Column="1" Margin="4"/>
                            <Button x:Name="BtnBrowseTitleExe" Grid.Row="1" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="2" Grid.Column="0" Content="BCPack Tables (VICTORY_BCPACK_TABLES)"/>
                            <TextBox x:Name="TxtBcpackTables" Grid.Row="2" Grid.Column="1" Margin="4"/>
                            <Button x:Name="BtnBrowseBcpack" Grid.Row="2" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="3" Grid.Column="0" Content="Binaries Dir (VKTORY_BIN)"/>
                            <TextBox x:Name="TxtBinDir" Grid.Row="3" Grid.Column="1" Margin="4" ToolTip="Blank = %LOCALAPPDATA%\victory\bin"/>
                            <Button x:Name="BtnBrowseBinDir" Grid.Row="3" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="4" Grid.Column="0" Content="Data Dir (VKTORY_DATA)"/>
                            <TextBox x:Name="TxtDataDir" Grid.Row="4" Grid.Column="1" Margin="4" ToolTip="Blank = %LOCALAPPDATA%\victory"/>
                            <Button x:Name="BtnBrowseDataDir" Grid.Row="4" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="5" Grid.Column="0" Content="Runs Dir (VKTORY_RUNS)"/>
                            <TextBox x:Name="TxtRunsDir" Grid.Row="5" Grid.Column="1" Margin="4" ToolTip="Blank = %LOCALAPPDATA%\victory\runs"/>
                            <Button x:Name="BtnBrowseRunsDir" Grid.Row="5" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="6" Grid.Column="0" Content="DXIL Probe (VKB_DXIL_PROBE)"/>
                            <TextBox x:Name="TxtDxilProbe" Grid.Row="6" Grid.Column="1" Margin="4" ToolTip="Blank = auto-detect in BinDir or DataDir\vkback"/>
                            <Button x:Name="BtnBrowseDxilProbe" Grid.Row="6" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="7" Grid.Column="0" Content="Shader Store (VKB_SHADER_STORE)"/>
                            <TextBox x:Name="TxtShaderStore" Grid.Row="7" Grid.Column="1" Margin="4" ToolTip="Blank = default; 0 = disable shader store recording/warm-up"/>
                            <Button x:Name="BtnBrowseShaderStore" Grid.Row="7" Grid.Column="2" Content="Browse..." Margin="4"/>

                            <Label Grid.Row="8" Grid.Column="0" Content="Victory Home Root (VICTORY_HOME)"/>
                            <TextBox x:Name="TxtVictoryHome" Grid.Row="8" Grid.Column="1" Margin="4" ToolTip="Unified root for cache, data, settings, and runs (Blank = %LOCALAPPDATA%\victory)"/>
                            <Button x:Name="BtnBrowseVictoryHome" Grid.Row="8" Grid.Column="2" Content="Browse..." Margin="4"/>
                        </Grid>

                        <GroupBox Header="Prerequisites Check">
                            <DockPanel LastChildFill="True">
                                <Button x:Name="BtnRefreshPrereqs" DockPanel.Dock="Right" Content="Refresh" VerticalAlignment="Top" Margin="8,0,0,0"/>
                                <TextBox x:Name="TxtPrereqs" IsReadOnly="True" AcceptsReturn="True" TextWrapping="NoWrap"
                                         FontFamily="Consolas" FontSize="12" Background="#090F1A" BorderThickness="0" Padding="4" Height="132"/>
                            </DockPanel>
                        </GroupBox>
                    </StackPanel>
                </ScrollViewer>
            </TabItem>

            <!-- Tab 2: Display & Console -->
            <TabItem Header="Display, Input &amp; Console">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="12">
                    <StackPanel>
                        <Grid>
                            <Grid.ColumnDefinitions>
                                <ColumnDefinition Width="250"/>
                                <ColumnDefinition Width="*"/>
                            </Grid.ColumnDefinitions>
                            <Grid.RowDefinitions>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                            </Grid.RowDefinitions>

                            <Label Grid.Row="0" Grid.Column="0" Content="Console Profile (VKTORY_CONSOLE)"/>
                            <ComboBox x:Name="CmbConsole" Grid.Row="0" Grid.Column="1" Margin="4">
                                <ComboBoxItem Content="Series X — 13.5 GB / 4K (default)" Tag="series-x"/>
                                <ComboBoxItem Content="Series S — 8 GB / lower res" Tag="series-s"/>
                            </ComboBox>

                            <Label Grid.Row="1" Grid.Column="0" Content="Resolution / Render Patch"/>
                            <ComboBox x:Name="CmbRenderPatch" Grid.Row="1" Grid.Column="1" Margin="4">
                                <ComboBoxItem Content="Console Native (no patch)" Tag="default"/>
                                <ComboBoxItem Content="1440p Output, 1080p Scene — recommended for 8 GB VRAM (VICTORY_RENDER_1080P=1)" Tag="render-1080p"/>
                                <ComboBoxItem Content="Native 1440p Output (VICTORY_NATIVE_1440P=1)" Tag="native-1440p"/>
                            </ComboBox>

                            <Border x:Name="BorderSeriesSWarning" Grid.Row="2" Grid.Column="1" Background="#451A03" BorderBrush="#D97706" BorderThickness="1" CornerRadius="4" Padding="8,5" Margin="4" Visibility="Collapsed">
                                <TextBlock x:Name="TxtSeriesSWarning" TextWrapping="Wrap" Foreground="#FDE68A" FontSize="12"
                                           Text="1440p output patches require the Series X profile (victory.exe rejects Series S + 1440p). Switch Console to Series X or Resolution to Console Native."/>
                            </Border>

                            <Label Grid.Row="3" Grid.Column="0" Content="Ray Tracing (VICTORY_MENU_RT)"/>
                            <ComboBox x:Name="CmbRayTracing" Grid.Row="3" Grid.Column="1" Margin="4" ToolTip="On runs the software BVH builder and ray traversal; Off skips RT builds for higher FPS">
                                <ComboBoxItem Content="On — Software RT BVH + Ray Traversal (default)" Tag="on"/>
                                <ComboBoxItem Content="Off — Skip RT Builds + Ray Misses (faster)" Tag="off"/>
                            </ComboBox>

                            <Label Grid.Row="4" Grid.Column="0" Content="Display Mode (VICTORY_DISPLAY_MODE)"/>
                            <ComboBox x:Name="CmbDisplayMode" Grid.Row="4" Grid.Column="1" Margin="4" IsEditable="True" ToolTip="Leave blank for 3840x2160 (or 2560x1440 under 1440p patch)">
                                <ComboBoxItem Content="(Default — 3840x2160)" Tag=""/>
                                <ComboBoxItem Content="2560x1440" Tag="2560x1440"/>
                                <ComboBoxItem Content="1920x1080" Tag="1920x1080"/>
                                <ComboBoxItem Content="1280x720" Tag="1280x720"/>
                            </ComboBox>

                            <Label Grid.Row="5" Grid.Column="0" Content="Window Mode (VICTORY_DISPLAY)"/>
                            <ComboBox x:Name="CmbWindowDisplay" Grid.Row="5" Grid.Column="1" Margin="4" ToolTip="Default maximizes window to screen; borderless/fullscreen handled by lifecycle.rs">
                                <ComboBoxItem Content="(Default — Windowed / Maximized)" Tag=""/>
                                <ComboBoxItem Content="Borderless Fullscreen (borderless)" Tag="borderless"/>
                                <ComboBoxItem Content="Fullscreen (fullscreen)" Tag="fullscreen"/>
                            </ComboBox>

                            <Label Grid.Row="6" Grid.Column="0" Content="Frame Pacing (VICTORY_FRAME_INTERVAL_MS)"/>
                            <ComboBox x:Name="CmbFrameInterval" Grid.Row="6" Grid.Column="1" Margin="4" IsEditable="True" ToolTip="Milliseconds per frame (or empty for title default)">
                                <ComboBoxItem Content="(Title Default)" Tag=""/>
                                <ComboBoxItem Content="33.333 (30 FPS)" Tag="33.333"/>
                                <ComboBoxItem Content="25 (40 FPS)" Tag="25"/>
                                <ComboBoxItem Content="16.667 (60 FPS)" Tag="16.667"/>
                                <ComboBoxItem Content="8.333 (120 FPS)" Tag="8.333"/>
                                <ComboBoxItem Content="0 (Uncapped)" Tag="0"/>
                            </ComboBox>

                            <Label Grid.Row="7" Grid.Column="0" Content="Gamertag (VICTORY_GAMERTAG)"/>
                            <TextBox x:Name="TxtGamertag" Grid.Row="7" Grid.Column="1" Margin="4" ToolTip="Blank = Player"/>

                            <Label Grid.Row="8" Grid.Column="0" Content="Audio DSP Gain (VICTORY_DSP_GAIN)"/>
                            <TextBox x:Name="TxtDspGain" Grid.Row="8" Grid.Column="1" Margin="4" ToolTip="Blank = 1"/>

                            <Label Grid.Row="9" Grid.Column="0" Content="Custom Native Size (VICTORY_NATIVE_SIZE)"/>
                            <ComboBox x:Name="CmbNativeSize" Grid.Row="9" Grid.Column="1" Margin="4" IsEditable="True" ToolTip="WxH multiples of 8 (1280..7680 x 720..4320); blank = 2560x1440">
                                <ComboBoxItem Content="(Default — 2560x1440)" Tag=""/>
                                <ComboBoxItem Content="2560x1440" Tag="2560x1440"/>
                                <ComboBoxItem Content="3440x1440" Tag="3440x1440"/>
                                <ComboBoxItem Content="1920x1080" Tag="1920x1080"/>
                            </ComboBox>

                            <Label Grid.Row="10" Grid.Column="0" Content="Frame Interval Draw Gate (VICTORY_FRAME_INTERVAL_DRAWS)"/>
                            <ComboBox x:Name="CmbFrameIntervalDraws" Grid.Row="10" Grid.Column="1" Margin="4" IsEditable="True" ToolTip="Keep intros/menus at 30 FPS until a frame runs >= N draws (500 recommended)">
                                <ComboBoxItem Content="(Off — Apply Interval Always)" Tag=""/>
                                <ComboBoxItem Content="500 (World Frames Only)" Tag="500"/>
                            </ComboBox>

                            <Label Grid.Row="11" Grid.Column="0" Content="DLSS Super Resolution (VICTORY_MENU_DLSS)"/>
                            <ComboBox x:Name="CmbDlss" Grid.Row="11" Grid.Column="1" Margin="4" ToolTip="Uses NVIDIA Streamline Vulkan DLSS when Get-NVIDIA-DLSS.cmd DLLs are installed">
                                <ComboBoxItem Content="Off (Title Default)" Tag="off"/>
                                <ComboBoxItem Content="Quality (67%)" Tag="quality"/>
                                <ComboBoxItem Content="Balanced (58%)" Tag="balanced"/>
                                <ComboBoxItem Content="Performance (50%)" Tag="performance"/>
                                <ComboBoxItem Content="Ultra Performance (33%)" Tag="ultraperformance"/>
                                <ComboBoxItem Content="DLAA (100% Native)" Tag="dlaa"/>
                            </ComboBox>

                            <Label Grid.Row="12" Grid.Column="0" Content="CAS Sharpening (VICTORY_SHARPEN)"/>
                            <ComboBox x:Name="CmbSharpen" Grid.Row="12" Grid.Column="1" Margin="4" IsEditable="True" ToolTip="5-tap linear-light CAS sharpening in Vulkan present_scale.comp">
                                <ComboBoxItem Content="0% (Off)" Tag="0"/>
                                <ComboBoxItem Content="20%" Tag="20"/>
                                <ComboBoxItem Content="40%" Tag="40"/>
                                <ComboBoxItem Content="60%" Tag="60"/>
                                <ComboBoxItem Content="80%" Tag="80"/>
                                <ComboBoxItem Content="100%" Tag="100"/>
                            </ComboBox>

                            <Label Grid.Row="13" Grid.Column="0" Content="Renderer Backend"/>
                            <ComboBox x:Name="CmbBackend" Grid.Row="13" Grid.Column="1" Margin="4" ToolTip="Built-in direct Vulkan backend or external darner D3D12 runner">
                                <ComboBoxItem Content="Vulkan (Built-in — Default)" Tag="vulkan"/>
                                <ComboBoxItem Content="D3D12 (External darner)" Tag="darner-d3d12"/>
                            </ComboBox>

                            <Label Grid.Row="14" Grid.Column="0" Content="External darner Path"/>
                            <TextBox x:Name="TxtDarnerPath" Grid.Row="14" Grid.Column="1" Margin="4" ToolTip="Root directory of external darner checkout (default F:\darner)"/>
                        </Grid>

                        <CheckBox x:Name="ChkNativeWide" Content="Follow ultrawide monitor aspect at 1440p height (VICTORY_NATIVE_WIDE=1)" Margin="4,10,4,2"/>
                        <CheckBox x:Name="ChkShaderOverlay" Content="Show 'Compiling shaders' overlay line (VKB_SHADER_OVERLAY; uncheck sets 0)" Margin="4,2,4,6"/>

                        <GroupBox Header="Input, Prompts &amp; Window Comfort (Hotkeys: F8 Auto-Center | F9 Mark/Shot | F10 Capture | [/] Sens)">
                            <StackPanel>
                                <Grid>
                                    <Grid.ColumnDefinitions>
                                        <ColumnDefinition Width="240"/>
                                        <ColumnDefinition Width="*"/>
                                    </Grid.ColumnDefinitions>
                                    <Grid.RowDefinitions>
                                        <RowDefinition Height="Auto"/>
                                        <RowDefinition Height="Auto"/>
                                        <RowDefinition Height="Auto"/>
                                    </Grid.RowDefinitions>

                                    <Label Grid.Row="0" Grid.Column="0" Content="Controls Mode (VICTORY_CONTROLS)"/>
                                    <ComboBox x:Name="CmbControls" Grid.Row="0" Grid.Column="1" Margin="4">
                                        <ComboBoxItem Content="(Auto — Controller / KBM)" Tag=""/>
                                        <ComboBoxItem Content="Keyboard &amp; Mouse (keyboard)" Tag="keyboard"/>
                                        <ComboBoxItem Content="Gamepad Only (gamepad)" Tag="gamepad"/>
                                        <ComboBoxItem Content="DualSense / DS4 HID (dualsense)" Tag="dualsense"/>
                                    </ComboBox>

                                    <Label Grid.Row="1" Grid.Column="0" Content="Pad Menu Shortcut (VICTORY_MENU_PAD)"/>
                                    <ComboBox x:Name="CmbMenuPad" Grid.Row="1" Grid.Column="1" Margin="4">
                                        <ComboBoxItem Content="(Off)" Tag=""/>
                                        <ComboBoxItem Content="L3+R3 Chord + D-Pad Navigation (1)" Tag="1"/>
                                        <ComboBoxItem Content="D-Pad Navigation When Open Only (menu)" Tag="menu"/>
                                    </ComboBox>

                                    <Label Grid.Row="2" Grid.Column="0" Content="Skip Bink Videos (VICTORY_SKIP_BINK)"/>
                                    <ComboBox x:Name="CmbSkipBink" Grid.Row="2" Grid.Column="1" Margin="4">
                                        <ComboBoxItem Content="(Off — Play All Movies)" Tag=""/>
                                        <ComboBoxItem Content="Logos &amp; Intros Only (1)" Tag="1"/>
                                        <ComboBoxItem Content="All Videos Including Menu Loops (all)" Tag="all"/>
                                    </ComboBox>
                                </Grid>
                                <UniformGrid Columns="2" Margin="0,6,0,2">
                                    <CheckBox x:Name="ChkMnk" Content="Enable M&amp;K bindings.ini (VICTORY_MNK=1)"/>
                                    <CheckBox x:Name="ChkNativeMouse" Content="Native 1:1 mouse aiming (uncheck = 0)"/>
                                    <CheckBox x:Name="ChkMenuMouse" Content="Interactive menu &amp; map mouse (uncheck = 0)"/>
                                    <CheckBox x:Name="ChkVehicleAutoCenter" Content="Re-enable vehicle camera auto-center (=1)"/>
                                    <CheckBox x:Name="ChkDualsense" Content="Enable Sony DualSense/DS4 HID (VICTORY_DUALSENSE=1)"/>
                                    <CheckBox x:Name="ChkFullscreenBars" Content="Aspect black bars in fullscreen (uncheck = 0)"/>
                                </UniformGrid>
                            </StackPanel>
                        </GroupBox>
                    </StackPanel>
                </ScrollViewer>
            </TabItem>

            <!-- Tab 3: GPU, Memory & Performance -->
            <TabItem Header="GPU, Memory &amp; Performance">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="12">
                    <StackPanel>
                        <Grid>
                            <Grid.ColumnDefinitions>
                                <ColumnDefinition Width="260"/>
                                <ColumnDefinition Width="*"/>
                            </Grid.ColumnDefinitions>
                            <Grid.RowDefinitions>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                                <RowDefinition Height="Auto"/>
                            </Grid.RowDefinitions>

                            <Label Grid.Row="0" Grid.Column="0" Content="Host GPU Profile (VICTORY_HOST_GPU)"/>
                            <ComboBox x:Name="CmbHostGpu" Grid.Row="0" Grid.Column="1" Margin="4">
                                <ComboBoxItem Content="NVIDIA (Wave32, default)" Tag="nvidia"/>
                                <ComboBoxItem Content="AMD (Wave64 / RDNA)" Tag="amd"/>
                            </ComboBox>

                            <Label Grid.Row="1" Grid.Column="0" Content="Lazy Commit Chunk MB (UMEM_LAZY_COMMIT_MB)"/>
                            <ComboBox x:Name="CmbLazyCommitMb" Grid.Row="1" Grid.Column="1" Margin="4" IsEditable="True" ToolTip="4 MiB default keeps multi-GB boot heaps from blowing 8 GB WDDM GTT; 0 disables">
                                <ComboBoxItem Content="4 (Default)" Tag="4"/>
                                <ComboBoxItem Content="0 (Disabled)" Tag="0"/>
                                <ComboBoxItem Content="2" Tag="2"/>
                                <ComboBoxItem Content="8" Tag="8"/>
                                <ComboBoxItem Content="16" Tag="16"/>
                            </ComboBox>

                            <Label Grid.Row="2" Grid.Column="0" Content="GTT Budget Cap GB (VKB_GTT_BUDGET_GB)"/>
                            <TextBox x:Name="TxtGttBudgetGb" Grid.Row="2" Grid.Column="1" Margin="4" ToolTip="Optional cap in GB for GTT texture budget"/>

                            <Label Grid.Row="3" Grid.Column="0" Content="Lazy GPU Unbind Delay ms (UMEM_LAZY_UNBIND_MS)"/>
                            <TextBox x:Name="TxtLazyUnbindMs" Grid.Row="3" Grid.Column="1" Margin="4" ToolTip="Used when UMEM_LAZY_UNBIND is enabled (default 1000)"/>

                            <Label Grid.Row="4" Grid.Column="0" Content="Pipeline Worker Threads (VKB_PIPE_THREADS)"/>
                            <TextBox x:Name="TxtPipeThreads" Grid.Row="4" Grid.Column="1" Margin="4" ToolTip="Blank = default (3 during play)"/>

                            <Label Grid.Row="5" Grid.Column="0" Content="Command Recording Threads (VKB_REC_THREADS)"/>
                            <TextBox x:Name="TxtRecThreads" Grid.Row="5" Grid.Column="1" Margin="4" ToolTip="Blank = default; 1 = single-threaded on renderer"/>

                            <Label Grid.Row="6" Grid.Column="0" Content="Shader Loop Limit (VICTORY_SHADER_LOOP_LIMIT)"/>
                            <TextBox x:Name="TxtShaderLoopLimit" Grid.Row="6" Grid.Column="1" Margin="4" ToolTip="Default 4096"/>

                            <Label Grid.Row="7" Grid.Column="0" Content="Parallel Build Jobs (VKTORY_JOBS)"/>
                            <TextBox x:Name="TxtBuildJobs" Grid.Row="7" Grid.Column="1" Margin="4" ToolTip="Default 6 (used by Rebuild)"/>

                            <Label Grid.Row="8" Grid.Column="0" Content="Vulkan GPU Adapter (VICTORY_ADAPTER)"/>
                            <TextBox x:Name="TxtAdapter" Grid.Row="8" Grid.Column="1" Margin="4" ToolTip="Adapter index (e.g. 0) or name substring (e.g. RTX 3070); blank = first discrete GPU"/>

                            <Label Grid.Row="9" Grid.Column="0" Content="VRAM Budget Cap MB (VICTORY_VRAM_BUDGET_MB)"/>
                            <TextBox x:Name="TxtVramBudgetMb" Grid.Row="9" Grid.Column="1" Margin="4" ToolTip="Optional cap in MiB on Vulkan VRAM residency budget (min 2048; blank = driver budget)"/>

                            <Label Grid.Row="10" Grid.Column="0" Content="Min Working-Set RAM GB (VICTORY_KEEP_RAM_GB)"/>
                            <TextBox x:Name="TxtKeepRamGb" Grid.Row="10" Grid.Column="1" Margin="4" ToolTip="Pin minimum working set in GB via SetProcessWorkingSetSizeEx (blank = off)"/>

                            <Label Grid.Row="11" Grid.Column="0" Content="Shader Cache Prune Days (VICTORY_SHADER_CACHE_DAYS)"/>
                            <TextBox x:Name="TxtShaderCacheDays" Grid.Row="11" Grid.Column="1" Margin="4" ToolTip="Prune cached shaders unused for N days on startup (blank = keep all)"/>

                            <Label Grid.Row="12" Grid.Column="0" Content="Skip Shader/Pipeline Hashes (VICTORY_LEAVE_OUT)"/>
                            <TextBox x:Name="TxtLeaveOut" Grid.Row="12" Grid.Column="1" Margin="4" ToolTip="Comma-separated 16-hex shader or pipeline hashes to skip cleanly"/>
                        </Grid>

                        <CheckBox x:Name="ChkLazyUnbind" Content="Enable lazy GPU unbinds (UMEM_LAZY_UNBIND=1; performance option, off by default)" Margin="4,10,4,2"/>
                        <CheckBox x:Name="ChkKeepOldShaders" Content="Keep old shader caches across translator version bumps (VICTORY_KEEP_OLD_SHADERS=1)" Margin="4,2,4,4"/>
                    </StackPanel>
                </ScrollViewer>
            </TabItem>

            <!-- Tab 4: Run Behavior & Diagnostics -->
            <TabItem Header="Run Behavior &amp; Diagnostics">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="12">
                    <StackPanel>
                        <GroupBox Header="Run Behavior">
                            <StackPanel>
                                <CheckBox x:Name="ChkWarmStore" Content="Warm shader store before launch (uncheck = -NoStoreWarm / STORE_WARM=0)"/>
                                <CheckBox x:Name="ChkAutoPress" Content="Auto-press Enter on startup menus (uncheck = -NoAutoPress / AUTOPRESS=0)"/>
                                <CheckBox x:Name="ChkStrictHle" Content="Strict HLE mode (-Strict: disable host DLL pass-through)"/>
                                <UniformGrid Columns="2" Margin="0,4,0,2">
                                    <CheckBox x:Name="ChkAllowModded" Content="Allow modded EXE for 1440p (VICTORY_ALLOW_MODDED=1)"/>
                                    <CheckBox x:Name="ChkSkipFileCheck" Content="Skip package file check (VICTORY_SKIP_FILE_CHECK=1)"/>
                                    <CheckBox x:Name="ChkSkipArchiveCheck" Content="Skip RPF9 archive check (VICTORY_ARCHIVE_CHECK=0)"/>
                                    <CheckBox x:Name="ChkKeepTitleWatchdog" Content="Keep 30 s hang watchdog (VICTORY_TITLE_WATCHDOG=1)"/>
                                </UniformGrid>
                                <Grid Margin="0,6,0,0">
                                    <Grid.ColumnDefinitions>
                                        <ColumnDefinition Width="220"/>
                                        <ColumnDefinition Width="*"/>
                                    </Grid.ColumnDefinitions>
                                    <Grid.RowDefinitions>
                                        <RowDefinition Height="Auto"/>
                                        <RowDefinition Height="Auto"/>
                                        <RowDefinition Height="Auto"/>
                                    </Grid.RowDefinitions>

                                    <Label Grid.Row="0" Grid.Column="0" Content="Auto-Stop After Seconds (-RunSecs)"/>
                                    <TextBox x:Name="TxtRunSecs" Grid.Row="0" Grid.Column="1" Margin="4" ToolTip="0 = run until closed"/>

                                    <Label Grid.Row="1" Grid.Column="0" Content="Unimplemented Imports (-Unimplemented)"/>
                                    <ComboBox x:Name="CmbUnimplemented" Grid.Row="1" Grid.Column="1" Margin="4">
                                        <ComboBoxItem Content="trap (default)" Tag="trap"/>
                                        <ComboBoxItem Content="zero" Tag="zero"/>
                                    </ComboBox>

                                    <Label Grid.Row="2" Grid.Column="0" Content="Extra Title Arguments (-TitleArgs)"/>
                                    <TextBox x:Name="TxtTitleArgs" Grid.Row="2" Grid.Column="1" Margin="4" ToolTip="Space-separated arguments passed after '--' (quote args containing spaces)"/>
                                </Grid>
                            </StackPanel>
                        </GroupBox>

                        <GroupBox Header="Diagnostics &amp; Debug Toggles">
                            <StackPanel>
                                <UniformGrid Columns="2">
                                    <CheckBox x:Name="ChkVkbStats" Content="Collect stats (VKB_STATS; default on)"/>
                                    <CheckBox x:Name="ChkVkbStrict" Content="Abort on rule-32 errors (VKB_STRICT=1)"/>
                                    <CheckBox x:Name="ChkUmemStrict" Content="Strict sparse unbinds (UMEM_STRICT=1)"/>
                                    <CheckBox x:Name="ChkVkbSyncOps" Content="Submit and wait per GPU op (VKB_SYNC_OPS=1)"/>
                                    <CheckBox x:Name="ChkVkbSync" Content="Global barrier mode (VKB_SYNC=1)"/>
                                    <CheckBox x:Name="ChkVkbNoPipeCache" Content="Disable Vulkan pipeline cache (VKB_NO_PIPELINE_CACHE=1)"/>
                                    <CheckBox x:Name="ChkVkbLat" Content="Latency trace (VKB_LAT=1)"/>
                                    <CheckBox x:Name="ChkUmemMemreport" Content="Memory report by owner (UMEM_MEMREPORT=1)"/>
                                    <CheckBox x:Name="ChkVkbDebugUtils" Content="Vulkan debug labels &amp; object names (VKB_DEBUG_UTILS=1 / -DebugUtils)"/>
                                </UniformGrid>
                                <Grid Margin="0,6,0,0">
                                    <Grid.ColumnDefinitions>
                                        <ColumnDefinition Width="220"/>
                                        <ColumnDefinition Width="*"/>
                                    </Grid.ColumnDefinitions>
                                    <Grid.RowDefinitions>
                                        <RowDefinition Height="Auto"/>
                                        <RowDefinition Height="Auto"/>
                                        <RowDefinition Height="Auto"/>
                                    </Grid.RowDefinitions>
                                    <Label Grid.Row="0" Grid.Column="0" Content="Rust Log Filter (RUST_LOG)"/>
                                    <ComboBox x:Name="CmbRustLog" Grid.Row="0" Grid.Column="1" Margin="4" IsEditable="True">
                                        <ComboBoxItem Content="(Default — info)" Tag=""/>
                                        <ComboBoxItem Content="info" Tag="info"/>
                                        <ComboBoxItem Content="debug" Tag="debug"/>
                                        <ComboBoxItem Content="warn" Tag="warn"/>
                                        <ComboBoxItem Content="error" Tag="error"/>
                                    </ComboBox>
                                    <Label Grid.Row="1" Grid.Column="0" Content="Vulkan Validation (-Validate)"/>
                                    <ComboBox x:Name="CmbVkValidate" Grid.Row="1" Grid.Column="1" Margin="4">
                                        <ComboBoxItem Content="Off (default)" Tag=""/>
                                        <ComboBoxItem Content="Standard (vk-validation.log + labels)" Tag="standard"/>
                                        <ComboBoxItem Content="Synchronization (hazards + barriers)" Tag="sync"/>
                                    </ComboBox>
                                    <Label Grid.Row="2" Grid.Column="0" Content="External Capture / Profiler"/>
                                    <ComboBox x:Name="CmbCaptureTool" Grid.Row="2" Grid.Column="1" Margin="4">
                                        <ComboBoxItem Content="None (default)" Tag=""/>
                                        <ComboBoxItem Content="RenderDoc (F9 mark captures frame)" Tag="renderdoc"/>
                                        <ComboBoxItem Content="Nsight Graphics (F11 Graphics Capture)" Tag="nsight"/>
                                        <ComboBoxItem Content="Nsight Systems (profile.nsys-rep + stats)" Tag="nsys"/>
                                    </ComboBox>
                                </Grid>
                            </StackPanel>
                        </GroupBox>

                        <GroupBox Header="Extra Environment Variables (KEY=VALUE per line, # comments ignored)">
                            <TextBox x:Name="TxtExtraEnv" AcceptsReturn="True" TextWrapping="NoWrap" FontFamily="Consolas"
                                     Height="74" VerticalContentAlignment="Top" VerticalScrollBarVisibility="Auto"/>
                        </GroupBox>
                    </StackPanel>
                </ScrollViewer>
            </TabItem>
        </TabControl>

        <!-- Output Log -->
        <GroupBox Grid.Row="2" Header="Live Output" Margin="0,8,0,8" Padding="6">
            <DockPanel>
                <StackPanel x:Name="PanelWarmProgress" DockPanel.Dock="Top" Margin="0,0,0,6" Visibility="Collapsed">
                    <TextBlock x:Name="TxtWarmProgress" Text="" Foreground="#67E8F9" FontSize="11.5" Margin="0,0,0,3"/>
                    <ProgressBar x:Name="PbWarm" Height="8" Minimum="0" Maximum="100" Value="0" Background="#0F172A" Foreground="#22D3EE" BorderBrush="#334155"/>
                </StackPanel>
                <Button x:Name="BtnClearLog" DockPanel.Dock="Right" Content="Clear Log" VerticalAlignment="Top" Margin="6,0,0,0"/>
                <TextBox x:Name="TxtOutput" IsReadOnly="True" AcceptsReturn="True" TextWrapping="NoWrap"
                         VerticalScrollBarVisibility="Auto" HorizontalScrollBarVisibility="Auto"
                         FontFamily="Consolas" FontSize="12" Background="#070C16" BorderThickness="0" VerticalContentAlignment="Top"/>
            </DockPanel>
        </GroupBox>

        <!-- Action Bar -->
        <DockPanel Grid.Row="3" LastChildFill="False">
            <StackPanel DockPanel.Dock="Left" Orientation="Horizontal">
                <Button x:Name="BtnLaunch" Content="Launch Game" Background="#16A34A" BorderBrush="#22C55E" FontWeight="Bold" Margin="0,0,6,0"/>
                <Button x:Name="BtnStop" Content="Stop" Background="#991B1B" BorderBrush="#DC2626" IsEnabled="False" Margin="0,0,6,0"/>
                <Button x:Name="BtnWarm" Content="Warm Shaders" Margin="0,0,6,0"/>
                <Button x:Name="BtnPreload" Content="Precompile All" ToolTip="Scan title shaders and precompile with a progress window" Margin="0,0,6,0"/>
                <Button x:Name="BtnBuild" Content="Rebuild" Margin="0,0,6,0"/>
                <Button x:Name="BtnOpenRun" Content="Open Latest Run" Margin="0,0,6,0"/>
            </StackPanel>
            <StackPanel DockPanel.Dock="Right" Orientation="Horizontal">
                <Button x:Name="BtnSave" Content="Save Settings" Margin="0,0,6,0"/>
                <Button x:Name="BtnLoadLocal" Content="Load vktory.local.ps1" Margin="0,0,6,0"/>
                <Button x:Name="BtnExportLocal" Content="Export vktory.local.ps1" Margin="0,0,6,0"/>
                <Button x:Name="BtnReset" Content="Reset"/>
            </StackPanel>
        </DockPanel>
    </Grid>
</Window>
"@

function New-LauncherUi {
    $reader = [System.Xml.XmlReader]::Create((New-Object System.IO.StringReader $WindowXaml))
    $win = [System.Windows.Markup.XamlReader]::Load($reader)
    $names = @(
        "TxtPrereqSummary", "StatusPill", "TxtStatus", "TxtConfigSource", "MainTabs",
        "TxtGameDir", "BtnBrowseGameDir", "TxtTitleExe", "BtnBrowseTitleExe",
        "TxtBcpackTables", "BtnBrowseBcpack", "TxtBinDir", "BtnBrowseBinDir",
        "TxtDataDir", "BtnBrowseDataDir", "TxtRunsDir", "BtnBrowseRunsDir",
        "TxtDxilProbe", "BtnBrowseDxilProbe", "TxtShaderStore", "BtnBrowseShaderStore", "TxtVictoryHome", "BtnBrowseVictoryHome",
        "BtnRefreshPrereqs", "TxtPrereqs",
        "CmbConsole", "CmbRenderPatch", "CmbRayTracing", "CmbDlss", "CmbSharpen", "CmbBackend", "TxtDarnerPath", "BorderSeriesSWarning", "TxtSeriesSWarning",
        "CmbDisplayMode", "CmbWindowDisplay", "CmbNativeSize", "CmbFrameInterval", "CmbFrameIntervalDraws", "TxtGamertag", "TxtDspGain", "ChkNativeWide", "ChkShaderOverlay",
        "CmbControls", "CmbMenuPad", "CmbSkipBink", "ChkMnk", "ChkNativeMouse", "ChkMenuMouse", "ChkVehicleAutoCenter", "ChkDualsense", "ChkFullscreenBars",
        "CmbHostGpu", "CmbLazyCommitMb", "TxtGttBudgetGb", "TxtLazyUnbindMs",
        "TxtPipeThreads", "TxtRecThreads", "TxtShaderLoopLimit", "TxtBuildJobs",
        "TxtAdapter", "TxtVramBudgetMb", "TxtKeepRamGb", "TxtShaderCacheDays", "TxtLeaveOut", "ChkLazyUnbind", "ChkKeepOldShaders",
        "ChkWarmStore", "ChkAutoPress", "ChkStrictHle", "ChkAllowModded", "ChkSkipFileCheck", "ChkSkipArchiveCheck", "ChkKeepTitleWatchdog", "TxtRunSecs", "CmbUnimplemented", "TxtTitleArgs",
        "ChkVkbStats", "ChkVkbStrict", "ChkUmemStrict", "ChkVkbSyncOps", "ChkVkbSync",
        "ChkVkbNoPipeCache", "ChkVkbLat", "ChkUmemMemreport", "ChkVkbDebugUtils", "CmbRustLog", "CmbVkValidate", "CmbCaptureTool", "TxtExtraEnv",
        "PanelWarmProgress", "TxtWarmProgress", "PbWarm", "BtnClearLog", "TxtOutput",
        "BtnLaunch", "BtnStop", "BtnWarm", "BtnPreload", "BtnBuild", "BtnOpenRun",
        "BtnSave", "BtnLoadLocal", "BtnExportLocal", "BtnReset"
    )
    $ctrl = @{}
    foreach ($n in $names) {
        $el = $win.FindName($n)
        if ($null -eq $el) { throw "Missing XAML control '$n'" }
        $ctrl[$n] = $el
    }
    return [ordered]@{ Window = $win; Controls = $ctrl }
}

function Set-ComboValue($combo, [string]$val) {
    $v = if ($null -eq $val) { "" } else { $val }
    foreach ($item in $combo.Items) {
        if ($item -is [System.Windows.Controls.ComboBoxItem] -and [string]$item.Tag -eq $v) {
            $combo.SelectedItem = $item
            return
        }
    }
    if ($combo.IsEditable) {
        $combo.SelectedItem = $null
        $combo.Text = $v
    } elseif ($combo.Items.Count -gt 0) {
        $combo.SelectedIndex = 0
    }
}

function Get-ComboValue($combo) {
    if (-not $combo.IsEditable) {
        $sel = $combo.SelectedItem
        if ($sel -is [System.Windows.Controls.ComboBoxItem]) {
            return [string]$sel.Tag
        }
        return ""
    }
    $txt = if ($null -eq $combo.Text) { "" } else { $combo.Text.Trim() }
    $sel = $combo.SelectedItem
    if ($sel -is [System.Windows.Controls.ComboBoxItem] -and $txt -eq ([string]$sel.Content).Trim()) {
        return [string]$sel.Tag
    }
    return $txt
}

function Set-UiFromSettings($ctrl, [System.Collections.IDictionary]$s) {
    $ctrl.TxtGameDir.Text          = [string]$s.GameDir
    $ctrl.TxtTitleExe.Text         = [string]$s.TitleExe
    $ctrl.TxtBcpackTables.Text     = [string]$s.BcpackTables
    $ctrl.TxtBinDir.Text           = [string]$s.BinDir
    $ctrl.TxtDataDir.Text          = [string]$s.DataDir
    $ctrl.TxtRunsDir.Text          = [string]$s.RunsDir
    $ctrl.TxtDxilProbe.Text           = [string]$s.DxilProbe
    $ctrl.TxtShaderStore.Text         = [string]$s.ShaderStore
    $ctrl.TxtVictoryHome.Text         = [string]$s.VictoryHome

    Set-ComboValue $ctrl.CmbConsole $s.Console
    Set-ComboValue $ctrl.CmbRenderPatch $s.RenderPatch
    Set-ComboValue $ctrl.CmbRayTracing $(if ($s.RayTracing -eq "off") { "off" } else { "on" })
    Set-ComboValue $ctrl.CmbDlss $(if ($s.Dlss) { $s.Dlss } else { "off" })
    Set-ComboValue $ctrl.CmbSharpen $(if ($s.Sharpen) { $s.Sharpen } else { "0" })
    Set-ComboValue $ctrl.CmbBackend $(if ($s.Backend) { $s.Backend } else { "vulkan" })
    $ctrl.TxtDarnerPath.Text          = [string]$s.DarnerPath
    Set-ComboValue $ctrl.CmbDisplayMode $s.DisplayMode
    Set-ComboValue $ctrl.CmbWindowDisplay $s.WindowDisplay
    Set-ComboValue $ctrl.CmbNativeSize $s.NativeSize
    $ctrl.ChkNativeWide.IsChecked     = [bool]$s.NativeWide
    Set-ComboValue $ctrl.CmbFrameInterval $s.FrameIntervalMs
    Set-ComboValue $ctrl.CmbFrameIntervalDraws $s.FrameIntervalDraws
    $ctrl.ChkShaderOverlay.IsChecked  = [bool]$s.ShaderOverlay
    Set-ComboValue $ctrl.CmbControls $s.Controls
    Set-ComboValue $ctrl.CmbMenuPad $s.MenuPad
    Set-ComboValue $ctrl.CmbSkipBink $s.SkipBink
    $ctrl.ChkMnk.IsChecked               = [bool]$s.Mnk
    $ctrl.ChkNativeMouse.IsChecked       = [bool]$s.NativeMouse
    $ctrl.ChkMenuMouse.IsChecked         = [bool]$s.MenuMouse
    $ctrl.ChkVehicleAutoCenter.IsChecked = [bool]$s.VehicleAutoCenter
    $ctrl.ChkDualsense.IsChecked         = [bool]$s.Dualsense
    $ctrl.ChkFullscreenBars.IsChecked    = [bool]$s.FullscreenBars
    $ctrl.TxtGamertag.Text            = [string]$s.Gamertag
    $ctrl.TxtDspGain.Text             = [string]$s.DspGain

    Set-ComboValue $ctrl.CmbHostGpu $s.HostGpu
    $ctrl.TxtAdapter.Text             = [string]$s.Adapter
    Set-ComboValue $ctrl.CmbLazyCommitMb $s.LazyCommitMb
    $ctrl.TxtGttBudgetGb.Text         = [string]$s.GttBudgetGb
    $ctrl.TxtVramBudgetMb.Text        = [string]$s.VramBudgetMb
    $ctrl.TxtKeepRamGb.Text           = [string]$s.KeepRamGb
    $ctrl.ChkLazyUnbind.IsChecked     = [bool]$s.LazyUnbind
    $ctrl.TxtLazyUnbindMs.Text        = [string]$s.LazyUnbindMs
    $ctrl.TxtPipeThreads.Text         = [string]$s.PipeThreads
    $ctrl.TxtRecThreads.Text          = [string]$s.RecThreads
    $ctrl.TxtShaderLoopLimit.Text     = [string]$s.ShaderLoopLimit
    $ctrl.TxtShaderCacheDays.Text     = [string]$s.ShaderCacheDays
    $ctrl.TxtLeaveOut.Text            = [string]$s.LeaveOut
    $ctrl.ChkKeepOldShaders.IsChecked = [bool]$s.KeepOldShaders
    $ctrl.TxtBuildJobs.Text           = [string]$s.BuildJobs

    $ctrl.ChkWarmStore.IsChecked         = [bool]$s.WarmStore
    $ctrl.ChkAutoPress.IsChecked         = [bool]$s.AutoPress
    $ctrl.ChkStrictHle.IsChecked         = [bool]$s.StrictHle
    $ctrl.ChkAllowModded.IsChecked       = [bool]$s.AllowModded
    $ctrl.ChkSkipFileCheck.IsChecked     = [bool]$s.SkipFileCheck
    $ctrl.ChkSkipArchiveCheck.IsChecked  = [bool]$s.SkipArchiveCheck
    $ctrl.ChkKeepTitleWatchdog.IsChecked = [bool]$s.KeepTitleWatchdog
    $ctrl.TxtRunSecs.Text                = [string]$s.RunSecs
    Set-ComboValue $ctrl.CmbUnimplemented $s.Unimplemented
    $ctrl.TxtTitleArgs.Text              = [string]$s.TitleArgs
    $ctrl.ChkVkbStats.IsChecked          = [bool]$s.VkbStats
    $ctrl.ChkVkbStrict.IsChecked         = [bool]$s.VkbStrict
    $ctrl.ChkUmemStrict.IsChecked        = [bool]$s.UmemStrict
    $ctrl.ChkVkbSyncOps.IsChecked        = [bool]$s.VkbSyncOps
    $ctrl.ChkVkbSync.IsChecked           = [bool]$s.VkbSync
    $ctrl.ChkVkbNoPipeCache.IsChecked    = [bool]$s.VkbNoPipelineCache
    $ctrl.ChkVkbLat.IsChecked            = [bool]$s.VkbLat
    $ctrl.ChkUmemMemreport.IsChecked     = [bool]$s.UmemMemreport
    $ctrl.ChkVkbDebugUtils.IsChecked     = [bool]$s.VkbDebugUtils
    Set-ComboValue $ctrl.CmbRustLog $s.RustLog
    Set-ComboValue $ctrl.CmbVkValidate $s.VkValidate
    Set-ComboValue $ctrl.CmbCaptureTool $s.CaptureTool
    $ctrl.TxtExtraEnv.Text               = [string]$s.ExtraEnv
}

function Get-SettingsFromUi($ctrl) {
    return [ordered]@{
        GameDir            = $ctrl.TxtGameDir.Text.Trim()
        TitleExe           = $ctrl.TxtTitleExe.Text.Trim()
        BcpackTables       = $ctrl.TxtBcpackTables.Text.Trim()
        BinDir             = $ctrl.TxtBinDir.Text.Trim()
        DataDir            = $ctrl.TxtDataDir.Text.Trim()
        RunsDir            = $ctrl.TxtRunsDir.Text.Trim()
        DxilProbe          = $ctrl.TxtDxilProbe.Text.Trim()
        ShaderStore        = $ctrl.TxtShaderStore.Text.Trim()
        VictoryHome        = $ctrl.TxtVictoryHome.Text.Trim()
        Console            = (Get-ComboValue $ctrl.CmbConsole)
        RenderPatch        = (Get-ComboValue $ctrl.CmbRenderPatch)
        RayTracing         = (Get-ComboValue $ctrl.CmbRayTracing)
        Dlss               = (Get-ComboValue $ctrl.CmbDlss)
        Sharpen            = (Get-ComboValue $ctrl.CmbSharpen)
        Backend            = (Get-ComboValue $ctrl.CmbBackend)
        DarnerPath         = $ctrl.TxtDarnerPath.Text.Trim()
        DisplayMode        = (Get-ComboValue $ctrl.CmbDisplayMode)
        WindowDisplay      = (Get-ComboValue $ctrl.CmbWindowDisplay)
        NativeSize         = (Get-ComboValue $ctrl.CmbNativeSize)
        NativeWide         = [bool]$ctrl.ChkNativeWide.IsChecked
        FrameIntervalMs    = (Get-ComboValue $ctrl.CmbFrameInterval)
        FrameIntervalDraws = (Get-ComboValue $ctrl.CmbFrameIntervalDraws)
        ShaderOverlay      = [bool]$ctrl.ChkShaderOverlay.IsChecked
        Controls           = (Get-ComboValue $ctrl.CmbControls)
        MenuPad            = (Get-ComboValue $ctrl.CmbMenuPad)
        SkipBink           = (Get-ComboValue $ctrl.CmbSkipBink)
        Mnk                = [bool]$ctrl.ChkMnk.IsChecked
        NativeMouse        = [bool]$ctrl.ChkNativeMouse.IsChecked
        MenuMouse          = [bool]$ctrl.ChkMenuMouse.IsChecked
        VehicleAutoCenter  = [bool]$ctrl.ChkVehicleAutoCenter.IsChecked
        Dualsense          = [bool]$ctrl.ChkDualsense.IsChecked
        FullscreenBars     = [bool]$ctrl.ChkFullscreenBars.IsChecked
        Gamertag           = $ctrl.TxtGamertag.Text.Trim()
        DspGain            = $ctrl.TxtDspGain.Text.Trim()
        HostGpu            = (Get-ComboValue $ctrl.CmbHostGpu)
        Adapter            = $ctrl.TxtAdapter.Text.Trim()
        LazyCommitMb       = (Get-ComboValue $ctrl.CmbLazyCommitMb)
        GttBudgetGb        = $ctrl.TxtGttBudgetGb.Text.Trim()
        VramBudgetMb       = $ctrl.TxtVramBudgetMb.Text.Trim()
        KeepRamGb          = $ctrl.TxtKeepRamGb.Text.Trim()
        LazyUnbind         = [bool]$ctrl.ChkLazyUnbind.IsChecked
        LazyUnbindMs       = $ctrl.TxtLazyUnbindMs.Text.Trim()
        PipeThreads        = $ctrl.TxtPipeThreads.Text.Trim()
        RecThreads         = $ctrl.TxtRecThreads.Text.Trim()
        ShaderLoopLimit    = $ctrl.TxtShaderLoopLimit.Text.Trim()
        ShaderCacheDays    = $ctrl.TxtShaderCacheDays.Text.Trim()
        LeaveOut           = $ctrl.TxtLeaveOut.Text.Trim()
        KeepOldShaders     = [bool]$ctrl.ChkKeepOldShaders.IsChecked
        BuildJobs          = $ctrl.TxtBuildJobs.Text.Trim()
        WarmStore          = [bool]$ctrl.ChkWarmStore.IsChecked
        AutoPress          = [bool]$ctrl.ChkAutoPress.IsChecked
        StrictHle          = [bool]$ctrl.ChkStrictHle.IsChecked
        AllowModded        = [bool]$ctrl.ChkAllowModded.IsChecked
        SkipFileCheck      = [bool]$ctrl.ChkSkipFileCheck.IsChecked
        SkipArchiveCheck   = [bool]$ctrl.ChkSkipArchiveCheck.IsChecked
        KeepTitleWatchdog  = [bool]$ctrl.ChkKeepTitleWatchdog.IsChecked
        RunSecs            = $ctrl.TxtRunSecs.Text.Trim()
        Unimplemented      = (Get-ComboValue $ctrl.CmbUnimplemented)
        TitleArgs          = $ctrl.TxtTitleArgs.Text.Trim()
        VkbStats           = [bool]$ctrl.ChkVkbStats.IsChecked
        VkbStrict          = [bool]$ctrl.ChkVkbStrict.IsChecked
        UmemStrict         = [bool]$ctrl.ChkUmemStrict.IsChecked
        VkbSyncOps         = [bool]$ctrl.ChkVkbSyncOps.IsChecked
        VkbSync            = [bool]$ctrl.ChkVkbSync.IsChecked
        VkbNoPipelineCache = [bool]$ctrl.ChkVkbNoPipeCache.IsChecked
        VkbLat             = [bool]$ctrl.ChkVkbLat.IsChecked
        UmemMemreport      = [bool]$ctrl.ChkUmemMemreport.IsChecked
        VkbDebugUtils      = [bool]$ctrl.ChkVkbDebugUtils.IsChecked
        VkValidate         = (Get-ComboValue $ctrl.CmbVkValidate)
        CaptureTool        = (Get-ComboValue $ctrl.CmbCaptureTool)
        RustLog            = (Get-ComboValue $ctrl.CmbRustLog)
        ExtraEnv           = $ctrl.TxtExtraEnv.Text
    }
}

function Invoke-SelfTest {
    $ui = New-LauncherUi
    $ctrl = $ui.Controls

    $local = Find-LocalConfPath
    $init = Load-InitialSettings
    Set-UiFromSettings $ctrl $init
    $roundUi = Get-SettingsFromUi $ctrl
    if ($roundUi.Console -notin @("series-x", "series-s")) { throw "Invalid initial Console value" }

    # Prereq check executes cleanly without error.
    $prereqs = Get-PrereqStatus $roundUi
    if ($prereqs.Count -ne 7) { throw "Expected 7 prerequisite entries" }

    # Case 1: Series X + render-1080p + 60 FPS + overlay off + no auto-press
    $s1 = Get-DefaultSettings
    $s1.GameDir         = "K:\Games\THEGAME\Game"
    $s1.TitleExe        = "game_scarlett_master.exe"
    $s1.Console         = "series-x"
    $s1.RenderPatch     = "render-1080p"
    $s1.FrameIntervalMs = "16.667"
    $s1.ShaderOverlay   = $false
    $s1.AutoPress       = $false
    $spec1 = Build-LaunchSpec $s1
    if ($spec1.Errors.Count -ne 0) { throw "Case 1 unexpected errors: $($spec1.Errors -join '; ')" }
    if ($spec1.EnvSet["VICTORY_RENDER_1080P"] -ne "1") { throw "Case 1 missing VICTORY_RENDER_1080P=1" }
    if ($spec1.EnvSet["VICTORY_FRAME_INTERVAL_MS"] -ne "16.667") { throw "Case 1 missing frame interval" }
    if ($spec1.EnvSet["VKB_SHADER_OVERLAY"] -ne "0") { throw "Case 1 missing VKB_SHADER_OVERLAY=0" }
    if ($spec1.EnvSet["AUTOPRESS"] -ne "0") { throw "Case 1 missing AUTOPRESS=0" }
    if ($spec1.CommandPreview -notmatch '-NoLocalConfig' -or $spec1.CommandPreview -notmatch '-NoAutoPress') {
        throw "Case 1 command preview missing expected flags: $($spec1.CommandPreview)"
    }

    # Case 2: Series S + default + UMEM_LAZY_UNBIND=1 + custom env var (and verify Series S + 1440p rejection)
    $s2 = Get-DefaultSettings
    $s2.GameDir     = "K:\Games\THEGAME\Game"
    $s2.TitleExe    = "game_scarlett_master.exe"
    $s2.Console     = "series-s"
    $s2.RenderPatch = "default"
    $s2.RayTracing  = "off"
    $s2.LazyUnbind  = $true
    $s2.ExtraEnv    = "# comment`nVICTORY_TEST_CUSTOM=hello=world"
    $s2.TitleArgs   = "--flag `"with space`""
    $spec2 = Build-LaunchSpec $s2
    if ($spec2.Errors.Count -ne 0) { throw "Case 2 unexpected errors: $($spec2.Errors -join '; ')" }
    if ($spec2.EnvSet["VKTORY_CONSOLE"] -ne "series-s") { throw "Case 2 missing series-s" }
    if ($spec2.EnvSet["VICTORY_MENU_RT"] -ne "off" -or $spec2.EnvSet["VKB_RT_OFF"] -ne "1" -or $spec2.EnvSet["VICTORY_BVH_MISS"] -ne "1") {
        throw "Case 2 missing RT off env vars"
    }
    if ($spec2.CommandPreview -notmatch "-RayTracing 'off'") {
        throw "Case 2 missing -RayTracing 'off': $($spec2.CommandPreview)"
    }
    if ($spec2.EnvSet["UMEM_LAZY_UNBIND"] -ne "1") { throw "Case 2 missing UMEM_LAZY_UNBIND=1" }
    if ($spec2.EnvSet["VICTORY_TEST_CUSTOM"] -ne "hello=world") { throw "Case 2 missing custom env var" }
    if ($spec2.EnvSet.ContainsKey("VICTORY_RENDER_1080P") -or $spec2.EnvSet.ContainsKey("VICTORY_NATIVE_1440P")) {
        throw "Case 2 should not set 1440p vars"
    }
    if ($spec2.CommandPreview -notmatch "-TitleArgs @\('--flag', 'with space'\)") {
        throw "Case 2 TitleArgs mismatch: $($spec2.CommandPreview)"
    }

    # Case 3: Phase 4 knobs round-trip through UI and Build-LaunchSpec
    $s3 = Get-DefaultSettings
    $s3.VictoryHome        = "D:\vktory-home"
    $s3.NativeSize         = "3440x1440"
    $s3.NativeWide         = $true
    $s3.FrameIntervalDraws = "500"
    $s3.Adapter            = "RTX 3070"
    $s3.VramBudgetMb       = "7168"
    $s3.KeepRamGb          = "12"
    $s3.ShaderCacheDays    = "14"
    $s3.LeaveOut           = "02384a60fda6f2d0"
    $s3.KeepOldShaders     = $true
    $s3.AllowModded        = $true
    $s3.SkipFileCheck      = $true
    $s3.SkipArchiveCheck   = $true
    $s3.KeepTitleWatchdog  = $true
    $s3.Dlss               = "quality"
    $s3.Sharpen            = "40"
    Set-UiFromSettings $ctrl $s3
    $rt3 = Get-SettingsFromUi $ctrl
    $spec3 = Build-LaunchSpec $rt3
    if ($spec3.EnvSet["VICTORY_DLSS"] -ne "1" -or $spec3.EnvSet["VICTORY_DLSS_MODE"] -ne "quality" -or $spec3.EnvSet["VICTORY_SHARPEN"] -ne "40") {
        throw "Case 3 missing DLSS/Sharpen env vars"
    }
    $s3d = Get-DefaultSettings
    $s3d.GameDir = "K:\Games\THEGAME\Game"
    $s3d.TitleExe = "game_scarlett_master.exe"
    $s3d.Backend = "darner-d3d12"
    $s3d.DarnerPath = "F:\darner"
    $spec3d = Build-LaunchSpec $s3d
    if ($spec3d.CommandPreview -notmatch 'darner') {
        throw "Case 3d missing darner command: $($spec3d.CommandPreview)"
    }
    if ($spec3.EnvSet["VICTORY_HOME"] -ne "D:\vktory-home") { throw "Case 3 VICTORY_HOME mismatch" }
    if ($spec3.EnvSet["VICTORY_ADAPTER"] -ne "RTX 3070") { throw "Case 3 VICTORY_ADAPTER mismatch" }
    if ($spec3.EnvSet["VICTORY_VRAM_BUDGET_MB"] -ne "7168") { throw "Case 3 VICTORY_VRAM_BUDGET_MB mismatch" }
    if ($spec3.EnvSet["VICTORY_FRAME_INTERVAL_DRAWS"] -ne "500") { throw "Case 3 VICTORY_FRAME_INTERVAL_DRAWS mismatch" }
    if ($spec3.EnvSet["VICTORY_NATIVE_SIZE"] -ne "3440x1440" -or $spec3.EnvSet["VICTORY_NATIVE_WIDE"] -ne "1") { throw "Case 3 native size mismatch" }
    if ($spec3.EnvSet["VICTORY_ARCHIVE_CHECK"] -ne "0" -or $spec3.EnvSet["VICTORY_SKIP_FILE_CHECK"] -ne "1") { throw "Case 3 preflight flag mismatch" }
    if ($spec3.EnvSet["VICTORY_KEEP_RAM_GB"] -ne "12" -or $spec3.EnvSet["VICTORY_SHADER_CACHE_DAYS"] -ne "14") { throw "Case 3 memory/cache mismatch" }
    if ($spec3.EnvSet["VICTORY_KEEP_OLD_SHADERS"] -ne "1" -or $spec3.EnvSet["VICTORY_ALLOW_MODDED"] -ne "1" -or $spec3.EnvSet["VICTORY_TITLE_WATCHDOG"] -ne "1") { throw "Case 3 toggle mismatch" }

    # Case 4: Phase 2 comfort knobs round-trip cleanly
    $s4 = Get-DefaultSettings
    $s4.GameDir           = "K:\Games\THEGAME\Game"
    $s4.TitleExe          = "game_scarlett_master.exe"
    $s4.Controls          = "keyboard"
    $s4.MenuPad           = "1"
    $s4.SkipBink          = "all"
    $s4.Mnk               = $true
    $s4.NativeMouse       = $false
    $s4.MenuMouse         = $false
    $s4.VehicleAutoCenter = $true
    $s4.Dualsense         = $true
    $s4.FullscreenBars    = $false
    Set-UiFromSettings $ctrl $s4
    $rt4 = Get-SettingsFromUi $ctrl
    $spec4 = Build-LaunchSpec $rt4
    if ($spec4.EnvSet["VICTORY_CONTROLS"] -ne "keyboard" -or $spec4.EnvSet["VICTORY_MENU_PAD"] -ne "1" -or $spec4.EnvSet["VICTORY_SKIP_BINK"] -ne "all") {
        throw "Case 4 Phase 2 combo mismatch"
    }
    if ($spec4.EnvSet["VICTORY_MNK"] -ne "1" -or $spec4.EnvSet["VICTORY_DUALSENSE"] -ne "1" -or $spec4.EnvSet["VICTORY_VEHICLE_AUTO_CENTER"] -ne "1") {
        throw "Case 4 Phase 2 opt-in toggle mismatch"
    }
    if ($spec4.EnvSet["VICTORY_NATIVE_MOUSE"] -ne "0" -or $spec4.EnvSet["VICTORY_MENU_MOUSE"] -ne "0" -or $spec4.EnvSet["VICTORY_FULLSCREEN_BARS"] -ne "0") {
        throw "Case 4 Phase 2 opt-out toggle mismatch"
    }

    # Case 5: Vulkan debug_utils, validation, and external capture/profiler switches round-trip
    $s5 = Get-DefaultSettings
    $s5.GameDir       = "K:\Games\THEGAME\Game"
    $s5.TitleExe      = "game_scarlett_master.exe"
    $s5.VkbDebugUtils = $true
    $s5.VkValidate    = "sync"
    $s5.CaptureTool   = "nsys"
    Set-UiFromSettings $ctrl $s5
    $rt5 = Get-SettingsFromUi $ctrl
    $spec5 = Build-LaunchSpec $rt5
    if ($spec5.Errors.Count -ne 0) { throw "Case 5 unexpected errors: $($spec5.Errors -join '; ')" }
    if ($spec5.EnvSet["VKB_DEBUG_UTILS"] -ne "1") { throw "Case 5 missing VKB_DEBUG_UTILS=1" }
    if ($spec5.CommandPreview -notmatch '-DebugUtils' -or $spec5.CommandPreview -notmatch "-Validate 'sync'" -or $spec5.CommandPreview -notmatch '-Nsys') {
        throw "Case 5 command preview mismatch: $($spec5.CommandPreview)"
    }
    foreach ($toolFlag in @(@("renderdoc", "-RenderDoc"), @("nsight", "-Nsight"))) {
        $s5.CaptureTool = $toolFlag[0]
        $spTool = Build-LaunchSpec $s5
        if ($spTool.CommandPreview -notmatch [regex]::Escape($toolFlag[1])) {
            throw "Case 5 $($toolFlag[0]) missing $($toolFlag[1]): $($spTool.CommandPreview)"
        }
    }
    Set-UiFromSettings $ctrl $init

    $sBad = Get-DefaultSettings
    $sBad.Console = "series-s"
    $sBad.RenderPatch = "render-1080p"
    $specBad = Build-LaunchSpec $sBad
    if ($specBad.Errors.Count -eq 0) { throw "Expected Series S + 1440p validation error" }

    # JSON save/load round-trip in temp file
    $tmpJson = Join-Path ([System.IO.Path]::GetTempPath()) ("vktory-launcher-test-" + [Guid]::NewGuid().ToString("N") + ".json")
    try {
        Save-SettingsJson $s2 $tmpJson
        $loaded = Load-SettingsJson $tmpJson (Get-DefaultSettings)
        if ($loaded.Console -ne "series-s" -or -not [bool]$loaded.LazyUnbind -or $loaded.ExtraEnv -ne $s2.ExtraEnv) {
            throw "JSON round-trip mismatch"
        }
    } finally {
        if (Test-Path $tmpJson) { Remove-Item -Force $tmpJson }
    }

    # Verify ProcRunner runs a real child process and captures stdout
    $runner = New-Object VktoryLauncher.ProcRunner
    $runner.Start("cmd.exe", "/c echo ok", $RootDir, @{ "VKTORY_SELFTEST_VAR" = "1" }, @())
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($runner.IsRunning -and $sw.ElapsedMilliseconds -lt 5000) {
        Start-Sleep -Milliseconds 20
    }
    if ($runner.ExitCode -ne 0) { throw "ProcRunner cmd exit code was $($runner.ExitCode)" }
    $lines = $runner.DrainLines()
    if (($lines -join "`n").Trim() -ne "ok") { throw "ProcRunner output mismatch: $($lines -join '|')" }

    Write-Host "SELF-TEST PASS (localConf=$(if ($local) { $local } else { 'none' }))"
}

if ($SelfTest) {
    Invoke-SelfTest
    exit 0
}

$ui = New-LauncherUi
$win = $ui.Window
$ctrl = $ui.Controls
$runner = New-Object VktoryLauncher.ProcRunner
$script:ActiveMode = "Idle"

$appendLog = {
    param([string]$text)
    if ($null -eq $text) { return }
    $ctrl.TxtOutput.AppendText($text + [Environment]::NewLine)
    $ctrl.TxtOutput.ScrollToEnd()
}

$setStatus = {
    param([string]$state, [string]$bg, [string]$border, [string]$fg)
    $ctrl.TxtStatus.Text = $state
    $ctrl.StatusPill.Background = $bg
    $ctrl.StatusPill.BorderBrush = $border
    $ctrl.TxtStatus.Foreground = $fg
}

$syncControlsState = {
    $busy = $runner.IsRunning
    $ctrl.BtnLaunch.IsEnabled  = (-not $busy)
    $ctrl.BtnWarm.IsEnabled    = (-not $busy)
    $ctrl.BtnPreload.IsEnabled = (-not $busy)
    $ctrl.BtnBuild.IsEnabled   = (-not $busy)
    $ctrl.BtnStop.IsEnabled   = $busy
    if (-not $busy) {
        & $setStatus "Idle" "#1E293B" "#475569" "#E2E8F0"
    }
}

$updatePrereqs = {
    $s = Get-SettingsFromUi $ctrl
    $items = Get-PrereqStatus $s
    $lines = New-Object System.Collections.Generic.List[string]
    $reqTotal = 0
    $reqOk = 0
    foreach ($it in $items) {
        $tag = if ($it.Ok) { "[OK]     " } elseif ($it.Required) { "[MISSING]" } else { "[WARN]   " }
        $pathDisp = if ($it.Path) { $it.Path } else { "(not set)" }
        $lines.Add("$tag $($it.Name.PadRight(18)) $pathDisp")
        if ($it.Required) {
            $reqTotal++
            if ($it.Ok) { $reqOk++ }
        }
    }
    $ctrl.TxtPrereqs.Text = ($lines -join [Environment]::NewLine)
    $ctrl.TxtPrereqSummary.Text = "Prerequisites: $reqOk / $reqTotal ready"
    $ctrl.TxtPrereqSummary.Foreground = if ($reqOk -eq $reqTotal) { "#4ADE80" } else { "#FBBF24" }
}

$updateConsolePatchRule = {
    $consoleVal = Get-ComboValue $ctrl.CmbConsole
    $patchVal = Get-ComboValue $ctrl.CmbRenderPatch
    $isSeriesS = ($consoleVal -eq "series-s")
    foreach ($item in $ctrl.CmbRenderPatch.Items) {
        if ($item -is [System.Windows.Controls.ComboBoxItem] -and [string]$item.Tag -in @("render-1080p", "native-1440p")) {
            $item.IsEnabled = (-not $isSeriesS)
        }
    }
    $invalid = ($isSeriesS -and $patchVal -in @("render-1080p", "native-1440p"))
    $ctrl.BorderSeriesSWarning.Visibility = if ($invalid) { [System.Windows.Visibility]::Visible } else { [System.Windows.Visibility]::Collapsed }
}

$updateLazyUnbindUi = {
    $ctrl.TxtLazyUnbindMs.IsEnabled = [bool]$ctrl.ChkLazyUnbind.IsChecked
}

$updateConfigLabel = {
    $src = if (Test-Path $ConfigPath) {
        $ConfigPath
    } elseif ((Find-LocalConfPath)) {
        Find-LocalConfPath
    } else {
        "defaults (unsaved)"
    }
    $ctrl.TxtConfigSource.Text = "Active config: $src"
}

$initial = Load-InitialSettings
Set-UiFromSettings $ctrl $initial
& $updatePrereqs
& $updateConsolePatchRule
& $updateLazyUnbindUi
& $updateConfigLabel

# Browse helpers
$pickFolder = {
    param([System.Windows.Controls.TextBox]$target, [string]$desc)
    $dlg = New-Object System.Windows.Forms.FolderBrowserDialog
    $dlg.Description = $desc
    if ($target.Text -and (Test-Path $target.Text)) { $dlg.SelectedPath = $target.Text }
    if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
        $target.Text = $dlg.SelectedPath
        & $updatePrereqs
    }
}

$pickFile = {
    param([System.Windows.Controls.TextBox]$target, [string]$filter, [string]$title)
    $dlg = New-Object System.Windows.Forms.OpenFileDialog
    $dlg.Filter = $filter
    $dlg.Title = $title
    if ($target.Text -and (Test-Path $target.Text)) {
        $dlg.InitialDirectory = Split-Path $target.Text -Parent
    }
    if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
        $target.Text = $dlg.FileName
        & $updatePrereqs
    }
}

$ctrl.BtnBrowseGameDir.Add_Click({ & $pickFolder $ctrl.TxtGameDir "Select Game Folder (VKTORY_GAME_DIR)" })
$ctrl.BtnBrowseTitleExe.Add_Click({
    $dlg = New-Object System.Windows.Forms.OpenFileDialog
    $dlg.Filter = "Executables (*.exe)|*.exe|All files (*.*)|*.*"
    $dlg.Title = "Select Title Executable"
    if ($ctrl.TxtGameDir.Text -and (Test-Path $ctrl.TxtGameDir.Text)) {
        $dlg.InitialDirectory = $ctrl.TxtGameDir.Text
    }
    if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
        $ctrl.TxtGameDir.Text = Split-Path $dlg.FileName -Parent
        $ctrl.TxtTitleExe.Text = Split-Path $dlg.FileName -Leaf
        & $updatePrereqs
    }
})
$ctrl.BtnBrowseBcpack.Add_Click({ & $pickFile $ctrl.TxtBcpackTables "BCPack tables (*.bin)|*.bin|All files (*.*)|*.*" "Select BCPack Constant Tables" })
$ctrl.BtnBrowseBinDir.Add_Click({ & $pickFolder $ctrl.TxtBinDir "Select Binaries Folder (VKTORY_BIN)" })
$ctrl.BtnBrowseDataDir.Add_Click({ & $pickFolder $ctrl.TxtDataDir "Select Data Folder (VKTORY_DATA)" })
$ctrl.BtnBrowseRunsDir.Add_Click({ & $pickFolder $ctrl.TxtRunsDir "Select Runs Folder (VKTORY_RUNS)" })
$ctrl.BtnBrowseDxilProbe.Add_Click({ & $pickFile $ctrl.TxtDxilProbe "DXIL Probe (dxil-probe.exe)|dxil-probe.exe|Executables (*.exe)|*.exe" "Select dxil-probe.exe" })
$ctrl.BtnBrowseShaderStore.Add_Click({ & $pickFolder $ctrl.TxtShaderStore "Select Shader Store Folder (VKB_SHADER_STORE)" })
$ctrl.BtnBrowseVictoryHome.Add_Click({ & $pickFolder $ctrl.TxtVictoryHome "Select Victory Home Root (VICTORY_HOME)" })

foreach ($tb in @($ctrl.TxtGameDir, $ctrl.TxtTitleExe, $ctrl.TxtBcpackTables, $ctrl.TxtBinDir, $ctrl.TxtDataDir, $ctrl.TxtVictoryHome, $ctrl.TxtRunsDir, $ctrl.TxtDxilProbe)) {
    $tb.Add_LostFocus({ & $updatePrereqs })
}
$ctrl.BtnRefreshPrereqs.Add_Click({ & $updatePrereqs })
$ctrl.CmbConsole.Add_SelectionChanged({ & $updateConsolePatchRule })
$ctrl.CmbRenderPatch.Add_SelectionChanged({ & $updateConsolePatchRule })
$ctrl.ChkLazyUnbind.Add_Checked({ & $updateLazyUnbindUi })
$ctrl.ChkLazyUnbind.Add_Unchecked({ & $updateLazyUnbindUi })
$ctrl.BtnClearLog.Add_Click({ $ctrl.TxtOutput.Clear() })

$startTask = {
    param([string]$modeName, [string]$bg, [string]$border, [string]$fg, [string]$fileName, [string]$arguments, [hashtable]$envSet, [string[]]$envRemove)
    try {
        $script:ActiveMode = $modeName
        $runner.Start($fileName, $arguments, $RootDir, $envSet, $envRemove)
        $ctrl.BtnLaunch.IsEnabled  = $false
        $ctrl.BtnWarm.IsEnabled    = $false
        $ctrl.BtnPreload.IsEnabled = $false
        $ctrl.BtnBuild.IsEnabled   = $false
        $ctrl.BtnStop.IsEnabled   = $true
        & $setStatus "$modeName (PID $($runner.Pid))" $bg $border $fg
    } catch {
        [System.Windows.MessageBox]::Show($_.Exception.Message, "VKtory Launcher", "OK", "Error") | Out-Null
        & $syncControlsState
    }
}

$ctrl.BtnSave.Add_Click({
    $s = Get-SettingsFromUi $ctrl
    Save-SettingsJson $s $ConfigPath
    & $updateConfigLabel
    & $appendLog "Saved settings to $ConfigPath"
})

$ctrl.BtnLoadLocal.Add_Click({
    $local = Find-LocalConfPath
    if (-not $local) {
        [System.Windows.MessageBox]::Show("No vktory.local.ps1 found at $LocalConfRoot or $LocalConfTools.", "VKtory Launcher", "OK", "Information") | Out-Null
        return
    }
    $s = Apply-LocalConfToSettings (Get-DefaultSettings) $local
    Set-UiFromSettings $ctrl $s
    & $updatePrereqs
    & $updateConsolePatchRule
    & $updateLazyUnbindUi
    & $appendLog "Loaded settings from $local"
})

$ctrl.BtnExportLocal.Add_Click({
    $ans = [System.Windows.MessageBox]::Show(
        "Overwrite $LocalConfRoot with the current launcher settings?",
        "VKtory Launcher — Confirm Export",
        "YesNo",
        "Question"
    )
    if ($ans -ne [System.Windows.MessageBoxResult]::Yes) { return }
    $s = Get-SettingsFromUi $ctrl
    $content = Format-LocalConfScript $s
    Set-Content -Path $LocalConfRoot -Value $content -Encoding UTF8
    & $appendLog "Exported settings to $LocalConfRoot"
})

$ctrl.BtnReset.Add_Click({
    $cur = Get-SettingsFromUi $ctrl
    $def = Get-DefaultSettings
    $def.GameDir      = $cur.GameDir
    $def.TitleExe     = $cur.TitleExe
    $def.BcpackTables = $cur.BcpackTables
    Set-UiFromSettings $ctrl $def
    & $updatePrereqs
    & $updateConsolePatchRule
    & $updateLazyUnbindUi
    & $appendLog "Reset launch parameters to defaults (kept detected paths)."
})

$ctrl.BtnStop.Add_Click({
    & $appendLog "Stopping $script:ActiveMode (PID $($runner.Pid))..."
    $runner.KillTree()
})

$ctrl.BtnLaunch.Add_Click({
    $s = Get-SettingsFromUi $ctrl
    $spec = Build-LaunchSpec $s
    if ($spec.Errors.Count -gt 0) {
        [System.Windows.MessageBox]::Show(($spec.Errors -join "`n"), "Invalid Launch Settings", "OK", "Warning") | Out-Null
        return
    }
    $missing = @((Get-PrereqStatus $s) | Where-Object { $_.Required -and -not $_.Ok })
    if ($missing.Count -gt 0) {
        $msg = "Missing required files:`n" + (($missing | ForEach-Object { " - $($_.Name): $($_.Path)" }) -join "`n")
        [System.Windows.MessageBox]::Show($msg, "Missing Prerequisites", "OK", "Error") | Out-Null
        & $updatePrereqs
        return
    }
    Save-SettingsJson $s $ConfigPath
    & $updateConfigLabel
    & $appendLog "=== Launching game ==="
    & $appendLog ("Cmd: " + $spec.CommandPreview)
    & $startTask "Running" "#14532D" "#22C55E" "#DCFCE7" "powershell.exe" $spec.EncodedArgs $spec.EnvSet $spec.EnvRemove
})

$ctrl.BtnWarm.Add_Click({
    $s = Get-SettingsFromUi $ctrl
    $spec = Build-LaunchSpec $s
    $eff = $spec.EffectivePaths
    if (-not (Test-Path $eff.VkStore)) {
        [System.Windows.MessageBox]::Show("Missing $($eff.VkStore). Run Rebuild first.", "Warm Shaders", "OK", "Warning") | Out-Null
        return
    }
    $warmEnv = @{}
    foreach ($k in $spec.EnvSet.Keys) { $warmEnv[$k] = $spec.EnvSet[$k] }
    $warmEnv["STORE_WARM"] = "1"
    $warmEnv["VKB_PROGRESS"] = "1"
    $warmScript = Join-Path $ToolsDir "store-warm.ps1"
    $cmd = "& $(Quote-PsSingle $warmScript) -BinDir $(Quote-PsSingle $eff.BinDir) -NoLocalConfig -Progress; exit `$LASTEXITCODE"
    $ctrl.PbWarm.Minimum = 0
    $ctrl.PbWarm.Maximum = 100
    $ctrl.PbWarm.Value = 0
    $ctrl.TxtWarmProgress.Text = "Starting shader warm-up..."
    $ctrl.PanelWarmProgress.Visibility = [System.Windows.Visibility]::Visible
    & $appendLog "=== Warming shader store ==="
    & $startTask "Warming" "#713F12" "#EAB308" "#FEF9C3" "powershell.exe" (Build-PowerShellEncodedArgs $cmd) $warmEnv $spec.EnvRemove
})

$ctrl.BtnPreload.Add_Click({
    $s = Get-SettingsFromUi $ctrl
    $spec = Build-LaunchSpec $s
    $eff = $spec.EffectivePaths
    if (-not (Test-Path $eff.Victory)) {
        [System.Windows.MessageBox]::Show("Missing $($eff.Victory). Run Rebuild first.", "Precompile Shaders", "OK", "Warning") | Out-Null
        return
    }
    $scanDir = if ($s.GameDir -and (Test-Path $s.GameDir)) { $s.GameDir } elseif ($eff.TitlePath) { Split-Path $eff.TitlePath -Parent } else { "" }
    $preloadEnv = @{}
    foreach ($k in $spec.EnvSet.Keys) { $preloadEnv[$k] = $spec.EnvSet[$k] }
    $preloadEnv["VKTORY_BIN"] = $eff.BinDir
    $preloadEnv["VKB_DXIL_PROBE"] = $eff.Probe
    $cmdArgs = New-Object System.Collections.Generic.List[string]
    $cmdArgs.Add("preload")
    if ($scanDir) { $cmdArgs.Add($(Quote-PsSingle $scanDir)) }
    $cmd = "& $(Quote-PsSingle $eff.Victory) " + ($cmdArgs -join " ") + "; exit `$LASTEXITCODE"
    & $appendLog "=== Precompiling shaders (progress window) ==="
    & $startTask "Precompiling" "#164E63" "#22D3EE" "#ECFEFF" "powershell.exe" (Build-PowerShellEncodedArgs $cmd) $preloadEnv $spec.EnvRemove
})

$ctrl.BtnBuild.Add_Click({
    $s = Get-SettingsFromUi $ctrl
    $spec = Build-LaunchSpec $s
    $eff = $spec.EffectivePaths
    $jobsInt = 6
    if (-not [int]::TryParse($s.BuildJobs, [ref]$jobsInt) -or $jobsInt -le 0) { $jobsInt = 6 }
    $buildScript = Join-Path $ToolsDir "build.ps1"
    $cmd = "& $(Quote-PsSingle $buildScript) -OutDir $(Quote-PsSingle $eff.BinDir) -Jobs $jobsInt -NoLocalConfig; exit `$LASTEXITCODE"
    & $appendLog "=== Rebuilding binaries (Jobs=$jobsInt) -> $($eff.BinDir) ==="
    & $startTask "Building" "#1E3A8A" "#3B82F6" "#DBEAFE" "powershell.exe" (Build-PowerShellEncodedArgs $cmd) $spec.EnvSet $spec.EnvRemove
})

$ctrl.BtnOpenRun.Add_Click({
    $s = Get-SettingsFromUi $ctrl
    $eff = Resolve-EffectivePaths $s
    $runs = $eff.RunsDir
    if (-not (Test-Path $runs)) {
        [System.Windows.MessageBox]::Show("Runs directory does not exist yet: $runs", "Open Latest Run", "OK", "Information") | Out-Null
        return
    }
    $latest = Get-ChildItem -Path $runs -Directory -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    $target = if ($latest) { $latest.FullName } else { $runs }
    Start-Process "explorer.exe" -ArgumentList "`"$target`""
})

$timer = New-Object System.Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromMilliseconds(150)
$timer.Add_Tick({
    $lines = $runner.DrainLines()
    if ($lines -and $lines.Length -gt 0) {
        $ctrl.TxtOutput.AppendText(($lines -join [Environment]::NewLine) + [Environment]::NewLine)
        $ctrl.TxtOutput.ScrollToEnd()
        foreach ($ln in $lines) {
            if ($ln -match 'vk-store progress step=(\d+) done=(\d+) total=(\d+)') {
                $st = [int]$Matches[1]
                $dn = [int]$Matches[2]
                $tot = [int]$Matches[3]
                $label = switch ($st) { 1 { "Scanning files" } 2 { "Translating DXIL" } 3 { "Compiling SPIR-V" } default { "Working" } }
                $ctrl.PanelWarmProgress.Visibility = [System.Windows.Visibility]::Visible
                $ctrl.PbWarm.Maximum = [Math]::Max(1, $tot)
                $ctrl.PbWarm.Value = [Math]::Min($dn, [Math]::Max(1, $tot))
                $ctrl.TxtWarmProgress.Text = "${label}: $dn / $tot"
            }
        }
    }
    if ($script:ActiveMode -ne "Idle" -and $runner.HasExited) {
        $rc = $runner.ExitCode
        $finalLines = $runner.DrainLines()
        if ($finalLines -and $finalLines.Length -gt 0) {
            $ctrl.TxtOutput.AppendText(($finalLines -join [Environment]::NewLine) + [Environment]::NewLine)
            $ctrl.TxtOutput.ScrollToEnd()
        }
        $ctrl.PanelWarmProgress.Visibility = [System.Windows.Visibility]::Collapsed
        & $appendLog "=== $script:ActiveMode finished with exit code $rc ==="
        $script:ActiveMode = "Idle"
        & $syncControlsState
        & $updatePrereqs
    }
})
$timer.Start()

$win.Add_Closing({
    $timer.Stop()
    if ($runner.IsRunning) {
        $ans = [System.Windows.MessageBox]::Show(
            "A child process ($script:ActiveMode, PID $($runner.Pid)) is still running. Stop it and close the launcher?",
            "VKtory Launcher",
            "YesNo",
            "Warning"
        )
        if ($ans -ne [System.Windows.MessageBoxResult]::Yes) {
            $_.Cancel = $true
            $timer.Start()
            return
        }
        $runner.KillTree()
    }
})

[void]$win.ShowDialog()
