//! Room for a full-size scene in the supported Series X retail image, and
//! smaller streaming heap option for 16 GB PCs (`VICTORY_RT_HEAP_MB`,
//! `VICTORY_SCENE_POOL_MB`, `VICTORY_TILE_HEAP_MB`).

use anyhow::{Context, Result, ensure};
use victory_loader::PreparedImage;

use super::native_1440p::{RETAIL_BUILD, same};

pub(super) struct HeapTable {
    table: u32,
    stock_total: u64,
    pub(super) stock_heap: u64,
}

impl HeapTable {
    const fn rt_heap(&self) -> u32 {
        self.table + 8 + 2 * 8
    }
}

pub(super) const SERIES_S: HeapTable = HeapTable {
    table: 0x0618_6250,
    stock_total: 8_572 << 20,
    stock_heap: 1_277 << 20,
};
pub(super) const SERIES_X: HeapTable = HeapTable {
    table: 0x0618_6250 + 0x50,
    stock_total: 13_312 << 20,
    stock_heap: 2_199 << 20,
};

pub(super) fn rt_heap_asked(console: &HeapTable) -> Option<u64> {
    let mb: u64 = std::env::var("VICTORY_RT_HEAP_MB").ok()?.trim().parse().ok()?;
    let bytes = mb.checked_mul(1 << 20)?;
    (bytes > console.stock_heap && mb <= 24 * 1024).then_some(bytes)
}

pub(super) fn prepare_rt_heap(
    image: &mut PreparedImage,
    console: &HeapTable,
    bytes: u64,
) -> Result<()> {
    ensure!(
        image.original_hash.to_hex().as_str() == RETAIL_BUILD,
        "the render-target heap is only known for the retail build {RETAIL_BUILD}"
    );
    let total = u64::from_le_bytes(*field::<8>(image, console.table)?);
    let heap = u64::from_le_bytes(*field::<8>(image, console.rt_heap())?);
    ensure!(
        total == console.stock_total && heap == console.stock_heap,
        "the console's heap table is not the stock one (total {total:#x}, heap 2 {heap:#x})"
    );
    ensure!(
        bytes > heap,
        "the render-target heap asked for is not bigger than the stock one"
    );
    *field::<8>(image, console.rt_heap())? = bytes.to_le_bytes();
    *field::<8>(image, console.table)? = (total + (bytes - heap)).to_le_bytes();
    Ok(())
}

const STOCK_TILE_HEAP_MB: u64 = 6236;
const MIN_TILE_HEAP_MB: u64 = 1024;
const TILE_HEAP_SITE: u32 = 0x0247_96bc;
const STOCK_TILE_HEAP_CODE: [u8; 10] = [0x49, 0xbb, 0x00, 0x00, 0xc0, 0x85, 0x01, 0x00, 0x00, 0x00];

pub(super) fn tile_heap_asked() -> Option<u64> {
    let spec = std::env::var("VICTORY_TILE_HEAP_MB").ok()?;
    let mb = parse_tile_heap_mb(&spec);
    if mb.is_none() {
        eprintln!(
            "VICTORY_TILE_HEAP_MB={spec}: expected MiB from {MIN_TILE_HEAP_MB} to {STOCK_TILE_HEAP_MB}; ignored"
        );
    }
    mb
}

fn parse_tile_heap_mb(spec: &str) -> Option<u64> {
    spec.trim()
        .parse::<u64>()
        .ok()
        .filter(|mb| (MIN_TILE_HEAP_MB..=STOCK_TILE_HEAP_MB).contains(mb))
}

fn tile_heap_code(mb: u64) -> [u8; 10] {
    let mut code = STOCK_TILE_HEAP_CODE;
    code[2..].copy_from_slice(&(mb << 20).to_le_bytes());
    code
}

pub(super) fn prepare_tile_heap(image: &mut PreparedImage, mb: u64) -> Result<()> {
    ensure!(
        image.original_hash.to_hex().as_str() == RETAIL_BUILD,
        "the streaming heap is only known for the retail build {RETAIL_BUILD}"
    );
    ensure!(
        (MIN_TILE_HEAP_MB..=STOCK_TILE_HEAP_MB).contains(&mb),
        "the streaming heap asked for is out of range"
    );
    let at = field::<10>(image, TILE_HEAP_SITE)?;
    ensure!(
        *at == STOCK_TILE_HEAP_CODE,
        "unexpected bytes at the streaming heap size (+{TILE_HEAP_SITE:#x}); another build?"
    );
    *at = tile_heap_code(mb);
    Ok(())
}

const SCENE_POOL_UNITS: u32 = 0x01d4_88ac;
const STOCK_SCENE_POOL: &str = "24ee573f2d52472e3a964bcf583618cb9f02f00ec4d9d98735fdab6bd3034a88";
const STOCK_UNITS: u32 = 0x2c60;
const STOCK_UNITS_S: u32 = 0x1290;

pub(super) fn scene_pool_s_asked() -> Option<u32> {
    let mb: u32 = std::env::var("VICTORY_SCENE_POOL_MB").ok()?.trim().parse().ok()?;
    scene_pool_s_units(mb)
}

fn scene_pool_s_units(mb: u32) -> Option<u32> {
    mb.checked_mul(16)
        .filter(|units| *units > STOCK_UNITS_S && *units <= STOCK_UNITS)
}

pub(super) fn prepare_scene_pool_s(image: &mut PreparedImage, units: u32) -> Result<()> {
    ensure!(
        image.original_hash.to_hex().as_str() == RETAIL_BUILD,
        "the scene pool is only known for the retail build {RETAIL_BUILD}"
    );
    ensure!(
        units > STOCK_UNITS_S && units <= STOCK_UNITS,
        "the scene pool asked for is not between the stock one and 710 MB"
    );
    let counts = field::<10>(image, SCENE_POOL_UNITS)?;
    ensure!(same(&counts[..], STOCK_SCENE_POOL), "unexpected scene pool unit counts");
    counts[1..5].copy_from_slice(&units.to_le_bytes());
    Ok(())
}

pub(super) fn scene_pool_asked() -> Option<u32> {
    let mb: u32 = std::env::var("VICTORY_SCENE_POOL_MB").ok()?.trim().parse().ok()?;
    let units = mb.checked_mul(16)?;
    (units > STOCK_UNITS && units <= 0xffff).then_some(units)
}

pub(super) fn prepare_scene_pool(image: &mut PreparedImage, units: u32) -> Result<u32> {
    ensure!(
        image.original_hash.to_hex().as_str() == RETAIL_BUILD,
        "the scene pool is only known for the retail build {RETAIL_BUILD}"
    );
    ensure!(
        units > STOCK_UNITS && units <= 0xffff,
        "the scene pool asked for is not bigger than the stock one"
    );
    ensure!(
        same(&field::<10>(image, SCENE_POOL_UNITS)?[..], STOCK_SCENE_POOL),
        "unexpected scene pool unit counts"
    );
    let array = relocate_unit_array(image, units)?;
    field::<10>(image, SCENE_POOL_UNITS)?[6..10].copy_from_slice(&units.to_le_bytes());
    Ok(array)
}

const UNIT_ARRAY_LEAS: [(u32, &str); 4] = [
    (0x0247_3fa1, "b7518a48bc0007deaa9966263959502315c9561f0fbc5ef8bb2623f6f104ab2a"),
    (0x0247_4079, "16882fd85dc4b9c44488bb550045230deb00eadcb0221819e2a1b67b845321bb"),
    (0x0247_40ec, "4a927d3bf20744b6f3eb7094de6a6ac4fb05b379da6857c8e201b614de915c4a"),
    (0x05eb_278d, "91f9b4974217482cdbfa4505b428080afa2e8b1fb49d5e8b22983da0ef30bdf8"),
];

fn relocate_unit_array(image: &mut PreparedImage, units: u32) -> Result<u32> {
    for &(rva, stock) in &UNIT_ARRAY_LEAS {
        ensure!(
            same(&field::<7>(image, rva)?[..], stock),
            "the scene pool's array is not taken where the stock image takes it (+{rva:#x})"
        );
    }
    let section = add_section(image, b".vicpool", units as usize * 8 + 0x1000)?;
    for &(rva, _) in &UNIT_ARRAY_LEAS {
        let disp = i32::try_from(i64::from(section) - (i64::from(rva) + 7))
            .context("the new array is out of reach")?;
        field::<7>(image, rva)?[3..7].copy_from_slice(&disp.to_le_bytes());
    }
    Ok(section)
}

fn add_section(image: &mut PreparedImage, name: &[u8; 8], size: usize) -> Result<u32> {
    const UNINITIALISED_READ_WRITE: u32 = 0xc000_0080;
    let b = &mut image.bytes;
    let u16_at = |b: &[u8], o: usize| b.get(o..o + 2).map(|v| u16::from_le_bytes([v[0], v[1]]));
    let u32_at =
        |b: &[u8], o: usize| b.get(o..o + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
    let short = "incomplete image headers";
    let pe = u32_at(b, 0x3c).context(short)? as usize;
    ensure!(b.get(pe..pe + 4) == Some(b"PE\0\0".as_slice()), "no PE header");
    let file = pe + 4;
    let count = usize::from(u16_at(b, file + 2).context(short)?);
    let optional = file + 20;
    ensure!(u16_at(b, optional) == Some(0x20b), "not a PE32+ image");
    let align = u32_at(b, optional + 32).context(short)?;
    ensure!(align.is_power_of_two(), "unexpected section alignment");
    let size_of_image_at = optional + 56;
    let headers = u32_at(b, optional + 60).context(short)? as usize;
    let table = optional + usize::from(u16_at(b, file + 16).context(short)?);
    let slot = table + count * 40;
    ensure!(
        slot + 40 <= headers && headers <= b.len(),
        "no room in the headers for another section"
    );
    ensure!(
        b[slot..slot + 40].iter().all(|&x| x == 0),
        "the next section header slot is not empty"
    );
    let end = (0..count)
        .filter_map(|i| u32_at(b, table + i * 40 + 12)?.checked_add(u32_at(b, table + i * 40 + 8)?))
        .max()
        .context("no sections")?;
    let rva = end.checked_next_multiple_of(align).context("image too big")?;
    ensure!(
        Some(rva) == u32_at(b, size_of_image_at),
        "the last section does not end at the image's size"
    );
    let virtual_size = u32::try_from(size)
        .ok()
        .and_then(|s| s.checked_next_multiple_of(align))
        .context("section too big")?;
    let new_size = rva.checked_add(virtual_size).context("image too big")?;
    b[slot..slot + 8].copy_from_slice(name);
    b[slot + 8..slot + 12].copy_from_slice(&virtual_size.to_le_bytes());
    b[slot + 12..slot + 16].copy_from_slice(&rva.to_le_bytes());
    b[slot + 36..slot + 40].copy_from_slice(&UNINITIALISED_READ_WRITE.to_le_bytes());
    b[file + 2..file + 4]
        .copy_from_slice(&u16::try_from(count + 1).context("too many sections")?.to_le_bytes());
    b[size_of_image_at..size_of_image_at + 4].copy_from_slice(&new_size.to_le_bytes());
    image.info.size_of_image = new_size;
    Ok(rva)
}

fn field<const N: usize>(image: &mut PreparedImage, rva: u32) -> Result<&mut [u8; N]> {
    let offset = image
        .info
        .rva_to_file_offset(rva)
        .context("memory budget field missing")? as usize;
    image
        .bytes
        .get_mut(offset..offset + N)
        .context("incomplete memory budget field")?
        .try_into()
        .context("invalid memory budget field length")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_heap_sizes_parse() {
        assert_eq!(parse_tile_heap_mb("3977"), Some(3977));
        assert_eq!(parse_tile_heap_mb(" 6236 "), Some(6236));
        assert_eq!(parse_tile_heap_mb("1024"), Some(1024));
        assert_eq!(parse_tile_heap_mb("1023"), None);
        assert_eq!(parse_tile_heap_mb("6237"), None);
        assert_eq!(parse_tile_heap_mb("big"), None);
        assert_eq!(parse_tile_heap_mb(""), None);
    }

    #[test]
    fn tile_heap_code_keeps_the_instruction() {
        assert_eq!(tile_heap_code(STOCK_TILE_HEAP_MB), STOCK_TILE_HEAP_CODE);
        assert_eq!(
            tile_heap_code(3977),
            [0x49, 0xbb, 0x00, 0x00, 0x90, 0xf8, 0x00, 0x00, 0x00, 0x00]
        );
    }
}
