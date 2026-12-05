# Creator message (04-12-2026)

Back on track. Fixes Series S black screen. Need to improve and test


Previous Series X test from 02-12-2026. Data captured from the cell segment:

Average FPS: 2.9. Average Ms: 340.0 ms
P99: 1798.8
Max Ms: 1741.1 ms
Resolution: 2560x1440 -> 1920x1017
Draws: 5912
Disp: 4494
VRAM Used/Budget: 6.8 GB / 7.1 GB
GTT Used/Budget: 6.2 GB / 7.1 GB
RAM Used/Budget: 12.2 GM / 16 GB
CPU Game/PC: 209% / 19


Specifications:

Videocard: RTX 3070 8 GB
CPU: AMD Ryzen 5 5600X 6-Core
RAM: 16 GB
Disc: SSD


Final verdict: runs bad as hell

Now for the Gemini part of the Readme

# VKtory-Nvidia

**VKtory-Nvidia** is a native **Windows + NVIDIA direct Vulkan** fork of [VKtory](https://github.com/vktory6/VKtory) (itself a direct-Vulkan fork of [VIctory](https://github.com/Marvisak/VIctory)), with UX, DLSS, Agility SDK, shader precompilation, and optimization features ported from [Darner](https://git.gtahub.st/TrustNo1/Darner).

This is a port of an Xbox Series title's platform layer, not an interpreter or D3D12 translation wrapper: the title's x64 binary runs natively on Windows while VKtory-Nvidia provides the PE loader, console high-level system libraries (HLE), RDNA ISA-to-DXIL-to-SPIR-V shader translator, unified memory manager (`umem`), NVIDIA Streamline Vulkan DLSS integration, and a direct Vulkan renderer (`vkback` / `vkback_unix.dll` loaded in-process via `LoadLibraryW`, with no Wine or Proton required).

> **Nothing from the title is included.**
> You need your own legally obtained copy of the title and the BCPack constant tables (`VICTORY_BCPACK_TABLES`). This repository contains no game files, shaders, captures, saves, or data tables (see [docs/asset-policy.md](docs/asset-policy.md)).

---

## Expectations: Read First

- **Work in progress — build from source.** There are no prebuilt releases or installers.
- **Keep game content out of issues and PRs.** Never attach screenshots of game content, videos, game files, shader dumps, captures, story spoilers, character names, or locations. Describe issues strictly in technical terms (logs, tool errors, frame timings, shader hashes/pass names).
- **Expect rough edges.** While boot, shader precompilation/caching, audio DSP, input, DLSS, and Vulkan rendering work on tested hardware, long sessions, heavy streaming, or 8 GB VRAM cards can still hit visual bugs, frame-time hitches, or crashes depending on drivers and system RAM.

---

## Architecture Overview

| Component | Location | Role |
|---|---|---|
| **Loader & CLI (`victory`)** | `apps/victory`, `crates/victory-loader`, `crates/victory-pe` | Maps the title executable/DLLs, applies optional native resolution/FPS patches, hosts the Win32 GDI shader precompilation progress window (`victory preload`), configures NVIDIA shader-heap DRS (`victory nvprofile`), exports D3D12 Agility SDK symbols (`match_d3d12_core`), and loads `vkback_unix.dll` directly on Windows |
| **Console HLE** | `crates/victory-hle` | High-level implementations of Xbox Series OS APIs (virtual memory, files, DirectStorage, FidelityFX-to-DLSS interposition, async audio DSP convolution, keyboard/mouse & HID controllers, saves, timers) |
| **GPU Bridge** | `crates/victory-gpu` | Command-list capture/tape bridge, EWMA/interval frame pacing, L3/core pinning (`cores.rs`), `safecopy`, startup settings (`victory-settings.txt`), and render resolution overrides |
| **Unified Memory (`umem`)** | `greenfield/umem` | Win32 section + placeholder virtual memory (`VK_EXT_external_memory_host`), lazy `SEC_RESERVE` paging, batched tiered eviction, `DEVICE_LOCAL` VRAM pool placement, and NVIDIA Streamline (`sl.interposer.dll`) Vulkan initialization & shutdown lifecycle |
| **Vulkan Backend (`vkback`)** | `greenfield/vkback`, `greenfield/wine/vkback-unix` | Direct Vulkan 1.3+ renderer compiled to `vkback_unix.dll`: NVIDIA Streamline Vulkan DLSS SR + 5-tap linear-light CAS sharpen (`present_scale.comp`), automatic 2-plane display compositing (4K UI/HUD over 1080p 3D world), non-ReBAR BAR fallback, sampler pooling, localized 7-page `F1` menu / `F2` advisor / `F3` stats overlays (`locales/`), `F6`/`F7`/`F9` diagnostics, `VK_EXT_debug_utils` labels, and empty-arena reclamation |
| **Shader Pipeline** | `crates/victory-shader`, `greenfield/vkback/translate`, `dxil-probe.exe` | Translates console RDNA ISA to DXIL (default Wave32 host profile on Windows NVIDIA), then compiles to Vulkan SPIR-V via `dxil-spirv` into per-version SQLite shader databases |
| **Launcher & Scripts** | `tools/launcher.ps1`, `tools/launch.cmd`, `tools/play.ps1`, `tools/build.ps1`, `Get-NVIDIA-DLSS.cmd`, `Get-D3D12.cmd` | Native Windows WPF GUI launcher (supporting both built-in Vulkan and optional external `darner` D3D12 execution), build/precompile scripts, and NVIDIA Streamline / D3D12 Agility SDK downloaders |

---

## Target Specifications

**Tested reference system:** Windows 10/11 x86-64, **NVIDIA GeForce RTX 3070** (Ampere, 8 GB GDDR6, non-ReBAR 214 MiB BAR), AMD Ryzen 5 5600X 6-Core, 16 GB system RAM, Vulkan 1.3+ NVIDIA driver.

| Spec | Minimum | Recommended |
|---|---|---|
| **Operating System** | Windows 10 (22H2+, run `Get-D3D12.cmd` if Agility SDK SM 6.6 is needed) or Windows 11 x86-64 *(upstream Linux + AMD RADV scripts remain in `tools/`)* | Windows 11 x86-64 |
| **GPU & Driver** | NVIDIA Turing / Ampere / Ada / Blackwell with Vulkan 1.3+ driver supporting `VK_EXT_external_memory_host`, `VK_EXT_descriptor_buffer`, `VK_EXT_mesh_shader`, `VK_KHR_win32_surface`, `VK_EXT_memory_priority`, and `VK_EXT_pageable_device_local_memory` *(Resizable BAR optional)* | NVIDIA RTX GPU with 12 GB+ VRAM and Resizable BAR enabled |
| **VRAM** | **8 GB** *(tuned with 128 MiB arena blocks, 88% WDDM VRAM ceiling, empty arena reclamation; use `-RayTracing off`, `-Dlss quality/performance`, Series X `VICTORY_RENDER_1080P=1`, or Series S profile)* | **12 GB+** *(for stock Series X 4K profile)* |
| **System RAM** | **16 GB** *(handled via 4 MiB lazy `SEC_RESERVE` commits, CPU-only OOM fallback, tiered `umem` eviction under WDDM's 50% shared GPU cap, and commit-budget monitoring)* | **32 GB+** *(greatly reduces eviction churn under heavy streaming)* |
| **Storage** | SSD (NVMe/SATA) recommended for DirectStorage streaming and compiled shader/pipeline caches | NVMe SSD |

---

## Required Software for Building

### Windows (Primary Target)

| Software | Purpose |
|---|---|
| **Rust (`rustup`)** | Pinned in [rust-toolchain.toml](rust-toolchain.toml) (`1.98.1`, target `x86_64-pc-windows-msvc`, components `rustfmt`, `clippy`) |
| **Visual Studio 2022** *(Build Tools, Community, Professional, or Enterprise)* | **Desktop development with C++** workload (MSVC x64 `cl.exe`, `vcvars64.bat`, Windows SDK) |
| **CMake** *(on `PATH`)* | Configures and builds `dxil-spirv-c-shared.dll` with generator `Visual Studio 17 2022` (`-A x64`) |
| **LunarG Vulkan SDK** *(on `PATH`)* | Provides `glslc` (compiles `vkback`'s `.comp`/`.vert`/`.frag` helper shaders), Vulkan headers, and optional validation layers / `spirv-val` |
| **Git** *(on `PATH`)* | Clones `HansKristian-Work/dxil-spirv` (`b540c8a2484eecc7c2155994c806bbd8a8706f41`) and submodules |
| **PowerShell 5.1+** *(built into Windows)* | Runs all build/launch scripts (`tools/*.ps1`) and the WPF GUI launcher |
| **Python 3** *(optional)* | For run summaries (`greenfield/tools/loud/loud-summary.py`) and frame-time analysis (`greenfield/tools/frec/frames.py`) |
| **RenderDoc / NVIDIA Nsight Graphics / Nsight Systems** *(optional)* | Used with `play.ps1` / launcher `-RenderDoc`, `-Nsight`, and `-Nsys` (`nsys`) capture & profiling switches |

### User-Supplied Runtime Files

- **Your copy of the title** (`VKTORY_GAME_DIR` + `VKTORY_TITLE_EXE`).
- **BCPack constant tables** (`VICTORY_BCPACK_TABLES`): DirectStorage textures in the title are BCPack-compressed and require these entropy/control/dictionary tables (layout documented at `Tables::parse` in `crates/victory-formats/src/bcpack.rs`).

---

## Building

### Windows + NVIDIA (Native)

1. **Create your local config** (git-ignored):
   ```powershell
   Copy-Item tools\vktory.example.ps1 vktory.local.ps1
   ```
   Edit `vktory.local.ps1` and set `$env:VKTORY_GAME_DIR`, `$env:VKTORY_TITLE_EXE`, and `$env:VICTORY_BCPACK_TABLES`.

2. **Build `dxil-probe.exe` and `dxil-spirv-c-shared.dll` (once):**
   ```powershell
   .\tools\build-dxil-probe.ps1
   ```
   Clones `HansKristian-Work/dxil-spirv` at the pinned commit into `%LOCALAPPDATA%\victory\deps\dxil-spirv` and installs `dxil-probe.exe` + `dxil-spirv-c-shared.dll` into `%LOCALAPPDATA%\victory\vkback`.

3. **Build and stage all native binaries:**
   ```powershell
   .\tools\build.ps1
   ```
   Staged artifacts in `%LOCALAPPDATA%\victory\bin` (or `$env:VKTORY_BIN` / `-OutDir`):
   - `victory.exe` (`diag` + `diagnostics` by default; pass `-Release` for `--release`, `-Jobs <N>` to change parallelism)
   - `vkback_unix.dll` (loaded directly by `victory.exe`)
   - `vk-store.exe`, `translate-dir.exe`, `rect-gs.exe`
   - `dxil-probe.exe` and `dxil-spirv-c-shared.dll` (copied from `%LOCALAPPDATA%\victory\vkback` if present)

4. **Verify tests & policy checks (optional):**
   ```powershell
   cargo xtask policy
   cargo test -p victory-hle --lib
   cd greenfield
   cargo test --lib -p frame -p umem -p vkback
   cargo test -p vkback --test policy
   cd ..
   powershell -NoProfile -ExecutionPolicy Bypass -File tools\launcher.ps1 -SelfTest
   ```
   *(On Windows, pass `--lib` to `umem` tests because its integration tests target Linux `libc`.)*

<details>
<summary>Upstream Linux + AMD RADV (Wine/Proton) Build</summary>

Upstream scripts remain in `tools/` for Linux + Mesa/RADV (requires `rustup` with `x86_64-pc-windows-msvc`, `cargo-xwin`, `glslc`, `git`, `cmake`, `ninja`, a C++17 compiler, and Proton 10+/Experimental):

```sh
cp tools/vktory.example.conf vktory.conf
tools/build-dxil-probe.sh
tools/build.sh
RUN_SECS=300 tools/play.sh
```

</details>

---

## Optional Runtime Add-Ons (DLSS & D3D12 Agility SDK)

Neither NVIDIA's proprietary Streamline/DLSS DLLs nor Microsoft's `D3D12Core.dll` are redistributed in this repository. Two helper scripts fetch verified official packages on demand:

### 1. NVIDIA Streamline DLSS Super Resolution (`Get-NVIDIA-DLSS.cmd`)

Double-click [Get-NVIDIA-DLSS.cmd](Get-NVIDIA-DLSS.cmd) or run:

```powershell
.\tools\get-dlss.ps1
```

This downloads NVIDIA **Streamline v2.14.16** (`sl.interposer.dll`, `sl.common.dll`, `sl.dlss.dll`, `sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll`, `nvngx_dlss.dll`, `nvngx_dlssg.dll`) into `%LOCALAPPDATA%\victory\streamline\bin\x64` and validates every binary's NVIDIA Authenticode signature before `umem` loads it at runtime.

- **How it works:** When DLSS is enabled (`-Dlss`, launcher, or `F1 > PICTURE > DLSS`), `victory-hle` interposes `amd_fidelityfx_loader_xbox.dll` (`ffxDispatch`) only if `sl.interposer.dll` is present on disk, routing upscaling to Vulkan Streamline DLSS (`slEvaluateFeature` on a dedicated real `VkCommandBuffer`) with safe bilinear `Tape` blit fallback if Streamline cannot evaluate a pass. If `sl.interposer.dll` is absent, the title cleanly keeps its native FidelityFX upscaler.
- **Tiers:** `off` (title default), `quality` (67%), `balanced` (58%), `performance` (50%), `ultraperformance` (33%), `dlaa` (100% native).
- **CAS Sharpening:** Available anytime (with or without DLSS) via `-Sharpen <0..100>`, launcher **CAS Sharpening**, or live in the `F1` menu (`VICTORY_SHARPEN`), implemented as a 5-tap linear-light CAS pass inside `vkback`'s `present_scale.comp`.

### 2. Microsoft Direct3D 12 Agility SDK (`Get-D3D12.cmd`)

Double-click [Get-D3D12.cmd](Get-D3D12.cmd) or run:

```powershell
.\tools\get-d3d12.ps1
```

Downloads **Microsoft Direct3D 12 Agility SDK `1.614.1`** (`D3D12Core.dll`, verified against Microsoft's SHA-256 and Authenticode signature) into `%LOCALAPPDATA%\victory\bin\D3D12`. `victory.exe` exports `D3D12SDKVersion` / `D3D12SDKPath` (`.\D3D12\`) and dynamically matches the `D3D12Core.dll` version present in that folder—useful on **Windows 10** (whose built-in runtime stops at SM 6.5 while translated shaders use SM 6.6) or when pairing with the optional external **`darner`** D3D12 backend.

---

## Play Instructions, Launching & Parameters

### Option 1: GUI Launcher (Recommended)

Double-click [tools/launch.cmd](tools/launch.cmd) or run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -STA -File tools\launcher.ps1
```

The WPF launcher saves configuration to `%LOCALAPPDATA%\victory\launcher.json` and organizes controls across 4 tabs (*Paths & Setup*, *Display, Input & Console*, *GPU, Memory & Performance*, *Run Behavior & Diagnostics*):
- **Renderer Backend:** Switch between the **Built-in Vulkan backend (`vulkan`)** and an optional **External `darner` D3D12 checkout (`darner-d3d12` / `VKTORY_DARNER_PATH`)**.
- **Display & Quality Controls:** Console Profile (`series-x` / `series-s`), Resolution / Render Patch, **Ray Tracing (`on` / `off`)**, **DLSS Super Resolution (`off`..`dlaa`)**, **CAS Sharpening (`0..100%`)**, Display/Window Mode, FPS Cap, Draw-Gated FPS Cap, and KBM/Controller options.
- **Action Bar:** **Launch Game**, **Stop**, **Warm Shaders** (`vk-store warm`), **Precompile All** (scans title archives/executables and launches the Win32 precompile progress window via `victory preload`), **Rebuild**, **Open Latest Run**, plus **Load / Export `vktory.local.ps1`**.

### Option 2: PowerShell CLI (`tools/play.ps1`)

```powershell
# Default: warm shader store and launch (reads vktory.local.ps1 and victory-settings.txt)
.\tools\play.ps1

# RTX 3070 / 8 GB recommended setup: Series X + DLSS Performance + Ray Tracing Off + 20% CAS Sharpen
.\tools\play.ps1 -Console series-x -RayTracing off -Dlss performance -Sharpen 20

# Precompile shaders with the progress window right before booting
.\tools\play.ps1 -Preload -RayTracing off -Dlss quality

# Series S profile (8 GB / lower res preset, 2-plane UI compositing)
.\tools\play.ps1 -Console series-s

# Clear cached translated shaders and Vulkan .vkcache before launch
.\tools\play.ps1 -ClearShaders

# Capture with Vulkan debug labels + validation / Nsight Systems / RenderDoc
.\tools\play.ps1 -Console series-s -DebugUtils -Validate sync -RunSecs 90
.\tools\play.ps1 -Console series-x -DebugUtils -Nsys -RunSecs 60
```

#### All `play.ps1` Parameters

| Switch | Values | Description |
|---|---|---|
| `-Console` | `series-x` \| `series-s` | Console model profile reported to the title (`VKTORY_CONSOLE`) |
| `-RayTracing` | `on` \| `off` | `on` enables software RT BVH builds/traversal (`VICTORY_BVH_BUILDER=1`); `off` skips RT builds and short-circuits ray hits (`VKB_RT_OFF=1`, `VICTORY_BVH_MISS=1`, default `VICTORY_SHADOW_LIFT=25`) |
| `-Dlss` | `off` \| `quality` \| `balanced` \| `performance` \| `ultraperformance` \| `dlaa` | Enables NVIDIA Streamline Vulkan DLSS (`VICTORY_MENU_DLSS`, `VICTORY_DLSS=1`, `VICTORY_DLSS_MODE`) when `sl.interposer.dll` is installed |
| `-Sharpen` | `0..100` | Contrast-adaptive sharpening percentage (`VICTORY_SHARPEN`) applied in Vulkan `present_scale.comp` |
| `-Preload` | *(switch)* | Runs `victory` shader precompilation with the Win32 progress window before booting instead of running `store-warm.ps1` |
| `-NoStoreWarm` | *(switch)* | Skips the default pre-run `vk-store warm` step (`STORE_WARM=0`) |
| `-ClearShaders` | *(switch)* | Clears PE shader caches and `vkback\*.vkcache` before launching (`victory clear-shaders`) |
| `-RunSecs` | `<seconds>` | Stops the game cleanly after `<N>` seconds (`0` = no timeout) |
| `-NoMenu` | *(switch)* | Ignores saved `%LOCALAPPDATA%\victory\victory-settings.txt` for this run |
| `-NoLocalConfig` | *(switch)* | Ignores `vktory.local.ps1` |
| `-NoAutoPress` | *(switch)* | Disables automatic `Enter` key presses during initial title prompts |
| `-Strict` | *(switch)* | Disables host DLL pass-through (`victory run --strict`) |
| `-Unimplemented` | `trap` \| `zero` | Behavior when hitting an unimplemented import |
| `-DebugUtils` | *(switch)* | Enables `VK_EXT_debug_utils` object/pass labels (`VKB_DEBUG_UTILS=1`) |
| `-Validate` | `standard` \| `sync` | Enables Khronos Vulkan validation (`sync` adds synchronization validation) into `vk-validation.log` |
| `-RenderDoc` / `-Nsight` / `-Nsys` | *(switches)* | Launches under RenderDoc, NVIDIA Nsight Graphics (`ngfx.exe`), or NVIDIA Nsight Systems (`nsys.exe`) |
| `-BinDir` / `-TitleExe` / `-TitleArgs` | `<path>` / `<args[]>` | Override staged binaries folder, title executable, or extra arguments passed to the title |

### Option 3: Direct `victory.exe` Subcommands

For direct CLI usage from `%LOCALAPPDATA%\victory\bin`:

```powershell
# Launch directly with explicit flags
victory.exe run "F:\Games\THEGAME\Game\title.exe" --execute --console series-x --rt off --preload

# Stand-alone shader precompilation with the Win32 GDI progress window
victory.exe preload "F:\Games\THEGAME\Game" --jobs 8
victory.exe preload --no-ui

# Clear translated shader + Vulkan pipeline caches
victory.exe clear-shaders

# Configure NVIDIA DRS driver shader heap (1024 or 2048 MiB) or check status
victory.exe nvprofile --status
victory.exe nvprofile --mb 2048

# Utilities: print resolved config, list XInput/HID controllers, inspect PE / containers
victory.exe config
victory.exe pads --seconds 30
victory.exe translate "F:\Games\THEGAME\Game" --pipelines --jobs 8
victory.exe shaders "F:\Games\THEGAME\Game" --jobs 8
```

### Recommended 8 GB VRAM Setup (e.g., RTX 3070)

- **Fastest 8 GB Series X preset:** Pass `-RayTracing off` (skips BVH builds and ray traversal), enable `-Dlss performance` or `quality` (with `-Sharpen 20` if desired), and keep `VICTORY_RENDER_1080P=1` (*1440p Output, 1080p Scene*) to trim large 4K temporal render targets while preserving Series X behavior.
- **Series S Profile (`-Console series-s`):** Uses the console's lighter 8 GB preset and 1080p world + 4K UI compositing (keep `VICTORY_RENDER_1080P` unset on `series-s`).
- **Precompile before playing long sessions:** Running `victory preload` / **Precompile All** (or `F1 > TOOLS > Precompile Shaders`) populates the SQLite shader database with a progress window up front so in-game stutters are limited mainly to final Vulkan pipeline creation.

### Xbox Series S Profile: Quirks & Fixes (Launcher & CLI)

Running `-Console series-s` exercises several Series S–only code paths (`amd_fidelityfx_upscaler_xbox.dll` / FSR 4, tighter memory/streaming budgets, and different GPU formats):

1. **1440p / 1080p Series X render patches are rejected under `series-s`**
   - **Symptom:** `victory.exe` exits immediately with `Error: 1440p output needs the Series X profile`.
   - **Fix:** Set **Console Profile** to `series-s` and **Resolution / Render Patch** to `Console Native (no patch)` (unset `VICTORY_RENDER_1080P` and `VICTORY_NATIVE_1440P`).

2. **Display mode defaults to `1920x1080` and uses 2-plane compositing on Series S (do not force `3840x2160`)**
   - **Quirk:** `VICTORY_DISPLAY_MODE` defaults to `1920x1080` on `series-s` (vs `3840x2160` on `series-x`). The title renders the 3D scene into Plane 0 (`1920x1080`) and 4K videos/HUD overlays into Plane 1 (`3840x2160`), which `vkback` composites automatically using draw tracking (`was_drawn`). Leave **Display Mode** blank/auto or `1920x1080`.

3. **Multi-worker DirectStorage & 16 GB RAM stability**
   - **Notes:** Multi-worker DirectStorage synchronization in `crates/victory-hle/src/modules/dstorage.rs` is hardened for parallel workers on both Series S and Series X. On tight 16 GB RAM PCs, keep `UMEM_LAZY_COMMIT_MB=4` (do not set `0`). If you still hit storage/mapping contention on an unusual SSD setup, you can conservatively serialize with `VICTORY_DSTORAGE_WORKERS=1` and `VICTORY_MAP_THREADS=1`.

4. **Valid binary `bcpack-tables.bin` is required**
   - **Fix:** Point `VICTORY_BCPACK_TABLES` to your **79,002-byte binary** `bcpack-tables.bin` (not an unpacked/JSON file).

5. **First-run FSR 4 shader compilation & Series S NVIDIA fixes**
   - **Quirk:** Series S loads `amd_fidelityfx_upscaler_xbox.dll` (FSR 4, 29 compute passes). Unless overridden by DLSS (`VICTORY_MENU_DLSS`), the first run compiles those compute passes at world entry and caches them in SQLite. Rebuild and run **Warm Shaders** / **Precompile All** after pulling updates.

6. **Keep `VKB_PRESENT_CALL` unset for normal play**
   - **Quirk:** `VKB_PRESENT_CALL=1` forces single-plane Plane 0 output and disables 2-plane compositing, hiding 4K intro videos and the HUD on Series S.

7. **Avoid `-Validate` and `-DebugUtils` during normal play**
   - **Quirk:** Vulkan validation (`sync`/`standard`) and `VKB_DEBUG_UTILS=1` add heavy CPU overhead and frame drops; use them only for diagnostics or RenderDoc/Nsight captures.

### In-Game Hotkeys & Overlays

| Key | Action |
|---|---|
| `F1` *(or `L3+R3` when `VICTORY_MENU_PAD=1`)* | Open/close the **7-page Vulkan Settings Menu** (`PICTURE`, `VULKAN`, `DISPLAY`, `STATS PANEL`, `CONTROLS`, `TOOLS`, `ADVANCED`) with localization (`en`, `zh-CN`). Supports **live** changes (`CAS Sharpening`, `FPS Cap`, `Gray Shadow Lift`, `Present Mode`, `Rec Threads`, `Pool Trim`, `Language`, `UI Scale`, `HUD Corner`, `Opacity`, `MNK Bindings`), `Autodetect` + `Undo`, and `TOOLS` actions (`Precompile Shaders`, `Clear Caches`, ZIP `Export`/`Import Save`, `Save & Restart`). Persists to `%LOCALAPPDATA%\victory\victory-settings.txt` (`CLI / explicit env > victory-settings.txt > defaults`). |
| `F2` | Toggle the localized **Vulkan Bottleneck Advisor** overlay |
| `F3` | Toggle the localized **Vulkan Stats Panel** (FPS, p99/max frame times, active console/resolution/**DLSS tier / CAS %**, draws/dispatches, shader compiles, VRAM/GTT, PC CPU/RAM, hardware specs, and 2-minute sparklines) |
| `F6` | Trigger **GPU Pass Profiler** for the next frame and write pass timings by op class and title pipeline to `vk.log` |
| `F7` | Trigger a screen-center **Pixel History Probe** (`pixprobe`) written to `shot.probe.txt` in the active run folder *(requires `VKB_LIVE_SHOT`)* |
| `F8` | Toggle vehicle camera auto-center in mouse mode (`VICTORY_VEHICLE_AUTO_CENTER`) |
| `F9` | Log a marker in `vk.log` and capture a screenshot (`shot-*`) into the active run folder |
| `F10` | Toggle mouse capture |
| `[` / `]` | Decrease / increase live mouse sensitivity |

### Run Outputs & Logs

Every launch creates a timestamped run directory under `%LOCALAPPDATA%\victory\runs\<YYYYMMDD-HHMMSS>\` containing:
- `log.txt` — PE loader & HLE stdout
- `vk.log` — `vkback` & `umem` renderer/memory diagnostics
- `stderr.txt` / `loud.txt` — error output & rule-32 loud-error summary (`loud-summary.py`)
- `store-warm.txt` — pre-run shader warming log
- `build.txt` — git commit info from `commit.txt`
- `shot-*` — F9 screenshots (`shot.probe.txt` when triggered via `F7`)
- `vk-validation.log` — Khronos Vulkan validation / sync-validation output when `-Validate` is enabled
- `profile.nsys-rep` / `nsys-stats.txt` — NVIDIA Nsight Systems trace & summary when `-Nsys` is enabled

*(Crash dumps and unhandled-exception logs are written per title under `%LOCALAPPDATA%\victory\data\<title id>\crashes.log` and `temp\`.)*

---

## Environment Variable & Options Reference

All `greenfield/` and `crates/victory-gpu/` toggles are verified against [greenfield/tools/policy/toggles.txt](greenfield/tools/policy/toggles.txt) by CI/policy tests.

### Paths, Build & Launch

| Variable | Default | Description |
|---|---|---|
| `VKTORY_GAME_DIR` | *(required)* | Folder containing your copy of the title |
| `VKTORY_TITLE_EXE` | *(required)* | Title executable filename inside `VKTORY_GAME_DIR` |
| `VICTORY_BCPACK_TABLES` | *(required for BCPack)* | Path to your `bcpack-tables.bin` constant tables file |
| `VICTORY_HOME` | `%LOCALAPPDATA%\victory` | Root directory for `victory-settings.txt` and `bindings.ini` |
| `VKTORY_DATA` | `%LOCALAPPDATA%\victory` | Base data directory for shader store, `streamline`, `vkback\dxil-probe.exe`, and `deps` |
| `VKTORY_BIN` | `%LOCALAPPDATA%\victory\bin` | Directory where `build.ps1` stages binaries and `play.ps1` launches from (and `D3D12\D3D12Core.dll` lives) |
| `VKTORY_RUNS` | `%LOCALAPPDATA%\victory\runs` | Directory where timestamped run logs and screenshots are written |
| `VKTORY_DARNER_PATH` | `F:\darner` *(launcher)* | Root directory of optional external `darner` checkout used when Backend = `D3D12 (External darner)` |
| `VKTORY_JOBS` | `6` | Parallel job count passed to `cargo` / CMake by build scripts |
| `DXIL_SPIRV_COMMIT` | `b540c8a2484eecc7c2155994c806bbd8a8706f41` | Pinned `dxil-spirv` commit checked out by `build-dxil-probe.ps1` |
| `STORE_WARM` | `1` *(in `play.ps1`)* | Set to `0` to skip `store-warm.ps1` (`vk-store warm`) before launch |
| `AUTOPRESS` | `1` *(in `play.ps1`)* | Set to `0` to disable automatic title-screen keypresses during boot |
| `VKB_DXIL_PROBE` | `<BinDir>\dxil-probe.exe` | Override path to `dxil-probe.exe` |
| `VKB_SHADER_STORE` | `%LOCALAPPDATA%\victory\shader-store` / data dir | Folder for shared shader store; set `0` to disable recording/warming |
| `VKB_LIVE_CACHE` | `<store>\db` | Folder for per-key SQLite shader translation databases |
| `VKB_TRANSLATE_DIR` | `<BinDir>\translate-dir.exe` | Override path to `translate-dir.exe` |
| `VKB_PRELOAD_JOBS` | logical cores | Worker thread count for `dxil-probe` / `translate-dir` during `vk-store warm` & precompile |
| `VKB_PROGRESS` | `0` | `1` = emit structured line-buffered progress updates from `translate-dir` / `vk-store` (used by `victory preload` UI) |
| `GLSLC` | `glslc` on `PATH` | Compiler used by `vkback`'s `build.rs` for `.comp`/`.vert`/`.frag` shaders |

### Upscaling (DLSS / CAS), Ray Tracing, Resolution & Display

| Variable | Default | Description |
|---|---|---|
| `VKTORY_CONSOLE` | `series-x` | Console model reported to title: `series-x` (13.5 GB / 4K) or `series-s` (8 GB / lower res) |
| `VICTORY_MENU_DLSS` | `off` | Saved DLSS tier (`off`, `quality`, `balanced`, `performance`, `ultraperformance`, `dlaa`); translated to `VICTORY_DLSS` + `VICTORY_DLSS_MODE` at startup |
| `VICTORY_DLSS` | `0` | `1` = enable NVIDIA Streamline Vulkan DLSS SR when `sl.interposer.dll` is present |
| `VICTORY_DLSS_MODE` | auto from render ratio | Explicit DLSS tier (`dlaa`, `quality`, `balanced`, `performance`, `ultraperformance`) |
| `VICTORY_DLSS_PRESET` | default | NVIDIA DLSS model preset letter (`a`..`m`) passed to `DlssOptions` |
| `VICTORY_STREAMLINE_DIR` | `%LOCALAPPDATA%\victory\streamline\bin\x64` | Directory containing `sl.interposer.dll` and Streamline DLSS plugins |
| `VICTORY_SHARPEN` | `0` | Live 5-tap linear-light CAS sharpening percentage (`0..=100`) in Vulkan `present_scale.comp` |
| `VICTORY_MENU_RT` | `on` | Saved ray tracing toggle (`on` / `off`, mirrors `-RayTracing` / `--rt`) |
| `VKB_RT_OFF` | `0` | `1` = disable software RT BVH builder compilation and dispatches |
| `VICTORY_BVH_BUILDER` | `1` *(when RT on)* | `1` = enable software RT BVH builder |
| `VICTORY_BVH_MISS` | `0` *(1 when RT off)* | `1` = short-circuit RT ray traversal to miss when RT is disabled |
| `VICTORY_SHADOW_LIFT` | `0` *(`25` when `-RayTracing off`)* | Live dark-shadow lift percentage (`0..=100`) in Vulkan present scaling shader |
| `VICTORY_RENDER_1080P` | unset | `1` = patch retail Series X executable for 1080p scene rendering + 1440p output *(requires `series-x`)* |
| `VICTORY_NATIVE_1440P` | unset | `1` = patch retail Series X executable for native `2560x1440` SDR output *(requires `series-x`)* |
| `VICTORY_NATIVE_SIZE` | `2560x1440` | Custom `WxH` target output resolution used with `VICTORY_NATIVE_1440P` / `VICTORY_MENU_RES` |
| `VICTORY_NATIVE_WIDE` | unset | `1` = experimental ultrawide aspect scaling at 1440p height |
| `VICTORY_DISPLAY` | `borderless` | Startup window mode: `borderless`, `fullscreen`, or `windowed` |
| `VICTORY_DISPLAY_MODE` | `3840x2160` (`series-x`) / `1920x1080` (`series-s`) | Reported console display dimensions |
| `VICTORY_FULLSCREEN` | `keep` | Fullscreen aspect handling: `keep`, `fill`, or `stretch` |
| `VICTORY_FULLSCREEN_BARS` | `1` | `0` = disable aspect letterbox/pillarbox bars in fullscreen |
| `VICTORY_FRAME_INTERVAL_MS` / `_US` | Title default | Target frame pacer interval in ms (`0` = uncapped) or microseconds |
| `VICTORY_FRAME_INTERVAL_DRAWS` | unset | Apply frame interval override only on frames with `>= N` draws (keeps intros/menus at 30 fps) |
| `VICTORY_TITLE_FPS` / `VICTORY_MENU_FPS` | auto / `60` (`none`, `120`, `60`, `30`) | Simulation step override and live F1 menu FPS limit |
| `VKB_PRESENT_MODE` | `auto` | Live Vulkan swapchain present mode: `auto`, `immediate`, `mailbox`, or `fifo` *(runtime switch)* |
| `VICTORY_PRESENT_PACE` | `1` | `0` = disable EWMA present pacing |

### GPU, Memory, VRAM, Performance & `umem`

| Variable | Default | Description |
|---|---|---|
| `VICTORY_HOST_GPU` | `nvidia` on Windows | Shader lowering target: `nvidia` (Wave32, non-RDNA) or `amd` (Wave64, RDNA) |
| `VICTORY_ADAPTER` | auto (discrete GPU) | Select Vulkan GPU by device index or case-insensitive name substring |
| `VICTORY_VRAM_BUDGET_MB` | Vulkan heap budget | Cap reported device-local VRAM budget in MiB (minimum `2048`) |
| `VKB_GTT_BUDGET_GB` | OS shared GPU budget | Override GTT (shared memory) budget ceiling in GiB for texture residency |
| `VKB_ARENA_BLOCK_MB` | `256` (`128` if VRAM `< 12 GiB`) | Override `vkback` texture arena allocation block size in MiB (`>= 4`) |
| `VICTORY_RT_HEAP_MB` | auto | Custom render-target streaming heap budget override in MiB |
| `VICTORY_KEEP_RAM_GB` | unset | Minimum Windows working-set RAM floor in GiB (`SetProcessWorkingSetSizeEx`) |
| `VICTORY_LOW_COMMIT_MB` | `2048` | Windows available virtual-commit warning floor in MiB (`0` = off) |
| `VICTORY_COMPILE_MEMORY` | `1` | `0` = disable virtual-commit compile admission guard in `compilemem.rs` |
| `UMEM_LAZY_COMMIT_MB` | `4` | Windows lazy `SEC_RESERVE` chunk size in MiB for virtual pool mappings (`0` = eager commit) |
| `UMEM_EVICT` | `1` | Windows background/OOM tiered LRU eviction of idle `umem` chunks back to CPU-only (`0` = off) |
| `UMEM_VRAM_POOL` | `1` | Windows placement of GPU-only pool chunks into `DEVICE_LOCAL` VRAM when headroom exists (`0` = off) |
| `UMEM_LAZY_UNBIND` / `UMEM_LAZY_UNBIND_MS` | `0` / `1000` | Opt-in delayed sparse GPU unbinds up to N ms (forced off by `UMEM_STRICT=1`) |
| `UMEM_BIND_COALESCE` / `UMEM_BIND_MERGE` | `1` | Runtime-switchable pending sparse-bind coalescing and contiguous range merging |
| `VKB_PIPE_THREADS` | `3` during play (`cores - 2` waiting/warming) | Pipeline compilation worker threads |
| `VKB_REC_THREADS` | `3` *(runtime)* | Threads recording taped command lists into Vulkan (`1` = record all commands on renderer thread) |
| `VKB_POOL_TRIM_MS` | `1000` *(runtime)* | Interval between Vulkan command-pool trims under load |
| `VKB_SHADER_OVERLAY` | `1` | `"Compiling shaders N/M"` overlay bar (`0` hides text while draws still wait) |
| `VKB_TEXTURE_SWEEP` | `1` | `0` = disable idle texture eviction sweeps in `residency.rs` |
| `VICTORY_CACHE_CORES` | unset | `1` = pin worker/title scheduling toward larger L3 V-Cache CCD |
| `VICTORY_SUBMIT_CORE` | auto | Dedicated core placement hint for GPU submit thread (`1`, `0`, `ccd1`) |
| `VICTORY_SMALL_COPY` | `1024` | SSE2 small-copy byte threshold in `safecopy.rs` |

### Shader Translator & Cache

| Variable | Default | Description |
|---|---|---|
| `VICTORY_HOST_FLOAT` | `1` on NVIDIA Wave32 | `0` = disable NVIDIA-native float lowering (`MAX_MIN \| LEGACY \| MED3 \| ZERO_SIGN`) for A/B testing |
| `VICTORY_SHADER_LOOP_LIMIT` | `4096` *(in `play.ps1`)* | Loop trip/unroll bound passed to the shader translator |
| `VICTORY_TRANSLATE_JOBS` | auto | Max concurrent shader translations on workers (`N` or `auto`) |
| `VICTORY_SHADER_CACHE_DAYS` | unset | Prune unused cached shader entries older than N days at startup |
| `VICTORY_KEEP_OLD_SHADERS` | unset | `1` = keep older translator shader caches across `TRANSLATOR_VERSION` upgrades |
| `VICTORY_CLEAR_SHADERS` | unset | `1` = one-shot clear of PE shader cache & `.vkcache` files on next start |
| `VICTORY_PRELOAD_SHADERS` | unset | `1` = one-shot shader store warm/preload before launching |
| `VICTORY_LEAVE_OUT` | unset | Comma/whitespace-separated shader or pipeline hashes to skip |
| `VKB_SKIP_FILE` | unset | File containing pipeline/shader hashes to skip |
| `VICTORY_WATER_TILE_APPEND` / `_LOCAL_PLAIN` / `_ALL_WRITE` | `1` | `0` = disable individual Wave32 water lighting/tile passes |
| `VICTORY_MINMAX_NONZERO` / `VICTORY_MED3_CLAMP` / `VICTORY_NAN_SCRUB` / `VICTORY_HDR_CLAMP` | translator defaults | Shader float/clamp/NaN lowering switches (folded into translation fingerprint) |

### Input, Audio, Overlays & Localization

| Variable | Default | Description |
|---|---|---|
| `VICTORY_MENU_LANGUAGE` | auto (system locale) | UI, F1/F2/F3 overlay, and log message language (`auto`, `en`, `zh-CN`; live switchable in `F1 > DISPLAY`) |
| `VICTORY_CONTROLS` | auto | Input preference (`keyboard`, `gamepad`, `dualsense`) |
| `VICTORY_MNK` / `VICTORY_MNK_BINDINGS` | unset (`1` in launcher) / `<home>\bindings.ini` | Customizable mouse & keyboard mapping and bindings file path |
| `VICTORY_NATIVE_MOUSE` / `VICTORY_MENU_MOUSE` | `1` | `0` = disable 1:1 raw mouse hook / menu cursor interactivity |
| `VICTORY_VEHICLE_AUTO_CENTER` | `0` | `1` = keep vehicle camera auto-center enabled in mouse mode (live synced with `F8`) |
| `VICTORY_SHOW_KEYS` | `1` | `1` = render keyboard/mouse button prompts in Scaleform UI when in MNK mode |
| `VICTORY_DUALSENSE` / `VICTORY_HID_PADS` | `0` / `1` | DualSense/DualShock 4 USB+Bluetooth HID & rumble controls |
| `VICTORY_GENERIC_PADS` / `VICTORY_GAMEPAD_SHIM` | `0` | `1` = enable generic USB HID pad / XInput shim routing |
| `VICTORY_MENU_PAD` | `1` | `1` = `L3+R3` opens F1 + pad navigation, `menu` = nav when open, `0` = off |
| `VICTORY_DSP_CONVOLVE` / `VICTORY_DSP_GAIN` | `1` / `1.0` | Async AVX2+FMA mono FFT DSP convolution and gain |
| `VICTORY_XMA_PRIORITY` | unset | Adjust XMA audio worker thread priority |
| `VICTORY_GAMERTAG` | default | Override player gamertag reported by `xuser` |
| `VICTORY_SKIP_MOVIES` / `VICTORY_SKIP_BINK` | off | `1` / `all` skips Bink intro movies on startup |
| `VICTORY_ICON` / `VICTORY_DARK_TITLE` / `VICTORY_DPI_AWARE` / `VICTORY_IME_ENGLISH` / `VICTORY_KEEP_AWAKE` | `1` | Desktop comfort toggles (`0` to opt out) |
| `VICTORY_MENU_FILE` / `_CONSOLE` / `_RES` | `<home>\victory-settings.txt` | Persistent F1 settings file path and saved startup presets |
| `VICTORY_ADVISOR` / `VICTORY_PANEL` / `VICTORY_FPS_LINE` | `0` | Show F2 Advisor / F3 Stats Panel / top-left FPS pill at launch |
| `VICTORY_PANEL_FPS` / `_GAME` / `_PICTURE` / `_GPU` / `_MEMORY` / `_CPU` / `_SPECS` / `_COST` / `_GRAPHS` | `1` *(per section)* | Live toggles for individual F3 Stats Panel sections (`0` = hide section) |
| `VICTORY_UI_PCT` / `VICTORY_HUD_SIDE` / `VICTORY_OVERLAY_OPACITY` | auto / `right` / `25` | Overlay scaling %, corner (`left`, `right`, `bottom-left`, `bottom-right`), and glass opacity (`0`, `25`, `50`, `75`) |
| `VICTORY_SAVE_DATA` / `VICTORY_SAVE_SHARE` | `<data>\<title id>` / `<game>\Saves` | Active save directory and ZIP export/import folder used by F1 Tools |

### HLE, DirectStorage, Diagnostics & Debugging

| Variable | Default | Description |
|---|---|---|
| `VICTORY_ALLOW_MODDED` | `0` | `1` = allow modified title executables |
| `VICTORY_SKIP_FILE_CHECK` / `VICTORY_ARCHIVE_CHECK` | `0` / `1` | Skip package file verification / `.rpf` header verification at startup |
| `VICTORY_TITLE_WATCHDOG` / `VICTORY_QUIET_WATCHDOG` | `0` / `1` | Title 30 s stall watchdog opt-in & log quiet mode |
| `VICTORY_STARTUP_PRIORITIES` / `VICTORY_TITLE_AFFINITY` / `VICTORY_TITLE_SLOW_SPREAD` | defaults | Title thread scheduling & CPU affinity (`fast`/`free`/`keep`) in `kernel.rs` |
| `VICTORY_FILE_BUFFERED` / `VICTORY_READ_BOUNCE` | `0` | File I/O buffering and 8 MiB user bounce buffer options in `files.rs` |
| `VICTORY_DSTORAGE_WORKERS` / `VICTORY_MAP_THREADS` | auto | Worker counts for DirectStorage and parallel `xmem` mapping (set `1` for conservative serialization) |
| `VICTORY_DSTORAGE_*` | defaults | DirectStorage staging/queue controls (`_STAGING_MB`, `_STAGING_NEXT`, `_PRIORITY`, `_POLL_WAIT_US`, `_BUFFERS`, `_BUFFER_BUDGET`) |
| `VKB_STATS` | `1` *(in `play.ps1`)* | `1` = print per-present `vk.log` pipeline, memory, and `umem` statistics |
| `VKB_DEBUG_UTILS` | `0` | `1` = enable `VK_EXT_debug_utils` Vulkan object names and command-buffer pass/op labels (`-DebugUtils`) |
| `VKB_PRESENT_CALL` | unset | `1` = diagnostic override forcing single-plane Plane 0 output and disabling 2-plane compositing *(keep unset for normal play)* |
| `VKB_STRICT` / `UMEM_STRICT` | `0` | `1` = abort on rule-32 errors / disable lazy unbinds so GPU faults surface immediately |
| `VKB_SYNC` / `VKB_SYNC_OPS` | `0` | `1` = global sync / submit-and-wait per op (slow; used to isolate hangs/device lost) |
| `VKB_NO_PIPELINE_CACHE` | `0` | `1` = ignore disk `VkPipelineCache` |
| `VKB_LAT` | `0` | `1` = record per-frame latency trace (`greenfield/tools/frec/frames.py`) |
| `UMEM_MEMREPORT` / `UMEM_TIMELINE` / `UMEM_BINDLOG` | `0` | Memory breakdown, hole classification timeline, and sparse bind trace logs |
| `VKB_LIVE_SHOT` | `<RunDir>\shot` | Prefix for F9 screenshots, F7 `shot.probe.txt` probes, and `.toggle` / `.watch` trigger files |
| `VICTORY_TIMER_LOG` / `VICTORY_FAULT_ASK` / `RUST_LOG` | `0` / unset | Frame-pacer logging, fault query diagnostics, and `tracing` filter |

---

## Differences Between Original VKtory and VKtory-Nvidia

Upstream **VKtory** targets **Linux + AMD RDNA4 (RX 9070 XT) under Wine/Proton + Mesa RADV**, with 16 GB+ VRAM and Wave64 hardware subgroups. **VKtory-Nvidia** adapts the entire stack to run natively on **Windows 10/11 + NVIDIA GPUs**:

| Area | Original VKtory (Upstream) | VKtory-Nvidia |
|---|---|---|
| **OS & Bridge** | Windows PE inside Wine/Proton talking to Linux `libvkback_unix.so` (`unixlib`) | Native Windows `victory.exe` loading `vkback_unix.dll` via `LoadLibraryW` (`vktory_dispatch`) + `VK_KHR_win32_surface` + D3D12 Agility SDK matching |
| **Unified Memory (`umem`)** | Linux `memfd`/`dma-buf` + `mmap(MAP_FIXED)` + `USERFAULT` assumptions | Win32 `CreateFileMappingW` + `VirtualAlloc2(MEM_RESERVE_PLACEHOLDER)` + `MapViewOfFile3` / `UnmapViewOfFile2` + `VK_EXT_external_memory_host`, placeholder split/coalescing, and contiguous `Lookup::extend` mapping coalescing |
| **WDDM 16 GB RAM Cap** | Assumes large Linux GTT (~15+ GB) | Handles WDDM's 50% physical RAM shared GPU cap (~7.3–7.9 GiB on 16 GB PCs) via 4 MiB `SEC_RESERVE` lazy chunks, Vectored Exception Handler materialization, single-flush batched LRU chunk eviction (`UMEM_EVICT`), CPU-only OOM fallback, and `DEVICE_LOCAL` VRAM pool placement (`UMEM_VRAM_POOL`) |
| **8 GB VRAM & ReBAR** | Tuned for 16 GB VRAM / RADV BAR | Non-ReBAR 214 MiB BAR fallback for `dbuf0` (~240 MiB); adaptive 128 MiB arena blocks on `< 12 GiB` GPUs with empty-block reclamation; 25% free VRAM headroom + 88% WDDM VRAM usage ceiling |
| **NVIDIA Vulkan Quirks** | Fixed 64-lane subgroups (`VUID` mismatch on NVIDIA); per-pipeline samplers; `D16_UNORM_S8_UINT`; 4 B uniform/storage alignment | Conditional `RequiredSubgroupSize` when `min == max == 32`; canonical `SamplerPool` deduplication (respecting NVIDIA's `maxSamplerAllocationCount = 4000`); `D16S8` probe falling back to `D32_SFLOAT_S8_UINT`; separate CBV vs SRV/UAV alignment (`view_align(cbv)`); skip opaque BDA capture replay on `0x10de` |
| **Upscaling & RT Control** | Console upscaler + always-on software RT BVH builder | NVIDIA **Streamline Vulkan DLSS SR** (`umem::streamline`, `vkback::streamline`, FidelityFX interposer) + live **5-tap CAS Sharpen** + **Ray Tracing On/Off** (`--rt`, `-RayTracing`, `VICTORY_MENU_RT`) |
| **Shader Lowering** | RDNA Wave64 (`is_rdna = true`), RADV subgroup rules | Default Windows `nvidia` Wave32 profile (`VICTORY_HOST_GPU`), Wave64→Wave32 folded lowering, Wave32 water/particle shader rewrites, NVIDIA native float lowering (`VICTORY_HOST_FLOAT`), `dxil-probe.exe` MSVC build (`--subgroup-min 32 --subgroup-max 32`) |
| **Windows Runtime Fixes** | Wine `d3d12.dll` / X11/Xwayland windowing | Inbox Win10 `d3d12.dll` root-signature flag mask (`0x3ff`), D3D12 Agility SDK SM 6.6 manifest support, DWM `DisableProcessWindowsGhosting`, keep-awake, case-insensitive file lookup, `odd-origin blend.frag` OOB guard, multi-worker DirectStorage hardening, prewarm pipeline + 30 s `VkPipelineCache` persistence |
| **Series S & 2-Plane Compositing** | Single-plane output tuned for Series X | Series S `SW_64KB_R_X` (`RDNA2_S`) XOR tiling, `E5B9G9R9 -> B10G11R11` NVIDIA RT/UAV stand-in, `ClearUAV`, coherent image `VolatileTexel` (`0x800`), `was_drawn` vs. clear tracking, and automatic linear-light 2-plane compositing (4K HUD over 1080p 3D world) |
| **User Experience** | Shell scripts (`tools/*.sh`) + `vktory.conf` | Full WPF GUI launcher (`tools/launcher.ps1`), Win32 shader precompile progress window (`victory preload`), localized 7-page F1 Vulkan settings menu, F2 advisor, F3 telemetry panel (`en`/`zh-CN`), `F6`/`F7`/`F9` diagnostics, `VK_EXT_debug_utils` + RenderDoc/Nsight switches, KBM prompts, DualSense/DS4 HID, async AVX2 audio DSP, Series X 1080p/1440p patches |

See [docs/learnings/nvidia-windows.md](docs/learnings/nvidia-windows.md) for measured RTX 3070 benchmarks and hardware notes (including cross-SM `vk-scopetest` L1 coherence verification).

---

## Additions from Other Versions & Community Forks

In addition to direct native Windows/NVIDIA engineering, this repository incorporates upstream updates and ported community work adapted cleanly to `vkback` / `umem`:

- **Ported from [Darner](https://git.gtahub.st/TrustNo1/Darner) (adapted to the Vulkan backend):**
  - **Shader Precompilation Progress Window:** Standalone `victory preload` (`apps/victory/src/preload_ui.rs`) and `-Preload` / Launcher **Precompile All** workflow driving `vk-store` / `translate-dir` structured progress (`VKB_PROGRESS`, `VKB_PRELOAD_JOBS`).
  - **Streamline DLSS, CAS Sharpening & Agility SDK Support:** `Get-NVIDIA-DLSS.cmd` (`tools/get-dlss.ps1`), NVIDIA Streamline `v2.14.16` Vulkan DLSS Super Resolution (`greenfield/umem/src/streamline.rs`, `greenfield/vkback/src/streamline/`, `crates/victory-hle/src/modules/fidelityfx.rs`), live 5-tap linear-light CAS sharpen (`present_scale.comp`), and `Get-D3D12.cmd` (`D3D12SDKVersion`/`D3D12SDKPath` dynamic matching in `apps/victory/src/main.rs`) plus optional external `darner` D3D12 runner support in `tools/launcher.ps1`.
  - **Replaced F1 / F2 / F3 Menu & Overlay UX + i18n:** Unified 7-page F1 menu (`PICTURE`, `VULKAN`, `DISPLAY`, `STATS PANEL`, `CONTROLS`, `TOOLS`, `ADVANCED`), per-section F3 telemetry toggles, `Autodetect` + `Undo`, hardware-aware bottleneck advisor rules, and `en` / `zh-CN` UI localization (`locales/`).
  - **Ray Tracing On / Off (`--rt`, `-RayTracing`, `VICTORY_MENU_RT`):** Launcher, CLI, and F1 Picture toggle to cleanly disable BVH builds (`VKB_RT_OFF=1`), short-circuit ray misses (`VICTORY_BVH_MISS=1`), and lift non-RT shadow bias (`VICTORY_SHADOW_LIFT=25`).
  - **Performance & Stability Optimizations:** Lightweight commit-headroom compile admission (`compilemem.rs`), `low_commit` warning monitor (`present/low_commit.rs`), EWMA present pacing (`present/pace.rs`), SSE2 `safecopy` (`crates/victory-gpu/src/safecopy.rs`), L3/submit-core pinning (`crates/victory-gpu/src/cores.rs`), `VICTORY_TRANSLATE_JOBS`, `VICTORY_RT_HEAP_MB` budget scaling, and XAsync/BCPack/GPU hot-path cleanups.

- **From upstream [`vktory6/VKtory`](https://github.com/vktory6/VKtory):**
  - Renderer CPU hot-path optimizations: zero-copy `ViewRef`/`ResolvedRef`, flat primary view-heap table, fused `Job::Null`/address updates, per-slot dirty masks (`SlotMasks`), negative `SlotCache` miss caching, and FIFO idle texture sweep queues (`idle::Unnamed`).
  - Per-heap VRAM/GTT residency splitting (`let_go_from` / `back_to_vram`), off-thread debug trigger polling (`vkback-triggers`), non-blocking bounded `bindlog` channel, striped `SentSlots` batch heap sync, null-descriptor fallback cleanup, BVH whole-triangle node reads, raw twin DXIL fix, and Vulkan validation/sync fixes.

- **Adapted from `VIctory-NVIDIA` (`trustno1-coder`):**
  - Vulkan-native **F1 Settings Menu**, **F2 Bottleneck Advisor**, **F3 Stats Panel**, persistent `victory-settings.txt`, and ZIP save export/import (`save_share.rs`).
  - Native 1:1 mouse aiming (`mousehook`), customizable `bindings.ini` (`mnk`), Scaleform GFx keyboard/mouse button prompts, generic/Stadia/DualSense controller support & XInput shim, desktop window polish (icon, dark title bar, DPI awareness, English IME, Bink skip).
  - Wave64→Wave32 folded lowering (`fold.rs`, `cost.rs`) and DXIL bitcode optimizer upgrades (`LICM`, `single_latches`, iterative `Bdd::ite`).
  - Pipeline/shader skiplist (`VICTORY_LEAVE_OUT`), HLE/DirectStorage/buffered-file/bounce-read controls, watchdog silencing (`VICTORY_TITLE_WATCHDOG`), `VICTORY_ADAPTER` GPU picker, `VICTORY_VRAM_BUDGET_MB`, draw-gated `VICTORY_FRAME_INTERVAL_DRAWS`, preflight archive/file checks, and shader cache pruning (`VICTORY_SHADER_CACHE_DAYS`).

- **Adapted from `foxhound` (`readmet3xt-lab/foxhound`) & `cool_fox` (`DoubleGhosty/cool_fox`):**
  - Asynchronous partitioned-FFT AVX2+FMA mono audio DSP convolver (`crates/victory-hle/src/modules/dsp/convolve.rs`), restoring reverb, TVs, and phone-call audio.
  - Retail Series X `native_1440p` / `VICTORY_RENDER_1080P` render patches (`apps/victory/src/native_1440p.rs`) and frame-rate cap unlocker (`crates/victory-loader/src/frame_rate.rs`).
  - DualShock 4 / DualSense / DualSense Edge USB + Bluetooth HID & rumble (`crates/victory-hle/src/modules/gameinput/hid.rs`).
  - Wave32 water tile-append/light-writer passes and NVIDIA native float lowering (`VICTORY_HOST_FLOAT`).

---

## Credits & License

VKtory-Nvidia builds upon the work of many authors and open-source projects:

- **[VIctory](https://github.com/Marvisak/VIctory)** — Created and maintained by **Marvisak (Marvis)** alongside all VIctory contributors listed in [CREDITS.md](CREDITS.md).
- **[VKtory](https://github.com/vktory6/VKtory)** — Upstream direct-Vulkan renderer (`vkback`), unified memory (`umem`), `frame`, `vicrec`, and ongoing optimization/correctness work.
- **[Darner](https://git.gtahub.st/TrustNo1/Darner)** — Windows D3D12 successor/fork and contributors (`TrustNo1` / `trustno1-coder`, the "scarlett" fork contributors, and everyone credited in Darner's `CREDITS.md`), from which the Win32 shader precompilation UI, Streamline DLSS + CAS pipeline design, D3D12 Agility SDK loader integration, rebuilt localized F1/F2/F3 menu UX, Ray Tracing On/Off switches, and core/memory/pacer optimizations were ported to the Vulkan backend.
- **Community Forks:**
  - **VIctory-NVIDIA** (`trustno1-coder`) — F1/F2/F3 UI & persistent settings architecture, Wave32/DXIL optimizations, native KBM/prompts/controllers, adapter/budget/cache controls.
  - **foxhound** (`readmet3xt-lab/foxhound`) & **cool_fox** (`DoubleGhosty/cool_fox`) — AVX2 audio DSP convolver, native 1440p/1080p Series X patches, FPS unlocker, DualSense HID, NVIDIA Wave32 shader fixes.
  - **fxceless**, **Duff**, **avatarmanz**, **Belobug**, **DexNom**, **Slaktarn700**, **Texbirds**, **myokex** (`victory-amd`), **XCL** (`ivall`), and all contributors listed in [CREDITS.md](CREDITS.md).
- **Dependencies & Prior Art:** **dxil-spirv** ([HansKristian-Work/dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv), MIT), **NVIDIA Streamline SDK** (runtime download via `Get-NVIDIA-DLSS.cmd`), **Microsoft D3D12 Agility SDK** (runtime download via `Get-D3D12.cmd`), **vkd3d-proton**, **DXVK**, **shadPS4**, **Wine/Proton**, **LunarG Vulkan SDK / shaderc (`glslc`)**, and **ash**.
- *Disclosure:* Portions of the native Windows/NVIDIA backend porting, launcher tooling, and cross-fork integrations were developed with AI coding assistance.

**License:** GNU General Public License v3.0 or later ([LICENSE](LICENSE)), matching VIctory, VKtory, and Darner. Existing copyright notices in individual source files remain unchanged; full contributor attribution is preserved in [CREDITS.md](CREDITS.md).
