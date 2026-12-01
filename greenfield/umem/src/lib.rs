//! umem: title memory that IS GPU memory.
//!
//! Every piece of title memory is an amdgpu buffer object allocated through
//! Vulkan as exportable memory (dma-buf), mapped at the title's fixed CPU
//! address with `mmap(MAP_FIXED | MAP_SHARED)` of the dma-buf fd, and visible
//! to the GPU as a `VkBuffer` with a device address. See README.md.

mod freelist;
pub mod lookup;
mod bindlog;
/// The bind log (`UMEM_BINDLOG`) for the renderer's own lines on the same clock (`bindlog_line`).
pub use bindlog::{line as bindlog_line, on as bindlog_on};
pub mod memreport;
pub mod lockwait;
use std::sync::atomic::Ordering::Relaxed;
mod binds;
pub mod switches;
mod lazy;
mod mapping;
mod os;
pub mod loud;
pub mod timeline;

pub use os::reserve;

use ash::vk;
use freelist::FreeList;
use lookup::{Lookup, RecordData, ADDR_LIMIT, PAGE};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, Condvar, Mutex};

pub const KIB: u64 = 1 << 10;
pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

/// Where memory lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// VRAM through resizable BAR: CPU writes fast (write-combined), reads very slow.
    Vram,
    /// GTT (system RAM), host-cached and coherent: CPU and GPU both read well.
    GttCached,
    /// GTT, write-combined: CPU writes fast, reads slow. Spill target of `Vram`.
    GttWriteCombined,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Vram, Kind::GttCached, Kind::GttWriteCombined];

    /// Map Xbox memory attributes to a placement. `None` = CPU-only, not ours.
    /// Inferred from measured values: GPU bits are 0x2000 (cached GPU memory)
    /// and 0x800 (GPU memory without CPU access, e.g. 0x801: biggest GPU reads);
    /// 0x400 = write-combined.
    /// 0x2404 / 0x801 -> VRAM; 0x2004 / 0x22004 -> GTT cached; 0x4 -> None.
    /// Decide by the allocation attributes, never by the current protection.
    pub fn from_xbox_attributes(attr: u32) -> Option<Kind> {
        const GPU_CACHED: u32 = 0x2000;
        const GPU_NO_CPU: u32 = 0x800;
        const WRITE_COMBINE: u32 = 0x400;
        if attr & (GPU_CACHED | GPU_NO_CPU) == 0 { None }
        else if attr & (WRITE_COMBINE | GPU_NO_CPU) != 0 { Some(Kind::Vram) }
        else { Some(Kind::GttCached) }
    }
    fn index(self) -> usize { self as usize }
}

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    /// The range overlaps memory this library already maps.
    Overlap,
    UnknownBlock,
    NoMemoryType(Kind),
    OutOfMemory(Kind),
    Vulkan(vk::Result),
    Os(std::io::Error),
    Setup(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for Error {}
impl From<vk::Result> for Error {
    fn from(r: vk::Result) -> Self { Error::Vulkan(r) }
}
pub type Result<T> = std::result::Result<T, Error>;

/// CPU protection of a mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prot { None, Read, ReadWrite }

/// Title addresses the GPU reaches lie below `1 << TITLE_ADDRESS_BITS`: one sparse window (the title
/// window, window 0) holds them all at device address `bias + title address`, which shaders reach
/// through views of it (`victory_shader::emit::TITLE_ADDRESS_BITS`; vkback's tests check that the two
/// agree). A window is that big: `WIN_SHIFT`.
pub const TITLE_ADDRESS_BITS: u32 = 37;
/// The device address umem asks for title address 0 (capture replay): every title mapping is bound into
/// sparse windows at `title address + bias` (see [`Memory::device_bias`]; RADV ORs its PRT bit in, so the
/// bias it gives is 0xffff_e000_0000_0000, flatva.md). Needs sparse binding and
/// bufferDeviceAddressCaptureReplay. The only mode since flatimpl (the per-chunk mode without windows,
/// which the HLE never chose, is gone); the value the sparse runs vk40-vk51 used.
pub const BIAS_REQUEST: u64 = 0xffff_a000_0000_0000;

pub type LogFn = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone)]
pub struct Config {
    /// Size of the shared chunks small commits are suballocated from.
    pub chunk_size: u64,
    /// Largest single buffer object; bigger commits become several extents.
    pub max_bo: u64,
    /// Keep this much of the VRAM heap budget free (spill before the driver says no).
    pub vram_headroom: u64,
    /// Artificial cap on VRAM bytes this library holds (tests, or a hard budget).
    pub vram_limit: Option<u64>,
    /// Index into the physical device list; default: first discrete GPU.
    pub device_index: Option<usize>,
    /// Enable every Vulkan 1.0-1.3 feature the device offers (a renderer shares this device).
    pub full_features: bool,
    /// Place EVERY commit in this kind whatever was asked (`UMEM_PLACE=gtt|gttwc|vram` set it until the
    /// merge of test-1129b; placement by attribute is the default since, victory-hle umem.rs
    /// `TITLE_VRAM_MAX`). For callers that still read the memory with the CPU (VRAM reads: 0.01 GB/s).
    /// Pools keep the kind they are created with (their creator chooses).
    pub force_kind: Option<Kind>,
    /// Windows: when set (e.g. `Some(4 * MIB)`), `commit_prot` into a Win32 placeholder backs the
    /// range with `SEC_RESERVE` lazy chunks of at most this size (0 RAM, 0 pagefile commit, and
    /// 0 WDDM GPU memory until first CPU fault or GPU reference). `None` keeps eager allocation.
    pub lazy_commit_chunk: Option<u64>,
    pub log: LogFn,
}
impl Default for Config {
    fn default() -> Self {
        Config {
            chunk_size: 64 * MIB,
            max_bo: GIB,
            vram_headroom: GIB,
            // The title's cap comes from the PE at init (victory-hle umem.rs `TITLE_VRAM_MAX`; was `UMEM_VRAM_MAX_MB`).
            vram_limit: None,
            device_index: None,
            full_features: false,
            force_kind: None,
            lazy_commit_chunk: None,
            log: Arc::new(|s| eprintln!("umem: {s}")),
        }
    }
}

/// One buffer object piece of a block, as the GPU sees it.
#[derive(Clone, Copy, Debug)]
pub struct Extent {
    /// Offset of this piece inside the block.
    pub block_offset: u64,
    pub len: u64,
    pub memory: vk::DeviceMemory,
    pub memory_offset: u64,
    pub buffer: vk::Buffer,
    /// Same as `memory_offset` (the buffer is bound at 0 of its memory).
    pub buffer_offset: u64,
    pub device_address: u64,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub id: u64,
    /// Where it was actually placed.
    pub kind: Kind,
    /// What the caller asked for (differs after a spill).
    pub requested: Kind,
    pub addr: usize,
    pub len: u64,
    pub extents: Vec<Extent>,
}
impl Block {
    pub fn device_address(&self) -> u64 { self.extents[0].device_address }
    pub fn memory(&self) -> vk::DeviceMemory { self.extents[0].memory }
    pub fn buffer(&self) -> vk::Buffer { self.extents[0].buffer }
}

/// A lazily backed physical page pool (see `Memory::create_pool`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pool(pub u64);

/// Where the GPU sees a CPU address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuLocation {
    pub buffer: vk::Buffer,
    pub offset: u64,
    pub device_address: u64,
    /// Bytes from the address to the end of the mapping it hit.
    pub remaining: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Budget {
    pub heap_size: u64,
    /// VK_EXT_memory_budget: what the process may use, and uses now (all of it, not only ours).
    pub heap_budget: u64,
    pub heap_usage: u64,
    /// Bytes of buffer objects this library holds for the kind.
    pub held: u64,
    /// Bytes handed out to commits.
    pub used: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub spills: u64,
    /// `UMEM_LAZY_UNBIND`: unview ranges left bound on the GPU, and stale ranges unbound later
    /// (their chunk range freed). Replaced by a later bind: the difference, roughly.
    pub unbinds_left: u64,
    pub unbinds_late: u64,
    /// Left-bound ranges a bind replaced (an unbind saved); stray-write detector checks made, failed
    /// to map, changed while shown elsewhere (fine), changed while shown nowhere (suspected strays).
    pub unbinds_saved: u64,
    pub stale_checks: u64,
    pub stale_checks_failed: u64,
    pub stale_changed_viewed: u64,
    pub stale_strays: u64,
    pub chunks_created: u64,
    pub chunks_freed: u64,
    /// Mappings entered into the lookup, and the `run`s of earlier mappings rewritten for them
    /// (`set_runs_before`): what the lock-free `span_of` costs the writers.
    pub maps_entered: u64,
    pub run_updates: u64,
    /// vkQueueBindSparse calls (one per flush of queued binds, `binds`).
    pub bind_flushes: u64,
    /// Binds and unbinds queued, and the SparseMemoryBinds the flushes sent for them after merging
    /// adjacent ones (`binds::merge`).
    pub binds_queued: u64,
    pub binds_sent: u64,
    /// Lock-free lookups that answered "not mapped" for a mapping caught in a change
    /// (`Lookup::busy_answers`, audit U3).
    pub lookup_busy: u64,
}

/// A chunk's Vulkan objects before they are booked (`Memory::make_chunk`, `Memory::enter_chunk`).
pub(crate) struct RawChunk {
    memory: vk::DeviceMemory,
    buffer: vk::Buffer,
    backing: os::Backing,
    device_address: u64,
}

struct Chunk {
    kind: Kind,
    memory: vk::DeviceMemory,
    buffer: vk::Buffer,
    backing: os::Backing,
    size: u64,
    device_address: u64,
    free: FreeList,
    dedicated: bool,
}

struct ExtentState { block_off: u64, len: u64, chunk: u32, chunk_off: u64 }

struct BlockState {
    kind: Kind,
    extents: Vec<ExtentState>,
    /// Starts of all live mappings of this block (primary and views).
    mappings: BTreeSet<usize>,
}

struct PoolState { block: u64, kind: Kind, size: u64, chunk_size: u64, backing: Vec<Option<(u32, Kind)>> }

/// `run`: bytes from the mapping's start that stay one GPU range (it and the mappings that follow at
/// the following CPU addresses and chunk offsets); the lookup record holds a copy (`RecordData::run`).
/// `cpu`: the range is mapped for the CPU too (`map_fd` at its title address); false: a GPU-only view
/// ([`Memory::pool_view_gpu_only`]), bound on the GPU with nothing mapped for the CPU (the caller's
/// reservation stays as it was).
struct Mapping { len: u64, block: u64, recs: Vec<(u32, u64, u64)>, chunk: u32, chunk_off: u64, run: u64, cpu: bool }

/// `UMEM_LAZY_UNBIND`: a title range unviewed but still bound on the GPU (`State::stale`, by start).
#[derive(Clone)]
pub(crate) struct Stale {
    end: usize,
    chunk: u32,
    chunk_off: u64,
    made: std::time::Instant,
    /// The stray-write detector (sampled): a hash of the range's bytes when it was unviewed.
    sample: Option<u64>,
}

/// One left-bound range in this many gets a content sample (`Stale::sample`).
const STALE_SAMPLE: u64 = 64;

/// A cheap hash of `len` bytes at `p` (the detector compares two of them).
unsafe fn content_hash(p: *const u8, len: usize) -> u64 {
    let words = std::slice::from_raw_parts(p as *const u64, len / 8);
    words.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &w| (h ^ w).wrapping_mul(0x0100_0000_01b3).rotate_left(5))
}

#[derive(Clone, Copy)]
struct Window { buffer: vk::Buffer, da: u64 }

/// One window is the title window ([`TITLE_ADDRESS_BITS`]); the HLE's pool window (`host_range`) is another.
const WIN_SHIFT: u32 = TITLE_ADDRESS_BITS;
const WIN_SIZE: u64 = 1 << WIN_SHIFT;

struct State {
    next_block: u64,
    next_chunk: u32,
    blocks: HashMap<u64, BlockState>,
    maps: BTreeMap<usize, Mapping>,
    chunks: HashMap<u32, Chunk>,
    pools: HashMap<u64, PoolState>,
    windows: HashMap<u64, Window>,
    pending: Vec<(vk::Buffer, vk::SparseMemoryBind)>,
    /// Title ranges of `pending` (start -> end): a range changed twice goes in a flush of its own.
    pending_ranges: BTreeMap<u64, u64>,
    /// Chunks freed once their unbinding flush ran (`binds::bury`).
    graveyard: Vec<binds::Dead>,
    by_kind: [Vec<u32>; 3],
    stats: Stats,
    /// Title ranges (start -> end) and chunks (-> claims) of operations whose system calls run
    /// outside the lock now (`mapping`); `Memory::idle` is signalled when one is dropped.
    busy: BTreeMap<usize, usize>,
    busy_chunks: HashMap<u32, u32>,
    /// Lazy chunks currently being committed and imported into Vulkan (`lazy.rs`).
    materializing: std::collections::HashSet<u32>,
    /// `UMEM_LAZY_UNBIND`: title ranges unviewed but left bound on the GPU (start -> end, chunk,
    /// chunk offset of start). A bind of the range replaces its entry; the ones naming a chunk range
    /// are unbound before that range is freed (`unbind_stale`).
    stale: BTreeMap<usize, Stale>,
    /// `stale` entries by age (oldest first; one replaced or unbound since, or made again, is skipped):
    /// entries older than `UMEM_LAZY_UNBIND_MS` are unbound by the sender (`expire_stale`).
    stale_age: std::collections::VecDeque<(std::time::Instant, usize)>,
    /// Unviews left bound so far: every `STALE_SAMPLE`th gets a content sample.
    stale_count: u64,
    /// Set by `unview` around its carve: removed mappings go to `stale` instead of being unbound.
    lazy_now: bool,
    /// The caller's own address space (start -> end, merged; [`Memory::host_range`]): never a title
    /// address, so no shader reaches it and the title window need not hold it.
    host: BTreeMap<usize, usize>,
}

impl State {
    /// Whether `[start, start + len)` lies wholly in one of the caller's own ranges (`host`).
    fn in_host(&self, start: usize, len: u64) -> bool {
        self.host.range(..=start).next_back().is_some_and(|(_, &e)| start as u64 + len <= e as u64)
    }

    /// Adds `[start, start + len)` to `host`, merged with the ranges it touches.
    fn add_host(&mut self, start: usize, len: u64) {
        let (mut s, mut e) = (start, start + len as usize);
        if let Some((&ps, &pe)) = self.host.range(..=s).next_back() {
            if pe >= s {
                s = ps;
                e = e.max(pe);
            }
        }
        let touched: Vec<(usize, usize)> = self.host.range(s..=e).map(|(&a, &b)| (a, b)).collect();
        for (a, b) in touched {
            self.host.remove(&a);
            e = e.max(b);
        }
        self.host.insert(s, e);
    }

    fn new() -> State {
        State { next_block: 0, next_chunk: 0, blocks: HashMap::new(), maps: BTreeMap::new(), chunks: HashMap::new(),
            pools: HashMap::new(), windows: HashMap::new(), pending: Vec::new(), pending_ranges: BTreeMap::new(), graveyard: Vec::new(),
            by_kind: Default::default(), stats: Stats::default(),
            busy: BTreeMap::new(), busy_chunks: HashMap::new(), materializing: std::collections::HashSet::new(), stale: BTreeMap::new(), stale_age: std::collections::VecDeque::new(), stale_count: 0, lazy_now: false, host: BTreeMap::new() }
    }
}

pub struct Memory {
    cfg: Config,
    _entry: ash::Entry,
    instance: ash::Instance,
    pdev: vk::PhysicalDevice,
    device: ash::Device,
    #[cfg(unix)]
    fdx: ash::khr::external_memory_fd::Device,
    #[cfg(windows)]
    _emh: ash::ext::external_memory_host::Device,
    device_fault: Option<ash::ext::device_fault::Device>,
    queue_family: u32,
    has_budget: bool,
    capture_replay: bool,
    use_capture_replay: bool,
    vendor_id: u32,
    subgroup_range: (u32, u32),
    sparse_align: u64,
    vram_device_heap: u32,
    sparse_queue: vk::Queue,
    /// Binds ordered against the reader's GPU work (`binds`).
    order: binds::Order,
    device_bias: std::sync::atomic::AtomicU64,
    types: [Option<u32>; 3],
    heaps: [u32; 3],
    max_bo: u64,
    lookup: Lookup,
    state: Mutex<State>,
    /// A claim was dropped (`mapping`).
    idle: Condvar,
    /// Per kind: bytes of device memory held, and of it given out. Changed only under `state`;
    /// read without it (`budget`: the renderer asked through the state lock and waited there
    /// for the title's mapping thread, which holds it through mmap/munmap; streaming.md).
    held: [std::sync::atomic::AtomicU64; 3],
    used: [std::sync::atomic::AtomicU64; 3],
}

/// CPU reads of VRAM or write-combined GTT by our own code, per caller: bytes since the last
/// warning, when that was.
static SLOW_READS: Mutex<Vec<(&'static str, u64, Option<std::time::Instant>)>> = Mutex::new(Vec::new());
/// Where the warnings go (stderr until set).
static WARN_SINK: std::sync::OnceLock<Box<dyn Fn(&str) + Send + Sync>> = std::sync::OnceLock::new();

/// Sends the slow-read warnings to `f` (vkback: its log).
pub fn set_warn_sink(f: Box<dyn Fn(&str) + Send + Sync>) {
    let _ = WARN_SINK.set(f);
}

/// Counts `len` bytes of a CPU read of VRAM/GTT-WC by `caller`; warns once per caller per 5 s:
/// "CPU read of VRAM: X MB by <caller>". Returns the warning when one is due (tests).
pub fn slow_read(caller: &'static str, len: u64) -> Option<String> {
    let mut v = crate::lockwait::lock(&SLOW_READS).unwrap_or_else(|e| e.into_inner());
    let i = match v.iter().position(|e| e.0 == caller) {
        Some(i) => i,
        None => {
            v.push((caller, 0, None));
            v.len() - 1
        }
    };
    let e = &mut v[i];
    e.1 += len;
    let now = std::time::Instant::now();
    if e.2.is_some_and(|t| now.duration_since(t).as_secs() < 5) {
        return None;
    }
    let line = format!("WARN CPU read of VRAM: {:.1} MB by {caller} (VRAM/write-combined GTT reads at 0.02-0.16 GB/s)", e.1 as f64 / 1048576.0);
    e.1 = 0;
    e.2 = Some(now);
    drop(v);
    warn(&line);
    Some(line)
}

/// One line to the warn sink (vkback: its log), or stderr before one is set.
pub fn warn(line: &str) {
    match WARN_SINK.get() {
        Some(f) => f(line),
        None => eprintln!("{line}"),
    }
}

impl Memory {
    pub fn new(cfg: Config) -> Result<Memory> {
        unsafe {
            let entry = ash::Entry::load().map_err(|e| Error::Setup(format!("vulkan loader: {e}")))?;
            let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
            // full_features (a renderer on this device): the surface extensions too, so it can present.
            let iexts_avail = entry.enumerate_instance_extension_properties(None).unwrap_or_default();
            let ihas = |n: &std::ffi::CStr| iexts_avail.iter().any(|e| e.extension_name_as_c_str().map(|x| x == n).unwrap_or(false));
            let mut iexts = vec![];
            if cfg.full_features {
                #[cfg(windows)]
                let surf_exts = [ash::khr::surface::NAME, ash::khr::win32_surface::NAME];
                #[cfg(unix)]
                let surf_exts = [ash::khr::surface::NAME, ash::khr::xcb_surface::NAME];
                for n in surf_exts {
                    if ihas(n) { iexts.push(n.as_ptr()); }
                }
            }
            // The bind log names every VA range the device maps (bindlog.rs, VK_EXT_device_address_binding_report).
            let surface = !iexts.is_empty();
            let va_report = bindlog::on() && ihas(ash::ext::debug_utils::NAME);
            if va_report { iexts.push(ash::ext::debug_utils::NAME.as_ptr()); }
            let instance = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&iexts), None)?;
            if va_report { bindlog::attach(&entry, &instance); }
            let pdevs = instance.enumerate_physical_devices()?;
            let pdev = match cfg.device_index {
                Some(i) => *pdevs.get(i).ok_or(Error::Setup("no such device".into()))?,
                None => *pdevs.iter().find(|p| instance.get_physical_device_properties(**p).device_type
                    == vk::PhysicalDeviceType::DISCRETE_GPU).ok_or(Error::Setup("no discrete GPU".into()))?,
            };
            let pdev_props = instance.get_physical_device_properties(pdev);
            let vendor_id = pdev_props.vendor_id;
            let avail = instance.enumerate_device_extension_properties(pdev)?;
            let has = |n: &std::ffi::CStr| avail.iter().any(|e| e.extension_name_as_c_str().map(|x| x == n).unwrap_or(false));
            #[cfg(unix)]
            let required_exts = [ash::khr::external_memory_fd::NAME, ash::ext::external_memory_dma_buf::NAME];
            #[cfg(windows)]
            let required_exts = [ash::ext::external_memory_host::NAME];
            for need in required_exts {
                if !has(need) { return Err(Error::Setup(format!("missing device extension {need:?}"))); }
            }
            let has_budget = has(ash::ext::memory_budget::NAME);
            let mut exts: Vec<*const i8> = required_exts.iter().map(|n| n.as_ptr()).collect();
            if has_budget { exts.push(ash::ext::memory_budget::NAME.as_ptr()); }
            let va_report = va_report && has(ash::ext::device_address_binding_report::NAME);
            if va_report { exts.push(ash::ext::device_address_binding_report::NAME.as_ptr()); }
            let mut vaf = vk::PhysicalDeviceAddressBindingReportFeaturesEXT::default().report_address_binding(va_report);
            let qfs = instance.get_physical_device_queue_family_properties(pdev);
            let qf = qfs.iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::TRANSFER)
                    || q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
                .ok_or(Error::Setup("no graphics queue".into()))? as u32;
            let mut sup12 = vk::PhysicalDeviceVulkan12Features::default();
            let mut sup = vk::PhysicalDeviceFeatures2::default().push_next(&mut sup12);
            instance.get_physical_device_features2(pdev, &mut sup);
            let sparse_ok = {
                let f = instance.get_physical_device_features(pdev);
                f.sparse_binding == vk::TRUE && f.sparse_residency_buffer == vk::TRUE
            };
            let capture_replay = sup12.buffer_device_address_capture_replay == vk::TRUE;
            // NVIDIA rejects arbitrary user-chosen opaqueCaptureAddress values (probe on RTX 3070:
            // VK_ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS); window 0's natural BDA is used as device_bias.
            let use_capture_replay = capture_replay && vendor_id != 0x10de;
            // Timeline semaphores: sparse binds are ordered on the GPU (`binds`).
            let mut f12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true)
                .buffer_device_address_capture_replay(capture_replay).timeline_semaphore(true);
            let prio = [1.0f32];
            // Binds go through their own queue (a transfer/compute family if there is one),
            // so they never need the caller's queue; fall back to graphics if it supports sparse binding.
            let bind_qf = qfs.iter().position(|q| q.queue_flags.contains(vk::QueueFlags::SPARSE_BINDING)
                && !q.queue_flags.contains(vk::QueueFlags::GRAPHICS)).map(|i| i as u32)
                .or_else(|| qfs[qf as usize].queue_flags.contains(vk::QueueFlags::SPARSE_BINDING).then_some(qf));
            let mut qci = vec![vk::DeviceQueueCreateInfo::default().queue_family_index(qf).queue_priorities(&prio)];
            if let Some(b) = bind_qf {
                if b != qf {
                    qci.push(vk::DeviceQueueCreateInfo::default().queue_family_index(b).queue_priorities(&prio));
                }
            }
            let feats = vk::PhysicalDeviceFeatures::default()
                .sparse_binding(sparse_ok).sparse_residency_buffer(sparse_ok);
            let mut has_device_fault = false;
            let device = if cfg.full_features {
                let mut g11 = vk::PhysicalDeviceVulkan11Features::default();
                let mut g12 = vk::PhysicalDeviceVulkan12Features::default();
                let mut g13 = vk::PhysicalDeviceVulkan13Features::default();
                let mut mesh = vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
                let mut bary = vk::PhysicalDeviceFragmentShaderBarycentricFeaturesKHR::default();
                let mut quad = vk::PhysicalDeviceShaderQuadControlFeaturesKHR::default();
                let mut maxrec = vk::PhysicalDeviceShaderMaximalReconvergenceFeaturesKHR::default();
                let mut rob2 = vk::PhysicalDeviceRobustness2FeaturesEXT::default();
                let mut descbuf = vk::PhysicalDeviceDescriptorBufferFeaturesEXT::default();
                let mut m5 = vk::PhysicalDeviceMaintenance5FeaturesKHR::default();
                let mut minlod = vk::PhysicalDeviceImageViewMinLodFeaturesEXT::default();
                let mut interlock = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default();
                let mut depth_clip = vk::PhysicalDeviceDepthClipEnableFeaturesEXT::default();
                let mut border = vk::PhysicalDeviceCustomBorderColorFeaturesEXT::default();
                let mut pageable = vk::PhysicalDevicePageableDeviceLocalMemoryFeaturesEXT::default();
                let mut fault_f = vk::PhysicalDeviceFaultFeaturesEXT::default();
                let mut exts = exts.clone();
                let mut g2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut g11).push_next(&mut g12).push_next(&mut g13);
                if has(ash::ext::mesh_shader::NAME) { exts.push(ash::ext::mesh_shader::NAME.as_ptr()); g2 = g2.push_next(&mut mesh); }
                if has(ash::khr::fragment_shader_barycentric::NAME) { exts.push(ash::khr::fragment_shader_barycentric::NAME.as_ptr()); g2 = g2.push_next(&mut bary); }
                if has(ash::khr::shader_quad_control::NAME) { exts.push(ash::khr::shader_quad_control::NAME.as_ptr()); g2 = g2.push_next(&mut quad); }
                if has(ash::khr::shader_maximal_reconvergence::NAME) { exts.push(ash::khr::shader_maximal_reconvergence::NAME.as_ptr()); g2 = g2.push_next(&mut maxrec); }
                if has(ash::khr::swapchain::NAME) && surface { exts.push(ash::khr::swapchain::NAME.as_ptr()); }
                if has(ash::ext::descriptor_buffer::NAME) { exts.push(ash::ext::descriptor_buffer::NAME.as_ptr()); g2 = g2.push_next(&mut descbuf); }
                if has(ash::ext::robustness2::NAME) { exts.push(ash::ext::robustness2::NAME.as_ptr()); g2 = g2.push_next(&mut rob2); }
                // Sized index buffer binds (vkCmdBindIndexBuffer2KHR), as vkd3d-proton requires it (device.c:2653):
                // without a size an index view reads on to its buffer object's end (spans review #6).
                if has(ash::khr::maintenance5::NAME) { exts.push(ash::khr::maintenance5::NAME.as_ptr()); g2 = g2.push_next(&mut m5); }
                // ResourceMinLODClamp of texture SRVs (VkImageViewMinLodCreateInfoEXT), as vkd3d-proton maps it
                // (resource.c vkd3d_setup_texture_view): streamed textures clamp sampling above levels not loaded yet.
                if has(ash::ext::image_view_min_lod::NAME) { exts.push(ash::ext::image_view_min_lod::NAME.as_ptr()); g2 = g2.push_next(&mut minlod); }
                // Fragment shader interlock: rasterizer ordered views (victory-shader 389db9ef makes the console's
                // ordered sections into them, the hair cards), as vkd3d-proton enables it (device.c:133, 1587) and
                // reports ROVs with pixel and sample interlock (device.c:9306).
                if has(ash::ext::fragment_shader_interlock::NAME) { exts.push(ash::ext::fragment_shader_interlock::NAME.as_ptr()); g2 = g2.push_next(&mut interlock); }
                // Conservative rasterization (D3D12 ConservativeRaster), as vkd3d-proton enables it (device.c:112) and
                // applies it per pipeline (state.c:3757-3770). No feature struct.
                if has(ash::ext::conservative_rasterization::NAME) { exts.push(ash::ext::conservative_rasterization::NAME.as_ptr()); }
                // Depth clip apart from depth clamp (D3D12 DepthClipEnable; D3D always clamps), as vkd3d-proton
                // enables it (device.c) and applies it per pipeline (state.c:3772-3782).
                if has(ash::ext::depth_clip_enable::NAME) { exts.push(ash::ext::depth_clip_enable::NAME.as_ptr()); g2 = g2.push_next(&mut depth_clip); }
                // Border colours other than the three standard ones (heap samplers' BorderColor), as vkd3d-proton
                // (resource.c:8505-8540, without format).
                if has(ash::ext::custom_border_color::NAME) { exts.push(ash::ext::custom_border_color::NAME.as_ptr()); g2 = g2.push_next(&mut border); }
                // Pageable device-local memory (NVIDIA Windows WDDM residency on 8 GB cards).
                if has(ash::ext::memory_priority::NAME) && has(ash::ext::pageable_device_local_memory::NAME) {
                    exts.push(ash::ext::memory_priority::NAME.as_ptr());
                    exts.push(ash::ext::pageable_device_local_memory::NAME.as_ptr());
                    g2 = g2.push_next(&mut pageable);
                }
                // Fault info on VK_ERROR_DEVICE_LOST (GPU virtual address, fault type, vendor fault codes).
                if has(ash::ext::device_fault::NAME) {
                    let mut probe = vk::PhysicalDeviceFaultFeaturesEXT::default();
                    let mut probe2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut probe);
                    instance.get_physical_device_features2(pdev, &mut probe2);
                    if probe.device_fault == vk::TRUE {
                        exts.push(ash::ext::device_fault::NAME.as_ptr());
                        g2 = g2.push_next(&mut fault_f);
                        has_device_fault = true;
                    }
                }
                // Device memory by owner (UMEM_MEMREPORT=1, diagnostics; memreport.rs): full_features devices only.
                let report = memreport::enabled() && has(ash::ext::device_memory_report::NAME) && {
                    let mut f = vk::PhysicalDeviceDeviceMemoryReportFeaturesEXT::default();
                    instance.get_physical_device_features2(pdev, &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut f));
                    f.device_memory_report == vk::TRUE
                };
                let mut report_f = vk::PhysicalDeviceDeviceMemoryReportFeaturesEXT::default();
                if report { exts.push(ash::ext::device_memory_report::NAME.as_ptr()); g2 = g2.push_next(&mut report_f); }
                instance.get_physical_device_features2(pdev, &mut g2);
                let mut report_ci = vk::DeviceDeviceMemoryReportCreateInfoEXT::default().pfn_user_callback(Some(memreport::callback));
                let mut dci = vk::DeviceCreateInfo::default().queue_create_infos(&qci).enabled_extension_names(&exts).push_next(&mut g2);
                if va_report { dci = dci.push_next(&mut vaf); }
                if report { dci = dci.push_next(&mut report_ci); }
                instance.create_device(pdev, &dci, None)?
            } else {
                let mut dci = vk::DeviceCreateInfo::default()
                    .enabled_features(&feats).queue_create_infos(&qci).enabled_extension_names(&exts).push_next(&mut f12);
                if va_report { dci = dci.push_next(&mut vaf); }
                instance.create_device(pdev, &dci, None)?
            };
            #[cfg(unix)]
            let fdx = ash::khr::external_memory_fd::Device::new(&instance, &device);
            #[cfg(windows)]
            let emh = ash::ext::external_memory_host::Device::new(&instance, &device);
            let device_fault = has_device_fault.then(|| ash::ext::device_fault::Device::new(&instance, &device));

            if !sparse_ok || (use_capture_replay && !capture_replay) {
                return Err(Error::Setup("umem needs sparse binding + sparse residency".into()));
            }
            let sparse_queue = match bind_qf {
                Some(b) => device.get_device_queue(b, 0),
                None => return Err(Error::Setup("no queue family for sparse binds".into())),
            };
            let order = binds::Order::new(&device)?;
            let mp = instance.get_physical_device_memory_properties(pdev);
            let vram_device_heap = (0..mp.memory_heap_count)
                .filter(|&i| mp.memory_heaps[i as usize].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
                .max_by_key(|&i| mp.memory_heaps[i as usize].size)
                .unwrap_or(0);
            type F = vk::MemoryPropertyFlags;
            #[cfg(unix)]
            let types = {
                let find = |want: F, not: F| (0..mp.memory_type_count).find(|&i| {
                    let f = mp.memory_types[i as usize].property_flags;
                    f.contains(want) && !f.intersects(not)
                });
                [
                    find(F::DEVICE_LOCAL | F::HOST_VISIBLE | F::HOST_COHERENT, F::HOST_CACHED),
                    find(F::HOST_VISIBLE | F::HOST_COHERENT | F::HOST_CACHED, F::DEVICE_LOCAL),
                    find(F::HOST_VISIBLE | F::HOST_COHERENT, F::DEVICE_LOCAL | F::HOST_CACHED),
                ]
            };
            #[cfg(windows)]
            let types = {
                // Probe VK_EXT_external_memory_host compatible memory types using a 64 KiB section view.
                let probe = os::Backing::create_section(64 * KIB)?;
                let mut hpp = vk::MemoryHostPointerPropertiesEXT::default();
                let res = (emh.fp().get_memory_host_pointer_properties_ext)(
                    device.handle(),
                    vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT,
                    probe.host_ptr as *const std::ffi::c_void,
                    &mut hpp,
                )
                .result();
                probe.close();
                res?;
                let bits = hpp.memory_type_bits;
                let find_bits = |want: F, not: F| (0..mp.memory_type_count).find(|&i| {
                    bits & (1 << i) != 0 && {
                        let f = mp.memory_types[i as usize].property_flags;
                        f.contains(want) && !f.intersects(not)
                    }
                });
                let cached = find_bits(F::HOST_VISIBLE | F::HOST_COHERENT | F::HOST_CACHED, F::DEVICE_LOCAL)
                    .or_else(|| (0..mp.memory_type_count).find(|&i| bits & (1 << i) != 0));
                let wc = find_bits(F::HOST_VISIBLE | F::HOST_COHERENT, F::DEVICE_LOCAL | F::HOST_CACHED).or(cached);
                // On Windows, CPU-mapped umem chunks use VK_EXT_external_memory_host (system RAM);
                // render targets and vkback's image arena use the true DEVICE_LOCAL heap (`vram_device_heap`).
                [wc, cached, wc]
            };
            let heaps = types.map(|t| t.map(|t| mp.memory_types[t as usize].heap_index).unwrap_or(0));
            let mut p11 = vk::PhysicalDeviceMaintenance3Properties::default();
            let mut sub = vk::PhysicalDeviceSubgroupProperties::default();
            let mut sub_ctrl = vk::PhysicalDeviceSubgroupSizeControlProperties::default();
            let mut p2 = vk::PhysicalDeviceProperties2::default()
                .push_next(&mut p11)
                .push_next(&mut sub)
                .push_next(&mut sub_ctrl);
            instance.get_physical_device_properties2(pdev, &mut p2);
            let subgroup_range = if sub_ctrl.min_subgroup_size > 0 && sub_ctrl.max_subgroup_size > 0 {
                (sub_ctrl.min_subgroup_size, sub_ctrl.max_subgroup_size)
            } else {
                let s = sub.subgroup_size.max(32);
                (s, s)
            };
            let sparse_align = {
                use vk::BufferUsageFlags as U;
                let pb = device.create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(64 * KIB)
                        .flags(vk::BufferCreateFlags::SPARSE_BINDING | vk::BufferCreateFlags::SPARSE_RESIDENCY)
                        .usage(U::TRANSFER_SRC | U::TRANSFER_DST | U::SHADER_DEVICE_ADDRESS | U::STORAGE_BUFFER),
                    None,
                )?;
                let req = device.get_buffer_memory_requirements(pb);
                device.destroy_buffer(pb, None);
                req.alignment.max(PAGE)
            };
            let max_bo = cfg.max_bo.min(p11.max_memory_allocation_size) / sparse_align * sparse_align;
            Ok(Memory {
                cfg, _entry: entry, instance, pdev, device,
                #[cfg(unix)] fdx,
                #[cfg(windows)] _emh: emh,
                device_fault,
                queue_family: qf, has_budget, capture_replay, use_capture_replay, vendor_id, subgroup_range,
                sparse_align, vram_device_heap, sparse_queue, order, device_bias: 0.into(),
                types, heaps, max_bo, lookup: Lookup::new(), state: Mutex::new(State::new()), idle: Condvar::new(),
                held: Default::default(), used: Default::default(),
            })
        }
    }

    pub fn device(&self) -> &ash::Device { &self.device }
    pub fn instance(&self) -> &ash::Instance { &self.instance }
    pub fn queue_family(&self) -> u32 { self.queue_family }
    /// `device address = title address + device_bias()` for every mapped byte (0 until the first window is made).
    pub fn device_bias(&self) -> u64 {
        self.device_bias.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn has_capture_replay(&self) -> bool { self.capture_replay }
    /// VK_EXT_conservative_rasterization enabled (full_features and offered: no feature struct).
    pub fn has_conservative(&self) -> bool {
        self.cfg.full_features && unsafe { self.instance.enumerate_device_extension_properties(self.pdev) }
            .is_ok_and(|v| v.iter().any(|e| e.extension_name_as_c_str() == Ok(ash::ext::conservative_rasterization::NAME)))
    }
    /// VK_EXT_image_view_min_lod enabled with its `minLod` feature (full_features, offered and supported).
    pub fn has_min_lod(&self) -> bool {
        let offered = self.cfg.full_features && unsafe { self.instance.enumerate_device_extension_properties(self.pdev) }
            .is_ok_and(|v| v.iter().any(|e| e.extension_name_as_c_str() == Ok(ash::ext::image_view_min_lod::NAME)));
        offered && {
            let mut f = vk::PhysicalDeviceImageViewMinLodFeaturesEXT::default();
            let mut f2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut f);
            unsafe { self.instance.get_physical_device_features2(self.pdev, &mut f2) };
            f.min_lod == vk::TRUE
        }
    }

    /// VK_EXT_depth_clip_enable enabled with its `depthClipEnable` feature (full_features, offered and supported).
    pub fn has_depth_clip_enable(&self) -> bool {
        let offered = self.cfg.full_features && unsafe { self.instance.enumerate_device_extension_properties(self.pdev) }
            .is_ok_and(|v| v.iter().any(|e| e.extension_name_as_c_str() == Ok(ash::ext::depth_clip_enable::NAME)));
        offered && {
            let mut f = vk::PhysicalDeviceDepthClipEnableFeaturesEXT::default();
            let mut f2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut f);
            unsafe { self.instance.get_physical_device_features2(self.pdev, &mut f2) };
            f.depth_clip_enable == vk::TRUE
        }
    }

    /// VK_EXT_custom_border_color enabled with customBorderColors and customBorderColorWithoutFormat.
    pub fn has_custom_border_color(&self) -> bool {
        let offered = self.cfg.full_features && unsafe { self.instance.enumerate_device_extension_properties(self.pdev) }
            .is_ok_and(|v| v.iter().any(|e| e.extension_name_as_c_str() == Ok(ash::ext::custom_border_color::NAME)));
        offered && {
            let mut f = vk::PhysicalDeviceCustomBorderColorFeaturesEXT::default();
            let mut f2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut f);
            unsafe { self.instance.get_physical_device_features2(self.pdev, &mut f2) };
            f.custom_border_colors == vk::TRUE && f.custom_border_color_without_format == vk::TRUE
        }
    }

    /// VK_KHR_maintenance5 enabled on the device (full_features and offered by it).
    pub fn has_maintenance5(&self) -> bool {
        self.cfg.full_features && unsafe { self.instance.enumerate_device_extension_properties(self.pdev) }
            .is_ok_and(|v| v.iter().any(|e| e.extension_name_as_c_str() == Ok(ash::khr::maintenance5::NAME)))
    }
    /// VK_EXT_device_fault enabled on the device (full_features, offered, and supported).
    pub fn has_device_fault(&self) -> bool {
        self.device_fault.is_some()
    }
    /// Queries `VK_EXT_device_fault` info on `VK_ERROR_DEVICE_LOST`.
    /// Must only be called after the device is lost (VUID-vkGetDeviceFaultInfoEXT-device-07337).
    pub fn device_fault_report(&self) -> Option<String> {
        let df = self.device_fault.as_ref()?;
        let mut counts = vk::DeviceFaultCountsEXT::default();
        let r = unsafe { (df.fp().get_device_fault_info_ext)(self.device.handle(), &mut counts, std::ptr::null_mut()) };
        if r != vk::Result::SUCCESS && r != vk::Result::INCOMPLETE {
            return Some(format!("vkGetDeviceFaultInfoEXT counts failed: {r:?}"));
        }
        // Skip vendor binary blobs; textual description, addresses, and vendor codes fit in vk.log.
        counts.vendor_binary_size = 0;
        let mut addrs = vec![vk::DeviceFaultAddressInfoEXT::default(); counts.address_info_count as usize];
        let mut vendors = vec![vk::DeviceFaultVendorInfoEXT::default(); counts.vendor_info_count as usize];
        let mut info = vk::DeviceFaultInfoEXT::default();
        if !addrs.is_empty() {
            info.p_address_infos = addrs.as_mut_ptr();
        }
        if !vendors.is_empty() {
            info.p_vendor_infos = vendors.as_mut_ptr();
        }
        let r = unsafe { (df.fp().get_device_fault_info_ext)(self.device.handle(), &mut counts, &mut info) };
        if r != vk::Result::SUCCESS && r != vk::Result::INCOMPLETE {
            return Some(format!("vkGetDeviceFaultInfoEXT info failed: {r:?}"));
        }
        addrs.truncate(counts.address_info_count as usize);
        vendors.truncate(counts.vendor_info_count as usize);
        let desc = info
            .description_as_c_str()
            .map_or_else(|_| String::from("?"), |s| s.to_string_lossy().into_owned());
        let mut parts = vec![format!("desc={desc:?}")];
        let bias = self.device_bias();
        if bias != 0 { parts.push(format!("title_win={bias:#x}..{:#x}", bias + WIN_SIZE)); }
        for a in &addrs {
            let va = a.reported_address;
            let prec = a.address_precision;
            let title_note = if bias != 0 && va >= bias && va < bias + WIN_SIZE {
                let ta = va - bias;
                match self.lookup.get(ta) {
                    Some(d) => format!(
                        " (title={ta:#x} mapped=true materialized={} range={:#x}+{:#x})",
                        d.memory != 0,
                        d.start,
                        d.len
                    ),
                    None => format!(" (title={ta:#x} mapped=false materialized=false)"),
                }
            } else {
                String::new()
            };
            parts.push(format!("addr[{:?} va={va:#x} prec={prec:#x}{title_note}]", a.address_type));
        }
        for v in &vendors {
            let vdesc = v
                .description_as_c_str()
                .map_or_else(|_| String::new(), |s| s.to_string_lossy().into_owned());
            parts.push(format!(
                "vendor[code={:#x} data={:#x} desc={vdesc:?}]",
                v.vendor_fault_code, v.vendor_fault_data
            ));
        }
        Some(parts.join(" | "))
    }
    pub fn physical_device(&self) -> vk::PhysicalDevice { self.pdev }
    pub fn memory_type(&self, k: Kind) -> Option<u32> { self.types[k.index()] }
    pub fn has_kind(&self, k: Kind) -> bool { self.types[k.index()].is_some() }
    pub fn vendor_id(&self) -> u32 { self.vendor_id }
    pub fn is_nvidia(&self) -> bool { self.vendor_id == 0x10de }
    pub fn is_amd(&self) -> bool { self.vendor_id == 0x1002 }
    pub fn subgroup_size_range(&self) -> (u32, u32) { self.subgroup_range }
    pub fn sparse_align(&self) -> u64 { self.sparse_align }
    pub fn stats(&self) -> Stats {
        let st = crate::lockwait::lock(&self.state).unwrap();
        Stats { lookup_busy: self.lookup.busy_answers(), ..st.stats }
    }
    pub fn lookup_table(&self) -> &Lookup { &self.lookup }

    fn log(&self, s: &str) { (self.cfg.log)(s) }

    pub fn budget(&self, kind: Kind) -> Budget {
        let mut b = self.heap_budget_index(self.heaps[kind.index()] as usize);
        b.held = self.held[kind.index()].load(Relaxed);
        b.used = self.used[kind.index()].load(Relaxed);
        b
    }

    /// Budget of the GPU's primary DEVICE_LOCAL VRAM heap (e.g., 7.83 GiB on RTX 3070 rather than
    /// the 214 MiB non-ReBAR BAR heap or system RAM used by host-imported umem chunks).
    pub fn device_vram_budget(&self) -> Budget {
        let mut b = self.heap_budget_index(self.vram_device_heap as usize);
        if self.heaps[0] == self.vram_device_heap {
            b.held = self.held[0].load(Relaxed);
            b.used = self.used[0].load(Relaxed);
        }
        b
    }

    fn heap_budget_index(&self, h: usize) -> Budget {
        unsafe {
            let mut bud = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
            let mut p2 = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut bud);
            self.instance.get_physical_device_memory_properties2(self.pdev, &mut p2);
            let size = p2.memory_properties.memory_heaps[h].size;
            if self.has_budget {
                Budget { heap_size: size, heap_budget: bud.heap_budget[h], heap_usage: bud.heap_usage[h], ..Default::default() }
            } else {
                Budget { heap_size: size, heap_budget: size, heap_usage: 0, ..Default::default() }
            }
        }
    }

    /// Would one more buffer object of `size` fit the policy for `kind`?
    fn can_grow(&self, kind: Kind, size: u64) -> bool {
        if kind != Kind::Vram { return true; }
        if let Some(l) = self.cfg.vram_limit {
            if self.held[0].load(Relaxed) + size > l { return false; }
        }
        let b = self.heap_budget_index(self.heaps[kind.index()] as usize);
        b.heap_budget.saturating_sub(b.heap_usage) >= size + self.cfg.vram_headroom
    }

    unsafe fn new_chunk(&self, st: &mut State, kind: Kind, size: u64, dedicated: bool) -> Result<u32> {
        let raw = self.make_chunk(kind, size)?;
        Ok(self.enter_chunk(st, kind, size, dedicated, raw))
    }

    /// A chunk's Vulkan objects (memory, buffer, device address, OS backing), made without the state lock.
    /// On Linux: exportable dma-buf BO; on Windows: Win32 section imported via VK_EXT_external_memory_host.
    pub(crate) unsafe fn make_chunk(&self, kind: Kind, size: u64) -> Result<RawChunk> {
        let _t = crate::span!("vk new_chunk");
        let _tag = memreport::tag(["umem chunk vram", "umem chunk gtt", "umem chunk gttwc"][kind.index()]);
        #[cfg(unix)]
        {
            let ty = self.types[kind.index()].ok_or(Error::NoMemoryType(kind))?;
            let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let mut exp = vk::ExportMemoryAllocateInfo::default()
                .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let memory = self.device.allocate_memory(&vk::MemoryAllocateInfo::default()
                .allocation_size(size).memory_type_index(ty).push_next(&mut exp).push_next(&mut flags), None)
                .map_err(|e| if e == vk::Result::ERROR_OUT_OF_DEVICE_MEMORY || e == vk::Result::ERROR_OUT_OF_HOST_MEMORY
                    { Error::OutOfMemory(kind) } else { e.into() })?;
            let mut ext = vk::ExternalMemoryBufferCreateInfo::default()
                .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            use vk::BufferUsageFlags as U;
            let buffer = match self.device.create_buffer(&vk::BufferCreateInfo::default().size(size)
                .usage(U::TRANSFER_SRC | U::TRANSFER_DST | U::SHADER_DEVICE_ADDRESS | U::STORAGE_BUFFER
                    | U::UNIFORM_BUFFER | U::VERTEX_BUFFER | U::INDEX_BUFFER | U::INDIRECT_BUFFER
                    | U::STORAGE_TEXEL_BUFFER | U::UNIFORM_TEXEL_BUFFER)
                .push_next(&mut ext), None) {
                Ok(b) => b,
                Err(e) => { self.device.free_memory(memory, None); return Err(e.into()); }
            };
            let req = self.device.get_buffer_memory_requirements(buffer);
            let fail = |e: Error| { self.device.destroy_buffer(buffer, None); self.device.free_memory(memory, None); e };
            if req.memory_type_bits & (1 << ty) == 0 { return Err(fail(Error::NoMemoryType(kind))); }
            if let Err(e) = self.device.bind_buffer_memory(buffer, memory, 0) { return Err(fail(e.into())); }
            let da = self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer));
            let fd = match self.fdx.get_memory_fd(&vk::MemoryGetFdInfoKHR::default().memory(memory)
                .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)) {
                Ok(fd) => fd,
                Err(e) => return Err(fail(e.into())),
            };
            Ok(RawChunk { memory, buffer, backing: os::Backing::from_fd(fd), device_address: da })
        }
        #[cfg(windows)]
        {
            let backing = os::Backing::create_section(size)?;
            match self.import_host_backing(kind, backing) {
                Ok(raw) => Ok(raw),
                Err(e) => { backing.close(); Err(e) }
            }
        }
    }

    #[cfg(windows)]
    pub(crate) unsafe fn make_lazy_chunk(&self, size: u64) -> Result<RawChunk> {
        let backing = os::Backing::create_section_reserved(size)?;
        Ok(RawChunk { memory: vk::DeviceMemory::null(), buffer: vk::Buffer::null(), backing, device_address: 0 })
    }

    #[cfg(windows)]
    pub(crate) unsafe fn import_host_backing(&self, kind: Kind, backing: os::Backing) -> Result<RawChunk> {
        let ty = self.types[kind.index()].ok_or(Error::NoMemoryType(kind))?;
        let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let mut imp = vk::ImportMemoryHostPointerInfoEXT::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT)
            .host_pointer(backing.host_ptr as *mut std::ffi::c_void);
        let memory = self.device.allocate_memory(&vk::MemoryAllocateInfo::default()
            .allocation_size(backing.size).memory_type_index(ty).push_next(&mut imp).push_next(&mut flags), None)
            .map_err(|e| if e == vk::Result::ERROR_OUT_OF_DEVICE_MEMORY || e == vk::Result::ERROR_OUT_OF_HOST_MEMORY
                { Error::OutOfMemory(kind) } else { e.into() })?;
        let mut ext = vk::ExternalMemoryBufferCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT);
        use vk::BufferUsageFlags as U;
        let buffer = match self.device.create_buffer(&vk::BufferCreateInfo::default().size(backing.size)
            .usage(U::TRANSFER_SRC | U::TRANSFER_DST | U::SHADER_DEVICE_ADDRESS | U::STORAGE_BUFFER
                | U::UNIFORM_BUFFER | U::VERTEX_BUFFER | U::INDEX_BUFFER | U::INDIRECT_BUFFER
                | U::STORAGE_TEXEL_BUFFER | U::UNIFORM_TEXEL_BUFFER)
            .push_next(&mut ext), None) {
            Ok(b) => b,
            Err(e) => { self.device.free_memory(memory, None); return Err(e.into()); }
        };
        let req = self.device.get_buffer_memory_requirements(buffer);
        let fail = |e: Error| { self.device.destroy_buffer(buffer, None); self.device.free_memory(memory, None); e };
        if req.memory_type_bits & (1 << ty) == 0 { return Err(fail(Error::NoMemoryType(kind))); }
        if let Err(e) = self.device.bind_buffer_memory(buffer, memory, 0) { return Err(fail(e.into())); }
        let da = self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer));
        Ok(RawChunk { memory, buffer, backing, device_address: da })
    }

    /// Windows: imports an already-committed `VirtualAlloc` range `[addr, addr + len)` in-place via
    /// `VK_EXT_external_memory_host`, splitting at `max_bo` if needed.
    #[cfg(windows)]
    pub(crate) unsafe fn alloc_existing_host(&self, st: &mut State, kind: Kind, addr: usize, len: u64) -> Result<(Kind, Vec<ExtentState>)> {
        let mut out: Vec<ExtentState> = Vec::new();
        let mut off = 0u64;
        while off < len {
            let n = (len - off).min(self.max_bo);
            let backing = os::Backing::existing(addr + off as usize, n);
            let raw = match self.import_host_backing(kind, backing) {
                Ok(r) => r,
                Err(e) => {
                    for x in out { self.used[kind.index()].fetch_sub(x.len, Relaxed); self.free_piece(st, x.chunk, x.chunk_off, x.len); }
                    return Err(e);
                }
            };
            let id = self.enter_chunk(st, kind, n, true, raw);
            st.chunks.get_mut(&id).unwrap().free.alloc(n, PAGE).unwrap();
            self.used[kind.index()].fetch_add(n, Relaxed);
            out.push(ExtentState { block_off: off, len: n, chunk: id, chunk_off: 0 });
            off += n;
        }
        Ok((kind, out))
    }

    /// Frees a chunk made by [`Self::make_chunk`] that was never booked (no mapping, bind or GPU use named it).
    pub(crate) unsafe fn free_raw_chunk(&self, raw: RawChunk) {
        if raw.buffer != vk::Buffer::null() { self.device.destroy_buffer(raw.buffer, None); }
        if raw.memory != vk::DeviceMemory::null() { self.device.free_memory(raw.memory, None); }
        raw.backing.close();
    }

    /// Books a chunk made by [`Self::make_chunk`] (under the state lock).
    pub(crate) fn enter_chunk(&self, st: &mut State, kind: Kind, size: u64, dedicated: bool, raw: RawChunk) -> u32 {
        let RawChunk { memory, buffer, backing, device_address: da } = raw;
        let id = st.next_chunk;
        st.next_chunk += 1;
        bindlog::line(format_args!("chunk new {id} mem={:#x} buf={:#x} da={da:#x} size={size:#x} {kind:?}",
            vk::Handle::as_raw(memory), vk::Handle::as_raw(buffer)));
        st.chunks.insert(id, Chunk { kind, memory, buffer, backing, size, device_address: da,
            free: FreeList::new(size), dedicated });
        st.by_kind[kind.index()].push(id);
        if memory != vk::DeviceMemory::null() {
            self.held[kind.index()].fetch_add(size, Relaxed);
        }
        st.stats.chunks_created += 1;
        id
    }

    unsafe fn destroy_chunk(&self, st: &mut State, id: u32) {
        self.unbind_stale(st, id, 0, u64::MAX);
        if let Some(c) = st.chunks.remove(&id) {
            bindlog::line(format_args!("chunk dead {id} da={:#x} size={:#x}", c.device_address, c.size));
            if c.memory == vk::DeviceMemory::null() {
                c.backing.close();
            } else {
                self.bury(st, c.backing, c.buffer, c.memory);
                self.held[c.kind.index()].fetch_sub(c.size, Relaxed);
            }
            st.by_kind[c.kind.index()].retain(|&x| x != id);
            st.stats.chunks_freed += 1;
        }
    }

    /// `UMEM_LAZY_UNBIND`: unbinds the stale ranges (`State::stale`) that name chunk `id` between
    /// `from` and `to`, before that memory is freed or handed to another allocation. Queued like any
    /// unbind, so they go in a flush numbered before the chunk's burial (`bury` forces one after them).
    fn unbind_stale(&self, st: &mut State, id: u32, from: u64, to: u64) {
        if st.stale.is_empty() { return; }
        let hit: Vec<usize> = st.stale.iter()
            .filter(|(&s, v)| v.chunk == id && v.chunk_off < to && v.chunk_off + (v.end - s) as u64 > from)
            .map(|(&s, _)| s).collect();
        for s in hit {
            // A whole entry is unbound: a part of it outside [from, to) names memory that stays, but
            // nothing reads an unviewed range, so unbinding more than needed is safe.
            self.retire_stale(st, s);
        }
    }

    /// Unbinds the stale entry at `s` (queued), checking its content sample first if it has one.
    fn retire_stale(&self, st: &mut State, s: usize) {
        let Some(v) = st.stale.remove(&s) else { return };
        st.stats.unbinds_late += 1;
        if let Some(before) = v.sample {
            self.check_sample(st, s, &v, before);
        }
        let _ = self.queue_bind(st, s, (v.end - s) as u64, vk::DeviceMemory::null(), 0);
    }

    /// The stray-write detector: the range's bytes, read through a temporary CPU view of its chunk,
    /// against the hash taken at the unview. A change while no view shows those bytes is a write
    /// through the stale GPU binding (or another GPU write to that memory): counted and logged. It sees
    /// writes only (and only in sampled ranges), never reads through a stale binding.
    fn check_sample(&self, st: &mut State, s: usize, v: &Stale, before: u64) {
        let Some(c) = st.chunks.get(&v.chunk) else { return };
        let len = v.end - s;
        let mut buf = vec![0u8; len];
        if unsafe { c.backing.read_at(v.chunk_off, &mut buf) }.is_err() {
            st.stats.stale_checks_failed += 1;
            return;
        }
        let now = unsafe { content_hash(buf.as_ptr(), len) };
        st.stats.stale_checks += 1;
        if now == before { return; }
        // Shown at another address meanwhile (the title may write it there): not a stray write.
        let (lo, hi) = (v.chunk_off, v.chunk_off + len as u64);
        let elsewhere = st.maps.values().any(|m| m.chunk == v.chunk && m.chunk_off < hi && m.chunk_off + m.len > lo);
        if elsewhere {
            st.stats.stale_changed_viewed += 1;
        } else {
            st.stats.stale_strays += 1;
            if st.stats.stale_strays <= 16 {
                self.log(&format!("umem: UMEM_LAZY_UNBIND stray-write detector: {s:#x}+{len:#x} changed while unviewed and shown nowhere ({:.0} ms after its unview): a GPU write through a stale binding?", v.made.elapsed().as_secs_f64() * 1e3));
            }
        }
    }

    /// `UMEM_LAZY_UNBIND`: unbinds the stale ranges older than the window (`UMEM_LAZY_UNBIND_MS`):
    /// an unview is undone on the GPU within that bound, unless a bind of the range replaced it first.
    pub(crate) fn expire_stale(&self, st: &mut State) {
        let window = crate::binds::lazy_unbind_window();
        let now = std::time::Instant::now();
        while let Some(&(t, s)) = st.stale_age.front() {
            if now.duration_since(t) < window { break; }
            st.stale_age.pop_front();
            // Gone (replaced, unbound) or made again since (then a younger queue entry stands for it).
            if st.stale.get(&s).is_some_and(|v| v.made == t) {
                self.retire_stale(st, s);
            }
        }
    }

    /// One piece (<= max_bo): suballocate from a chunk, or a dedicated BO if big.
    unsafe fn alloc_piece(&self, st: &mut State, kind: Kind, len: u64) -> Result<(u32, u64)> {
        let align = self.sparse_align.max(if len >= 64 * KIB { 64 * KIB } else { PAGE });
        let chunk_size = self.cfg.chunk_size.min(self.max_bo);
        if len <= chunk_size / 2 {
            for &id in &st.by_kind[kind.index()] {
                let c = st.chunks.get_mut(&id).unwrap();
                if c.dedicated { continue; }
                if let Some(off) = c.free.alloc(len, align) { return Ok((id, off)); }
            }
            let size = chunk_size;
            if !self.can_grow(kind, size) { return Err(Error::OutOfMemory(kind)); }
            let id = self.new_chunk(st, kind, size, false)?;
            let off = st.chunks.get_mut(&id).unwrap().free.alloc(len, align).unwrap();
            Ok((id, off))
        } else {
            if !self.can_grow(kind, len) { return Err(Error::OutOfMemory(kind)); }
            let id = self.new_chunk(st, kind, len, true)?;
            st.chunks.get_mut(&id).unwrap().free.alloc(len, PAGE).unwrap();
            Ok((id, 0))
        }
    }

    unsafe fn free_piece(&self, st: &mut State, id: u32, off: u64, len: u64) {
        self.unbind_stale(st, id, off, off + len);
        let c = st.chunks.get_mut(&id).unwrap();
        c.free.free(off, len);
        let empty = c.free.free_bytes() == c.size;
        let dedicated = c.dedicated;
        let kind = c.kind;
        if empty {
            let others = st.by_kind[kind.index()].iter().filter(|&&x| x != id).count();
            if dedicated || others > 0 { self.destroy_chunk(st, id); }
        }
    }

    unsafe fn alloc_extents(&self, st: &mut State, kind: Kind, len: u64) -> Result<Vec<ExtentState>> {
        let mut out: Vec<ExtentState> = Vec::new();
        let mut off = 0;
        while off < len {
            let n = (len - off).min(self.max_bo);
            match self.alloc_piece(st, kind, n) {
                Ok((chunk, chunk_off)) => out.push(ExtentState { block_off: off, len: n, chunk, chunk_off }),
                Err(e) => {
                    for x in out { self.used[kind.index()].fetch_sub(x.len, Relaxed); self.free_piece(st, x.chunk, x.chunk_off, x.len); }
                    return Err(e);
                }
            }
            self.used[kind.index()].fetch_add(n, Relaxed);
            off += n;
        }
        Ok(out)
    }

    /// Window (sparse buffer) covering a title address, created on first use.
    fn window(&self, st: &mut State, idx: u64) -> Result<Window> {
        if let Some(w) = st.windows.get(&idx) { return Ok(*w); }
        use vk::BufferUsageFlags as U;
        let usage = U::TRANSFER_SRC | U::TRANSFER_DST | U::SHADER_DEVICE_ADDRESS | U::STORAGE_BUFFER
            | U::UNIFORM_BUFFER | U::VERTEX_BUFFER | U::INDEX_BUFFER | U::INDIRECT_BUFFER;
        let base_flags = vk::BufferCreateFlags::SPARSE_BINDING | vk::BufferCreateFlags::SPARSE_RESIDENCY;
        let buffer = unsafe {
            if self.use_capture_replay {
                let want = BIAS_REQUEST.wrapping_add(idx << WIN_SHIFT);
                let mut cap = vk::BufferOpaqueCaptureAddressCreateInfo::default().opaque_capture_address(want);
                self.device.create_buffer(
                    &vk::BufferCreateInfo::default().size(WIN_SIZE)
                        .flags(base_flags | vk::BufferCreateFlags::DEVICE_ADDRESS_CAPTURE_REPLAY)
                        .usage(usage)
                        .push_next(&mut cap),
                    None,
                )
            } else {
                Err(vk::Result::ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS)
            }
            .or_else(|_| {
                // NVIDIA rejects invented opaqueCaptureAddress values: allocate window VA naturally.
                self.device.create_buffer(&vk::BufferCreateInfo::default().size(WIN_SIZE).flags(base_flags).usage(usage), None)
            })?
        };
        let da = unsafe { self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer)) };
        if self.use_capture_replay {
            // RADV adds a constant (its PRT bit) to sparse addresses; it must be the same for all windows.
            let bias = da.wrapping_sub(idx << WIN_SHIFT);
            let old = self.device_bias.swap(bias, std::sync::atomic::Ordering::Relaxed);
            if old != 0 && old != bias { return Err(Error::Setup("sparse windows got inconsistent device biases".into())); }
        } else if idx == 0 {
            self.device_bias.store(da, std::sync::atomic::Ordering::Relaxed);
        }
        let w = Window { buffer, da };
        st.windows.insert(idx, w);
        Ok(w)
    }

    /// Enter a mapping into the lookup (and queue its bind).
    fn insert_mapping(&self, st: &mut State, start: usize, len: u64, block: u64, chunk: u32, chunk_off: u64, bind: bool, cpu: bool) -> Result<()> {
        let _t = crate::span!("book insert_mapping");
        let mut recs = Vec::new();
        let host_only = st.in_host(start, len);
        // The run goes on into the mapping that follows if it is the chunk's next bytes (a run is always committed
        // memory in one chunk: `memory_of`; `locate_span` looks further only for a view longer than it).
        let run = len + st.maps.get(&(start + len as usize)).filter(|n| n.chunk == chunk && n.chunk_off == chunk_off + len).map_or(0, |n| n.run);
        if !host_only {
            let (mut s, e) = (start as u64, start as u64 + len);
            while s < e {
                let idx = s >> WIN_SHIFT;
                let hi = e.min((idx + 1) << WIN_SHIFT);
                let w = self.window(st, idx)?;
                // (A mapping across a window boundary gives its second record the mapping's run, an
                // overestimate by the first record's length; `locate_span` cuts at the window's end.)
                let c = &st.chunks[&chunk];
                let off = chunk_off + (s - start as u64);
                let mem_raw = vk::Handle::as_raw(c.memory);
                let backing_da = if mem_raw == 0 { 0 } else { c.device_address + off };
                let _l = crate::span!("book lookup insert");
                let rec = self.lookup.insert(RecordData { start: s, len: hi - s, buffer: vk::Handle::as_raw(w.buffer),
                    buffer_offset: s - (idx << WIN_SHIFT), device_base: w.da, run, backing: backing_da,
                    memory: mem_raw, memory_off: off, memory_size: c.size, kind: c.kind.index() as u64 }).map_err(Error::Invalid)?;
                recs.push((rec, s, hi - s));
                s = hi;
            }
        }
        crate::timeline::mapped(start as u64, len);
        if bind && !host_only {
            let mem = st.chunks[&chunk].memory;
            if mem != vk::DeviceMemory::null() {
                let _q = crate::span!("book queue_bind");
                self.queue_bind(st, start, len, mem, chunk_off)?;
            }
        }
        st.maps.insert(start, Mapping { len, block, recs, chunk, chunk_off, run, cpu });
        st.stats.maps_entered += 1;
        self.set_runs_before(st, start);
        st.blocks.get_mut(&block).unwrap().mappings.insert(start);
        self.check_reach(st, start, len);
        Ok(())
    }

    /// Remove every mapping part inside [s, e) from the bookkeeping. Returns
    /// the removed pieces, each with whether it is mapped for the CPU (those are replaced by
    /// reservations in the kernel; a GPU-only piece has nothing mapped to replace).
    fn carve(&self, st: &mut State, s: usize, e: usize, unbind: bool) -> Result<Vec<(usize, u64, bool)>> {
        let _t = crate::span!("book carve");
        let hits: Vec<usize> = st.maps.range(..e).rev()
            .take_while(|(&ms, m)| ms + m.len as usize > s).map(|(&ms, _)| ms).collect();
        let mut removed = Vec::new();
        for ms in hits {
            let m = st.maps.remove(&ms).unwrap();
            { let _l = crate::span!("book lookup remove"); for &(r, rs, rl) in &m.recs { self.lookup.remove(r, rs, rl); } }
            st.blocks.get_mut(&m.block).unwrap().mappings.remove(&ms);
            let me = ms + m.len as usize;
            removed.push((ms.max(s), (me.min(e) - ms.max(s)) as u64, m.cpu));
            crate::timeline::unmapped(ms.max(s) as u64, (me.min(e) - ms.max(s)) as u64);
            if unbind && st.chunks.get(&m.chunk).is_some_and(|c| c.memory != vk::DeviceMemory::null()) {
                let (from, to) = (ms.max(s), me.min(e));
                if st.lazy_now {
                    // Left bound on the GPU (`UMEM_LAZY_UNBIND`): unbound when its window ends, before its
                    // chunk range is freed, or replaced by a bind. The CPU view is still mapped here (the
                    // caller unmaps it after the carve): a sampled range's bytes are hashed now.
                    st.stale_count += 1;
                    // (A GPU-only piece has no CPU view to hash: never sampled.)
                    let sample = (m.cpu && st.stale_count % STALE_SAMPLE == 0).then(|| unsafe { content_hash(from as *const u8, to - from) });
                    let made = std::time::Instant::now();
                    st.stale.insert(from, Stale { end: to, chunk: m.chunk, chunk_off: m.chunk_off + (from - ms) as u64, made, sample });
                    st.stale_age.push_back((made, from));
                    st.stats.unbinds_left += 1;
                } else {
                    let _q = crate::span!("book queue_bind");
                    self.queue_bind(st, from, (to - from) as u64, vk::DeviceMemory::null(), 0)?;
                }
            }
            if ms < s {
                self.insert_mapping(st, ms, (s - ms) as u64, m.block, m.chunk, m.chunk_off, false, m.cpu)?;
            }
            if me > e {
                self.insert_mapping(st, e, (me - e) as u64, m.block, m.chunk, m.chunk_off + (e - ms) as u64, false, m.cpu)?;
            }
        }
        // The mappings before `s` ran into what is gone.
        self.set_runs_before(st, s);
        Ok(removed)
    }

    /// Brings the `run` of the mappings that end at `at` (and of those that run into them) up to
    /// date after the mappings from `at` on changed. Walks back while the runs change: a pool
    /// filled 64 KiB view by view in rising order rewrites every earlier view of its chunk each
    /// time (quadratic in views per chunk; counted in `Stats::run_updates`).
    fn set_runs_before(&self, st: &mut State, at: usize) {
        let _t = crate::span!("book set_runs_before");
        // Per chunk. Runs across chunks made this walk go back over whole title regions:
        // 154M rewrites for 487k mappings in vk53. `locate_span` looks across chunks only for a view longer than
        // its run (`locate_span`).
        let mut next = st.maps.get(&at).map(|m| (m.chunk, m.chunk_off, m.run));
        let mut at = at;
        loop {
            let Some((&ms, m)) = st.maps.range(..at).next_back() else { return };
            if ms + m.len as usize != at {
                return;
            }
            let run = m.len + match next { Some((c, off, r)) if c == m.chunk && off == m.chunk_off + m.len => r, _ => 0 };
            if run == m.run {
                return;
            }
            let m = st.maps.get_mut(&ms).unwrap();
            m.run = run;
            for &(r, _, _) in &m.recs {
                self.lookup.set_run(r, run);
            }
            next = Some((m.chunk, m.chunk_off, run));
            st.stats.run_updates += 1;
            at = ms;
        }
    }

    fn check_range(addr: usize, len: u64) -> Result<()> {
        if addr as u64 % PAGE != 0 || len % PAGE != 0 || len == 0 { return Err(Error::Invalid("address and length must be 4 KiB aligned, length > 0")); }
        if addr as u64 + len > ADDR_LIMIT { return Err(Error::Invalid("address above 2^48")); }
        Ok(())
    }

    /// `[start, start + len)` is the caller's own address space, never a title address: victory-hle's
    /// pool window (umem.rs `reserve_window`, above 2^41 on purpose), through which our HLE writers
    /// (DirectStorage ...) reach pool pages. No shader reaches it, so the title window need not hold
    /// it, and a mapping there past the window's end is no rule-32 error. Mappings at any other address
    /// past the end still are. Ranges only grow (the window is never given back).
    pub fn host_range(&self, start: usize, len: u64) {
        self.lock_state().add_host(start, len);
    }

    /// A mapping at or past the title window's end (`TITLE_ADDRESS_BITS`) that is not the caller's own
    /// range (`host_range`): shaders reach nothing there (an address past the window gets their null
    /// view). Rule 32: loud. (The bind itself goes to another window, so buffer views and copies of it
    /// still work.)
    fn check_reach(&self, st: &State, start: usize, len: u64) {
        if start as u64 + len > 1 << TITLE_ADDRESS_BITS && !st.in_host(start, len) {
            crate::loud::fail("mapping past the end of the title window (shaders read 0 there)", || format!("umem: {start:#x}+{len:#x}, the window ends at {:#x}", 1u64 << TITLE_ADDRESS_BITS));
        }
    }

    /// The title window: the sparse buffer that holds every title address below `1 <<
    /// TITLE_ADDRESS_BITS` from byte 0 on, and its device address (`bias + 0`). Made at the first call
    /// (None when it cannot be made). The window never moves, so views
    /// of it are written once (vkback's views over title memory).
    pub fn title_window(&self) -> Option<(vk::Buffer, u64)> {
        let mut st = self.lock_state();
        match self.window(&mut st, 0) {
            Ok(w) => Some((w.buffer, w.da)),
            Err(e) => {
                self.log(&format!("umem: ERROR the title window was not made: {e}"));
                None
            }
        }
    }

    /// Translate a CPU address inside a block or view to where the GPU sees
    /// it: (buffer, offset in buffer, device address). Lock-free.
    #[inline]
    pub fn gpu_address_of(&self, cpu: usize) -> Option<(vk::Buffer, u64, u64)> {
        self.locate(cpu).map(|l| (l.buffer, l.offset, l.device_address))
    }

    /// The memory kinds that back `[cpu, cpu + len)` where umem maps it (none: not umem memory).
    /// Lock-free, from the lookup's records, skipping empty spans of the tree (it took the state lock before,
    /// which title threads hold while they map: the renderer waited there for every texture's provider call and
    /// every `cpu_read_ok`; streaming.md, s1). A mapping being replaced meanwhile reads as not mapped, as in `locate`.
    pub fn kinds_in(&self, cpu: usize, len: u64) -> Vec<Kind> {
        let end = (cpu as u64).saturating_add(len.max(1));
        let mut at = cpu as u64;
        let mut out = vec![];
        while at < end {
            match self.lookup.get_or_gap(at) {
                Ok(d) => {
                    let k = Kind::ALL[d.kind as usize];
                    if !out.contains(&k) {
                        out.push(k);
                    }
                    at = d.start + d.len;
                }
                Err(next) => at = next,
            }
        }
        out
    }

    /// The device memory behind CPU address `cpu` (for an image bound in place over title memory):
    /// (memory, offset in it, bytes that follow in the same mapping and chunk, memory type index).
    /// Lock-free from the lookup's record (the state lock and a walk of the following mappings before: 98 µs a
    /// call while textures stream in, most of it waiting for the lock; streaming.md, s1). The bytes that follow
    /// are the record's run (mappings that continue in the same chunk), cut at the chunk's end.
    pub fn memory_of(&self, cpu: usize) -> Option<(vk::DeviceMemory, u64, u64, u32)> {
        let mut d = self.lookup.get(cpu as u64)?;
        if d.memory == 0 {
            let _ = self.ensure_materialized_at(cpu);
            d = self.lookup.get(cpu as u64)?;
            if d.memory == 0 { return None; }
        }
        let delta = cpu as u64 - d.start;
        let off = d.memory_off + delta;
        if off >= d.memory_size {
            return None;
        }
        let ty = self.types[d.kind as usize]?;
        Some((<vk::DeviceMemory as vk::Handle>::from_raw(d.memory), off, (d.run - delta).min(d.memory_size - off), ty))
    }

    /// The checked entry point for CPU reads of title memory by our own code (HLE, vkback):
    /// false when part of the range is VRAM or write-combined GTT, which the CPU reads at
    /// 0.02-0.16 GB/s. Such reads are counted per caller ([`slow_read`]); the caller should not
    /// read (or read only what it must, from RAM staging).
    pub fn cpu_read_ok(&self, cpu: usize, len: u64, caller: &'static str) -> bool {
        let slow = self.kinds_in(cpu, len).iter().any(|k| matches!(k, Kind::Vram | Kind::GttWriteCombined));
        if slow {
            slow_read(caller, len);
        }
        !slow
    }

    /// Bytes from `cpu` on that are one GPU range over committed memory in `locate`'s buffer: the mappings that follow
    /// in the same buffer object at the following offsets (the record's `run`, kept by `set_runs_before`). Sparse
    /// mode can reach further (`locate_span` with a length). `locate`'s `remaining` ends at the first
    /// mapping's end (pool views are 64 KiB mappings). Lock-free: it ran per buffer view write on the renderer
    /// thread, and through the state lock and the mapping tree it cost 8.5 % of that thread (perf-2 p16).
    #[inline]
    pub fn span_of(&self, cpu: usize) -> Option<u64> {
        let d = self.lookup.get(cpu as u64)?;
        Some(d.run - (cpu as u64 - d.start))
    }

    /// `locate`, with `remaining` reaching as far as `span_of` when `len` goes past the first mapping:
    /// one lookup for both.
    #[inline]
    pub fn locate_span(&self, cpu: usize, len: u64) -> Option<GpuLocation> {
        let mut d = self.lookup.get(cpu as u64)?;
        if d.memory == 0 {
            let _ = self.ensure_materialized_at(cpu);
            d = self.lookup.get(cpu as u64)?;
            if d.memory == 0 { return None; }
        }
        let delta = cpu as u64 - d.start;
        let offset = d.buffer_offset + delta;
        let mut remaining = d.len - delta;
        if len > remaining {
            let run = d.run - delta;
            remaining = remaining.max(if len > run { self.committed_from(cpu, len) } else { run });
        }
        Some(GpuLocation { buffer: <vk::Buffer as vk::Handle>::from_raw(d.buffer), offset, device_address: d.device_base + offset, remaining })
    }

    /// Sparse-window mode, for a view longer than its run: the committed bytes from `cpu` on, looked at up to `len`, in
    /// mappings that follow in title address whatever chunk backs them (each is bound at its own place in the window),
    /// cut at the window's end. A hole (an uncommitted page) ends it: what an unbound sparse page reads is not defined
    /// without residencyNonResidentStrict (spans review #14). Only views longer than one chunk's run come here.
    ///
    /// Lock-free, hopping run by run through the lookup (each record's `run` reaches the end of its chunk's run, the
    /// next record starts where that ends or there is a hole). It walked the mapping tree 64 KiB mapping by mapping
    /// under the state lock before: 5.4 % of the renderer thread in the world (perf5 f1, whole-buffer views over
    /// pools), and the lock is the one title threads map under. A record read while its mapping is replaced reads as
    /// a hole, as `locate` and `span_of` do.
    fn committed_from(&self, cpu: usize, len: u64) -> u64 {
        let cpu = cpu as u64;
        let win = WIN_SIZE - (cpu & (WIN_SIZE - 1));
        let want = len.min(win);
        let materialize = want <= 128 * MIB;
        let Some(d) = self.lookup.get(cpu) else { return 0 };
        let mut end = d.start + d.run;
        while end - cpu < want {
            match self.lookup.get(end) {
                Some(n) if n.start == end => {
                    if materialize && n.memory == 0 {
                        let _ = self.ensure_materialized_at(end as usize);
                    }
                    end = n.start + n.run;
                }
                _ => break,
            }
        }
        (end - cpu).min(win)
    }

    /// Where the bytes at `cpu` live: (backing address, bytes left in the mapping). The backing address is the
    /// device address of the page in its buffer object (chunk), so two views of the same pages (a texture's own view
    /// and the pool window DirectStorage writes through) give the same value. `locate`'s device address
    /// does not: it is the view's place in the window (bias + title address), one per view.
    /// Lock-free, from the lookup's record (as `locate`). It took the state lock before, which title threads map under:
    /// 539 ms per 5 s of the renderer thread, mostly off the CPU, while textures stream in (streaming.md, b2), since
    /// `title_written` asks per 64 KiB page. Bytes left: to the end of the record (a mapping's part in one window),
    /// at most the mapping's; a record read while its mapping is replaced reads as not mapped.
    pub fn backing_of(&self, cpu: usize) -> Option<(u64, u64)> {
        let mut d = self.lookup.get(cpu as u64)?;
        if d.memory == 0 {
            let _ = self.ensure_materialized_at(cpu);
            d = self.lookup.get(cpu as u64)?;
            if d.memory == 0 { return None; }
        }
        let delta = cpu as u64 - d.start;
        Some((d.backing + delta, d.len - delta))
    }

    /// Like `gpu_address_of`, plus how many bytes remain in the mapping.
    #[inline]
    pub fn locate(&self, cpu: usize) -> Option<GpuLocation> {
        let mut d = self.lookup.get(cpu as u64)?;
        if d.memory == 0 {
            let _ = self.ensure_materialized_at(cpu);
            d = self.lookup.get(cpu as u64)?;
            if d.memory == 0 { return None; }
        }
        let delta = cpu as u64 - d.start;
        let offset = d.buffer_offset + delta;
        Some(GpuLocation { buffer: <vk::Buffer as vk::Handle>::from_raw(d.buffer), offset,
            device_address: d.device_base + offset, remaining: d.len - delta })
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        lazy::unregister(self);
        unsafe {
            let mut st = crate::lockwait::lock(&self.state).unwrap();
            for (&s, m) in st.maps.iter() { os::map_none(s, m.len); }
            // Queued binds name the windows and chunks: they run (or are dropped) before those go.
            st.pending.clear(); st.pending_ranges.clear(); self.drop_unsent(); self.set_reader_timeline(vk::Semaphore::null());
            self.device.device_wait_idle().ok();
            let ids: Vec<u32> = st.chunks.keys().copied().collect();
            for id in ids { self.destroy_chunk(&mut st, id); }
            self.device.device_wait_idle().ok();
            self.reap_all(&mut st);
            for (_, w) in st.windows.drain() { self.device.destroy_buffer(w.buffer, None); }
            self.order.destroy(&self.device);
            drop(st);
            self.device.destroy_device(None);
            bindlog::detach(&self.instance);
            self.instance.destroy_instance(None);
        }
    }
}

#[cfg(test)]
mod slow_read_tests {
    #[test]
    fn warns_once_per_caller_per_five_seconds() {
        assert!(super::slow_read("test caller a", 3 << 20).is_some_and(|l| l.contains("3.0 MB by test caller a")));
        assert!(super::slow_read("test caller a", 1 << 20).is_none());
        assert!(super::slow_read("test caller b", 1 << 20).is_some());
    }
}

#[cfg(test)]
mod host_range_tests {
    #[test]
    fn host_ranges_merge_and_cover_only_what_was_declared() {
        let mut st = super::State::new();
        let w = 1usize << 41;
        st.add_host(w + 0x20000, 0x10000);
        st.add_host(w, 0x10000);
        assert!(st.in_host(w, 0x10000) && st.in_host(w + 0x20000, 0x10000));
        assert!(!st.in_host(w, 0x30000), "the gap at +0x10000 was never declared");
        st.add_host(w + 0x10000, 0x10000);
        assert_eq!(st.host.len(), 1, "touching ranges merge");
        assert!(st.in_host(w, 0x30000));
        assert!(!st.in_host(w, 0x30001) && !st.in_host(w - 0x1000, 0x2000));
    }
}

#[cfg(test)]
mod windows_gpu_tests {
    #[cfg(windows)]
    use super::*;

    /// Live RTX/Windows GPU test: verifies Memory::new(full_features), true VRAM budget,
    /// subgroup size, placeholder commit + aliased view + pool_view_gpu_only + read_backing +
    /// host_range bind skip + in-place VirtualAlloc import + GPU zero-copy round-trip.
    #[cfg(windows)]
    #[test]
    fn umem_windows_nvidia_end_to_end() {
        let cfg = Config { chunk_size: 4 * MIB, full_features: true, ..Default::default() };
        let mem = Memory::new(cfg).expect("umem::Memory::new on Windows Vulkan");
        assert!(mem.device_vram_budget().heap_size >= GIB, "real DEVICE_LOCAL VRAM heap expected, not BAR");
        let (smin, smax) = mem.subgroup_size_range();
        assert!(smin >= 16 && smax >= smin, "subgroup range ({smin}, {smax})");
        let (win_buf, win_da) = mem.title_window().expect("title_window");
        assert_ne!(win_da, 0);

        // 1. Placeholder commit + aliased view + GPU-only view + read_backing (inside title window 0, < 2^37).
        let base = reserve(Some(0x1_0000_0000), 4 * MIB)
            .or_else(|_| reserve(Some(0x2_0000_0000), 4 * MIB))
            .expect("reserve placeholder in title window");
        let blk = mem.commit(Kind::GttCached, base, 128 * KIB).expect("commit placeholder");
        let alias = base + (256 * KIB) as usize;
        mem.view(&blk, 0, 128 * KIB, alias).expect("aliased view");
        unsafe { (base as *mut u32).write_volatile(0x1357_9bdf) };
        assert_eq!(unsafe { (alias as *const u32).read_volatile() }, 0x1357_9bdf, "CPU alias sees write");

        let pool = mem.create_pool(Kind::GttCached, 8 * MIB, 4 * MIB).expect("create_pool");
        let p_cpu = base + (512 * KIB) as usize;
        let p_gpu = base + (1024 * KIB) as usize;
        mem.pool_view(pool, 0, 64 * KIB, p_cpu).expect("pool_view");
        mem.pool_view_gpu_only(pool, 0, 64 * KIB, p_gpu, None).expect("pool_view_gpu_only");
        unsafe { ((p_cpu + 64) as *mut u64).write_volatile(0xdead_beef_cafe_babe) };
        let mut raw = [0u8; 8];
        mem.read_backing(p_gpu + 64, &mut raw).expect("read_backing of GPU-only pool view");
        assert_eq!(u64::from_le_bytes(raw), 0xdead_beef_cafe_babe);

        // 2. host_range skips GPU sparse binds.
        let binds_before = mem.stats().binds_queued;
        let host_win = reserve(None, 2 * MIB).expect("reserve host_range");
        mem.host_range(host_win, 2 * MIB);
        mem.pool_view(pool, 0, 64 * KIB, host_win).expect("pool_view in host_range");
        assert_eq!(mem.stats().binds_queued, binds_before, "host_range must not queue GPU sparse binds");
        assert_eq!(unsafe { ((host_win + 64) as *const u64).read_volatile() }, 0xdead_beef_cafe_babe);

        // 3. GPU zero-copy round-trip through sparse title_window.
        assert!(mem.wait_binds(5_000_000_000));
        let loc = mem.locate(p_gpu).expect("locate p_gpu");
        assert_eq!(loc.buffer, win_buf);
        unsafe {
            let d = mem.device();
            let q = d.get_device_queue(mem.queue_family(), 0);
            let cp = d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(mem.queue_family()), None).unwrap();
            let cb = d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(cp).command_buffer_count(1)).unwrap()[0];
            d.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).unwrap();
            d.cmd_fill_buffer(cb, loc.buffer, loc.offset + 128, 16, 0x55aa_cc33);
            let mb = vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::TRANSFER_WRITE).dst_access_mask(vk::AccessFlags::HOST_READ);
            d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST, vk::DependencyFlags::empty(), &[mb], &[], &[]);
            d.end_command_buffer(cb).unwrap();
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
            mem.queue_submit(q, &[cb], None, fence).unwrap();
            d.wait_for_fences(&[fence], true, u64::MAX).unwrap();
            d.destroy_fence(fence, None);
            d.destroy_command_pool(cp, None);
        }
        assert_eq!(unsafe { ((p_cpu + 128) as *const u32).read_volatile() }, 0x55aa_cc33, "CPU sees GPU write through sparse window");

        // 4. Existing VirtualAlloc commit imported in-place.
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let va = unsafe { VirtualAlloc(std::ptr::null(), 128 * 1024, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(va, 0);
        let blk2 = mem.commit(Kind::GttCached, va, 128 * KIB).expect("commit existing VirtualAlloc");
        assert!(mem.locate(va).is_some());
        mem.decommit(&blk2).unwrap();
        mem.wait_binds(5_000_000_000);
        unsafe { VirtualFree(va as *mut _, 0, MEM_RELEASE) };

        mem.unview(host_win, 64 * KIB).unwrap();
        mem.unview(p_gpu, 64 * KIB).unwrap();
        mem.unview(p_cpu, 64 * KIB).unwrap();
        mem.destroy_pool(pool).unwrap();
        mem.decommit(&blk).unwrap();
    }
}
