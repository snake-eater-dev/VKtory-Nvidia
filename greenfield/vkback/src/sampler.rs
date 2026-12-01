//! Console 27-word sampler decoding to host 13-word sampler description.
//! Split out of `vkback/src/lib.rs` to keep file size under policy limits.

/// victory-gpu `sampler::console`: the console's 27-word sampler description as the D3D12 13-word one.
pub(crate) fn console_sampler(words: &[u32; 27]) -> [u32; 13] {
    let (mag, min, mip, mode) = (words[1], words[2], words[3], words[5]);
    let linear = |f: u32| u32::from(f == 1 || f == 3);
    let aniso = mag >= 2 || min >= 2;
    let compare = words[16];
    let compares = (2..=7).contains(&compare);
    let reduction = match mode {
        1 => 2,
        2 => 3,
        _ => u32::from(compares),
    };
    // victory-gpu `sampler::Fields::host`: anisotropic with point mips (Vulkan has it, so its
    // `aniso_point_mip` is true here), LODs made finite, max at least min, and no mip filter
    // clamping sampling to the minimum LOD.
    let filter = if aniso { 0x54 | u32::from(mip == 2) } else { linear(min) << 4 | linear(mag) << 2 | u32::from(mip == 2) };
    let lod = |w: u32, fallback: f32| {
        let v = f32::from_bits(w);
        if v.is_nan() { fallback } else { v.clamp(-f32::MAX, f32::MAX) }
    };
    let min_lod = lod(words[9], 0.0);
    let max_lod = if mip == 0 { min_lod } else { lod(words[10], min_lod).max(min_lod) };
    let bias = f32::from_bits(words[11]);
    let bias = if bias.is_nan() { 0.0 } else { bias.clamp(-16.0, 15.99) };
    // Address modes outside 1..=5 become clamp, as there (victory-gpu sampler.rs `address_mode`). The
    // console's encoding of these words is not proven (the reference's 1..=5 are D3D12's enum): a value
    // outside it is a rule-32 error, so a title that uses another encoding shows up at once.
    let address = |m: u32| {
        if (1..=5).contains(&m) {
            m
        } else {
            umem::loud::fail("console sampler address mode outside 1..5 (clamp taken)", || format!("vkback: mode {m}; sampler words {words:x?}"));
            3
        }
    };
    if aniso && !(1..=16).contains(&words[13]) {
        // victory-gpu `Fields::host` clamps to 1..=16 too; a log2 encoding would land here (rule 32).
        umem::loud::fail("console sampler anisotropy outside 1..16 (clamped)", || format!("vkback: anisotropy word {}; sampler words {words:x?}", words[13]));
    }
    [
        reduction << 7 | filter,
        address(words[6]),
        address(words[7]),
        address(words[8]),
        bias.to_bits(),
        if aniso { words[13].clamp(1, 16) } else { 1 },
        if reduction == 1 { compare } else { 1 },
        words[17],
        words[18],
        words[19],
        words[20],
        min_lod.to_bits(),
        max_lod.to_bits(),
    ]
}
