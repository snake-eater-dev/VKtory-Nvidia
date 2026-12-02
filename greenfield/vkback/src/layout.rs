//! The pipeline layout every translated shader is made with: set 0 = the resource descriptor
//! buffer (bindings 0-6, `desc_counts`), set 1 = 2,048 samplers, set 2 = the pipeline's own static
//! samplers (nine embedded immutable samplers, `with_samplers`), 256 bytes of push constants, all
//! stages. The renderer (`VulkanBackend::with_dev`, `pipeline_layout`) and the offline cost tool
//! (`vk-xlcost`) both make it here, so the tool compiles a shader exactly as a run does (RADV folds
//! the static samplers into the code).
use crate::dev::Dev;
use crate::shader::SamplerDesc;
use crate::viewdesc;
use ash::vk;

pub struct Layout {
    pub sets: [vk::DescriptorSetLayout; 2],
    pub pipe: vk::PipelineLayout,
}

/// Slots per resource-descriptor binding (set 0, bindings 0-6) for `heap_slots`: the layout, the null
/// fill and the slot-range check (desccheck.rs) all read it.
///
/// The typed bindings are addressed by the title's slot (`0..heap_slots`); bindings 4/5 also hold
/// the raw twins at `index + RAW_TWIN`. A slot census on the house scene (a contributor-side
/// diagnostic of PR #34, not in the tree) reached the last slot of every binding, so the arrays are
/// sized to exactly those ranges. The old fixed 2^21/2^22 counts declared 20,971,520 descriptors
/// against the device's 8,388,606 (`VkPipelineLayoutCreateInfo-descriptorType-03018` and friends),
/// and the storage-buffer pair alone was 2 over.
pub(crate) fn desc_counts(heap_slots: u32) -> [u32; 7] {
    let typed = heap_slots;
    let twin = typed + crate::RAW_TWIN; // heap_slots <= RAW_TWIN (`make`)
    [typed, typed, typed, typed, twin, twin, typed]
}

/// The heap's view slots: `VKB_HEAP_SLOTS`, else the title's 1,245,184. The run, vk-replay and
/// vk-xlcost all read it here, so a tool's layout is the run's.
pub fn heap_slots() -> Result<u32, String> {
    match std::env::var("VKB_HEAP_SLOTS") {
        Err(std::env::VarError::NotPresent) => Ok(1_245_184),
        Ok(v) => v.parse().map_err(|_| format!("VKB_HEAP_SLOTS={v:?} is not a number")),
        Err(e) => Err(format!("VKB_HEAP_SLOTS: {e}")),
    }
}

/// Makes the layout for a heap of `heap_slots` view slots.
pub fn make(d: &Dev, heap_slots: u32) -> Result<Layout, String> {
    if heap_slots == 0 || heap_slots > crate::RAW_TWIN {
        return Err(format!(
            "VKB_HEAP_SLOTS {heap_slots} out of range 1..={} (deliberately unhandled: 0 is an empty layout, above RAW_TWIN \
             the typed slots of bindings 4/5 overlap the raw twins)",
            crate::RAW_TWIN
        ));
    }
    let e = |x: vk::Result| format!("vulkan: {x}");
    let all = vk::ShaderStageFlags::ALL;
    let ty = [
        vk::DescriptorType::SAMPLED_IMAGE,
        vk::DescriptorType::STORAGE_IMAGE,
        vk::DescriptorType::UNIFORM_TEXEL_BUFFER,
        vk::DescriptorType::STORAGE_TEXEL_BUFFER,
        vk::DescriptorType::STORAGE_BUFFER,
        vk::DescriptorType::STORAGE_BUFFER,
        vk::DescriptorType::UNIFORM_BUFFER,
    ];
    let counts = desc_counts(heap_slots);
    let b0: Vec<_> = ty
        .iter()
        .enumerate()
        .map(|(i, t)| vk::DescriptorSetLayoutBinding::default().binding(i as u32).descriptor_type(*t).descriptor_count(counts[i]).stage_flags(all))
        .collect();
    // SAFETY: plain object creation on a live device; the create infos outlive the calls.
    unsafe {
        let l0 = d.dev.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().flags(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT).bindings(&b0), None).map_err(e)?;
        let b1 = [vk::DescriptorSetLayoutBinding::default().binding(0).descriptor_type(vk::DescriptorType::SAMPLER).descriptor_count(2048).stage_flags(all)];
        let l1 = d.dev.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().flags(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT).bindings(&b1), None).map_err(e)?;
        let sets = [l0, l1];
        let push = [vk::PushConstantRange::default().stage_flags(all).offset(0).size(256)];
        let pipe = d.dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sets).push_constant_ranges(&push), None).map_err(e)?;
        Ok(Layout { sets, pipe })
    }
}

/// Canonical hashable key for a sanitized Vulkan sampler, used to deduplicate immutable static
/// samplers across pipelines (NVIDIA caps `maxSamplerAllocationCount` at 4,000).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SamplerKey {
    filter: u32,
    address: [u32; 3],
    bias_bits: u32,
    aniso: u32,
    cmp: u32,
    border_raw: i32,
    custom_rgba: Option<[u32; 4]>,
    min_lod_bits: u32,
    max_lod_bits: u32,
}

fn canonical_sampler(d: &Dev, q: Option<&SamplerDesc>) -> (SamplerDesc, vk::BorderColor, Option<[f32; 4]>, SamplerKey) {
    let dflt = SamplerDesc { filter: 0x15, address: [3, 3, 3], bias: 0.0, aniso: 1, cmp: 1, border: 0, border_rgba: None, min_lod: 0.0, max_lod: 1000.0 };
    let q = viewdesc::sanitise_sampler(&q.copied().unwrap_or(dflt), d.limits.max_sampler_lod_bias);
    let (border, custom) = match viewdesc::border_color(&q, d.custom_border) {
        (_, Some(_)) if !viewdesc::custom_border_room() => (vk::BorderColor::FLOAT_TRANSPARENT_BLACK, None),
        b => b,
    };
    let key = SamplerKey {
        filter: q.filter,
        address: q.address,
        bias_bits: q.bias.to_bits(),
        aniso: q.aniso.clamp(1, 16),
        cmp: q.cmp.saturating_sub(1).min(7),
        border_raw: border.as_raw(),
        custom_rgba: custom.map(|c| c.map(f32::to_bits)),
        min_lod_bits: q.min_lod.to_bits(),
        max_lod_bits: q.max_lod.to_bits(),
    };
    (q, border, custom, key)
}

/// The layout of one pipeline: sets 0 and 1 of [`make`] plus set 2 with only the static samplers
/// its shaders declare (`descs[i]` = s`i`), deduplicated in `d.sampler_pool` so pipelines stay
/// well below NVIDIA's 4,000 `maxSamplerAllocationCount` limit. Returns the layout, set 2's layout,
/// and an empty per-pipeline sampler vec (pooled samplers live on `Dev`).
pub fn with_samplers(d: &Dev, sets: [vk::DescriptorSetLayout; 2], descs: &[Option<SamplerDesc>; 9]) -> Result<(vk::PipelineLayout, vk::DescriptorSetLayout, Vec<vk::Sampler>), String> {
    let e = |x: vk::Result| format!("vulkan: {x}");
    let mut handles: Vec<(u32, vk::Sampler)> = Vec::new();
    for (i, q) in descs.iter().enumerate() {
        if let Some(desc) = q {
            handles.push((i as u32, pooled_sampler(d, Some(desc))?));
        }
    }
    let b2: Vec<_> = handles
        .iter()
        .map(|(i, s)| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(*i)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .stage_flags(vk::ShaderStageFlags::ALL)
                .immutable_samplers(std::slice::from_ref(s))
        })
        .collect();
    // SAFETY: plain object creation on a live device; the create infos and pooled samplers outlive the calls.
    unsafe {
        let l2 = d.dev.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default()
                .flags(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT | vk::DescriptorSetLayoutCreateFlags::EMBEDDED_IMMUTABLE_SAMPLERS_EXT)
                .bindings(&b2),
            None,
        ).map_err(e)?;
        let layouts = [sets[0], sets[1], l2];
        let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::ALL).offset(0).size(256)];
        let pl = d.dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts).push_constant_ranges(&push), None).map_err(e)?;
        Ok((pl, l2, Vec::new()))
    }
}

/// Shared pooled sampler owned by `Dev` (used for pipeline static samplers).
pub fn pooled_sampler(d: &Dev, q: Option<&SamplerDesc>) -> Result<vk::Sampler, String> {
    let (sanitized, border, custom, key) = canonical_sampler(d, q);
    d.sampler_pool.get_or_insert(key, || create_sampler_raw(d, &sanitized, border, custom))
}

/// A D3D12 sampler (static description or heap sampler) as a fresh Vulkan sampler owned by the caller.
pub fn sampler(d: &Dev, q: Option<&SamplerDesc>) -> Result<vk::Sampler, String> {
    let (sanitized, border, custom, _) = canonical_sampler(d, q);
    create_sampler_raw(d, &sanitized, border, custom)
}

fn create_sampler_raw(d: &Dev, q: &SamplerDesc, border: vk::BorderColor, custom: Option<[f32; 4]>) -> Result<vk::Sampler, String> {
    let lin = |b: bool| if b { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
    let addr = |a: u32| match a {
        1 => vk::SamplerAddressMode::REPEAT,
        2 => vk::SamplerAddressMode::MIRRORED_REPEAT,
        4 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
        5 => vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE,
        3 => vk::SamplerAddressMode::CLAMP_TO_EDGE,
        _ => {
            umem::loud::fail("sampler address mode outside D3D12's set (CLAMP assumed)", || format!("vkback: D3D12_TEXTURE_ADDRESS_MODE {a}"));
            vk::SamplerAddressMode::CLAMP_TO_EDGE
        }
    };
    let f = q.filter;
    // D3D12_FILTER_ANISOTROPIC (0x55) and MIN_MAG_ANISOTROPIC_MIP_POINT (0x54), with their
    // comparison and min/max forms: the anisotropic bit.
    let aniso = f & 0x40 != 0;
    let cmp = f & 0x180 == 0x80;
    let reduction = match f & 0x180 {
        0x100 => Some(vk::SamplerReductionMode::MIN),
        0x180 => Some(vk::SamplerReductionMode::MAX),
        _ => None,
    };
    let mut ci = vk::SamplerCreateInfo::default()
        .mag_filter(lin(f & 4 != 0))
        .min_filter(lin(f & 0x10 != 0))
        .mipmap_mode(if f & 1 != 0 { vk::SamplerMipmapMode::LINEAR } else { vk::SamplerMipmapMode::NEAREST })
        .address_mode_u(addr(q.address[0]))
        .address_mode_v(addr(q.address[1]))
        .address_mode_w(addr(q.address[2]))
        .mip_lod_bias(q.bias)
        .anisotropy_enable(aniso && q.aniso > 1)
        .max_anisotropy(q.aniso.clamp(1, 16) as f32)
        .compare_enable(cmp)
        .compare_op(vk::CompareOp::from_raw(q.cmp.saturating_sub(1).min(7) as i32))
        .min_lod(q.min_lod)
        .max_lod(q.max_lod)
        .border_color(border);
    let mut cbc = vk::SamplerCustomBorderColorCreateInfoEXT::default().custom_border_color(vk::ClearColorValue { float32: custom.unwrap_or_default() });
    if custom.is_some() {
        ci = ci.push_next(&mut cbc);
    }
    let mut red = vk::SamplerReductionModeCreateInfo::default();
    if let Some(r) = reduction {
        red = red.reduction_mode(r);
        ci = ci.push_next(&mut red);
    }
    // SAFETY: plain object creation; the chained structs outlive the call.
    unsafe { d.dev.create_sampler(&ci, None) }.map_err(|e| format!("sampler: {e}"))
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    /// Live Windows/NVIDIA GPU test: verifies BAR fallback for a 240 MiB descriptor buffer on
    /// non-ReBAR GPUs (214 MiB BAR on RTX 3070), subgroup range detection, and sampler pooling
    /// past NVIDIA's 4,000 `maxSamplerAllocationCount` cap (5,000 pipeline layouts with 0..9 static samplers).
    #[cfg(windows)]
    #[test]
    fn nvidia_bar_fallback_and_sampler_pool_beyond_4000_pipelines() {
        let d = Dev::new().expect("Dev::new on Windows Vulkan");
        if d.vendor_id == 0x10de {
            assert_eq!(d.subgroup_range, (32, 32));
            assert_eq!(crate::pipejob::host_subgroup_range(), (32, 32));
        }
        // 240 MiB descriptor buffer (exceeds RTX 3070's 214 MiB BAR heap).
        let dbuf = d
            .buffer_bar(
                240 << 20,
                vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT | vk::BufferUsageFlags::TRANSFER_DST,
            )
            .expect("240 MiB buffer_bar must succeed via host-coherent fallback when BAR is small");
        assert_ne!(dbuf.addr, 0);
        assert!(!dbuf.ptr.is_null());
        d.free_buf(dbuf);

        let base = make(&d, 1_245_184).expect("layout::make");
        let s_linear = SamplerDesc { filter: 0x15, address: [1, 1, 1], bias: 0.0, aniso: 1, cmp: 1, border: 0, border_rgba: None, min_lod: 0.0, max_lod: 1000.0 };
        let s_point = SamplerDesc { filter: 0x00, address: [3, 3, 3], bias: 0.0, aniso: 1, cmp: 1, border: 0, border_rgba: None, min_lod: 0.0, max_lod: 1000.0 };
        let mut layouts = Vec::with_capacity(5000);
        for i in 0..5000 {
            let descs = match i % 3 {
                0 => [None; 9],
                1 => [Some(s_linear), Some(s_point), None, None, None, None, None, None, None],
                _ => [Some(s_linear), Some(s_point), Some(s_linear), Some(s_point), Some(s_linear), Some(s_point), Some(s_linear), Some(s_point), Some(s_linear)],
            };
            let (pl, l2, owned) = with_samplers(&d, base.sets, &descs).expect("with_samplers");
            assert!(owned.is_empty(), "static samplers must be pooled on Dev");
            layouts.push((pl, l2));
        }
        assert_eq!(d.sampler_pool.len(), 2, "5,000 pipelines must deduplicate to 2 VkSamplers");
        unsafe {
            for (pl, l2) in layouts {
                d.dev.destroy_pipeline_layout(pl, None);
                d.dev.destroy_descriptor_set_layout(l2, None);
            }
            d.dev.destroy_pipeline_layout(base.pipe, None);
            for l in base.sets {
                d.dev.destroy_descriptor_set_layout(l, None);
            }
        }
    }
}
