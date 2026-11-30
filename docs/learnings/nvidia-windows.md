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
