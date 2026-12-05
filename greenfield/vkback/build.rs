//! Compiles the compute shaders in shaders/ (*.comp) to SPIR-V in OUT_DIR, where the code includes
//! them (`include_bytes!(concat!(env!("OUT_DIR"), "/<name>.spv"))`). The .spv files are not in git
//! (.gitignore `*.spv`): before 2026-11-29 every worktree carried hand-made copies, so a changed .comp
//! did nothing in a worktree whose copy was older, without a sign (shore-jar: the clamp.comp fix; rule
//! 3, one source). glslc (shaderc) with the flags the hand-made copies were made with: their bytes are
//! identical (checked for all six, 2026-11-29).
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

#[derive(serde::Deserialize)]
struct Locale {
    tag: String,
    #[serde(default)]
    aliases: Vec<String>,
    messages: BTreeMap<String, String>,
}

fn compile_locales(out: &str) {
    let dir = Path::new("../../locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let locales: Vec<Locale> = files
        .iter()
        .map(|path| serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap())
        .collect();
    let english = locales.iter().position(|l| l.tag == "en").expect("missing English catalog");
    let mut output = format!("const ENGLISH: usize = {english};\nconst CATALOGS: &[Catalog] = &[\n");
    for locale in &locales {
        writeln!(
            output,
            "Catalog {{ tag: {:?}, aliases: &{:?}, messages: &[",
            locale.tag, locale.aliases
        )
        .unwrap();
        for (key, text) in &locale.messages {
            writeln!(output, "({key:?}, {text:?}),").unwrap();
        }
        output.push_str("]},\n");
    }
    output.push_str("];\n");
    std::fs::write(Path::new(out).join("locales.rs"), output).unwrap();
}

fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    compile_locales(&out);
    let glslc = std::env::var("GLSLC").unwrap_or_else(|_| "glslc".into());
    println!("cargo:rerun-if-env-changed=GLSLC");
    println!("cargo:rerun-if-changed=shaders");
    for e in std::fs::read_dir("shaders").unwrap().flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "comp") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", p.display());
        let name = p.file_stem().unwrap().to_str().unwrap();
        let spv = Path::new(&out).join(format!("{name}.spv"));
        let o = Command::new(&glslc)
            .args(["--target-env=vulkan1.2", "-fshader-stage=compute"])
            .arg(&p)
            .arg("-o")
            .arg(&spv)
            .output()
            .unwrap_or_else(|e| panic!("{glslc} (shaderc) is needed to build vkback's shaders: {e}"));
        assert!(o.status.success(), "{glslc} {}: {}", p.display(), String::from_utf8_lossy(&o.stderr));
    }
    // The overlay's blend draw (src/present/blend.vert, blend.frag): SPIR-V words in a generated
    // Rust file, `include!`d by present/blend.rs.
    let mut rs = String::new();
    for (src, name) in [("blend.vert", "VERT"), ("blend.frag", "FRAG")] {
        let p = Path::new("src/present").join(src);
        println!("cargo:rerun-if-changed={}", p.display());
        let spv = Path::new(&out).join(format!("{src}.spv"));
        let o = Command::new(&glslc)
            .args(["-O", "--target-env=vulkan1.3"])
            .arg(&p)
            .arg("-o")
            .arg(&spv)
            .output()
            .unwrap_or_else(|e| panic!("{glslc} (shaderc) is needed to build vkback's shaders: {e}"));
        assert!(o.status.success(), "{glslc} {}: {}", p.display(), String::from_utf8_lossy(&o.stderr));
        let words: Vec<String> = std::fs::read(&spv)
            .unwrap()
            .chunks_exact(4)
            .map(|c| format!("{:#010x}", u32::from_le_bytes(c.try_into().unwrap())))
            .collect();
        rs += &format!("pub const {name}: &[u32] = &[{}];
", words.join(", "));
    }
    std::fs::write(Path::new(&out).join("blend_spv.rs"), rs).unwrap();
}
