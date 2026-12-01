# README NOT UPDATED

AI model used: Gemini 4 Neon Extra High

No tests has been made yet. Expect personal tests in 3 days

<details>

<summary>Full Gemini message</summary>

### 1. Native Windows + NVIDIA Architecture Changes

- **Zero-copy unified memory (`umem`) — `os.rs`, `lib.rs`, `binds.rs`, `mapping.rs`**
  - Replaced Linux `dma-buf` + `mmap(MAP_FIXED)` with Win32 section + placeholder virtual memory (`CreateFileMappingW`, `VirtualAlloc2(MEM_RESERVE_PLACEHOLDER)`, `MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)`, `UnmapViewOfFile2(MEM_PRESERVE_PLACEHOLDER)`, `MEM_COALESCE_PLACEHOLDERS`) imported into Vulkan via `VK_EXT_external_memory_host`.
  - Supports in-place import of existing committed `VirtualAlloc` blocks (including `MEM_WRITE_WATCH` blocks from `XMemVirtualAlloc`), releases Vulkan `VkBuffer`/`VkDeviceMemory` before unmapping OS backings, aligns sparse suballocations to 64 KiB, and skips `BUFFER_DEVICE_ADDRESS_CAPTURE_REPLAY` opaque address requests on NVIDIA (`vendor_id == 0x10de`).
  - Enables `VK_KHR_win32_surface`, `VK_EXT_memory_priority`, and `VK_EXT_pageable_device_local_memory` when offered by the driver.
- **Native Windows bridge (no Wine) — `vkback-unix/src/lib.rs`, `umem.rs`, `xmem.rs`, `vklive.rs`**
  - `vkback-unix` now compiles as a native Windows DLL (`vkback_unix.dll`) exporting `vktory_dispatch(_funcs, op, args)` with `victory_gpu::unixgate::Dispatcher` ABI over the shared `codes.rs` table.
  - `victory.exe` loads `vkback_unix.dll` directly via `LoadLibraryW` + `GetProcAddress`, reserves the pool window with `MEM_RESERVE_PLACEHOLDER`, maps/unmaps pools directly via `umem::pool_show`/`pool_hide`, and passes the native Win32 `HWND` to `win32.rs` (`VK_KHR_win32_surface`).
- **NVIDIA Vulkan renderer (`vkback`) & tools — `dev.rs`, `layout.rs`, `pipejob.rs`, `residency.rs`**
  - **214 MiB non-ReBAR BAR fallback:** `dbuf0` is ~240 MiB on NVIDIA descriptor sizes, exceeding the RTX 3070's 214 MiB BAR heap (`memoryHeaps[2]`). `Dev::buffer_bar` now checks `req.size <= bar_heap_size / 2` and falls back to `HOST_VISIBLE | HOST_COHERENT` (`memoryTypes[3]`) on non-ReBAR GPUs while preserving BAR placement on ReBAR GPUs.
  - **4,000 sampler cap fix (`maxSamplerAllocationCount = 4000`):** Added canonical `SamplerPool` deduplication on `Dev` and only bind declared static samplers in descriptor set 2 (verified on RTX 3070: 5,000 pipeline layouts reuse 2 `VkSampler` handles instead of crashing at ~444 pipelines).
  - **Wave32-only subgroup handling:** `pipejob.rs` records the device's `(min, max)` subgroup range and omits `RequiredSubgroupSize` when `min == max` (preventing `VUID-02760` on NVIDIA's fixed 32-lane warps).
  - **8 GB VRAM budget scaling:** `umem::Memory::device_vram_budget()` queries the largest `DEVICE_LOCAL` heap (`7.83 GiB`) and `residency.rs` scales free headroom / RT reserve proportionally for `< 12 GiB` GPUs.
  - Ported Windows OS primitives across `selfread.rs`, `lat.rs`, `live.rs` (`renderdoc.dll`), `hotkey.rs`, `tmem.rs`, `restore.rs`, `memrestore.rs`, `rawdesc.rs`, and `shader/tools.rs`.
- **Shader pipeline & `dxil-probe.exe` — `lower.rs`, `probe.cpp`**
  - `set_vkback_host()` defaults to `(max_wave = 32, is_rdna = false)` on Windows and `(64, true)` on Linux (overridable via `VICTORY_HOST_GPU=nvidia|amd`, hashed into `translation_fingerprint()`).
  - `probe.cpp` builds with MSVC and accepts `--subgroup-min` / `--subgroup-max` (default `32, 32` on `_WIN32`).
  - Documented measured RTX 3070 hardware facts (including cross-SM memory coherence via `vk-scopetest`) in `docs/learnings/nvidia-windows.md`.

---

### 2. Roadmap Improvements Applied

1. **Skip GPU sparse binds for `host_range` pool windows (`docs/ROADMAP.md`, `greenfield/umem/src/lib.rs`):** Avoids unnecessary sparse page-table updates for CPU-only pool mappings.
2. **Negative miss cache for "not a view" descriptor slots (`slotcache.rs`, `live/slots.rs`):** Unified `SlotCache` (16-entry `recent` page cache + direct `NotAView` caching + packed `SlotFlags`) skips repeated resolve/null work on non-view slots in O(1) without scanning descriptors or touching `miss_cache`.
3. **Only bind declared static samplers in set 2 (`layout.rs`):** Eliminates dummy immutable sampler bindings when a pipeline uses fewer than 9 static samplers.
4. **Move debug trigger file polling off the renderer thread (`triggers.rs`, `live/present.rs`, `switches.rs`):** Background `vkback-triggers` thread polls `.rdc`/`.gpuprof`/`.texcheck`/`.dump`/`.trace`/`.skip`/`.toggle`/`.probe` into an atomic bitmask (`take()`), leaving normal presents with zero filesystem syscalls on the renderer thread.
5. **Wake pending fence/remap waiters if the renderer stops or panics (`vkback-unix/src/lib.rs`):** Prevents deadlocks on title threads if the Vulkan renderer exits unexpectedly.
6. **Ignore host XInput controllers during scripted `VICTORY_KEYS_FILE` runs (`gameinput.rs`)** and **log + count silenced DSP stream commands (`dsp.rs`)**.

---

### 3. Windows Build & Run Scripts

- `tools/vktory.example.ps1` — local config template (copy to git-ignored `vktory.local.ps1`).
- `tools/build-dxil-probe.ps1` — clones pinned `dxil-spirv` (`b540c8a2`) and builds `dxil-spirv-c-shared.dll` + `dxil-probe.exe` via CMake + MSVC.
- `tools/build.ps1` — builds and stages all 7 native artifacts into `%LOCALAPPDATA%\victory\bin`.
- `tools/store-warm.ps1` & `tools/play.ps1` — shader store warming and native launch workflow (documented in `README.md`).

---

### 4. Verification Results (RTX 3070, No Game Files)

| Check | Result |
| --- | --- |
| `.\tools\build-dxil-probe.ps1` | **PASS** — `dxil-probe.exe` + `dxil-spirv-c-shared.dll` built |
| `.\tools\build.ps1 -Jobs 6` | **PASS** — all 7 binaries staged in `%LOCALAPPDATA%\victory\bin` (`victory.exe`, `vkback_unix.dll`, `vk-store.exe`, `translate-dir.exe`, `rect-gs.exe`, `dxil-probe.exe`, `dxil-spirv-c-shared.dll`) |
| `cargo xtask policy` & `cargo test -p xtask` | **PASS** — `asset policy: 539 files ok`, `6/6` tests passed |
| `greenfield` `vkback --test policy` | **PASS** — `6/6` (`file_size`, `toggles_registered`, `list_commands_go_through_the_tape`, `unix_call_codes_come_from_codes_rs`) |
| `umem` unit + live RTX 3070 sparse zero-copy test | **PASS** — `16/16` (including `umem_windows_nvidia_end_to_end`) |
| `frame` & `vicrec` unit tests | **PASS** — `10/10` |
| `vkback` unit + live RTX 3070 GPU tests | **PASS** — `146/146` + both ignored GPU tests (`gpu_detile_matches_the_cpu_detile`, `gpu_only_wait_value_is_read_through_umem`), including live 240 MiB BAR fallback + 5,000-pipeline sampler pool test and end-to-end `dxc -> dxil-probe --vkmm --subgroup-min 32 --subgroup-max 32 -> coherent::device_scope -> VkPipeline` on RTX 3070 |
| `spirv-val.exe --target-env vulkan1.3` on `dxil-probe.exe` output | **PASS** — exit `0` (`2496` bytes valid Vulkan 1.3 SPIR-V) |
| `vk-scopetest.exe 18 8` on RTX 3070 | **PASS** — empirically confirmed Ampere L1 returns up to `56,729` stale cross-SM loads in CU scope vs `0` stale loads / `0/8` wrong roots with `coherent.rs` device-scope patching |
| `victory-core`, `victory-formats`, `victory-pe`, `victory-loader` | **PASS** — `148/148` |
| `victory-gpu --features diagnostics` | **PASS** — `121/121` (`1` ignored) |
| `victory-hle --features diagnostics` (incl. live `umem_backs_gpu_allocations` loading `vkback_unix.dll` on RTX 3070) | **PASS** — `170/170` (`2` benchmarks ignored) |
| `cargo clippy -D clippy::correctness` on `umem` & `vkback-unix` | **PASS** — `0` correctness issues |
| `victory-shader --lib` | `294` passed (incl. `wave64_tests`, `permlane_tests`, `diff_tests`, `cube_lod_tests`), `5` ignored; `45` D3D12-harness tests failed only because inbox Windows 10 `d3d12.dll` caps at SM 6.5 (`0x65`) without the DirectX Agility SDK (`43` tests) and Vulkan SDK's newer `dxil.dll` rejected PSV0 in `2` validator tests — none affect the Vulkan + `dxil-spirv` runtime path. |

---

### Usage (Once Game Files Are Available)

```powershell
Copy-Item tools\vktory.example.ps1 vktory.local.ps1   # set $env:VKTORY_GAME and $env:VKTORY_BCPACK
.\tools\play.ps1                                      # warms the shader store, then launches victory.exe natively
```
</details>

# VKtory

VKtory runs an Xbox Series title on Linux under Wine/Proton, with a **direct Vulkan backend**
instead of a Direct3D 12 translation layer. The name is VIctory + Vulkan: it is a fork of
[VIctory](https://github.com/Marvisak/VIctory) (see [CREDITS.md](CREDITS.md)).

This is a port of the title's platform layer, not an emulator. The title's own x64 code runs
natively. VKtory supplies what the console would: a loader, high-level implementations of the
console's system libraries, and a renderer that executes the title's GPU work on a PC GPU.

**Nothing from the title is included.** You need your own, legally obtained copy of the title. The
repository holds no game files, shaders, captures, saves or data tables (see
[docs/asset-policy.md](docs/asset-policy.md)).

## ⚠️ Expectations: read this first

**VKtory is a work in progress for developers. It is not ready to play.**

- **Not 30 fps yet.** The title targets 30 fps. On the reference system (RX 9070 XT) the reference scenes run at
  roughly 22-23 fps, with long stalls and hitches while the world streams in. See
  [docs/ROADMAP.md](docs/ROADMAP.md) for the current numbers.
- **Not at console parity yet.** Lighting, ray tracing, LOD transitions and other effects still differ from the
  console in places, some things are missing (e.g. headlights cast no light), and there are known visual bugs.
  The list of known issues is in the roadmap.
- **No builds are published.** There are no releases, binaries or installers, and there won't be until it is
  ready. You build it yourself, and you need your own copy of the title.
- **Expect crashes, black screens and breaking changes.** Interfaces, formats and scripts change without notice.
- **Only one target system** (Linux + AMD RDNA4 with RADV, see [Target system](#target-system)). Other hardware
  may not work at all.

If you want to help get it there, start with [CONTRIBUTING](#contributing) and
[PHILOSOPHY.md](PHILOSOPHY.md). If you want to play the game, this is not for you yet.

## How it works

| Part | Where | What it does |
|---|---|---|
| Loader | `crates/victory-loader`, `crates/victory-pe` | Maps the title's executable and DLLs, resolves imports, patches the few sites that need it |
| HLE | `crates/victory-hle` | The console system libraries (memory, files, DirectStorage, input, audio, saves, timers, ...) |
| umem | `greenfield/umem`, `greenfield/wine/umem-*` | Title memory *is* GPU memory, at the console's addresses: the GPU reads title memory where the title wrote it, with no per-frame copies |
| vkback | `greenfield/vkback`, `greenfield/wine/vkback-unix` | The renderer: records the title's command lists straight into Vulkan, runs on the Unix side of Wine (a unixlib) |
| Shader translator | `crates/victory-shader` | Console RDNA ISA to DXIL; `dxil-spirv` then makes SPIR-V |
| Frame tools | `greenfield/frame`, `greenfield/vicrec` | Decoding, replay and statistics for recorded frames |

`crates/victory-gpu` and parts of `crates/victory-hle` still carry pieces of the original D3D12
path. They are being slimmed down (see the roadmap).

## Status (2026-11-30)

Measured on the reference system: AMD RX 9070 XT (RDNA4, 16 GB), 31 GB RAM, Mesa/RADV 26.3, Linux
7.x, KWin/Wayland (the title runs through Xwayland), Proton 11.

**Works:**

- The title boots, plays its intro and runs its world. All rendering goes through vkback.
- The prison cell scene renders with the title's own ray-traced indirect light (its BVH builder and
  walkers, translated, at the console's wave sizes).
- The boat scene and its cutscenes render correctly: shore and sea, the boat floats, faces animate,
  hair and glass look right.
- Free roam after the boat mission is reachable. Audio plays, autosaves are written and load.
- Shaders that are not translated yet make the draw wait (a small overlay shows the progress)
  instead of being dropped. Translations are kept in a shader store across runs.
- No crash in a 45-minute play session.

**Performance** (goal: a stable 30 fps, every frame at or under 33.3 ms):

| Scene | fps | Frame time |
|---|---|---|
| Boat scene, world start with cutscenes, every frame counted | 23.1 | mean 43.5 ms, p99 164 ms |
| Prison cell, steady state | 22-23 | mean 42.7-45.1 ms, p90 58-61 ms |

For comparison, the D3D12 path this started from ran the same world at 62-68 ms a frame. In the
prison cell both the GPU (~35 ms a frame, mostly ray-tracing and GI compute) and the renderer thread
(~33 ms of CPU) are over budget. In the boat scene the worst frames come from streaming.

**Known issues:**

- Frame-time spikes while the world streams in; occasional multi-second stalls.
- Car headlights cast no light.
- After 30+ minutes, parts of the static world can turn black (reloading a save fixes it).
- The player character's voice is silent in phone calls.
- LOD cross-fades draw both levels.
- No vsync yet: frame-time variation reaches the screen directly.
- The first start after a translator change is slow while shaders are translated again.

The full list of open work, with what is known and where to start: [docs/ROADMAP.md](docs/ROADMAP.md).

## Target system

**Linux with an AMD RDNA4 GPU (RX 9070 XT) on RADV is the target.** Every design decision and every
optimisation is made for this exact system, and that will not change.

Fixes for NVIDIA or other GPUs, other drivers, or a Windows port are welcome **only if** they do not
limit how far the code can be optimised for the target system and do not make the code worse or
messier. Changes that add vendor branches through hot paths, lowest-common-denominator designs,
abstraction layers for other platforms, or extra maintenance burden on the target path will not be
merged, however useful they are elsewhere. Work on other platforms happens in your own fork first (see
[Contributing](#contributing)).

## Building

### Windows + NVIDIA (native Vulkan, no Wine)

Requirements:

- Windows 10/11 x86-64 with an NVIDIA GPU (Vulkan 1.3+ driver supporting `VK_EXT_external_memory_host`, `VK_EXT_descriptor_buffer`, `VK_EXT_mesh_shader`, `VK_KHR_win32_surface`).
- Rust via rustup (`rust-toolchain.toml` pins the exact MSVC toolchain).
- Visual Studio 2022 C++ Build Tools (MSVC x64) and CMake.
- LunarG Vulkan SDK (`glslc`, validation layers, Vulkan headers/tools).
- Git (for cloning `dxil-spirv` once).
- Your own copy of the title and the BCPack constant tables (below).

```powershell
Copy-Item tools\vktory.example.ps1 vktory.local.ps1   # edit paths (git-ignored)
.\tools\build-dxil-probe.ps1                          # once: builds dxil-spirv + dxil-probe.exe
.\tools\build.ps1                                     # builds victory.exe, vkback_unix.dll, vk-store.exe, translate-dir.exe, rect-gs.exe
```

Running natively on Windows:

```powershell
.\tools\play.ps1                                      # warms shader store, then launches victory.exe natively
.\tools\play.ps1 -RunSecs 300 -NoAutoPress
```

See [docs/learnings/nvidia-windows.md](docs/learnings/nvidia-windows.md) for measured NVIDIA/Windows findings (non-ReBAR 214 MiB BAR fallback, 4,000 sampler cap pooling, wave32-only subgroup control, `VK_EXT_external_memory_host` + sparse zero-copy).

### Linux + AMD RADV (Wine/Proton)

Requirements:

- Linux on x86-64, Mesa/RADV, a Vulkan 1.3 driver with the extensions vkback asks for (it says
  which one is missing at start).
- Rust via rustup; `rust-toolchain.toml` pins the version and the `x86_64-pc-windows-msvc` target.
- [cargo-xwin](https://github.com/rust-cross/cargo-xwin) for the Windows (PE) side.
- `glslc` (shaderc) for vkback's helper shaders.
- git, cmake, ninja and a C++17 compiler for dxil-probe (built once).
- Proton (Experimental or 10+).
- Your own copy of the title, and the BCPack format tables (below).

```sh
cp tools/vktory.example.conf vktory.conf   # then set your paths (vktory.conf is git-ignored)
tools/build-dxil-probe.sh                  # once: dxil-spirv + dxil-probe into the data dir
tools/build.sh                             # victory.exe, libvkback_unix.so, translate-dir, rect-gs, vk-store
```

Native unit tests of the pure crates:

```sh
cargo test -p victory-shader -p victory-formats -p victory-core -p xtask   # xtask: the asset policy
(cd greenfield && cargo test -p umem -p frame -p vkback --lib)
```

GPU tests and the translator's on-card tests (wave64, VALU, waterfall) need the GPU; the latter run
under Proton (see `tools/proton-run.sh` and [docs/tools.md](docs/tools.md)).

**BCPack tables.** The title's DirectStorage textures are BCPack-compressed. The decoder needs the
format's constant tables (entropy models, rank tables, BC7 control words, dictionaries). They cannot
be derived and are not ours to ship, so they are not in this repository. Point
`VICTORY_BCPACK_TABLES` at a tables file you have (the layout is documented at `Tables::parse` in
`crates/victory-formats/src/bcpack.rs`). Without it, BCPack reads fail loudly.

## Running

```sh
tools/play.sh            # store warm-up, then the title; press-A is automatic until the world shows
RUN_SECS=300 tools/play.sh
```

Each start gets a run folder under `VKTORY_RUNS` with `log.txt` (PE side) and `vk.log` (vkback). F9
in the game window marks a moment: a line in `vk.log` and a screenshot in the run folder. Every
switch (`VKB_*`, `UMEM_*`, `VICTORY_*`) is documented where it is read, and listed in
`greenfield/tools/policy/toggles.txt`.

## Contributing

**Don't ask for permission first: fork, build it, and show it working.** Pick an item from
[docs/ROADMAP.md](docs/ROADMAP.md) or anything else you want to work on, including NVIDIA, Intel or Windows
support, and do it in your own fork. Once you have something that works and is measured, open a pull request
and we talk about merging it. Issues are for bugs you can show and findings you measured, not for asking
whether something would be accepted.

**Expect slow answers.** This is a one-person project. Issues and pull requests can sit without a reply for
days; that is not a rejection.

**Keep the game out of issues, pull requests and comments.** No screenshots, videos, game files, shader dumps
or captures, and no story, characters, places or other game content. Describe problems technically: the scene
("the boat start", "the prison cell"), what renders wrong, frame times, logs with our own messages. Technical
identifiers our tools print (shader hashes, pass and shader names) are fine. Posts that break this get edited or
removed.

What keeps a fork mergeable:

1. Read [docs/AGENTS.md](docs/AGENTS.md). It holds the codebase rules (for people and coding agents
   alike), each with the incident behind it, and the learnings index in
   [docs/learnings/](docs/learnings/README.md).
2. **One topic per pull request.** Two unrelated fixes are two pull requests.
3. **Performance claims need measurements:** the standard scene, before and after, interleaved runs
   (A B B A), frame-time statistics from the latency trace (`VKB_LAT`, read with
   `greenfield/tools/frec/frames.py`), and the machine you measured on. Changes that touch what is
   drawn need before/after screenshots at fixed points.
4. **The console is the reference.** A fix names the console behaviour it reproduces. A change whose
   only evidence is "it looks better" is not a fix.
5. Never commit anything from the title: no game files, shaders, captures, dumps or saves. `cargo
   xtask policy` checks the tree.

Issues and pull requests go to the project page: https://github.com/vktory6/VKtory

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE). Copyright notices in individual files stay as
their authors wrote them; contributors are listed in [CREDITS.md](CREDITS.md).
