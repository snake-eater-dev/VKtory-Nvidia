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

**VKtory-Nvidia** is a native **Windows + NVIDIA direct Vulkan** fork of [VKtory](https://github.com/vktory6/VKtory) (itself a direct-Vulkan fork of [VIctory](https://github.com/Marvisak/VIctory)).

This is a port of an Xbox Series title's platform layer, not an interpreter or D3D12 translation wrapper: the title's x64 binary runs natively on Windows while VKtory-Nvidia provides the PE loader, console high-level system libraries (HLE), RDNA ISA-to-DXIL-to-SPIR-V shader translator, unified memory manager (`umem`), and a direct Vulkan renderer (`vkback` / `vkback_unix.dll` loaded in-process via `LoadLibraryW`, with no Wine or Proton required).

> **Nothing from the title is included.**
> You need your own legally obtained copy of the title and the BCPack constant tables (`VICTORY_BCPACK_TABLES`). This repository contains no game files, shaders, captures, saves, or data tables (see [docs/asset-policy.md](docs/asset-policy.md)).

---

## Expectations: Read First

- **Work in progress — build from source.** There are no prebuilt releases or installers.
- **Keep game content out of issues and PRs.** Never attach screenshots of game content, videos, game files, shader dumps, captures, story spoilers, character names, or locations. Describe issues strictly in technical terms (logs, tool errors, frame timings, shader hashes/pass names).
- **Expect rough edges.** While boot, shader caching, audio DSP, input, and Vulkan rendering work on tested hardware, long sessions, heavy streaming, or 8 GB VRAM cards can still hit visual bugs, frame-time hitches, or crashes depending on drivers and system RAM.

---

## Architecture Overview

| Component | Location | Role |
|---|---|---|
| **Loader & PE Bridge** | `apps/victory`, `crates/victory-loader`, `crates/victory-pe` | Maps the title executable/DLLs, applies optional native resolution/FPS patches, and loads `vkback_unix.dll` directly on Windows |
| **Console HLE** | `crates/victory-hle` | High-level implementations of Xbox Series OS APIs (virtual memory, files, DirectStorage, async audio DSP convolution, keyboard/mouse & HID controllers, saves, timers) |
| **GPU Bridge** | `crates/victory-gpu` | Command-list capture/tape bridge, frame pacing, startup settings (`victory-settings.txt`), and render resolution overrides |
| **Unified Memory (`umem`)** | `greenfield/umem` | Win32 section + placeholder virtual memory (`VK_EXT_external_memory_host`), lazy `SEC_RESERVE` paging, batched tiered eviction, and `DEVICE_LOCAL` VRAM pool placement |
| **Vulkan Backend (`vkback`)** | `greenfield/vkback`, `greenfield/wine/vkback-unix` | Direct Vulkan 1.3+ renderer compiled to `vkback_unix.dll`, including automatic 2-plane display compositing (4K UI/HUD over 1080p 3D world), non-ReBAR BAR fallback, sampler pooling, in-game `F1`/`F2`/`F3` overlays, `F6`/`F7` diagnostics, `VK_EXT_debug_utils` labels, and empty-arena reclamation |
| **Shader Pipeline** | `crates/victory-shader`, `greenfield/vkback/translate`, `dxil-probe.exe` | Translates console RDNA ISA to DXIL (default Wave32 host profile on Windows NVIDIA), then compiles to Vulkan SPIR-V via `dxil-spirv` |
| **Launcher & Scripts** | `tools/launcher.ps1`, `tools/launch.cmd`, `tools/play.ps1`, `tools/build.ps1` | Native Windows WPF GUI launcher, build scripts, and shader store pre-warming workflow |

---

## Target Specifications

**Tested reference system:** Windows 10/11 x86-64, **NVIDIA GeForce RTX 3070** (Ampere, 8 GB GDDR6, non-ReBAR 214 MiB BAR), 16 GB system RAM, Vulkan 1.3+ NVIDIA driver.

| Spec | Minimum | Recommended |
|---|---|---|
| **Operating System** | Windows 10 (22H2+) or Windows 11 x86-64 *(upstream Linux + AMD RADV Wine/Proton scripts also remain in `tools/`)* | Windows 11 x86-64 |
| **GPU & Driver** | NVIDIA Turing / Ampere / Ada / Blackwell with Vulkan 1.3+ driver supporting `VK_EXT_external_memory_host`, `VK_EXT_descriptor_buffer`, `VK_EXT_mesh_shader`, `VK_KHR_win32_surface`, `VK_EXT_memory_priority`, and `VK_EXT_pageable_device_local_memory` *(Resizable BAR optional)* | NVIDIA GPU with 12 GB+ VRAM and Resizable BAR enabled |
| **VRAM** | **8 GB** *(tuned with 128 MiB arena blocks, 88% WDDM VRAM ceiling, empty arena reclamation; use Series X `VICTORY_RENDER_1080P=1` or Series S profile)* | **12 GB+** *(for stock Series X 4K profile)* |
| **System RAM** | **16 GB** *(handled via 4 MiB lazy `SEC_RESERVE` commits, CPU-only OOM fallback, and tiered `umem` eviction under Windows WDDM's 50% shared GPU memory cap)* | **32 GB+** *(greatly reduces eviction churn under heavy streaming)* |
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
| **PowerShell 5.1+** *(built into Windows)* | Runs all build scripts (`tools/*.ps1`) and the WPF GUI launcher |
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
   - `vk-store.exe`
   - `translate-dir.exe`
   - `rect-gs.exe`
   - `dxil-probe.exe` and `dxil-spirv-c-shared.dll` (copied from `%LOCALAPPDATA%\victory\vkback` if present)

4. **Verify tests & policy checks (optional):**
   ```powershell
   cargo xtask policy
   cd greenfield
   cargo test --lib -p frame -p umem -p vkback
   cargo test -p vkback --test policy
   cd ..
   powershell -NoProfile -ExecutionPolicy Bypass -File tools\launcher.ps1 -SelfTest
   ```
   *(On Windows, pass `--lib` to `umem` tests because its integration test targets Linux `libc`.)*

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

## Play Instructions

### Option 1: GUI Launcher (Recommended)

Double-click [tools/launch.cmd](tools/launch.cmd) or run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -STA -File tools\launcher.ps1
```

The launcher provides 4 configuration tabs (*Paths & Setup*, *Display, Input & Console*, *GPU, Memory & Performance*, *Run Behavior & Diagnostics*), saves state to `%LOCALAPPDATA%\victory\launcher.json`, and supports **Load / Export `vktory.local.ps1`**, **Warm Shaders**, **Rebuild**, and **Open Latest Run**.

### Option 2: Command Line (`tools/play.ps1`)

```powershell
# Warm shader store and launch (uses vktory.local.ps1)
.\tools\play.ps1

# Launch using the Xbox Series S profile (8 GB / lower res, no RT by default)
.\tools\play.ps1 -Console series-s

# Timed 5-minute run without automatic button pressing
.\tools\play.ps1 -RunSecs 300 -NoAutoPress

# Clear cached translated shaders and Vulkan pipeline cache before launch
.\tools\play.ps1 -ClearShaders

# Capture with Vulkan debug labels + validation / Nsight Systems / RenderDoc
.\tools\play.ps1 -Console series-s -DebugUtils -Validate sync -RunSecs 90
.\tools\play.ps1 -Console series-s -DebugUtils -Nsys -RunSecs 60
```

Common `play.ps1` switches: `-Console series-x|series-s`, `-RunSecs <N>`, `-Strict`, `-NoStoreWarm`, `-NoAutoPress`, `-NoMenu`, `-NoLocalConfig`, `-ClearShaders`, `-Unimplemented trap|zero`, `-DebugUtils`, `-Validate standard|sync`, `-RenderDoc`, `-Nsight`, `-Nsys`.

### Recommended 8 GB VRAM Setup (e.g., RTX 3070)

- **Series X + 1080p/1440p Render Patch (recommended visual/VRAM balance):** Keep `Console = series-x` and enable `VICTORY_RENDER_1080P=1` (*1440p Output, 1080p Scene*). Avoids the heavy 4K temporal targets while preserving Series X behavior.
- **Series S Profile (`-Console series-s`):** Puts the title on its 8 GB / non-RT preset (no standalone `VICTORY_RENDER_1080P` patch needed, see quirks below).
- **Ray Tracing:** There is no standalone live emulator flag to strip ray tracing (`VKB_NO_RTBUILD` applies only to `vk-replay`). Running `series-s` puts the title on its Series S preset (RT off by default), or you can select the non-RT *Performance* mode inside the game's graphics settings.

### Xbox Series S Profile: Quirks & Fixes (Launcher & CLI)

Running `-Console series-s` exercises several Series S–only code paths in the title (`amd_fidelityfx_upscaler_xbox.dll` / FSR 4, tighter memory/streaming budgets, and different GPU formats). Use the settings below when launching **Series S**:

1. **1440p / 1080p Series X render patches are rejected under `series-s`**
   - **Symptom:** `victory.exe` exits immediately with `Error: 1440p output needs the Series X profile`.
   - **Launcher:** On **Display, Input & Console**, set **Console Profile (`VKTORY_CONSOLE`)** to `Series S — 8 GB / lower res` and **Resolution / Render Patch** to `Console Native (no patch)`.
   - **CLI:** Pass `-Console series-s` and make sure neither `vktory.local.ps1` nor your shell sets `VICTORY_RENDER_1080P=1` or `VICTORY_NATIVE_1440P=1` (or pass `-NoLocalConfig`).

2. **Display mode defaults to `1920x1080` and uses 2-plane compositing on Series S (do not force `3840x2160`)**
   - **Quirk:** `VICTORY_DISPLAY_MODE` automatically defaults to `1920x1080` when `series-s` is active (keeping `3840x2160` on `series-x`). Explicitly setting `3840x2160` wastes scarce 8 GB VRAM/GTT headroom. On Series S, the title renders into **two display planes**: Plane 0 (`1920x1080`) for the 3D scene and Plane 1 (`3840x2160`) for 4K intro/loading videos and premultiplied-alpha HUD/UI overlays. `vkback` automatically tracks real draws (`was_drawn`) vs. clears (`[0, 0, 0, 0]`) so intro videos show the 4K plane while 3D gameplay composites the 4K HUD over the 1080p scene in linear light.
   - **Launcher:** On **Display, Input & Console**, leave **Display Mode (`VICTORY_DISPLAY_MODE`)** blank (auto) or set it to `1920x1080`.
   - **CLI:** Leave `$env:VICTORY_DISPLAY_MODE` unset or set `$env:VICTORY_DISPLAY_MODE = "1920x1080"`.

3. **Fast SSD DirectStorage / page-mapping streaming race crashes during loading**
   - **Symptom:** Crashes/breakpoint traps during archive loading (`+0x4da6315` / `+0x4f8377c`) on fast NVMe/SATA SSDs under the Series S memory profile, or OOM/early termination if lazy commits are disabled on 16 GB RAM PCs.
   - **Launcher:** On **Run Behavior & Diagnostics** → **Extra Environment Variables (KEY=VALUE per line, # comments ignored)**, add:
     ```ini
     VICTORY_DSTORAGE_WORKERS=1
     VICTORY_MAP_THREADS=1
     ```
     On **GPU, Memory & Performance**, keep **Lazy Commit Chunk MB (`UMEM_LAZY_COMMIT_MB`)** at `4` (do **not** set `0` on 16 GB RAM machines).
   - **CLI:**
     ```powershell
     $env:VICTORY_DSTORAGE_WORKERS = "1"
     $env:VICTORY_MAP_THREADS = "1"
     .\tools\play.ps1 -Console series-s
     ```

4. **Valid binary `bcpack-tables.bin` is required**
   - **Symptom:** Unpacked/wrong-format (e.g., JSON) tables fail `Tables::parse` in `bcpack.rs`, causing texture corruption or startup/streaming failures.
   - **Launcher:** On **Paths & Setup** → **BCPack Tables (`VICTORY_BCPACK_TABLES`)**, point to your **79,002-byte binary** `bcpack-tables.bin`.
   - **CLI:** Set `$env:VICTORY_BCPACK_TABLES = "F:\path\to\bcpack-tables.bin"` in `vktory.local.ps1` or your shell.

5. **First-run FSR 4 shader stalls & Series S NVIDIA fixes (tiling, coherency, formats, compositing)**
   - **Quirk:** Series S loads `amd_fidelityfx_upscaler_xbox.dll` (FSR 4, 29 compute passes), which Series X does not. The first run compiles those extra shaders at world entry (cached in SQLite for subsequent runs). On NVIDIA GPUs, Series S also relies on a `VK_FORMAT_B10G11R11_UFLOAT_PACK32` stand-in for `DXGI_FORMAT_R9G9B9E5_SHAREDEXP` (DXGI `67`) RT/UAV targets, `ClearUnorderedAccessViewUint`/`Float` (`0x1a8`/`0x1b0`) support, Series S `SW_64KB_R_X` (`RDNA2_S`) XOR texture tiling, `VolatileTexel` (`0x800`) patching on `Coherent` storage image reads/writes, and automatic 2-plane UI compositing—older builds without these render a black 3D scene or miss the HUD/UI.
   - **Launcher:** Click **Rebuild** after pulling updates, then click **Warm Shaders** before **Launch Game**.
   - **CLI:** Run `.\tools\build.ps1`, then launch with `.\tools\play.ps1 -Console series-s` (runs shader warming by default unless `-NoStoreWarm` / `STORE_WARM=0` is passed).

6. **Diagnostic override `VKB_PRESENT_CALL=1` breaks intro videos and hides the HUD**
   - **Quirk:** Setting `VKB_PRESENT_CALL=1` forces single-plane Plane 0 output and disables 2-plane compositing. On Series S, this turns 4K intro/loading screens black and hides the 4K HUD/UI during 3D gameplay (it is only meant for A/B present debugging).
   - **Fix:** Ensure `VKB_PRESENT_CALL=1` is removed from **Run Behavior & Diagnostics** → **Extra Environment Variables** (or unset in your shell / `vktory.local.ps1`) before normal play.

7. **Vulkan validation & debug labels add heavy overhead**
   - **Quirk:** Enabling `-Validate standard|sync` (`vk-validation.log`) or `-DebugUtils` (`VKB_DEBUG_UTILS=1`) substantially lowers frame rate and increases stutter.
   - **Fix:** Leave **DebugUtils** and **Validation** unchecked in Tab 4 of the launcher (and omit `-Validate` / `-DebugUtils` in `play.ps1`) for normal gameplay; use them only when diagnosing synchronization/barrier bugs or taking RenderDoc / Nsight captures.

### In-Game Hotkeys & Overlays

| Key | Action |
|---|---|
| `F1` *(or `L3+R3` when `VICTORY_MENU_PAD=1`)* | Open/close the **7-page Vulkan Settings Menu** (`PICTURE`, `VULKAN / PERF`, `DISPLAY & HUD`, `STATS PANEL`, `CONTROLS`, `TOOLS`, `ADVANCED`). Changes persist to `%LOCALAPPDATA%\victory\victory-settings.txt` (precedence: `CLI / explicit env > victory-settings.txt > defaults`) |
| `F2` | Toggle the **Vulkan Bottleneck Advisor** overlay |
| `F3` | Toggle the **Vulkan Stats Panel** (FPS, p99/max frame times, draws/dispatches, shader compiles, VRAM/GTT usage, PC RAM/CPU%, and 2-minute sparklines) |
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
- `nsys-run.nsys-rep` — NVIDIA Nsight Systems trace when `-Nsys` is enabled

---

## Environment Variable & Options Reference

All `greenfield/` and `crates/victory-gpu/` toggles are also tracked in [greenfield/tools/policy/toggles.txt](greenfield/tools/policy/toggles.txt).

### Paths, Build & Launch

| Variable | Default | Description |
|---|---|---|
| `VKTORY_GAME_DIR` | *(required)* | Folder containing your copy of the title |
| `VKTORY_TITLE_EXE` | *(required)* | Title executable filename inside `VKTORY_GAME_DIR` |
| `VICTORY_BCPACK_TABLES` | *(required for BCPack)* | Path to your `bcpack-tables.bin` constant tables file |
| `VICTORY_HOME` | `%LOCALAPPDATA%\victory` | Root directory for `victory-settings.txt` and `bindings.ini` |
| `VKTORY_DATA` | `%LOCALAPPDATA%\victory` | Base data directory for shader store, `vkback\dxil-probe.exe`, and `deps` |
| `VKTORY_BIN` | `%LOCALAPPDATA%\victory\bin` | Directory where `build.ps1` stages binaries and `play.ps1` launches from |
| `VKTORY_RUNS` | `%LOCALAPPDATA%\victory\runs` | Directory where timestamped run logs and screenshots are written |
| `VKTORY_JOBS` | `6` | Parallel job count passed to `cargo` / CMake by build scripts |
| `DXIL_SPIRV_COMMIT` | `b540c8a2484eecc7c2155994c806bbd8a8706f41` | Pinned `dxil-spirv` commit checked out by `build-dxil-probe.ps1` |
| `STORE_WARM` | `1` *(in `play.ps1`)* | Set to `0` to skip `store-warm.ps1` (`vk-store warm`) before launch |
| `AUTOPRESS` | `1` *(in `play.ps1`)* | Set to `0` to disable automatic title-screen keypresses during boot |
| `VKB_DXIL_PROBE` | `<BinDir>\dxil-probe.exe` | Override path to `dxil-probe.exe` |
| `VKB_SHADER_STORE` | `~/.local/share/victory/shader-store` / data dir | Folder for shared shader store; set `0` to disable recording/warming |
| `VKB_LIVE_CACHE` | `<store>\db` | Folder for per-key SQLite shader translation databases |
| `VKB_TRANSLATE_DIR` | `<BinDir>\translate-dir.exe` | Override path to `translate-dir.exe` |
| `GLSLC` | `glslc` on `PATH` | Compiler used by `vkback`'s `build.rs` for `.comp`/`.vert`/`.frag` shaders |

### Console, Resolution, Display & Frame Pacing

| Variable | Default | Description |
|---|---|---|
| `VKTORY_CONSOLE` | `series-x` | Console model reported to title: `series-x` (13.5 GB / 4K) or `series-s` (8 GB / lower res) |
| `VICTORY_RENDER_1080P` | unset | `1` = patch retail Series X executable for 1080p scene rendering + 1440p output *(requires `series-x`)* |
| `VICTORY_NATIVE_1440P` | unset | `1` = patch retail Series X executable for native `2560x1440` SDR output *(requires `series-x`)* |
| `VICTORY_NATIVE_SIZE` | `2560x1440` | Custom `WxH` target resolution used with `VICTORY_NATIVE_1440P` / `VICTORY_MENU_RES` |
| `VICTORY_NATIVE_WIDE` | unset | `1` = experimental ultrawide aspect scaling at 1440p height |
| `VICTORY_DISPLAY` | `borderless` | Startup window mode: `borderless`, `fullscreen`, or `windowed` |
| `VICTORY_DISPLAY_MODE` | `3840x2160` (`series-x`) / `1920x1080` (`series-s`) | Reported console display dimensions |
| `VICTORY_FULLSCREEN` | `keep` | Fullscreen aspect handling: `keep`, `fill`, or `stretch` |
| `VICTORY_FULLSCREEN_BARS` | `1` | `0` = disable aspect letterbox/pillarbox bars in fullscreen |
| `VICTORY_FRAME_INTERVAL_MS` | Title default | Target frame pacer interval in ms (e.g. `16.667` for 60 fps, `0` = uncapped) |
| `VICTORY_FRAME_INTERVAL_US` | unset | Target frame pacer interval in microseconds |
| `VICTORY_FRAME_INTERVAL_DRAWS` | unset | Apply frame interval override only on frames with `>= N` draws (keeps intro videos at 30 fps) |
| `VICTORY_TITLE_FPS` | auto from interval | Override simulation step cap (`off` or numeric FPS) |
| `VICTORY_MENU_FPS` | `none` | Live & saved F1 menu FPS limit (`none`, `120`, `60`, `30`) |
| `VKB_PRESENT_MODE` | `auto` | Live Vulkan swapchain present mode: `auto`, `immediate`, `mailbox`, or `fifo` |
| `VICTORY_SHADOW_LIFT` | `0` | Live dark-shadow lift percentage (`0..=100`) in Vulkan present scaling shader |

### GPU, Memory, VRAM & `umem`

| Variable | Default | Description |
|---|---|---|
| `VICTORY_HOST_GPU` | `nvidia` on Windows | Shader lowering target: `nvidia` (Wave32, non-RDNA) or `amd` (Wave64, RDNA) |
| `VICTORY_ADAPTER` | auto (discrete GPU) | Select Vulkan GPU by device index or case-insensitive name substring |
| `VICTORY_VRAM_BUDGET_MB` | Vulkan heap budget | Cap reported device-local VRAM budget in MiB (minimum `2048`) |
| `VKB_GTT_BUDGET_GB` | OS shared GPU budget | Override GTT (shared memory) budget ceiling in GiB for texture residency |
| `VKB_ARENA_BLOCK_MB` | `256` (`128` if VRAM `< 12 GiB`) | Override `vkback` texture arena allocation block size in MiB (`>= 4`) |
| `VICTORY_KEEP_RAM_GB` | unset | Minimum Windows working-set RAM floor in GiB (`SetProcessWorkingSetSizeEx`) |
| `UMEM_LAZY_COMMIT_MB` | `4` | Windows lazy `SEC_RESERVE` chunk size in MiB for virtual pool mappings (`0` = eager commit) |
| `UMEM_EVICT` | `1` | Windows background/OOM tiered LRU eviction of idle `umem` chunks back to CPU-only (`0` = off) |
| `UMEM_VRAM_POOL` | `1` | Windows placement of GPU-only pool chunks into `DEVICE_LOCAL` VRAM when headroom exists (`0` = off) |
| `UMEM_LAZY_UNBIND` | `0` | `1` = delay sparse GPU unbinds up to `UMEM_LAZY_UNBIND_MS` (perf opt-in; forced off by `UMEM_STRICT=1`) |
| `UMEM_LAZY_UNBIND_MS` | `1000` | Grace period in ms for `UMEM_LAZY_UNBIND` |
| `UMEM_BIND_COALESCE` | `1` | `0` = flush instead of replacing duplicate pending binds on the same range (runtime toggleable) |
| `UMEM_BIND_MERGE` | `1` | `0` = disable merging contiguous `SparseMemoryBind` ranges before `vkQueueBindSparse` (runtime toggleable) |
| `VKB_PIPE_THREADS` | `3` during play | Pipeline compilation worker threads (scales up while waiting/warming) |
| `VKB_REC_THREADS` | auto | Command-list Vulkan recording worker threads (`1` = record all commands on renderer thread) |
| `VKB_SHADER_OVERLAY` | `1` | `"Compiling shaders N/M"` overlay banner (`0` hides text while draws still wait) |
| `VKB_TEXTURE_SWEEP` | `1` | `0` = disable idle texture eviction sweeps in `residency.rs` |

### Shader Translator & Cache

| Variable | Default | Description |
|---|---|---|
| `VICTORY_HOST_FLOAT` | `1` on NVIDIA Wave32 | `0` = disable NVIDIA-native float lowering (`MAX_MIN \| LEGACY \| MED3 \| ZERO_SIGN`) for A/B testing |
| `VICTORY_SHADER_LOOP_LIMIT` | `4096` *(in `play.ps1`)* | Loop trip/unroll bound passed to the shader translator |
| `VICTORY_SHADER_CACHE_DAYS` | unset | Prune unused cached shader entries older than N days at startup |
| `VICTORY_KEEP_OLD_SHADERS` | unset | `1` = keep older translator shader caches across `TRANSLATOR_VERSION` upgrades |
| `VICTORY_CLEAR_SHADERS` | unset | `1` = one-shot clear of PE shader cache & `.vkcache` files on next start |
| `VICTORY_PRELOAD_SHADERS` | unset | `1` = one-shot shader store warm before launching |
| `VICTORY_LEAVE_OUT` | unset | Comma/whitespace-separated shader or pipeline hashes to skip |
| `VKB_SKIP_FILE` | unset | File containing pipeline/shader hashes to skip |
| `VICTORY_WATER_TILE_APPEND` | `1` | `0` = disable Wave32 water tile-append rewrite |
| `VICTORY_WATER_LOCAL_PLAIN` | `1` | `0` = disable routing local-light water tiles through the plain `_Tiled` pass |
| `VICTORY_WATER_ALL_WRITE` | `1` | `0` = disable Wave32 water light-writer rewrite |
| `VICTORY_MINMAX_NONZERO` / `VICTORY_MED3_CLAMP` / `VICTORY_NAN_SCRUB` / `VICTORY_HDR_CLAMP` | translator defaults | Shader float/clamp/NaN lowering switches (folded into translation fingerprint) |

### Input, Audio & Desktop Comfort

| Variable | Default | Description |
|---|---|---|
| `VICTORY_CONTROLS` | auto | Input preference (e.g. `keyboard` for mouse & keyboard) |
| `VICTORY_MNK` | unset (`1` in launcher) | `1` = enable customizable `bindings.ini` mouse & keyboard mapping |
| `VICTORY_MNK_BINDINGS` | `<home>\bindings.ini` | Explicit path to `bindings.ini` (hot-reloaded by F1 Controls) |
| `VICTORY_NATIVE_MOUSE` | `1` | `0` = disable raw-input 1:1 mouse aiming hook |
| `VICTORY_MENU_MOUSE` | `1` | `0` = disable interactive cursor support in menus/map/radial wheels |
| `VICTORY_VEHICLE_AUTO_CENTER` | `0` | `1` = keep automatic vehicle camera centering active in mouse mode (synced with `F8`) |
| `VICTORY_SHOW_KEYS` | `1` | `1` = render keyboard/mouse button prompts in Scaleform UI when in MNK mode |
| `VICTORY_DUALSENSE` | `0` | `1` = enable DualSense/DualShock 4 HID controller driver & rumble |
| `VICTORY_HID_PADS` | `1` | `0` = disable Sony HID driver opt-out in `gameinput/hid.rs` |
| `VICTORY_GENERIC_PADS` / `VICTORY_GAMEPAD_SHIM` | `0` | `1` = enable generic USB HID pad / XInput shim routing |
| `VICTORY_MENU_PAD` | unset | `menu` = pad navigation inside F1 menu; `1` = also allow `L3+R3` chord to open F1 |
| `VICTORY_DSP_CONVOLVE` | `1` | `0` = disable async AVX2+FMA mono FFT DSP convolution (reverb, phones, TVs) |
| `VICTORY_DSP_GAIN` | `1.0` | Output gain multiplier for DSP convolution |
| `VICTORY_XMA_PRIORITY` | unset | Adjust XMA audio worker thread priority |
| `VICTORY_GAMERTAG` | default | Override player gamertag reported by `xuser` |
| `VICTORY_SKIP_BINK` / `VICTORY_SKIP_MOVIES` | off | `1` / `all` skips Bink intro movies on startup |
| `VICTORY_ICON` / `VICTORY_DARK_TITLE` / `VICTORY_DPI_AWARE` / `VICTORY_IME_ENGLISH` / `VICTORY_KEEP_AWAKE` | `1` | Desktop comfort toggles (`0` to opt out: title icon, dark titlebar, Per-Monitor V2 DPI, English IME lock, prevent display sleep) |

### Overlays, Settings & Save Tools

| Variable | Default | Description |
|---|---|---|
| `VICTORY_MENU_FILE` | `%LOCALAPPDATA%\victory\victory-settings.txt` | Path to persistent F1 settings file |
| `VICTORY_MENU_CONSOLE` | saved from F1 | Saved console profile (`series-x` / `series-s`) |
| `VICTORY_MENU_RES` | `native` | Saved resolution selector (`native`, `720p`, `1080p`, `1440p`, `4k`) |
| `VICTORY_ADVISOR` | `0` | `1` = show F2 Vulkan Bottleneck Advisor at launch |
| `VICTORY_PANEL` | `0` | `1` = show F3 Vulkan Stats Panel & sparklines at launch |
| `VICTORY_PANEL_SECTIONS` | all | Comma-separated visible sections on F3 Stats Panel |
| `VICTORY_FPS_LINE` | `0` | `1` = show compact top-left FPS pill |
| `VICTORY_OVERLAY_OPACITY` | `25` | Overlay glass opacity percentage (`0`, `25`, `50`, `75`) |
| `VICTORY_SAVE_DATA` / `VICTORY_SAVE_SHARE` | `<data>\<title id>` / `<game>\Saves` | Active save directory and ZIP export/import folder used by F1 Tools |

### HLE, DirectStorage, Preflight & Watchdog

| Variable | Default | Description |
|---|---|---|
| `VICTORY_ALLOW_MODDED` | `0` | `1` = allow modified title executables |
| `VICTORY_SKIP_FILE_CHECK` | `0` | `1` = skip startup package file verification |
| `VICTORY_ARCHIVE_CHECK` | `1` | `0` = skip `.rpf` archive header verification on startup |
| `VICTORY_TITLE_WATCHDOG` | `0` | `1` = keep the title's 30 s stall watchdog active (silenced by default to avoid traps during shader stalls) |
| `VICTORY_QUIET_WATCHDOG` | `1` | `1` = suppress periodic watchdog log spam |
| `VICTORY_STARTUP_PRIORITIES` / `VICTORY_TITLE_AFFINITY` / `VICTORY_TITLE_SLOW_SPREAD` | defaults | Title thread scheduling & CPU affinity (`fast`/`free`/`keep`) in `kernel.rs` |
| `VICTORY_FILE_BUFFERED` / `VICTORY_READ_BOUNCE` | `0` | File I/O buffering and 8 MiB user bounce buffer options in `files.rs` |
| `VICTORY_DSTORAGE_WORKERS` | auto | Number of DirectStorage worker threads (set `1` to serialize fast-SSD streaming on Series S) |
| `VICTORY_MAP_THREADS` | auto | Number of parallel page-mapping threads in `xmem` (set `1` alongside `VICTORY_DSTORAGE_WORKERS=1` to avoid SSD mapping races) |
| `VICTORY_DSTORAGE_*` | defaults | DirectStorage staging/queue controls (`_STAGING_MB`, `_STAGING_NEXT`, `_PRIORITY`, `_POLL_WAIT_US`, `_BUFFERS`, `_BUFFER_BUDGET`) |

### Diagnostics & Debugging

| Variable | Default | Description |
|---|---|---|
| `VKB_STATS` | `1` *(in `play.ps1`)* | `1` = print per-present `vk.log` pipeline, memory, and `umem` statistics |
| `VKB_DEBUG_UTILS` | `0` | `1` = enable `VK_EXT_debug_utils` Vulkan object names and command-buffer pass/op labels (`-DebugUtils` in `play.ps1` / launcher) |
| `VKB_PRESENT_CALL` | unset | `1` = diagnostic override forcing single-plane Plane 0 output and disabling 2-plane UI compositing *(keep unset for normal play)* |
| `VKB_STRICT` / `UMEM_STRICT` | `0` | `1` = abort on rule-32 errors / disable lazy unbinds so GPU faults surface immediately |
| `VKB_SYNC` / `VKB_SYNC_OPS` | `0` | `1` = global sync / submit-and-wait per op (slow; used to isolate hangs/device lost) |
| `VKB_NO_PIPELINE_CACHE` | `0` | `1` = ignore disk `VkPipelineCache` |
| `VKB_LAT` | `0` | `1` = record per-frame latency trace (`greenfield/tools/frec/frames.py`) |
| `VKB_POOL_TRIM_MS` | auto | Command-pool trim interval in ms (`0` = trim every retire) |
| `UMEM_MEMREPORT` | `0` | `1` = print per-owner GPU memory breakdown in memory logs |
| `UMEM_TIMELINE` / `UMEM_BINDLOG` | `0` | `1` = record title-memory hole classifications / detailed sparse bind logs |
| `VKB_LIVE_SHOT` | `<RunDir>\shot` | Prefix for F9 screenshots, F7 `shot.probe.txt` pixel history probes, and `.toggle` / `.watch` trigger files |
| `VICTORY_TIMER_LOG` / `VICTORY_FAULT_ASK` | `0` | `1` = log frame pacing timer samples / always call `VirtualQuery` on unguarded write faults |
| `RUST_LOG` | unset | Standard `tracing_subscriber` log filter |

---

## Differences Between Original VKtory and VKtory-Nvidia

Upstream **VKtory** targets **Linux + AMD RDNA4 (RX 9070 XT) under Wine/Proton + Mesa RADV**, with 16 GB+ VRAM and Wave64 hardware subgroups. **VKtory-Nvidia** adapts the entire stack to run natively on **Windows 10/11 + NVIDIA GPUs**:

| Area | Original VKtory (Upstream) | VKtory-Nvidia |
|---|---|---|
| **OS & Bridge** | Windows PE inside Wine/Proton talking to Linux `libvkback_unix.so` (`unixlib`) | Native Windows `victory.exe` loading `vkback_unix.dll` via `LoadLibraryW` (`vktory_dispatch`) + `VK_KHR_win32_surface` |
| **Unified Memory (`umem`)** | Linux `memfd`/`dma-buf` + `mmap(MAP_FIXED)` + `USERFAULT` assumptions | Win32 `CreateFileMappingW` + `VirtualAlloc2(MEM_RESERVE_PLACEHOLDER)` + `MapViewOfFile3` / `UnmapViewOfFile2` + `VK_EXT_external_memory_host`, placeholder split/coalescing, and contiguous `Lookup::extend` mapping coalescing |
| **WDDM 16 GB RAM Cap** | Assumes large Linux GTT (~15+ GB) | Handles WDDM's 50% physical RAM shared GPU cap (~7.3–7.9 GiB on 16 GB PCs) via 4 MiB `SEC_RESERVE` lazy chunks, Vectored Exception Handler materialization, single-flush batched LRU chunk eviction (`UMEM_EVICT`), CPU-only OOM fallback, and `DEVICE_LOCAL` VRAM pool placement (`UMEM_VRAM_POOL`) |
| **8 GB VRAM & ReBAR** | Tuned for 16 GB VRAM / RADV BAR | Non-ReBAR 214 MiB BAR fallback for `dbuf0` (~240 MiB); adaptive 128 MiB arena blocks on `< 12 GiB` GPUs with empty-block reclamation; 25% free VRAM headroom + 88% WDDM VRAM usage ceiling |
| **NVIDIA Vulkan Quirks** | Fixed 64-lane subgroups (`VUID` mismatch on NVIDIA); per-pipeline samplers; `D16_UNORM_S8_UINT`; 4 B uniform/storage alignment | Conditional `RequiredSubgroupSize` when `min == max == 32`; canonical `SamplerPool` deduplication (respecting NVIDIA's `maxSamplerAllocationCount = 4000`); `D16S8` probe falling back to `D32_SFLOAT_S8_UINT`; separate CBV vs SRV/UAV alignment (`view_align(cbv)`); skip opaque BDA capture replay on `0x10de` |
| **Shader Lowering** | RDNA Wave64 (`is_rdna = true`), RADV subgroup rules | Default Windows `nvidia` Wave32 profile (`VICTORY_HOST_GPU`), Wave64→Wave32 folded lowering, Wave32 water/particle shader rewrites, NVIDIA native float lowering (`VICTORY_HOST_FLOAT`), `dxil-probe.exe` MSVC build (`--subgroup-min 32 --subgroup-max 32`) |
| **Windows Runtime Fixes** | Wine `d3d12.dll` / X11/Xwayland windowing | Inbox Win10 `d3d12.dll` root-signature flag mask (`0x3ff`), DWM `DisableProcessWindowsGhosting`, keep-awake, case-insensitive file lookup, `odd-origin blend.frag` OOB guard, prewarm pipeline + 30 s `VkPipelineCache` persistence |
| **Series S & 2-Plane Compositing** | Single-plane output tuned for Series X | Series S `SW_64KB_R_X` (`RDNA2_S`) XOR tiling, `E5B9G9R9 -> B10G11R11` NVIDIA RT/UAV stand-in, `ClearUAV`, coherent image `VolatileTexel` (`0x800`), `was_drawn` vs. clear tracking, and automatic linear-light 2-plane compositing (4K HUD over 1080p 3D world) |
| **User Experience** | Shell scripts (`tools/*.sh`) + `vktory.conf` | Full WPF GUI launcher (`tools/launcher.ps1`), F1 7-page Vulkan settings menu, F2 advisor, F3 telemetry panel, `F6`/`F7` diagnostics, `VK_EXT_debug_utils` + RenderDoc / Nsight / Vulkan validation switches, KBM prompts, DualSense/DS4 HID, async AVX2 audio DSP, Series X 1080p/1440p render patches |

See [docs/learnings/nvidia-windows.md](docs/learnings/nvidia-windows.md) for measured RTX 3070 benchmarks and hardware notes (including cross-SM `vk-scopetest` L1 coherence verification).

---

## Additions from Other Versions & Community Forks

In addition to direct native Windows/NVIDIA engineering, this repository incorporates upstream updates and ported community fork features adapted cleanly to `vkback` / `umem`:

- **From upstream [`vktory6/VKtory`](https://github.com/vktory6/VKtory):**
  - Renderer CPU hot-path optimizations: zero-copy `ViewRef`/`ResolvedRef`, flat primary view-heap table, fused `Job::Null`/address updates, per-slot dirty masks (`SlotMasks`), negative `SlotCache` miss caching, and FIFO idle texture sweep queues (`idle::Unnamed`).
  - Per-heap VRAM/GTT residency splitting (`let_go_from` / `back_to_vram`), off-thread debug trigger polling (`vkback-triggers`), non-blocking bounded `bindlog` channel, striped `SentSlots` batch heap sync, null-descriptor fallback cleanup, BVH whole-triangle node reads, raw twin DXIL fix, and Vulkan validation/sync fixes.

- **Adapted from `VIctory-NVIDIA` (`trustno1-coder`):**
  - In-process Vulkan-native **F1 Settings Menu**, **F2 Bottleneck Advisor**, **F3 Stats Panel**, persistent `victory-settings.txt`, and ZIP save export/import (`save_share.rs`).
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
- **Community Forks:**
  - **VIctory-NVIDIA** (`trustno1-coder`) — F1/F2/F3 UI & persistent settings concepts, Wave32/DXIL optimizations, native KBM/prompts/controllers, adapter/budget/cache controls.
  - **foxhound** (`readmet3xt-lab/foxhound`) & **cool_fox** (`DoubleGhosty/cool_fox`) — AVX2 audio DSP convolver, native 1440p/1080p Series X patches, FPS unlocker, DualSense HID, NVIDIA Wave32 shader fixes.
  - **fxceless**, **Duff**, **avatarmanz**, **Belobug**, **DexNom**, **Slaktarn700**, **Texbirds**, **myokex** (`victory-amd`), and **XCL** (`ivall`) — community fixes and research documented in [CREDITS.md](CREDITS.md).
- **Dependencies & Prior Art:** **dxil-spirv** ([HansKristian-Work/dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv), MIT), **vkd3d-proton**, **DXVK**, **shadPS4**, **Wine/Proton**, **LunarG Vulkan SDK / shaderc (`glslc`)**, and **ash**.
- *Disclosure:* Portions of the native Windows/NVIDIA backend porting, launcher tooling, and cross-fork integrations were developed with AI coding assistance.

**License:** GNU General Public License v3.0 or later ([LICENSE](LICENSE)), matching VIctory and upstream VKtory. Existing copyright notices in individual source files remain unchanged; full contributor attribution is preserved in [CREDITS.md](CREDITS.md).
