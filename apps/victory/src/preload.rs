//! Shader precompilation driver for VKtory's SQLite shader store (`vk-store.exe`).
//!
//! When invoked with `--ui` (default on Windows), spawns a headless `--no-ui` worker
//! inside [`crate::preload_ui::run`] so the user sees a native progress window with
//! ETA, **Play Now**, and **Quit**.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use victory_shader::{Container, FourCC, HwStage, native_programs};

/// Extensions that never hold console DXBC/SGD5 shader containers.
fn may_hold_shaders(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    !matches!(
        ext.as_deref(),
        Some(
            "bik" | "bk2" | "mp4" | "webm" | "wav" | "xma" | "ogg" | "flac"
                | "png" | "jpg" | "jpeg" | "dds" | "tga" | "bmp"
                | "txt" | "xml" | "json" | "log" | "ini" | "toml" | "md"
                | "pdb" | "lib" | "zip" | "7z"
        )
    )
}

fn bin_candidates(name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = std::env::var_os("VKTORY_BIN").filter(|v| !v.is_empty()) {
        out.push(PathBuf::from(dir).join(name));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        out.push(dir.join(name));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        let base = PathBuf::from(local).join("victory");
        out.push(base.join("bin").join(name));
        out.push(base.join("vkback").join(name));
    }
    out
}

fn find_tool(env_var: Option<&str>, name: &str) -> Result<PathBuf> {
    if let Some(var) = env_var
        && let Some(p) = std::env::var_os(var).filter(|v| !v.is_empty())
    {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
    }
    for cand in bin_candidates(name) {
        if cand.is_file() {
            return Ok(cand);
        }
    }
    anyhow::bail!("missing {name} (run tools/build.ps1 first)")
}

fn stage_label(stage: HwStage) -> Option<&'static str> {
    match stage {
        HwStage::Vs => Some("vertex"),
        HwStage::Ps => Some("pixel"),
        HwStage::Cs => Some("compute"),
        HwStage::Ms => Some("mesh"),
        HwStage::Ls | HwStage::Hs | HwStage::Es | HwStage::Gs => None,
    }
}

fn detect_stage(container_bytes: &[u8]) -> Option<&'static str> {
    let c = Container::parse(container_bytes).ok()?;
    let part = c.part(FourCC::DXIL).or_else(|| c.part(FourCC::ACCC))?;
    let progs = native_programs(part.data).ok()?;
    progs.iter().find_map(|p| stage_label(p.stage))
}

fn seed_folder_into_store(folder: &Path, vk_store: &Path) -> Result<()> {
    let candidates: Vec<PathBuf> = walkdir::WalkDir::new(folder)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && may_hold_shaders(e.path()))
        .map(|e| e.into_path())
        .collect();
    let total = candidates.len();
    println!("vk-store progress step=1 done=0 total={total}");
    let _ = std::io::stdout().flush();

    let staging = tempfile::tempdir().context("create shader seed staging dir")?;
    let cdir = staging.path().join("containers");
    std::fs::create_dir_all(&cdir)?;

    let mut seen: HashSet<[u8; 16]> = HashSet::new();
    let mut written = 0usize;
    for (idx, path) in candidates.iter().enumerate() {
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len > 0 && len <= crate::shader::MAX_FILE
            && let Ok(data) = std::fs::read(path)
        {
            for src in crate::shader::sources(&data) {
                let Some(bytes) = src.bytes() else { continue };
                let Some(stage) = detect_stage(&bytes) else { continue };
                let hash16: [u8; 16] = blake3::hash(&bytes).as_bytes()[..16].try_into().unwrap();
                if seen.insert(hash16) {
                    let hex: String = hash16.iter().map(|b| format!("{b:02x}")).collect();
                    if std::fs::write(cdir.join(format!("{stage}-{hex}.bin")), &*bytes).is_ok() {
                        written += 1;
                    }
                }
            }
        }
        let done = idx + 1;
        if done % 10 == 0 || done == total {
            println!("vk-store progress step=1 done={done} total={total}");
            let _ = std::io::stdout().flush();
        }
    }

    if written > 0 {
        let status = Command::new(vk_store)
            .arg("seed")
            .arg("--wanted")
            .arg(staging.path())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .context("spawn vk-store seed")?;
        if !status.success() {
            anyhow::bail!("vk-store seed exited with {status}");
        }
    }
    Ok(())
}

pub fn run(folder: Option<PathBuf>, jobs: Option<usize>, no_ui: bool) -> Result<()> {
    #[cfg(windows)]
    if !no_ui {
        let exe = std::env::current_exe().context("locate victory.exe")?;
        let outcome = crate::preload_ui::run(&exe, folder.as_deref(), jobs);
        match outcome {
            crate::preload_ui::Outcome::Finished(res) => {
                let st = res.context("spawn shader preload worker")?;
                if !st.success() {
                    anyhow::bail!("shader preload exited with {st}");
                }
            }
            crate::preload_ui::Outcome::PlayNow | crate::preload_ui::Outcome::Quit => {}
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    let _ = no_ui;

    let vk_store = find_tool(None, &format!("vk-store{}", std::env::consts::EXE_SUFFIX))?;
    let translate_dir = find_tool(
        Some("VKB_TRANSLATE_DIR"),
        &format!("translate-dir{}", std::env::consts::EXE_SUFFIX),
    )?;
    let probe = find_tool(
        Some("VKB_DXIL_PROBE"),
        &format!("dxil-probe{}", std::env::consts::EXE_SUFFIX),
    )?;

    if let Some(dir) = folder.filter(|p| p.exists()) {
        seed_folder_into_store(&dir, &vk_store)?;
    }

    let mut cmd = Command::new(&vk_store);
    cmd.arg("warm")
        .env("VKB_PROGRESS", "1")
        .env("VKB_TRANSLATE_DIR", &translate_dir)
        .env("VKB_DXIL_PROBE", &probe)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    if std::env::var_os("VICTORY_HOST_GPU").is_none_or(|v| v.is_empty()) {
        cmd.env("VICTORY_HOST_GPU", "nvidia");
    }
    if std::env::var_os("VICTORY_SHADER_LOOP_LIMIT").is_none_or(|v| v.is_empty()) {
        cmd.env("VICTORY_SHADER_LOOP_LIMIT", "4096");
    }
    if let Some(j) = jobs {
        cmd.env("VKB_PRELOAD_JOBS", j.to_string());
    }
    let status = cmd.status().context("spawn vk-store warm")?;
    if !status.success() {
        anyhow::bail!("vk-store warm exited with {status}");
    }
    Ok(())
}
