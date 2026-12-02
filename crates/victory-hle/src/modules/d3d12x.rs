//! `d3d12_xs.dll`: virtual memory setup, device creation, root signature
//! serialization. The device and everything it creates live in
//! `victory-gpu`.

use std::ffi::c_void;

use victory_gpu::device;
use victory_gpu::object::{HRESULT, Iid, Object};

use crate::{HleExport, HleModule};

/// Device creation; first hands the device the title's general allocator
/// (`XMemAlloc`, which honours the title's hooks) for resource memory.
extern "system" fn create_device(
    adapter: *const c_void,
    parameters: *const u32,
    iid: *const Iid,
    out: *mut *const Object,
) -> HRESULT {
    victory_gpu::resource::use_allocator(super::xmem::XMemAlloc, super::xmem::XMemFree);
    victory_gpu::resource::use_page_mapper(super::xmem::map_alias);
    victory_gpu::resource::use_many_page_mapper(super::xmem::map_aliases);
    // The GPU's writes the CPU emulates (timestamps) may land in GPU-only views (xmem `gpu_only_space`).
    victory_gpu::resource::use_title_writer(super::xmem::write_title);
    // The lists' upload memory is the card's memory where the title's is (umem).
    #[cfg(windows)]
    if super::umem::enabled() {
        victory_gpu::upload_gpu_memory_by(super::umem::commit_upload);
    }
    device::create(adapter, parameters, iid, out)
}


/// Translates `container` into the cache ([`use_shader_cache`]) ahead of
/// any run: whether it was there already, or why it does not translate.
pub fn precompile(container: &[u8]) -> Result<bool, String> {
    #[cfg(windows)]
    {
        victory_gpu::shader_cache::precompile(container)
    }
    #[cfg(not(windows))]
    {
        let _ = container;
        Err("no host".into())
    }
}

/// Of the cached translations met since the start: those an earlier build
/// of the translator made, those translated again, and those that came out
/// different (`victory_gpu::shader_cache`).
pub fn stale_shaders() -> (u64, u64, u64) {
    #[cfg(windows)]
    {
        victory_gpu::shader_cache::stale_counts()
    }
    #[cfg(not(windows))]
    {
        (0, 0, 0)
    }
}

/// The fork's offline warm-up (`victory translate --warm`), by
/// [`precompile`]: whether it was translated now.
pub fn warm_shader(container: &[u8]) -> Result<bool, String> {
    #[cfg(windows)]
    {
        victory_gpu::shader_cache::precompile(container).map(|was_there| !was_there)
    }
    #[cfg(not(windows))]
    {
        let _ = container;
        Err("no shader cache on this host".into())
    }
}

/// Keeps the PE side's translations of the title's shaders in `dir` (a folder of the cache)
/// across runs.
pub fn use_shader_cache(dir: std::path::PathBuf) {
    #[cfg(windows)]
    victory_gpu::shader_cache::use_shader_cache(dir);
    #[cfg(not(windows))]
    let _ = dir;
}

/// Identifier of the shader translator version and cache format.
pub fn shader_translator_id() -> Option<String> {
    #[cfg(windows)]
    {
        Some(victory_gpu::shader_cache::translator_id())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "d3d12x",
        dlls: &["d3d12_xs.dll"],
        exports: vec![
            HleExport {
                name: "D3D12ConfigureVirtualMemoryX",
                address: device::configure_virtual_memory as *const () as usize,
            },
            HleExport {
                name: "D3D12XboxCreateDevice",
                address: create_device as *const () as usize,
            },
            HleExport {
                name: "D3D12SerializeRootSignature",
                address: victory_gpu::root::serialize as *const () as usize,
            },
            HleExport {
                name: "D3D12SerializeVersionedRootSignature",
                address: victory_gpu::root::serialize_versioned as *const () as usize,
            },
            // The AMD upscaler's (Series S).
            HleExport {
                name: "D3D12CreateRootSignatureDeserializer",
                address: victory_gpu::root::create_deserializer as *const () as usize,
            },
            // A data import: the title reads the id at this address.
            HleExport {
                name: "IID_ID3D12Device",
                address: (&raw const device::IID) as usize,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HleResolver, HostPolicy};
    use victory_loader::ImportResolver;
    use victory_loader::Resolution;
    use victory_pe::ImportSymbol;

    #[test]
    fn the_interface_id_import_is_bound_to_data() {
        let symbol = ImportSymbol::Name {
            hint: 0,
            name: "IID_ID3D12Device".into(),
        };
        let r = HleResolver::new(HostPolicy::none());
        let Resolution::Found { address, .. } = r.resolve("d3d12_xs.dll", &symbol) else {
            panic!("not bound");
        };
        // SAFETY: the address is our static id.
        assert_eq!(unsafe { *(address as *const [u8; 16]) }, device::IID);
    }
}
