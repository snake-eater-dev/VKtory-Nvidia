# Copy to vktory.local.ps1 at the repository root (git-ignored) and edit for your machine.
# Used by tools/build.ps1, tools/play.ps1, tools/store-warm.ps1, and tools/build-dxil-probe.ps1.

# Folder holding your own legally obtained copy of the title and its executable name.
$env:VKTORY_GAME_DIR   = "K:\Games\THEGAME\Game"
$env:VKTORY_TITLE_EXE  = "game_scarlett_master.exe"

# Path to your BCPack constant tables file (required for BCPack-compressed DirectStorage textures).
# $env:VICTORY_BCPACK_TABLES = "D:\Games\bcpack-tables.bin"

# Where built Windows binaries are copied (default: %LOCALAPPDATA%\victory\bin).
# $env:VKTORY_BIN = Join-Path $env:LOCALAPPDATA "victory\bin"

# Where dxil-probe.exe, shader store, and build deps live (default: %LOCALAPPDATA%\victory).
# $env:VKTORY_DATA = Join-Path $env:LOCALAPPDATA "victory"

# Where per-run logs and screenshots are written (default: %LOCALAPPDATA%\victory\runs).
# $env:VKTORY_RUNS = Join-Path $env:LOCALAPPDATA "victory\runs"

# Host GPU shader profile: "nvidia" (default on Windows: wave32, non-RDNA) or "amd" (wave64, RDNA).
$env:VICTORY_HOST_GPU  = "nvidia"

# Parallel build jobs (default: 6).
$env:VKTORY_JOBS       = "6"
