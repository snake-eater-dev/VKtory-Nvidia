# Replay and capture

## Current state (2026-11-27)

- This file is about the offline VICREC02 replay (`vk-replay`, capture rec5-v2), the 2026-11-26
  bring-up tool. Live work replaced it; the live game streams its own data, so the replay's
  "missing GPU-resident state" problem does not apply there.
- RenderDoc captures of the live game (capture works, replaying a world capture runs out of
  RAM): running-the-game.md, "RenderDoc on the live game".
- Replay pitfalls (push blocks, buffer views, tick order) and cost numbers: vkback-pitfalls.md;
  batched replay timing: handoff-vkback-batching.md.

The capture format is VICREC02 (recorder on branch capture/step1-probes,
crates/victory-gpu/src/record.rs). It records at VIctory's **D3D12 boundary**,
not as console commands. The capture used: `$VKTORY_DATA/captures/rec5-v2`
(read-only), with 205,916 calls and 3 presents. Present 3 has 663 passes; the
first G-buffer pass is #264.

## What a captured frame cannot tell you (2026-11-26, solid)

- **GPU-resident state from before the capture window is missing.** The G-buffer
  pass drew nothing because the vertices it referenced read all-zero positions.
  The 42 MB geometry buffer (0x12a30010, stride 48) is zero from +4 MB on. It's
  filled by GPU copies (streaming from upload heaps) in earlier frames, and a
  present-3-only replay never runs them.
- **Correction:** before that, this was blamed on (1) the hanging culling shader,
  (2) culling counters that never change (0xc42ecc0, 0xb2946c000), and (3)
  missing pages in the t254 directory (u253 faults). All three were checked and
  fixed or ruled out, and none was the cause. What found it was dumping the mesh
  shader's outputs (`VKB_MSDEBUG=1`): positions fine, indices fine, the
  referenced vertices zero. **Look at the actual data a draw consumes before
  theorising about the chain that produces it.**
- The live game streams its own data, so this class of problem goes away there.
- The u253 fault loop (`<tmp>/autofault.sh`) converges in 4 rounds
  (286, 213, 7, then 0 pages). The faults all come from the ray-tracing structure
  builder.

## Cost of replays

- A presents-1-3 replay with mesh debug ran over 6 minutes and holds the GPU
  lock. The culprit was a 28 MiB memset per draw over thousands of draws; clear
  only the written prefix.
- Never restore the full 14 GB capture while the game runs: running-the-game.md (run rules).

## Useful knobs (vkback)

`VKB_TRACE`, `VKB_PEEK=0xADDR,..`, `VKB_WATCHMEM=addr,..` (prints every op after
which a word changes), `VKB_COVER`, `VKB_DIFFBUF`, `VKB_STATS=1` (pipeline
statistics), `VKB_MSDEBUG=1`, `VKB_FAULTS_FILE`, `VKB_SKIP_FILE`, `VKB_DROP`,
`VKB_WINDOW`. Examples: `frame/examples/coverage`, `evfind`.
