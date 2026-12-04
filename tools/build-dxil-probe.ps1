#Requires -Version 5.1
<#
.SYNOPSIS
    Builds dxil-probe.exe (greenfield/vkback/tools/probe.cpp) against dxil-spirv on Windows (MSVC + CMake).
.DESCRIPTION
    Clones/updates HansKristian-Work/dxil-spirv at the pinned commit, compiles dxil-spirv-c-shared.dll,
    builds dxil-probe.exe, and installs both into $VktoryData\vkback (default: %LOCALAPPDATA%\victory\vkback).
#>
param(
    [string]$DataDir = "",
    [string]$Commit = "",
    [int]$Jobs = 0,
    [switch]$NoLocalConfig
)

$ErrorActionPreference = "Stop"

# Merge Machine/User PATH segments without clobbering session-local PATH entries.
foreach ($seg in (@([System.Environment]::GetEnvironmentVariable("Path", "Machine"), [System.Environment]::GetEnvironmentVariable("Path", "User")) -join ';').Split(';') | Where-Object { $_ -and $_.Trim() -ne "" }) {
    if ($seg -notin $env:Path.Split(';')) { $env:Path = "$env:Path;$seg" }
}

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$LocalConf = Join-Path $Root "vktory.local.ps1"
if (-not $NoLocalConfig -and (Test-Path $LocalConf)) { . $LocalConf }

if (-not $DataDir) { $DataDir = if ($env:VKTORY_DATA) { $env:VKTORY_DATA } else { Join-Path $env:LOCALAPPDATA "victory" } }
if (-not $Commit)  { $Commit  = if ($env:DXIL_SPIRV_COMMIT) { $env:DXIL_SPIRV_COMMIT } else { "b540c8a2484eecc7c2155994c806bbd8a8706f41" } }
if ($Jobs -le 0)   { $Jobs    = if ($env:VKTORY_JOBS) { [int]$env:VKTORY_JOBS } else { 6 } }
$Deps = Join-Path $DataDir "deps"
$Src = Join-Path $Deps "dxil-spirv"
$BuildDir = Join-Path $Src "build-win64"
$OutDir = Join-Path $DataDir "vkback"
New-Item -ItemType Directory -Force -Path $Deps, $OutDir | Out-Null

if (-not (Test-Path (Join-Path $Src ".git"))) {
    Write-Host "Cloning dxil-spirv into $Src..."
    git clone https://github.com/HansKristian-Work/dxil-spirv.git $Src
    if ($LASTEXITCODE -ne 0) { throw "git clone dxil-spirv failed" }
}

$prevEap = $ErrorActionPreference
$ErrorActionPreference = "Continue"
git -C $Src fetch --quiet origin 2>$null
$ErrorActionPreference = $prevEap
git -C $Src checkout --quiet $Commit
if ($LASTEXITCODE -ne 0) { throw "git checkout $Commit failed" }
git -C $Src submodule update --init --recursive
if ($LASTEXITCODE -ne 0) { throw "git submodule update failed" }

Write-Host "Configuring dxil-spirv (CMake Release, MSVC x64)..."
cmake -S $Src -B $BuildDir -G "Visual Studio 17 2022" -A x64 -DDXIL_SPIRV_CLI=OFF -DDXIL_SPIRV_ENABLE_TESTS=OFF
if ($LASTEXITCODE -ne 0) { throw "cmake configure failed" }

Write-Host "Building dxil-spirv-c-shared ($Jobs jobs)..."
cmake --build $BuildDir --config Release --target dxil-spirv-c-shared --parallel $Jobs
if ($LASTEXITCODE -ne 0) { throw "cmake build dxil-spirv-c-shared failed" }

# Locate the built Release import library and DLL.
$Lib = Get-ChildItem -Path $BuildDir -Recurse -Filter "dxil-spirv-c-shared.lib" | Where-Object { $_.Directory.Name -eq "Release" } | Select-Object -First 1
if (-not $Lib) { $Lib = Get-ChildItem -Path $BuildDir -Recurse -Filter "dxil-spirv-c-shared.lib" | Select-Object -First 1 }
$Dll = Get-ChildItem -Path $BuildDir -Recurse -Filter "dxil-spirv-c-shared.dll" | Where-Object { $_.Directory.Name -eq "Release" } | Select-Object -First 1
if (-not $Dll) { $Dll = Get-ChildItem -Path $BuildDir -Recurse -Filter "dxil-spirv-c-shared.dll" | Select-Object -First 1 }
if (-not $Lib -or -not $Dll) {
    throw "dxil-spirv-c-shared.lib/.dll not found under $BuildDir"
}

# Find VS 2022 vcvars64.bat via vswhere or standard paths.
$VsWhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$VcVars = $null
if (Test-Path $VsWhere) {
    $VsPath = & $VsWhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($VsPath) {
        $Cand = Join-Path $VsPath "VC\Auxiliary\Build\vcvars64.bat"
        if (Test-Path $Cand) { $VcVars = $Cand }
    }
}
if (-not $VcVars) {
    foreach ($ed in @("Community", "Professional", "Enterprise", "BuildTools")) {
        $Cand = "C:\Program Files\Microsoft Visual Studio\2022\$ed\VC\Auxiliary\Build\vcvars64.bat"
        if (Test-Path $Cand) { $VcVars = $Cand; break }
    }
}
if (-not $VcVars) { throw "Could not find Visual Studio 2022 vcvars64.bat" }

$ProbeCpp = Join-Path $Root "greenfield\vkback\tools\probe.cpp"
$OutExe = Join-Path $OutDir "dxil-probe.exe"
$OutObj = Join-Path $BuildDir "probe.obj"

Write-Host "Compiling dxil-probe.exe..."
$Cmd = "call `"$VcVars`" >nul && cl /nologo /O2 /std:c++17 /EHsc /I`"$Src`" `"$ProbeCpp`" /Fo`"$OutObj`" /Fe`"$OutExe`" /link `"$($Lib.FullName)`""
cmd.exe /c $Cmd
if ($LASTEXITCODE -ne 0) { throw "cl.exe failed compiling probe.cpp" }

Copy-Item -Force $Dll.FullName (Join-Path $OutDir $Dll.Name)
Write-Host "Installed $OutExe + $($Dll.Name) (dxil-spirv $Commit)"
