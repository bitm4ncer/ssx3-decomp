//! `ssx3 dump-textures --iso <path> --out <dir> [--force]`: every texture on
//! the disc image, decoded to the runtime's names (`ssx3-gfx::file_tex`) and
//! written as `<name>.png` — the dump a game session produces (`SSX3_TEX_DUMP`),
//! without the game. SSH sheets are read directly and out of BIGF/BIG4
//! archives (members may be RefPack-compressed); one name is written once.

use ssx3_core::hash::HashSet;
use ssx3_core::iso::Disc;
use ssx3_gfx::file_tex;
use std::path::{Path, PathBuf};

pub struct Dump {
    /// Textures written (new files).
    pub written: usize,
    /// Textures already there (skipped, unless `--force`).
    pub skipped: usize,
    /// SSH sheets and BIG archives read.
    pub archives: usize,
    /// Entries that failed to decode (counted, non-fatal).
    pub bad_entries: usize,
    /// Archives that failed (their path; the run's exit code is non-zero).
    pub errors: Vec<String>,
}

pub fn run(args: &[String]) -> i32 {
    let (mut iso, mut out, mut force) = (None, None, false);
    let mut a = args.iter();
    while let Some(arg) = a.next() {
        match arg.as_str() {
            "--iso" => iso = a.next().cloned(),
            "--out" => out = a.next().cloned(),
            "--force" => force = true,
            other => {
                eprintln!("dump-textures: unknown argument {other}");
                eprintln!("usage: ssx3 dump-textures --iso <path> --out <dir> [--force]");
                return 2;
            }
        }
    }
    let (Some(iso), Some(out)) = (iso, out) else {
        eprintln!("usage: ssx3 dump-textures --iso <path> --out <dir> [--force]");
        return 2;
    };
    if !iso_path(&iso).is_file() {
        eprintln!("dump-textures: disc image not found: {iso}");
        return 1;
    }
    let mut disc = match Disc::open(&iso_path(&iso)) {
        Ok(disc) => disc,
        Err(e) => {
            eprintln!("dump-textures: cannot open {iso}: {e}");
            return 1;
        }
    };
    let out = PathBuf::from(&out);
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("dump-textures: cannot create {}: {e}", out.display());
        return 1;
    }
    match dump(&mut disc, &out, force) {
        Ok(d) => {
            println!(
                "dump-textures: {} textures written, {} already there, from {} archives ({} bad entries)",
                d.written, d.skipped, d.archives, d.bad_entries
            );
            for e in &d.errors {
                eprintln!("dump-textures: {e}");
            }
            if d.errors.is_empty() {
                0
            } else {
                1
            }
        }
        Err(e) => {
            eprintln!("dump-textures: {e}");
            1
        }
    }
}

fn iso_path(s: &str) -> PathBuf {
    Path::new(s).to_path_buf()
}

/// The dump itself: walk the disc, write every texture.
pub fn dump(disc: &mut Disc, out: &Path, force: bool) -> Result<Dump, String> {
    if let Err(e) = std::fs::create_dir_all(out) {
        return Err(format!("cannot create {}: {e}", out.display()));
    }
    let mut d = Dump {
        written: 0,
        skipped: 0,
        archives: 0,
        bad_entries: 0,
        errors: Vec::new(),
    };
    let mut written_names: HashSet<String> = HashSet::default();
    let files = disc.walk();
    for f in files {
        if f.sector == 0 && f.size == 0 {
            continue;
        }
        let mut data = disc.read_vec(f.sector, f.size.div_ceil(2048));
        data.truncate(f.size as usize);
        if process(&data, &f.name, 0, out, force, &mut d, &mut written_names) {
            d.archives += 1;
        }
    }
    Ok(d)
}

/// One file: an SSH sheet, a BIG archive (recursed) or something else (no).
/// Whether the file was a sheet or archive.
fn process(
    data: &[u8],
    path: &str,
    depth: u32,
    out: &Path,
    force: bool,
    d: &mut Dump,
    written: &mut HashSet<String>,
) -> bool {
    if data.starts_with(b"SHPS") {
        sheet(data, path, out, force, d, written);
        return true;
    }
    if depth < 4 && (data.starts_with(b"BIGF") || data.starts_with(b"BIG4")) {
        d.archives += 1;
        for (name, member) in members(data, path, d) {
            process(&member, &name, depth + 1, out, force, d, written);
        }
        return true;
    }
    false
}

/// The BIGF/BIG4 members (big-endian offsets and sizes, NUL-terminated
/// names), RefPack-compressed ones unpacked. Failures land in `d.errors`.
fn members(data: &[u8], path: &str, d: &mut Dump) -> Vec<(String, Vec<u8>)> {
    let be = |p: usize| -> Result<u32, String> {
        data.get(p..p + 4)
            .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
            .ok_or_else(|| format!("{path}: archive header is truncated"))
    };
    let count = match be(8) {
        Ok(c) => c as usize,
        Err(e) => {
            d.errors.push(e);
            return Vec::new();
        }
    };
    if count > 65536 {
        d.errors
            .push(format!("{path}: member count {count} is absurd"));
        return Vec::new();
    }
    let mut pos = 16;
    let mut out = Vec::new();
    for _ in 0..count {
        let (Some(off), Some(size)) = (be(pos).ok(), be(pos + 4).ok()) else {
            d.errors.push(format!("{path}: member table is truncated"));
            return out;
        };
        pos += 8;
        let Some(end) = data[pos.min(data.len())..]
            .iter()
            .position(|b| *b == 0)
            .map(|p| p + pos)
        else {
            d.errors
                .push(format!("{path}: member name is unterminated"));
            return out;
        };
        let name = String::from_utf8_lossy(&data[pos..end]).into_owned();
        pos = end + 1;
        let Some(end) = off.checked_add(size) else {
            d.errors.push(format!("{path}: member {name} is too large"));
            continue;
        };
        let Some(body) = data.get(off as usize..end as usize).map(|b| b.to_vec()) else {
            d.errors
                .push(format!("{path}: member {name} is outside the archive"));
            continue;
        };
        // Compressed member: a RefPack stream (`10 fb`).
        let body = if body.starts_with(&[0x10, 0xfb]) {
            match ssx3_core::refpack::decode(&body, 1 << 29) {
                Ok(unpacked) => unpacked,
                Err(e) => {
                    d.errors.push(format!("{path}: member {name}: {e}"));
                    continue;
                }
            }
        } else {
            body
        };
        out.push((format!("{path}:{name}"), body));
    }
    out
}

/// The entries of one SSH sheet, written as PNGs (once per name).
fn sheet(
    data: &[u8],
    path: &str,
    out: &Path,
    force: bool,
    d: &mut Dump,
    written: &mut HashSet<String>,
) {
    let entries = match file_tex::shps_entries(data) {
        Ok(entries) => entries,
        Err(e) => {
            d.errors.push(format!("{path}: {e}"));
            return;
        }
    };
    d.archives += 1;
    for e in entries {
        let nm = String::from_utf8_lossy(&e.name).into_owned();
        match file_tex::decode_file_tex(data, e.offset) {
            Ok((k, decoded)) => {
                let n = ssx3_gfx::pack::name(&k);
                if !written.insert(n.clone()) {
                    continue;
                }
                let file = out.join(format!("{n}.png"));
                if !force && file.exists() {
                    d.skipped += 1;
                    continue;
                }
                match file_tex::write_png(&file, &decoded) {
                    Ok(()) => d.written += 1,
                    Err(err) => d.errors.push(format!("{path}:{nm}: {err}")),
                }
            }
            // Sheets hold entries that are no texture (long names, metal
            // bins); only count the ones that should decode.
            Err(msg) => {
                d.bad_entries += 1;
                if msg.contains("is truncated") || msg.contains("outside") {
                    d.errors.push(format!("{path}:{nm}: {msg}"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_core::iso::Source;

    struct InMemory(Vec<u8>);
    impl Source for InMemory {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            let off = off as usize;
            buf.copy_from_slice(&self.0[off..off + buf.len()]);
            Ok(())
        }
    }

    /// An SHPS file with one 8-bit 2x2 texture, as in `file_tex`'s tests.
    fn sheet_file(name: &[u8; 4], pixels: &[u8]) -> Vec<u8> {
        let palette: Vec<u8> = (0..256u32)
            .flat_map(|i| {
                [
                    (i * 16) as u8,
                    i as u8,
                    (0x80u32.wrapping_sub(i)) as u8,
                    0x80,
                ]
            })
            .collect();
        let mut d = Vec::new();
        d.extend_from_slice(b"SHPS"); // +0: the magic
        d.extend_from_slice(&0u32.to_le_bytes()); // +4: size (patched below)
        d.extend_from_slice(&1u32.to_le_bytes()); // +8: entry count
        d.extend_from_slice(&0u32.to_le_bytes()); // +12
        d.extend_from_slice(name);
        let px_off = 24usize;
        d.extend_from_slice(&(px_off as u32).to_le_bytes());
        let clut_off = px_off + 16 + pixels.len();
        d.extend_from_slice(&((((clut_off - px_off) as u32) << 8) | 2u32).to_le_bytes());
        d.extend_from_slice(&2u16.to_le_bytes());
        d.extend_from_slice(&2u16.to_le_bytes());
        d.extend_from_slice(&[0u8; 8]);
        d.extend_from_slice(pixels);
        d.extend_from_slice(&0x21u32.to_le_bytes());
        d.extend_from_slice(&256u32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&[0u8; 6]);
        d.extend_from_slice(&palette);
        let size = d.len() as u32;
        d[4..8].copy_from_slice(&size.to_le_bytes());
        d
    }

    /// A BIGF archive of members, packed like `pluginpic::pack_bigf`.
    fn bigf(members: &[(String, Vec<u8>)]) -> Vec<u8> {
        let header: usize = 16 + members.iter().map(|(n, _)| 8 + n.len() + 1).sum::<usize>();
        let mut off = header.next_multiple_of(4);
        let mut out = vec![0u8; off];
        out[..4].copy_from_slice(b"BIGF");
        let mut table = Vec::new();
        for (name, body) in members {
            table.extend_from_slice(&(off as u32).to_be_bytes());
            table.extend_from_slice(&(body.len() as u32).to_be_bytes());
            table.extend_from_slice(name.as_bytes());
            table.push(0);
            out.resize((off + body.len()).max(out.len()), 0);
            out[off..off + body.len()].copy_from_slice(body);
            off = (off + body.len()).next_multiple_of(4);
        }
        out.resize(off, 0);
        out[16..16 + table.len()].copy_from_slice(&table);
        let size = out.len() as u32;
        out[4..8].copy_from_slice(&size.to_be_bytes());
        out[8..12].copy_from_slice(&(members.len() as u32).to_be_bytes());
        out
    }

    /// A minimal ISO9660 image: PVD at 16, the root directory at 17, the
    /// files after it.
    fn fixture_iso(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut iso = vec![0u8; 18 * 2048];
        let pvd = &mut iso[16 * 2048..17 * 2048];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[6] = 1;
        // The root directory record (a directory at sector 17).
        let root = &mut pvd[156..156 + 34];
        root[0] = 34;
        root[2..6].copy_from_slice(&17u32.to_le_bytes());
        root[10..14].copy_from_slice(&2048u32.to_le_bytes());
        root[25] = 2;
        root[32] = 1;
        root[33] = 0;
        // The root directory's records, then the files' bodies.
        let mut dir = vec![0u8; 2048];
        let mut lba = 18u32;
        let mut pos = 0usize;
        for (name, body) in files {
            let rec_len = 33 + name.len() + (name.len() + 1) % 2;
            let rec = &mut dir[pos..pos + rec_len];
            rec[0] = rec_len as u8;
            rec[2..6].copy_from_slice(&lba.to_le_bytes());
            rec[10..14].copy_from_slice(&(body.len() as u32).to_le_bytes());
            rec[25] = 0;
            rec[32] = name.len() as u8;
            rec[33..33 + name.len()].copy_from_slice(name.as_bytes());
            pos += rec_len;
            let at = lba as usize * 2048;
            let end = at + body.len().div_ceil(2048) * 2048;
            iso.resize(end.max(iso.len()), 0);
            iso[at..at + body.len()].copy_from_slice(body);
            lba += body.len().div_ceil(2048) as u32;
        }
        iso[17 * 2048..18 * 2048].copy_from_slice(&dir);
        iso
    }

    fn dump_of(iso: Vec<u8>, out: &Path, force: bool) -> Dump {
        let mut disc = Disc::from_source(Box::new(InMemory(iso)));
        dump(&mut disc, out, force).unwrap()
    }

    #[test]
    fn writes_the_runtime_names_from_sheets_and_archives() {
        let dir = std::env::temp_dir().join(format!("ssx3-dump-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sheet1 = sheet_file(b"over", &[0, 1, 2, 3]);
        let sheet2 = sheet_file(b"tex0", &[4, 5, 6, 7]);
        let big = bigf(&[("INNER.SSH".into(), sheet2)]);
        let iso = fixture_iso(&[("FE_1.SSH;1", sheet1), ("ARCH.BIG;1", big)]);
        let d = dump_of(iso, &dir, false);
        assert_eq!(d.written, 2, "one texture per sheet");
        assert!(d.errors.is_empty());
        assert!(dir.join("6b98c19ec43cb484.png").exists());
        assert!(dir.join("7d2892a24a1fb984.png").exists());
        // The same name twice (two sheets with the same texture) writes once.
        let sheet1 = sheet_file(b"over", &[0, 1, 2, 3]);
        let iso = fixture_iso(&[
            ("FE_1.SSH;1", sheet1.clone()),
            ("GL_1.SSH;1", sheet_file(b"over", &[0, 1, 2, 3])),
        ]);
        let d = dump_of(iso, &dir, false);
        assert_eq!(d.written, 0);
        assert_eq!(
            d.skipped, 1,
            "the second sheet's texture is new, the first is there"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn force_rewrites_and_broken_archives_are_reported() {
        let dir = std::env::temp_dir().join(format!("ssx3-dump2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sheet1 = sheet_file(b"over", &[0, 1, 2, 3]);
        let iso = fixture_iso(&[("FE_1.SSH;1", sheet1)]);
        let d = dump_of(iso.clone(), &dir, false);
        assert_eq!(d.written, 1);
        let d = dump_of(iso.clone(), &dir, false);
        assert_eq!(d.written, 0);
        assert_eq!(d.skipped, 1);
        let d = dump_of(iso.clone(), &dir, true);
        assert_eq!(d.written, 1, "--force rewrites");
        assert_eq!(d.skipped, 0);
        // A member outside its archive is an error with the archive's path.
        let mut big = bigf(&[("INNER.SSH".into(), sheet_file(b"tex0", &[4, 5, 6, 7]))]);
        // Lie about the member's size: it is past the archive's end.
        big[20..24].copy_from_slice(&0x7fff_ffffu32.to_be_bytes());
        let iso = fixture_iso(&[("ARCH.BIG;1", big)]);
        let mut disc = Disc::from_source(Box::new(InMemory(iso)));
        let d = dump(&mut disc, &dir, true).unwrap();
        assert!(d
            .errors
            .iter()
            .any(|e| e.starts_with("/ARCH.BIG:") && e.contains("INNER.SSH")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
