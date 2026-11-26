# dump-textures: file → TexKey parity protocol

How a texture's bytes on the disc map to the runtime dump's names
(`ssx3-gfx::pack::name`), and what the offline extractor
(`ssx3 dump-textures`) therefore does. Verified empirically against the
runtime dumps (see `docs/upstream/2026-11-26-dump-textures.md` in the
launcher repo for the numbers).

## The name's inputs

`TexKey { hash, format, tex0, texa }` (the runtime's `tex::key`):

- **hash** — FNV-1a-64 (offset `0xcbf29ce484222325`, prime
  `0x100000001b3`) over the **level-0 pixel bytes as the game stores them
  in RAM** followed by the **whole CLUT as stored in RAM**.
- **format** — the TexMan format code: 9 (8-bit), 0xb (4-bit), 0 (32-bit
  direct) for SHPS textures; 10/0xc mark pre-swizzled copies (not from
  SHPS files, see below).
- **tex0** — the TexInfo's TEX0 image with the VRAM placements masked out
  (`!0x3fff` for TBP0, `!0x3fff << 37` for CBP). Reconstructed:
  `TBW << 14 | PSM << 20 | log2(w) << 26 | log2(h) << 30 | TCC << 34 | flag << 61`
  with TBW = `max(1, w·bpp/8/64)`, TCC = 1, and the game's indexed flag
  (bit 61) = 1 for 8/4-bit, 0 for 32-bit. PSM: `0x1b` (PSMT8H) for 8-bit,
  `0x14` for 4-bit, `0x00` for 32-bit — the game **retags PSMT8 as T8H**,
  i.e. the hashed pixel bytes of SHPS textures are **the file's linear
  bytes, unmodified**.
- **texa** — the game's constant `0x8000000080` (ta0 = ta1 = 0x80, AEM
  clear; the GS reset default is `0x80 << 32`, the game then sets ta0).

All four were verified byte-exact against the runtime dump: the FE_1.SSH
entries `over` → `c82dacc7c32c7429` and `help` → `f897162c0f661c8b`, the
EFFECTS.SSH entry `load` → `92016147ce04aa6d`, and further entries seen
in a boot dump (`Widg`, `moun`, `ssxt`).

## The file side

- ISO9660 (2048-byte sectors) → files at `DATA/...`; SSH sheets loose
  (16) and inside BIGF/BIG4 archives (7101 members, ~93% RefPack
  compressed, `10 fb` streams).
- SHPS: magic `SHPS`, the entry count at +8, the name table at +16
  (4-char name + u32 offset). Entries are chunk chains: header u32 (type
  in the low byte, the byte length to the next chunk in the upper 24),
  u16 width, u16 height, 8 more bytes; data at +16.
- Chunk types: 1 (4-bit), 2 (8-bit), 5 (32-bit direct), 0x20/0x21
  (palette: 16 or 256 BGRA entries, CSM1 order, GS alpha 0..0x80), 0x70
  (long name), 0x69 (metal bin, not a texture); bit 7 marks RefPack-
  compressed pixels (the size field is the packed length, the unpacked
  length is the texture's own).

## Coverage and exclusions

- The offline walk covers every SSH sheet on the disc: 5714 textures
  (one name per entry; sheets repeat across archives, the name dedupes).
- The runtime also dumps textures from other sources: the LUI front-end
  screens (the pause/main-menu prompt atlases — e.g. the e943a94-era
  atlas `75df99fccd7d9d0b` is **not** an SHPS texture), 3D model and
  track data, movies. Those need their own file formats and are excluded
  from the offline extractor for now; the launcher's runtime-dump path
  (one game session with `SSX3_TEX_DUMP`) adds them.
- Pre-swizzled format-10 names (the game swizzles some non-SHPS textures
  into RAM copies) are not produced from files; tested: zero of 10106
  SHPS-derived candidates match the runtime dumps.

## The diagnostic

`SSX3_TEX_KEYS=1` (with a dump active) prints every key's fields as the
game uploads it: `[texkey] <name> fmt=… tex0=… texa=… hash=… WxH`. It is
how the mapping above was verified and how future format work (LUI,
models) can be anchored.
