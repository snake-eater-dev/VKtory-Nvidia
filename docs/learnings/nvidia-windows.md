# NVIDIA + Windows native Vulkan port

## Current state

Measured on Windows 10/11 x86-64 with an **NVIDIA GeForce RTX 3070** (Ampere, 8 GB GDDR6, driver `616.56`,
Vulkan `1.4.351`, `vendorID = 0x10de`, `deviceID = 0x2484`, LunarG Vulkan SDK `1.4.363.1`, MSVC 14.44).
All core crates (`umem`, `vicrec`, `frame`, `vkback`, `vkback_unix.dll`, `translate-dir.exe`,
`rect-gs.exe`, `dxil-probe.exe`, `vk-store.exe`, `victory.exe`) build and pass unit, policy, and live
RTX 3070 GPU tests natively without Wine/Proton.

## Measured hardware & driver facts (RTX 3070, Windows)

### 1. Memory heaps & 214 MiB BAR without Resizable BAR (*Solid*)

- `memoryHeaps[0]`: **7.83 GiB** (`DEVICE_LOCAL`, OS budget ~7.08 GiB) — `memoryTypes[1, 2]`.
- `memoryHeaps[1]`: **7.96 GiB** (system RAM, OS budget ~7.32 GiB) — `memoryTypes[3]` (`HOST_VISIBLE | HOST_COHERENT`), `memoryTypes[4]` (`+ HOST_CACHED`).
- `memoryHeaps[2]`: **214 MiB** (`DEVICE_LOCAL | HOST_VISIBLE | HOST_COHERENT`) — `memoryTypes[5]`.
- **Impact 1 (`vkback/src/dev.rs` `buffer_bar`):** `dbuf0` (1,245,184 slots, NVIDIA descriptor sizes 4/4/16/16/8/4 bytes, alignment `0x40`) is **240.0 MiB**, exceeding the 214 MiB BAR heap. `Dev::buffer_bar` now checks `req.size <= self.bar_heap_size / 2` and falls back to `HOST_VISIBLE | HOST_COHERENT` (`memoryTypes[3]`) on non-ReBAR GPUs while preserving BAR placement on ReBAR GPUs.
- **Impact 2 (`umem` & `vkback/src/residency.rs`):** `umem::Memory::device_vram_budget()` queries the largest `DEVICE_LOCAL` heap (`memoryHeaps[0]`, 7.83 GiB) instead of `Kind::Vram`'s heap (which may be BAR or host RAM). `over_line()` scales VRAM free headroom (`max(budget/5, 768 MiB)`) and render-target reserve (`budget/4`) on cards with `< 12 GiB` VRAM budget so 8 GB cards retain ~3.8 GiB for streamed textures instead of ~80 MiB.

### 2. `maxSamplerAllocationCount = 4000` (*Solid*)

- RTX 3070 reports `limits.maxSamplerAllocationCount = 4000` (all NVIDIA GPUs).
- Previously `layout::with_samplers` created 9 fresh `VkSampler`s per pipeline (~18,000 samplers over ~2,000 pipelines), exhausting the cap after ~444 pipelines (`VK_ERROR_TOO_MANY_OBJECTS`).
- **Fix (`vkback/src/dev.rs` `SamplerPool` + `vkback/src/layout.rs`):** Immutable static samplers are deduplicated by canonical sanitized key on `Dev::sampler_pool`, and set 2 only binds the static samplers each pipeline's shaders actually declare. Verified on RTX 3070: 5,000 pipeline layouts reuse 2 `VkSampler` handles.

### 3. Subgroup size is fixed at 32 lanes (*Solid*)

- RTX 3070 reports `subgroupSize = 32`, `minSubgroupSize = 32`, `maxSubgroupSize = 32`.
- Requesting `requiredSubgroupSize = 64` fails Vulkan validation (`VUID-02760`) and pipeline creation.
- **Fix:**
  - `vkback/src/pipejob.rs` records the device's `(min, max)` subgroup range and omits `VkPipelineShaderStageRequiredSubgroupSizeCreateInfo` when `min == max`.
  - `crates/victory-shader/src/emit/lower.rs` `set_vkback_host()` defaults to `max_wave = 32, is_rdna = false` on Windows (overridable via `VICTORY_HOST_GPU=nvidia|amd`, hashed into `translation_fingerprint()`).
  - `greenfield/vkback/tools/probe.cpp` accepts `--subgroup-min N --subgroup-max N` (defaulting to `32, 32` on `_WIN32`).

### 4. Zero-copy title memory via `VK_EXT_external_memory_host` + Win32 placeholders (*Solid*)

- Replaces Linux `dma-buf` + `mmap(MAP_FIXED)` with `CreateFileMappingW(INVALID_HANDLE_VALUE)` + `VirtualAlloc2(MEM_RESERVE_PLACEHOLDER)` + `MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)` + `UnmapViewOfFile2(MEM_PRESERVE_PLACEHOLDER)` + `VK_EXT_external_memory_host` (`HOST_ALLOCATION_EXT`, `memoryTypes[4]`).
- Empirically verified on RTX 3070: `vkQueueBindSparse` binds host-imported `VkDeviceMemory` into a 128 GiB sparse `title_window` buffer (`sparseAddressSpaceSize = 1 TiB`, sparse alignment `64 KiB`) with full bidirectional CPU <-> GPU zero-copy coherency across aliased Win32 views.
- Note on Vulkan validation layers: NVIDIA's `vkGetBufferMemoryRequirements` on sparse buffers reports `memoryTypeBits = 0x2` (device-local only) even though binding `HOST_ALLOCATION_EXT` (`memoryTypes[4]`) via `vkQueueBindSparse` succeeds (`VK_SUCCESS`) and is coherent in hardware.
- `VK_EXT_external_memory_host` requires freeing the Vulkan `VkBuffer` and `VkDeviceMemory` **before** unmapping/closing the OS backing (`reap`/`reap_all`/`free_raw_chunk`).
- Existing `VirtualAlloc` committed blocks (including `MEM_WRITE_WATCH` blocks from `XMemVirtualAlloc`) are imported in-place via `VK_EXT_external_memory_host`.

### 5. `BUFFER_DEVICE_ADDRESS_CAPTURE_REPLAY` opaque address rejection (*Solid*)

- RTX 3070 rejects arbitrary user-chosen `VkBufferOpaqueCaptureAddressCreateInfo` values (`BIAS_REQUEST = 0x400_0000_0000`) with `VK_ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS` (`-1000257000`).
- `umem` skips `DEVICE_ADDRESS_CAPTURE_REPLAY` on NVIDIA (`vendor_id == 0x10de`) and uses window 0's natural BDA as `device_bias`.

### 6. Native Windows bridge & presentation (no Wine) (*Solid*)

- `greenfield/wine/vkback-unix` compiles as a native Windows DLL (`vkback_unix.dll`) exporting `vktory_dispatch(_funcs, op, args)` with the exact `victory_gpu::unixgate::Dispatcher` signature over the shared `greenfield/wine/codes.rs` table.
- `victory-hle` (`umem.rs`) and `victory-gpu` (`vklive.rs`) load `vkback_unix.dll` via `LoadLibraryW` + `GetProcAddress` when not running under Wine, and pass Win32 `HWND` directly to `vkback::present::win32` (`VK_KHR_win32_surface`).
- `VK_EXT_memory_priority` + `VK_EXT_pageable_device_local_memory` are enabled when offered so Windows WDDM handles VRAM oversubscription gracefully.

### 7. Cross-SM memory coherence (`vk-scopetest`) (*Solid*)

Measured with `vk-scopetest 18 8` (262,144 leaves, 8,192 workgroups of 32, 8 rounds per mode) on RTX 3070 (Ampere):

| Mode | Loads / Stores | Stale sibling loads | Wrong roots |
| --- | --- | ---: | ---: |
| 0 | CU / CU | 387 | 8 / 8 |
| 1 | Device / CU | 0 | 0 / 8 |
| 2 | CU / Device | 413 | 8 / 8 |
| 3 | Device / Device (`coherent.rs`) | 0 | 0 / 8 |
| 4 | CU / CU (pre-read) | 56,729 | 8 / 8 |
| 5 | Device / CU (pre-read) | 0 | 0 / 8 |
| 6 | CU / Device (pre-read) | 41,877 | 8 / 8 |
| 7 | Device / Device (pre-read) | 0 | 0 / 8 |

- NVIDIA Ampere's per-SM L1 cache behaves identically to AMD RDNA4's CU cache for cross-workgroup reductions/BVH climbs: CU-scoped loads return tens of thousands of stale lines even when stores are device-scoped.
- Keeping `vkback/src/coherent.rs`'s SPIR-V `Volatile` patching active on NVIDIA is **mandatory** and eliminates 100% of stale loads across all rounds.

### 8. WDDM 50% RAM Shared GPU cap & first-touch lazy `umem` (*Solid*)

- Windows WDDM hard-caps Vulkan's Shared System GPU Memory (`memoryHeaps[1]`) at 50% of physical RAM (**7.96 GiB** on a 16 GB PC, OS budget ~7.32 GiB).
- At boot, the title maps ~3.92 GiB of direct GPU heaps plus its entire **6,236 MB** `TileHeap` physical pool (`0xe20800000`) up front (`10.0+ GiB` total), causing eager `vkAllocateMemory(HOST_ALLOCATION_EXT)` to fail with `OutOfMemory(GttCached)` and abort at boot.
- **Fix (`umem/src/lazy.rs`, `umem/src/os.rs`, `victory-hle/src/modules/umem.rs`):**
  - Windows pool chunks use **4 MiB** `CreateFileMappingW(PAGE_READWRITE | SEC_RESERVE)` sections (0 bytes of RAM, pagefile commit, and WDDM GPU memory while untouched).
  - First CPU access faults into `umem`'s Vectored Exception Handler (`lazy.rs`), committing the section, importing via `VK_EXT_external_memory_host`, updating lock-free `Lookup` records (`set_backing`), binding title views into the sparse window, and committing CPU views before resuming execution.
  - First GPU access (`locate`/`locate_span`/`memory_of`/`backing_of`), GPU-only views (`pool_view_gpu_only`), DirectStorage `pool_window`, `safecopy` (`victory_gpu::set_lazy_fault`), and kernel `ReadFile` (`OP_ENSURE`) all materialize lazily touched chunks transparently.
  - `residency.rs` scales GTT headroom to `max(budget/10, 512 MiB)` on `< 12 GiB` GTT heaps so VRAM textures are not falsely refused at boot.
- **Verified live on RTX 3070 (16 GB RAM):** Title boots cleanly with 0 `umem`/pool errors, translates shaders, and presents 3840x2160 frames at **30.0 fps (33.3 ms median)** with `VRAM 1150/7250 MB` and `GTT 5758/7490 MB`.

### 9. Windows 10 inbox `d3d12.dll` rejects SM 6.6 directly-indexed root-signature flags (*Solid*)

- Windows 10 22H2 inbox `C:\Windows\System32\d3d12.dll` (`10.0.19041.3570`, pre-SM 6.6) rejects `D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED` (`0x400`) and `SAMPLER_HEAP_DIRECTLY_INDEXED` (`0x800`) in `D3D12SerializeVersionedRootSignature` with `0x80070057` (`E_INVALIDARG`: `"Unsupported bit-flag set (root signature flags c00)."`).
- `victory-gpu` / `vkback` never hands the serialized blob to a host D3D12 device (`vkback` reads bindings from shader FSSM/DXIL metadata), so returning `E_INVALIDARG` from `D3D12SerializeVersionedRootSignature` leaves the title's effect root-signature slot null and crashes worker threads during `Game Init`.
- **Fix (`crates/victory-gpu/src/root.rs`):** Try full non-console flags first (unchanged on Win11 22H2+ / Agility SDK / Wine); if the host `d3d12.dll` rejects flags above bit 9 (`0x3ff`), log once and retry masked to `INBOX_WIN10_FLAGS` (`0x3ff`). Any remaining failure is logged loudly with HRESULT, flags, and `ID3DBlob` text.

### 10. NVIDIA lacks `VK_FORMAT_D16_UNORM_S8_UINT` (`nvoglv64.dll` divide-by-zero) (*Solid*)

- Console DXGI formats `118..=120` (`D16_UNORM_S8_UINT` and its depth/stencil views) map to `VK_FORMAT_D16_UNORM_S8_UINT` on AMD RDNA, which supports it.
- NVIDIA RTX 3070 reports `optimalTilingFeatures = 0` for `VK_FORMAT_D16_UNORM_S8_UINT` (offering `D16_UNORM`, `D24_UNORM_S8_UINT`, and `D32_SFLOAT_S8_UINT`). Passing `D16_UNORM_S8_UINT` to `vkCreateImage` triggers `STATUS_INTEGER_DIVIDE_BY_ZERO` (`0xc0000094`) inside `nvoglv64.dll`.
- **Fix (`vkback/src/fmt.rs`, `vkback/src/dev.rs`, `vkback/src/imgmake.rs`):** `Dev::new` / `Dev::from_umem` probes `D16_UNORM_S8_UINT` for `DEPTH_STENCIL_ATTACHMENT`; when unsupported, `fmt::dxgi` maps DXGI `118` and depth-capable `119`/`120` to `VK_FORMAT_D32_SFLOAT_S8_UINT` (matching `D24_UNORM_S8_UINT` on RADV, supported by `twin.rs`, `copysub.rs`, `pipejob.rs`, and all Vulkan GPUs). `make_image` also refuses empty `optimal_tiling_features` before calling `vkCreateImage`.

### 11. Separate storage vs uniform offset alignment on NVIDIA (`bufview.rs`) (*Solid*)

- RTX 3070 reports `minStorageBufferOffsetAlignment = 16`, `minTexelBufferOffsetAlignment = 16`, and `minUniformBufferOffsetAlignment = 64` (vs `4` for all three on RADV).
- Previously `VulkanBackend::view_align` used `max(storage, uniform) = 64` for every buffer view, forcing thousands of 16-byte-aligned SRVs and UAVs into `exact_buf` shadow copies and writeback dispatches.
- **Fix (`vkback/src/bufview.rs`):** `view_align(cbv)` requires `minUniformBufferOffsetAlignment` only for CBVs (`cbv == true`) and `minStorageBufferOffsetAlignment` (16 B on NVIDIA) for SRV/UAV storage buffers.

### 12. NVIDIA Wave32 shader correctness, native float lowering, and quality-of-life features (*Solid*)

- **Wave32 shader fixes (`crates/victory-shader`):**
  - `emit/water_tile_append.rs` (`VICTORY_WATER_TILE_APPEND=0` and `VICTORY_WATER_LOCAL_PLAIN=0` opt-outs) and `emit/water_light_writers.rs` (`VICTORY_WATER_ALL_WRITE=0` opt-out) rewrite console 64-lane water tile append/light-writer passes to safe 32-lane Vulkan subgroups when `host_max_wave() == 32` and route local-light water tiles through the plain `_Tiled` pass.
  - Ten 64-thread `scene_kernel` water/volumetric/particle shader digests (`emit/mod.rs`) widen safely with group barriers on 32-lane hosts, and `emit_program`'s loop-retry guard respects `lower::host_max_wave()`.
  - `resource.rs` tracks per-instruction lane guards (`guards[block][inst]`) and `restored_lanes` (`s_or_b64` / `s_or_b32` exec restores), fixing dead-lane descriptor join exclusions and `valu` restored-lane tracking.
- **NVIDIA native float lowering (`VICTORY_HOST_FLOAT`, `crates/victory-shader`):**
  - `set_vkback_host_for(max_wave, is_rdna)` automatically calls `set_host_nvidia(!is_rdna && max_wave == 32)`, enabling `MAX_MIN | LEGACY | MED3 | ZERO_SIGN` (never `FRACT`) via `host_float()` while preserving exact console zero sign (`rdna::ZERO_SIGN`) and hashing into `translation_fingerprint()` / `host_settings()`. Set `VICTORY_HOST_FLOAT=0` to disable for A/B comparison.
- **Native 1440p / 1080p render mode (`apps/victory/src/native_1440p.rs`, `victory-gpu`):**
  - `VICTORY_NATIVE_1440P=1` (and `VICTORY_RENDER_1080P=1`) patches the retail Series X image (checked by BLAKE3 hash before writing) for `2560x1440` SDR output, avoiding the 4K temporal pass and reducing VRAM pressure on 8 GB cards.
  - `victory-gpu/src/draw.rs` + `list.rs` emit a temporary `3840x2160` viewport (keeping the `2560x1440` scissor via `vkback/src/viewport.rs`) for frontend screens that project against the legacy 4K canvas.
- **Frame-rate unlock, audio DSP, Sony HID, display modes, and fault retry:**
  - `VICTORY_FRAME_INTERVAL_MS=<ms>` (with `victory-loader/src/frame_rate.rs` + `victory-gpu/src/frame.rs`) unlocks the title's 30 fps cap and simulation min-step (`VICTORY_TITLE_FPS=off|<fps>` override, `VICTORY_TIMER_LOG=1` pacing log).
  - `victory-hle/src/modules/dsp/convolve.rs` computes 2048-point partitioned FFT mono convolution asynchronously on per-stream worker threads using AVX2+FMA (`VICTORY_DSP_CONVOLVE=0` opt-out, `VICTORY_DSP_GAIN` default `1.0`).
  - `victory-hle/src/modules/gameinput/hid.rs` adds native DualShock 4 / DualSense / DualSense Edge USB & Bluetooth HID + rumble (`VICTORY_HID_PADS=0` opt-out).
  - `lifecycle.rs` adds `SetThreadExecutionState` keep-awake (`VICTORY_KEEP_AWAKE=0` opt-out) and `VICTORY_DISPLAY=fullscreen|borderless`; `xuser.rs` adds `VICTORY_GAMERTAG`; `windows.rs` adds case-insensitive `file_in()`; `vklive.rs` logs `victory_gpu::frame_times` p50/p95/p99/max; `watch.rs` retries recently opened fault blocks once before calling `VirtualQuery` (`VICTORY_FAULT_ASK=1` opt-out).

### 13. Win32 placeholder split/coalesce (`pool_window` `0xc0000005` / Win32 error 487) (*Solid*)

- Unconditionally issuing blind `MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS` and `MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER` before `MapViewOfFile3` (or mapping over overlapping views without splitting overhangs) left Win32 placeholder boundaries misaligned, failing `pool_window` maps with Win32 error 487 and triggering `0xc0000005` on title access.
- **Fix (`umem/src/os.rs`, `umem/src/lazy.rs`, `crates/victory-hle/src/modules/umem.rs`):** `prepare_placeholder_range` inspects `VirtualQuery` placeholder bounds (`AllocationBase` .. `BaseAddress + RegionSize`), trims boundary overhangs with `MEM_PRESERVE_PLACEHOLDER`, coalesces sub-placeholders within the exact range via `MEM_COALESCE_PLACEHOLDERS`, and defers redundant whole-range coalescing in `clear_views_locked`.

### 14. Odd-origin `blend.frag` helper-lane OOB BDA read (*Solid*)

- On NVIDIA, fragment shader 2x2 quad helper lanes outside a rectangle or odd-origin swapchain edge executed the `Px(p.addr)` buffer-device-address read with negative or out-of-bounds `q = ivec2(gl_FragCoord.xy) - p.origin`, causing OOB device-memory faults during present composition.
- **Fix (`vkback/src/present/blend.frag`, `vkback/src/present/blend.rs`, `vkback/src/present/blend.vert`):** Pass `uvec2 size` in push constants, return `vec4(0.0)` early when `q` lies outside `[0, size)`, and clamp `cq` to `[0, size - 1]` before indexing `Px(p.addr).v`.

### 15. Cold shader compile stall, DWM window ghosting & `VkPipelineCache` persistence (*Solid*)

- Compiling a list's pipelines strictly inline stalled the title window long enough for Windows DWM to replace it with a frozen ghost window (`Not Responding`), while saving `VkPipelineCache` only during running `warm_step` left cold-compile progress unsaved if a session stopped early.
- **Fix (`vkback/src/pipewait.rs`, `vkback/src/xlate.rs`, `vkback/src/live.rs`, `crates/victory-hle/src/modules/lifecycle.rs`):**
  - `Live::prewarm_lists` + `VulkanBackend::prewarm_pipelines` + `pump_prewarm` enqueue all shaders and pipelines referenced by incoming command lists concurrently ahead of draws, scaling `xlate.rs` workers via `default_threads(cores)` (`4..=8`).
  - `overlay_tick` calls `maybe_save_pcache()` during stalls (every 30s on `vkback-pcache`) so compiled pipelines persist across runs.
  - `lifecycle.rs` calls `DisableProcessWindowsGhosting()` once when the title's top-level window is created.

### 16. Mid-recording `flush_setup()` GPU use-after-free & fault diagnostics (*Solid*)

- When `flush_setup()` submitted a mid-recording setup command buffer on `serial`, any buffers freed, exact-cache homes detached, or `umem` chunks buried during the still-unsubmitted command list also carried `serial`, allowing `retire()` / `reap()` to free them while the recorded list still referenced them (`WRITE_INVALID`).
- **Fix (`vkback/src/submit.rs`, `vkback/src/exact.rs`, `greenfield/umem/src/binds.rs`, `greenfield/umem/src/lib.rs`, `vkback/src/fault.rs`):**
  - `defer_unsubmitted_retirements(taken)` pushes list-owned entries in `retired`, `inflight_temps`, `exact::Homes::defer_serial`, and `umem::Memory::defer_reader_buried` forward from `taken` to `taken + 1` whenever `cb.is_some() || !ended.is_empty()`.
  - `umem::Memory::device_fault_report()` annotates `title_win=bias..end` and title-window mapping/materialization state, and `VulkanBackend::recent_ops_report()` (`fault.rs`) records the last 32 draws/dispatches for `VK_ERROR_DEVICE_LOST` triage.
