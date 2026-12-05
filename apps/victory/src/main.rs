//! `victory`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod census;
mod inspect;
#[cfg(windows)]
mod nvprofile;
mod preload;
#[cfg(windows)]
mod preload_ui;
mod run;
mod shader;
mod translate;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(
    name = "victory",
    version,
    about = "Run an Xbox Series title natively on Windows"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Summarise one PE image: headers, sections, imports, TLS, build id.
    Inspect {
        file: PathBuf,
        /// List every imported function.
        #[arg(long)]
        imports: bool,
        /// List every exported function.
        #[arg(long)]
        exports: bool,
    },
    /// Aggregate the imports of every PE image under the given paths and
    /// show which ones our runtime covers. Defaults to the configured
    /// game and test-title directories.
    Census {
        paths: Vec<PathBuf>,
        /// Do not count host pass-through as covered.
        #[arg(long)]
        strict: bool,
        /// List every missing `dll!function`, most used first.
        #[arg(long)]
        missing: bool,
    },
    /// List the `dll!export` pairs an import library describes.
    LibExports {
        lib: PathBuf,
        /// List every export, not just per-DLL counts.
        #[arg(long)]
        list: bool,
    },
    /// Find shader containers in files or directories (also inside engine
    /// archives, if uncompressed) and report their layout.
    ShaderInfo {
        paths: Vec<PathBuf>,
        /// Print one line per container found.
        #[arg(long)]
        verbose: bool,
        /// Also list the decoded native instructions (implies --verbose).
        #[arg(long)]
        disasm: bool,
    },
    /// Run every shader found (containers, SGD5 files) through the
    /// translator and report what it cannot handle yet.
    Translate {
        paths: Vec<PathBuf>,
        /// Check emitted DXIL with dxil.dll's validator (`VICTORY_DXIL`,
        /// else the newest Windows SDK's).
        #[arg(long)]
        validate: bool,
        /// Also create a host D3D12 pipeline for each emitted shader.
        #[arg(long)]
        pipelines: bool,
        /// Print one line per program and outcome.
        #[arg(long)]
        list: bool,
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<usize>,
        /// Warm the run's shader cache: a file of shader hashes (the 16
        /// hex digits a run's log names a shader by, anywhere in a line);
        /// the containers with those hashes are translated into the
        /// cache and nothing else is done.
        #[arg(long)]
        warm: Option<PathBuf>,
    },
    /// Translate every shader found (as `translate` finds them) into the
    /// shader cache, so that no run has to: a few minutes, once per version
    /// of the translator. Translations an earlier build of the same version
    /// cached are made again, and those that came out different counted.
    Shaders {
        paths: Vec<PathBuf>,
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<usize>,
        /// Also write every shader that does not translate to this file,
        /// one line each: hash, where it was found, why.
        #[arg(long)]
        list: Option<PathBuf>,
    },
    /// Precompile shaders into the Vulkan SQLite shader store with a progress window.
    Preload {
        /// Optional title folder to scan and seed containers from before warming.
        path: Option<PathBuf>,
        /// Worker threads for DXIL/SPIR-V translation.
        #[arg(long)]
        jobs: Option<usize>,
        /// Run headlessly in the console without spawning the Win32 progress window.
        #[arg(long)]
        no_ui: bool,
    },
    /// Prepare, map and bind a title executable; with --execute, run it.
    Run {
        exe: PathBuf,
        /// What unimplemented imports do when called.
        #[arg(long, value_enum, default_value_t = Unimplemented::Trap)]
        unimplemented: Unimplemented,
        /// Disable host pass-through (everything must be implemented by us).
        #[arg(long)]
        strict: bool,
        /// Actually start the title. Without it, stop after binding.
        #[arg(long)]
        execute: bool,
        /// The console model the title sees (device type, memory).
        #[arg(long, value_enum, default_value_t = Console::SeriesX)]
        console: Console,
        /// Software ray-tracing BVH builder and ray traversal (overrides VICTORY_MENU_RT).
        #[arg(long, value_enum)]
        rt: Option<RtMode>,
        /// Precompile shaders with a progress window before starting the title.
        #[arg(long)]
        preload: bool,
        /// Arguments for the title, after `--` (it reads the whole command
        /// line; a title that relaunches itself passes some).
        #[arg(last = true)]
        title_args: Vec<String>,
    },
    /// Show the resolved configuration and check it.
    Config,
    /// Delete cached translated shaders and compiled pipeline caches.
    ClearShaders,
    /// List active XInput/HID gamepads and monitor raw generic HID buttons/axes.
    #[cfg(windows)]
    Pads {
        /// How long to monitor generic HID pads, in seconds.
        #[arg(long, default_value_t = 60)]
        seconds: u64,
    },
    /// Configure an NVIDIA driver shader-heap profile (`0x001ABC0F`) via NVAPI DRS.
    #[cfg(windows)]
    NvProfile {
        /// The shader heap size in MiB: 1024 or 2048.
        #[arg(long, default_value_t = 2048)]
        mb: u32,
        /// Delete the profile created by this tool instead.
        #[arg(long, conflicts_with = "status")]
        remove: bool,
        /// Only show what the driver applies now (no administrator needed).
        #[arg(long)]
        status: bool,
        /// Additional exe names to apply the setting to.
        #[arg(long = "exe", value_name = "NAME")]
        exes: Vec<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Unimplemented {
    Trap,
    Zero,
}

#[derive(Clone, Copy, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
}

#[derive(Clone, Copy, ValueEnum)]
enum RtMode {
    On,
    Off,
}

#[cfg(windows)]
#[unsafe(no_mangle)]
#[used]
#[allow(non_upper_case_globals)]
pub static D3D12SDKVersion: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(614);

#[cfg(windows)]
#[repr(transparent)]
pub struct SdkPath(*const std::ffi::c_char);
#[cfg(windows)]
unsafe impl Sync for SdkPath {}

#[cfg(windows)]
#[unsafe(no_mangle)]
#[used]
#[allow(non_upper_case_globals)]
pub static D3D12SDKPath: SdkPath = SdkPath(c".\\D3D12\\".as_ptr());

fn agility_version(dll: &[u8]) -> Option<u32> {
    let sig = 0xFEEF_04BD_u32.to_le_bytes();
    let at = dll.windows(4).position(|w| w == sig)?;
    let most = u32::from_le_bytes(dll.get(at + 8..at + 12)?.try_into().ok()?);
    let (major, minor) = (most >> 16, most & 0xffff);
    (major == 1 && minor >= 600).then_some(minor)
}

#[cfg(windows)]
fn match_d3d12_core() {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(core) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("D3D12").join("D3D12Core.dll"))) else {
        return;
    };
    if let Ok(bytes) = std::fs::read(&core)
        && let Some(v) = agility_version(&bytes)
    {
        D3D12SDKVersion.store(v, Relaxed);
    }
}

fn main() -> Result<()> {
    #[cfg(windows)]
    match_d3d12_core();
    victory_core::logging::init("info");
    #[cfg(windows)]
    victory_hle::modules::lifecycle::wait_for_previous();
    victory_gpu::settings_file::load_startup_env();
    victory_core::i18n::initialize(None);
    if std::env::var_os("VICTORY_CLEAR_SHADERS").is_some_and(|v| v == "1") {
        // SAFETY: startup main thread before spawning workers.
        unsafe { std::env::remove_var("VICTORY_CLEAR_SHADERS") };
        if let Ok(cfg) = victory_core::Config::load()
            && let Ok(freed) = run::clear_all_shader_caches(&cfg.cache_dir)
        {
            println!("cleared shader & pipeline caches ({:.1} MB freed)", freed as f64 / 1e6);
        }
    }
    // The audio recorder `run` starts for `VICTORY_AUDIO_CAPTURE`.
    #[cfg(all(windows, feature = "diagnostics"))]
    if victory_hle::modules::audio::capture::child() {
        return Ok(());
    }
    let cli = Cli::parse();
    match cli.command {
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::Census {
            paths,
            strict,
            missing,
        } => census::run(paths, strict, missing),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Translate {
            paths,
            validate,
            pipelines,
            list,
            jobs,
            warm,
        } => {
            // As vkback's host (the run's PE side translates with these too).
            victory_shader::emit::set_vkback_host();
            if let Some(file) = warm {
                return translate::warm(paths, &file, jobs);
            }
            translate::run(paths, validate, pipelines, list, jobs)
        }
        Command::Shaders { paths, jobs, list } => translate::precompile(paths, jobs, list),
        Command::Preload { path, jobs, no_ui } => preload::run(path, jobs, no_ui),
        Command::Run {
            exe,
            unimplemented,
            strict,
            execute,
            mut console,
            rt,
            preload,
            title_args,
        } => {
            if preload {
                // SAFETY: startup main thread before spawning workers.
                unsafe { std::env::set_var("VICTORY_PRELOAD_SHADERS", "1") };
            }
            if let Some(mode) = rt {
                let val = match mode {
                    RtMode::On => "on",
                    RtMode::Off => "off",
                };
                // SAFETY: startup main thread before spawning workers.
                unsafe {
                    std::env::set_var("VICTORY_MENU_RT", val);
                    std::env::remove_var("VKB_RT_OFF");
                    std::env::remove_var("VICTORY_BVH_MISS");
                    std::env::remove_var("VICTORY_BVH_BUILDER");
                }
                victory_gpu::settings_file::translate_menu_rt();
            }
            let cli_console = std::env::args_os().any(|a| {
                let s = a.to_string_lossy();
                s == "--console" || s.starts_with("--console=")
            });
            if !cli_console && victory_gpu::settings_file::saved_console().as_deref() == Some("series-s") {
                console = Console::SeriesS;
            }
            victory_hle::runtime::set_title_args(title_args);
            run::run(&exe, unimplemented, strict, execute, console)
        }
        Command::Config => show_config(),
        Command::ClearShaders => {
            let cfg = victory_core::Config::load()?;
            let freed = run::clear_all_shader_caches(&cfg.cache_dir)?;
            println!("cleared shader & pipeline caches ({:.1} MB freed)", freed as f64 / 1e6);
            Ok(())
        }
        #[cfg(windows)]
        Command::Pads { seconds } => {
            victory_hle::modules::gameinput::monitor_pads(seconds);
            Ok(())
        }
        #[cfg(windows)]
        Command::NvProfile {
            mb,
            remove,
            status,
            exes,
        } => {
            let own = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            let exes = nvprofile::exe_names(own.as_deref(), &exes);
            if remove {
                nvprofile::remove()
            } else if status {
                nvprofile::status(&exes)
            } else {
                nvprofile::install(mb, &exes)
            }
        }
    }
}

fn show_config() -> Result<()> {
    let cfg = victory_core::Config::load()?;
    let status = |p: &Option<PathBuf>| match p {
        Some(p) if p.exists() => format!("{}", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    };
    println!(
        "config file : {}",
        cfg.source
            .as_ref()
            .map_or("(none)".into(), |p| p.display().to_string())
    );
    println!("game_dir    : {}", status(&cfg.game_dir));
    println!("cache_dir   : {}", cfg.cache_dir.display());
    println!("data_dir    : {}", cfg.data_dir.display());
    for t in &cfg.test_titles {
        println!("test_title  : {}", status(&Some(t.clone())));
    }
    for p in cfg
        .game_dir
        .iter()
        .chain(&cfg.test_titles)
        .chain([&cfg.cache_dir, &cfg.data_dir])
    {
        if let Err(e) = victory_core::ensure_outside_repo(p) {
            println!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod agility_tests {
    #[test]
    fn parses_vs_fixedfileinfo_agility_version() {
        let mut blob = vec![0u8; 64];
        blob[12..16].copy_from_slice(&0xFEEF_04BD_u32.to_le_bytes());
        let ver = (1u32 << 16) | 614;
        blob[20..24].copy_from_slice(&ver.to_le_bytes());
        assert_eq!(super::agility_version(&blob), Some(614));
        assert_eq!(super::agility_version(&[0; 12]), None);
    }
}

/// Paths given on the command line, or the configured game + test titles.
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    if !paths.is_empty() {
        return Ok(paths);
    }
    let cfg = victory_core::Config::load()?;
    let all: Vec<PathBuf> = cfg.game_dir.into_iter().chain(cfg.test_titles).collect();
    anyhow::ensure!(
        !all.is_empty(),
        "no paths given and none configured (see victory.example.toml)"
    );
    Ok(all)
}
