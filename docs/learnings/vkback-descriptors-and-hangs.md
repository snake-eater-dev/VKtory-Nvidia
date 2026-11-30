# vkback: descriptors, and GPU hangs on RADV

## Current state (2026-11-27)

- Settled: an out-of-bounds descriptor index hangs RADV silently (ring timeout after about 2 s,
  no fault). Size every binding to the translator's clamp: bindings 0-3 >= 2^21 entries, 4/5/6
  2^22 (raw twins at slot + 2^21).
- Descriptors live in VK_EXT_descriptor_buffer buffers. The replay applies queued writes in
  stream order (handoff-vkback-batching.md); the live path writes blobs straight into
  host-visible descriptor buffers as vkd3d-proton does (vkback-live-cpu.md).
- Later descriptor bugs (SRV union one word early, read-only raw twins, null views keeping old
  descriptors) are in live-bridge.md; slots never sent in standalone in heap-sync.md.

## The silent hang (2026-11-26, solid)

- **An out-of-bounds descriptor index silently hangs RADV.** There is no VM
  fault, no validation message, just SPI busy, `ring gfx_0.0.0 timeout` after
  about 2 s, and a ring reset.
- Cause in vkback: set 0 binding 6 (CBV/UBO array) was too small. The translator
  reads CBV raw twins at 2^21 + slot.
- **Size every binding to the translator's clamp:** bindings 0-3 need ≥ 2^21
  entries, bindings 4/5/6 need 2^22. vkd3d is safe because it uses a full-size
  heap plus a UMin clamp to the heap size. Fix: shaders cd91be03.
- **Correction:** before that, the hang was first blamed on "we feed it wrong
  data" (a loop bounded by data). The agent found no loop in the ISA. Then it was
  blamed on vkd3d's VK_EXT_descriptor_heap mode versus our descriptor sets. Both
  were wrong. The data-independence tests were right all along: it hung with zero
  push data and dummy descriptors, because the index came from fixed offsets in
  the translator, not from data.

## Debugging a hang: what worked

- A standalone repro, without replay or title memory:
  `VKB_DUMMY=1 VKB_TEST_SHADER=<hash> vk-replay <capture> --out DIR` dispatches
  one group with valid dummy descriptors.
- Bisect in SPIR-V text (spirv-dis/spirv-as): replace op classes (image ops,
  atomics, BDA loads, SSBO/UBO loads), or return early at structured-if headers.
  This narrowed the hang to code after a table lookup.
- Compare which features the hanging shaders share and the working ones lack.
  Here: an ImageBuffer write plus 16 ImageQuerySize plus root t255.
- What did NOT tell us anything: `RADV_DEBUG=nocache|llvm`,
  `RADV_PERFTEST=cswave32|nosam`, `ACO_DEBUG=noopt,nosched,novn`, `spirv-opt -O`.

## Descriptor layout (vkback, 2026-11-26)

- Three persistent update-after-bind sets (*changed 2026-11-26:* sets 0/1 now have
  descriptor-buffer layouts and set 2 is the pipeline's embedded immutable samplers; see the
  last section and handoff-vkback-batching.md):
  - set 0: one bindless array per type, indexed by the title's slot number, with
    raw twins at slot + 2^21;
  - set 1: heap samplers;
  - set 2: the pipeline's immutable static samplers.
- Every entry starts as a null descriptor (VK_EXT_robustness2), so unwritten
  slots read 0 instead of faulting.
- **The batching problem (resolved by descriptor buffers, see handoff-vkback-batching.md):** descriptors are written while recording, so batching
  ops lets a later write change what an earlier recorded op sees. That's why
  vkback does one submit per op, which is far too slow for live play; being fixed.
  Prior art: shadPS4 uses push descriptors or a fresh set per draw; AnyPS5 reuses
  sets keyed by serial. See prior-art.md.

## Other

- Mesh shaders already compile as wave64 (`api_subgroup_size 64`). vkback now
  requests subgroup size 64 for compute, mesh and task stages (`VKB_NOWAVE64`
  turns it off).
- ExecuteIndirect in the capture: 5 one-argument signatures, all with max=1. So a
  tiny clamp pass followed by a plain `vkCmd*Indirect` is enough.

## Descriptor buffers on RADV gfx1201 (2026-11-26)

Done since: batched replay on them (handoff-vkback-batching.md), then direct writes in live
(vkback-live-cpu.md).

- VK_EXT_descriptor_buffer works here (Mesa 26.3.1): descriptor sizes are 32 B for
  sampled/storage images, 16 B for buffers, texel buffers and samplers. Layout
  flags `DESCRIPTOR_BUFFER_EXT`; static samplers as embedded immutable samplers
  (`EMBEDDED_IMMUTABLE_SAMPLERS_EXT`); pipelines need
  `PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT`. The SPIR-V does not change.
- Switching the layout kind invalidates Mesa's shader disk cache for every pipeline:
  the first batched run of present 3 took 155 s of CPU time, mostly compiling.
  **Correction:** only about 63 s of it was compiling; the warm run still took 92.6 s,
  91 s of which was the per-texture memory restore in the texture provider (fixed in
  b2be2a4d, see vkback-pitfalls.md). Warm batched: 2.55 s.
