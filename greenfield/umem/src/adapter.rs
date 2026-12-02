//! Vulkan physical device selection (`VICTORY_ADAPTER`) and enumeration.

use ash::vk;

/// Summary of an enumerated Vulkan physical device for logging and UI pickers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub index: usize,
    pub name: String,
    pub device_type: vk::PhysicalDeviceType,
    pub vendor_id: u32,
    pub vram_mb: u64,
}

/// Picks an adapter index from `(name, is_discrete)` pairs.
fn pick_index(devs: &[(String, bool)], spec: Option<&str>, fallback_any: bool) -> Result<usize, String> {
    let avail = || {
        devs.iter()
            .enumerate()
            .map(|(i, (n, _))| format!("{i}: {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(s) = spec.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(idx) = s.parse::<usize>() {
            return if idx < devs.len() {
                Ok(idx)
            } else {
                Err(format!(
                    "VICTORY_ADAPTER={idx}: only {} Vulkan adapter(s) ({})",
                    devs.len(),
                    avail()
                ))
            };
        }
        let needle = s.to_ascii_lowercase();
        return devs
            .iter()
            .position(|(n, _)| n.to_ascii_lowercase().contains(&needle))
            .ok_or_else(|| format!("VICTORY_ADAPTER={s:?} matched no Vulkan adapter ({})", avail()));
    }
    devs.iter()
        .position(|(_, discrete)| *discrete)
        .or_else(|| (fallback_any && !devs.is_empty()).then_some(0))
        .ok_or_else(|| if fallback_any { "no Vulkan GPU".to_owned() } else { "no discrete GPU".to_owned() })
}

/// Selects a physical device using `device_index` if explicitly provided, else
/// `VICTORY_ADAPTER` (index or case-insensitive substring), else the first
/// discrete GPU (and first device overall when `fallback_any` is true).
pub fn pick_physical_device(
    instance: &ash::Instance,
    pdevs: &[vk::PhysicalDevice],
    device_index: Option<usize>,
    fallback_any: bool,
) -> Result<(vk::PhysicalDevice, String), String> {
    let devs: Vec<(String, bool)> = pdevs
        .iter()
        .map(|&p| {
            // SAFETY: `p` came from `instance.enumerate_physical_devices()`.
            let props = unsafe { instance.get_physical_device_properties(p) };
            let name = props
                .device_name_as_c_str()
                .map(|c| c.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "unknown".to_owned());
            (name, props.device_type == vk::PhysicalDeviceType::DISCRETE_GPU)
        })
        .collect();
    if let Some(i) = device_index {
        let (name, _) = devs.get(i).ok_or_else(|| "no such device".to_owned())?;
        return Ok((pdevs[i], name.clone()));
    }
    let spec = std::env::var("VICTORY_ADAPTER").ok();
    let idx = pick_index(&devs, spec.as_deref(), fallback_any)?;
    Ok((pdevs[idx], devs[idx].0.clone()))
}

/// Enumerates all Vulkan physical devices on the host. Returns an empty list on error.
pub fn list_adapters() -> Vec<AdapterInfo> {
    // SAFETY: standalone Vulkan loader/instance setup for read-only physical device query.
    unsafe {
        let Ok(entry) = ash::Entry::load() else {
            return Vec::new();
        };
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let Ok(instance) = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None) else {
            return Vec::new();
        };
        let pdevs = instance.enumerate_physical_devices().unwrap_or_default();
        let out = pdevs
            .into_iter()
            .enumerate()
            .map(|(index, p)| {
                let props = instance.get_physical_device_properties(p);
                let mem = instance.get_physical_device_memory_properties(p);
                let name = props
                    .device_name_as_c_str()
                    .map(|c| c.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "unknown".to_owned());
                let vram_mb = (0..mem.memory_heap_count as usize)
                    .filter(|&h| mem.memory_heaps[h].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
                    .map(|h| mem.memory_heaps[h].size >> 20)
                    .max()
                    .unwrap_or(0);
                AdapterInfo {
                    index,
                    name,
                    device_type: props.device_type,
                    vendor_id: props.vendor_id,
                    vram_mb,
                }
            })
            .collect();
        instance.destroy_instance(None);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::pick_index;

    fn sample() -> Vec<(String, bool)> {
        vec![
            ("Intel(R) UHD Graphics".to_owned(), false),
            ("NVIDIA GeForce RTX 3070".to_owned(), true),
        ]
    }

    #[test]
    fn picks_by_index_or_substring_or_default_discrete() {
        let devs = sample();
        assert_eq!(pick_index(&devs, None, false), Ok(1));
        assert_eq!(pick_index(&devs, Some("0"), false), Ok(0));
        assert_eq!(pick_index(&devs, Some(" 1 "), false), Ok(1));
        assert!(pick_index(&devs, Some("2"), false).is_err());
        assert_eq!(pick_index(&devs, Some("rtx 3070"), false), Ok(1));
        assert_eq!(pick_index(&devs, Some("uhd"), false), Ok(0));
        assert!(pick_index(&devs, Some("radeon"), false).is_err());

        let integrated_only = vec![("Intel(R) UHD Graphics".to_owned(), false)];
        assert!(pick_index(&integrated_only, None, false).is_err());
        assert_eq!(pick_index(&integrated_only, None, true), Ok(0));
        assert!(pick_index(&[], None, true).is_err());
    }
}
