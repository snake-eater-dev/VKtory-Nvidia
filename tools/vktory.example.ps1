# Copy to vktory.local.ps1 at the repository root (git-ignored) and edit for your machine.
# Used by tools/build.ps1, tools/play.ps1, tools/store-warm.ps1, and tools/build-dxil-probe.ps1.

# Folder holding your own legally obtained copy of the title and its executable name.
$env:VKTORY_GAME_DIR   = "D:\Games\YourTitle"
$env:VKTORY_TITLE_EXE  = "Title.exe"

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

# Console model reported to the title: "series-x" (default, 13.5 GB / 4K) or "series-s" (8 GB / lower res).
# $env:VKTORY_CONSOLE = "series-s"

# Optional render-resolution / frame-pacing overrides for 8 GB VRAM cards (Series X mode):
# $env:VICTORY_NATIVE_1440P = "1"
# $env:VICTORY_RENDER_1080P = "1"
# $env:VICTORY_FRAME_INTERVAL_MS = "16.667"

# Parallel build jobs (default: 6).
$env:VKTORY_JOBS       = "6"
