//! File-side SHPS texture decoding: the textures of a disc image, decoded to
//! the same names the runtime dump uses (`pack::name`), without running the
//! game. `TexMan_LoadTexture` (0x367440) receives a texture's pixels, width,
//! height, format and CLUT from the SHPS chunks; the name depends on the
//! level-0 pixel bytes and the whole CLUT (FNV-1a, as at runtime), the
//! TexMan format (9: 8-bit, 0xb: 4-bit, 0: 32-bit direct), the TEX0 image
//! minus the VRAM placements (TBW, PSM 0x1b/0x14/0x00, log2 width/height,
//! TCC 1, the game's indexed flag at bit 61) and the game's constant TEXA.
//!
//! SSH sheets hold 4-bit (chunk type 1), 8-bit (2) and 32-bit direct (5)
//! textures, a palette chunk (0x20/0x21), long names (0x70) and metal bins
//! (0x69); bit 7 of a chunk type marks RefPack-compressed pixel data.

use ssx3_core::hash::HashSet;
use ssx3_core::refpack;
use std::path::Path;

use crate::pack::{self, name};
use crate::tex::{Decoded, TexKey};

/// The game's TEXA: ta0 = ta1 = 0x80, AEM clear.
pub const TEXA: u64 = 0x8000_0000_80;

/// One entry of an SHPS file's name table.
pub struct ShpsEntry {
    pub name: [u8; 4],
    pub offset: u32,
}

/// The name table of an SHPS file: the count at +8, `count` entries of a
/// 4-char name and an offset at +16 (as `icon` reads it).
pub fn shps_entries(d: &[u8]) -> Result<Vec<ShpsEntry>, String> {
    if d.get(..4) != Some(b"SHPS") {
        return Err("not an SHPS file".into());
    }
    let at = |o: usize| -> Result<u32, String> {
        d.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or_else(|| "SHPS header is truncated".to_string())
    };
    let count = at(8)?;
    if count == 0 || count > 4096 {
        return Err(format!("SHPS entry count {count} is absurd"));
    }
    (0..count)
        .map(|i| {
            let o = 16 + 8 * i as usize;
            let mut name = [0u8; 4];
            name.copy_from_slice(d.get(o..o + 4).ok_or("SHPS name table is truncated")?);
            Ok(ShpsEntry {
                name,
                offset: at(o + 4)?,
            })
        })
        .collect()
}

/// FNV-1a over `data` (the runtime's named fingerprint).
fn fnv1a(data: &[u8]) -> u64 {
    fnv1a_from(0xcbf2_9ce4_8422_2325, data)
}

fn fnv1a_from(h: u64, data: &[u8]) -> u64 {
    let mut h = h;
    for &b in data {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn log2_pow2(v: u32) -> Result<u32, String> {
    let n = v.trailing_zeros();
    if v == 0 || 1 << n != v {
        return Err(format!("{v} is not a power of two"));
    }
    Ok(n)
}

/// Decode the chunk chain at `off`: the texture's key and level-0 RGBA (GS
/// alpha 0..0x80, as the runtime's `tex::decode`). The key's `info`, `pixels`
/// and `clut` are 0: at runtime they are RAM pointers.
pub fn decode_file_tex(d: &[u8], off: u32) -> Result<(TexKey, Decoded), String> {
    let at = |o: usize, n: usize| -> Result<&[u8], String> {
        d.get(o..o + n)
            .ok_or_else(|| format!("SHPS chunk at {o:#x} is truncated"))
    };
    let (mut w, mut h) = (0u32, 0u32);
    let (mut base, mut compressed) = (0u8, false);
    let (mut pixels_off, mut clut_off, mut pixels_next) = (None, None, 0usize);
    let mut off = off as usize;
    let mut seen = HashSet::default();
    while seen.insert(off) {
        let hdr = at(off, 16)?;
        let word = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let kind = (word & 0xff) as u8;
        let next = (word >> 8) as usize;
        match kind & 0x7f {
            1 | 2 | 5 => {
                // The image chunk carries the geometry; a sheet may hold
                // several, the last wins (as the game's loader does).
                base = kind & 0x7f;
                compressed = kind & 0x80 != 0;
                pixels_off = Some(off);
                pixels_next = next;
                w = u16::from_le_bytes(hdr[4..6].try_into().unwrap()) as u32;
                h = u16::from_le_bytes(hdr[6..8].try_into().unwrap()) as u32;
            }
            0x20 | 0x21 => clut_off = Some(off),
            // 0x70: long name; 0x69: metal bin; anything else: skip.
            _ => {}
        }
        if next == 0 {
            break;
        }
        off += next;
    }
    let pixels_off = pixels_off.ok_or("SHPS chunk chain has no image chunk")?;
    if w == 0 || h == 0 || w > 1024 || h > 1024 {
        return Err(format!("SHPS texture is {w}x{h}"));
    }
    let (bpp, format, psm, indexed) = match base {
        2 => (8u32, 9u32, 0x1bu64, 1u64),
        1 => (4, 0xb, 0x14, 1),
        _ => (32, 0, 0x00, 0),
    };
    let n = (w * h * bpp / 8) as usize;
    let pixels = if compressed {
        // The image chunk's size field is the packed stream's; the unpacked
        // size is the texture's own.
        let packed = at(pixels_off + 16, pixels_next.saturating_sub(16))?;
        let unpacked = refpack::decode(packed, n)?;
        if unpacked.len() != n {
            return Err(format!(
                "SHPS chunk at {pixels_off:#x}: unpacked {} bytes, expected {n}",
                unpacked.len()
            ));
        }
        unpacked
    } else {
        at(pixels_off + 16, n)?.to_vec()
    };
    let clut = match base {
        5 => Vec::new(),
        _ => {
            let bytes = 4usize << bpp; // 64 for 4-bit, 1024 for 8-bit
            let co = clut_off.ok_or("SHPS chunk chain has no palette chunk")?;
            at(co + 16, bytes)?.to_vec()
        }
    };
    let tw = log2_pow2(w)? as u64;
    let th = log2_pow2(h)? as u64;
    let tbw = ((w * bpp / 8 + 63) / 64).max(1) as u64;
    let tex0 = (tbw << 14) | (psm << 20) | (tw << 26) | (th << 30) | (1 << 34) | (indexed << 61);
    let hash = fnv1a_from(fnv1a(&pixels), &clut);
    let key = TexKey {
        info: 0,
        pixels: 0,
        clut: 0,
        format,
        tex0,
        texa: TEXA,
        hash,
    };
    let decoded = decode_pixels(base, &pixels, &clut, w, h)?;
    Ok((key, decoded))
}

/// The texture's RGBA (GS alpha): palette lookups for indexed formats, direct
/// bytes otherwise.
fn decode_pixels(base: u8, pixels: &[u8], clut: &[u8], w: u32, h: u32) -> Result<Decoded, String> {
    let n = (w * h) as usize;
    let rgba: Vec<u32> = match base {
        5 => pixels
            .chunks_exact(4)
            .take(n)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        2 => {
            if clut.len() < 1024 {
                return Err("8-bit palette is short".into());
            }
            pixels
                .iter()
                .take(n)
                .map(|&i| clut_at(clut, i as usize))
                .collect()
        }
        _ => {
            if clut.len() < 64 {
                return Err("4-bit palette is short".into());
            }
            pixels
                .iter()
                .take(n.div_ceil(2))
                .flat_map(|&b| [b & 0xf, b >> 4])
                .take(n)
                .map(|i| clut_at(clut, i as usize))
                .collect()
        }
    };
    Ok(Decoded {
        width: w,
        height: h,
        rgba,
    })
}

/// Palette entry `i` in CSM1 order (entries 8-15 and 16-23 of each 32 are
/// swapped; 256-entry palettes only, as the GS reads them). Out-of-range
/// indices read transparent black, as the runtime's decode does.
fn clut_at(clut: &[u8], i: usize) -> u32 {
    let j = if clut.len() == 1024 {
        (i & !0x18) | (i & 0x8) << 1 | (i & 0x10) >> 1
    } else {
        i
    };
    clut.get(4 * j..4 * j + 4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .unwrap_or(0)
}

/// Write a dumped texture as `<name>.png` (alpha doubled, as at runtime).
pub fn write_png(path: &Path, d: &Decoded) -> Result<(), String> {
    let rgba: Vec<u8> = d
        .rgba
        .iter()
        .flat_map(|p| {
            let [r, g, b, a] = p.to_le_bytes();
            [r, g, b, (a as u32 * 2).min(255) as u8]
        })
        .collect();
    pack::write_png(path, d.width, d.height, &rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An SHPS file with one texture: chunk `kind`, `w`x`h`, pixel bytes and
    /// palette bytes.
    fn fixture(kind: u8, w: u16, h: u16, pixels: &[u8], clut: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&0u32.to_le_bytes()); // +0: size (patched below)
        d.extend_from_slice(&0u32.to_le_bytes()); // +4
        d.extend_from_slice(&1u32.to_le_bytes()); // +8: entry count
        d.extend_from_slice(&0u32.to_le_bytes()); // +12
        d.extend_from_slice(b"test"); // +16: the entry's name
        let px_off = 24usize;
        d.extend_from_slice(&(px_off as u32).to_le_bytes()); // +20: its offset
        let clut_off = px_off + 16 + pixels.len();
        d.extend_from_slice(&((((clut_off - px_off) as u32) << 8) | kind as u32).to_le_bytes());
        d.extend_from_slice(&w.to_le_bytes());
        d.extend_from_slice(&h.to_le_bytes());
        d.extend_from_slice(&[0u8; 8]);
        d.extend_from_slice(pixels);
        d.extend_from_slice(&0x21u32.to_le_bytes()); // palette, the last chunk
        d.extend_from_slice(&((clut.len() / 4) as u32).to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&[0u8; 6]);
        d.extend_from_slice(clut);
        let size = d.len() as u32;
        d[0..4].copy_from_slice(&size.to_le_bytes());
        d
    }

    fn palette_16() -> Vec<u8> {
        (0..16u32)
            .flat_map(|i| [(i * 16) as u8, i as u8, (0x80 - i) as u8, 0x80])
            .collect()
    }

    fn palette_256() -> Vec<u8> {
        (0..256u32)
            .flat_map(|i| {
                [
                    (i * 16) as u8,
                    i as u8,
                    (0x80u32.wrapping_sub(i)) as u8,
                    0x80,
                ]
            })
            .collect()
    }

    #[test]
    fn names_8bit_files_like_the_runtime() {
        let d = fixture(2, 2, 2, &[0, 1, 2, 3], &palette_256());
        let (k, dec) = decode_file_tex(&d, 24).unwrap();
        assert_eq!(name(&k), "6b98c19ec43cb484");
        assert_eq!((dec.width, dec.height), (2, 2));
        // Palette entries 0..3, GS alpha; the first 8 CSM1 entries are
        // identity.
        assert_eq!(dec.rgba[0], 0x8080_0000);
        assert_eq!(dec.rgba[1], 0x807f_0110);
    }

    #[test]
    fn names_4bit_files() {
        // Pixels 1, 0, 0, 0 as nibbles.
        let d = fixture(1, 2, 2, &[0x01, 0x00], &palette_16());
        let (k, dec) = decode_file_tex(&d, 24).unwrap();
        assert_eq!(name(&k), "3df41d3cf9a8f759");
        assert_eq!(dec.rgba[0], 0x807f_0110);
        assert_eq!(dec.rgba[1], 0x8080_0000);
        assert_eq!(dec.rgba[2], 0x8080_0000);
        assert_eq!(dec.rgba[3], 0x8080_0000);
    }

    #[test]
    fn names_32bit_files() {
        let px: Vec<u8> = [
            10, 20, 30, 0x80, 40, 50, 60, 0x40, 0, 0, 0, 0x80, 255, 255, 255, 0x80,
        ]
        .into_iter()
        .collect();
        let d = fixture(5, 2, 2, &px, &[]);
        let (k, dec) = decode_file_tex(&d, 24).unwrap();
        assert_eq!(name(&k), "d957a03a8d7ca3d0");
        assert_eq!(dec.rgba[0], 0x801e_140a);
        assert_eq!(dec.rgba[1], 0x403c_3228);
    }

    #[test]
    fn compressed_pixels_are_unpacked() {
        // RefPack: 3-byte size (4), one 4-literal command, the stop command.
        let stream = vec![0x10, 0xfb, 0, 0, 4, 0xe0, b'a', b'b', b'c', b'd', 0xfc];
        let mut d = fixture(2, 2, 2, &[], &palette_256());
        // Overwrite the pixel chunk with the compressed stream: its length
        // differs, so rebuild the tail by hand.
        d.truncate(24 + 16);
        let px_off = 24usize;
        let clut_off = px_off + 16 + stream.len();
        let word = (((clut_off - px_off) as u32) << 8) | 2 | 0x80;
        d[px_off..px_off + 4].copy_from_slice(&word.to_le_bytes());
        d.extend_from_slice(&stream);
        d.extend_from_slice(&0x21u32.to_le_bytes());
        d.extend_from_slice(&256u32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&[0u8; 6]);
        d.extend_from_slice(&palette_256());
        let (k, _) = decode_file_tex(&d, 24).unwrap();
        let plain = fixture(2, 2, 2, b"abcd", &palette_256());
        let (k2, _) = decode_file_tex(&plain, 24).unwrap();
        assert_eq!(name(&k), name(&k2));
        // The decompressed pixels decode exactly like the plain ones.
        let (_, dec) = decode_file_tex(&d, 24).unwrap();
        let (_, dec2) = decode_file_tex(&plain, 24).unwrap();
        assert_eq!(dec.rgba, dec2.rgba);
    }

    #[test]
    fn rejects_broken_files() {
        assert!(decode_file_tex(b"junk", 0).is_err());
        let mut d = vec![0u8; 24];
        d[0..4].copy_from_slice(b"SHPS");
        d[8..12].copy_from_slice(&4097u32.to_le_bytes());
        assert!(shps_entries(&d).is_err());
        // Non-power-of-two sizes have no TEX0 fields.
        let d = fixture(2, 3, 2, &[0; 12], &palette_16());
        assert!(decode_file_tex(&d, 24).is_err());
    }

    /// The real sheets on the disc decode to the runtime's names (the
    /// frontend atlas `over` and the controller-diagram sheet `help`, both
    /// seen in dumps with these names).
    #[test]
    fn the_real_frontend_sheet_matches_the_runtime_names() {
        let Some(iso) = std::env::var_os("SSX3_ISO") else {
            eprintln!("no SSX3_ISO: skipped");
            return;
        };
        let mut disc = match ssx3_core::iso::Disc::open(std::path::Path::new(&iso)) {
            Ok(disc) => disc,
            Err(e) => {
                eprintln!("no disc image: {e}: skipped");
                return;
            }
        };
        let e = disc.find("DATA/UI/FE_1.SSH").expect("FE_1.SSH on the disc");
        let mut sheet = disc.read_vec(e.sector, e.size.div_ceil(2048));
        sheet.truncate(e.size as usize);
        let entries = shps_entries(&sheet).unwrap();
        for (nm, want) in [(b"over", "c82dacc7c32c7429"), (b"help", "f897162c0f661c8b")] {
            let entry = entries
                .iter()
                .find(|e| e.name == *nm)
                .unwrap_or_else(|| panic!("{} in FE_1.SSH", String::from_utf8_lossy(nm)));
            let (k, _) = decode_file_tex(&sheet, entry.offset).unwrap();
            assert_eq!(name(&k), want);
        }
    }
}
