//! EA RefPack (QFS) decompression: `10 fb` streams in BIG members and SHPS
//! image chunks. The decoder follows the game's `RefPack_Decode` (0x3b49d0)
//! as documented in `ssx3-game`'s LUI patch (`lui_patch.rs`), with strict
//! bounds: nothing is read or written past the declared sizes.

/// Decode a RefPack stream. `max` caps the declared output size (a corrupt
/// header must not reserve memory).
pub fn decode(data: &[u8], max: usize) -> Result<Vec<u8>, String> {
    if data.len() < 5 || data[1] != 0xfb {
        return Err("not a RefPack stream".into());
    }
    let size_bytes = if data[0] & 0x80 != 0 { 4 } else { 3 };
    let mut pos = 2;
    let mut expected = 0usize;
    for _ in 0..size_bytes {
        expected = expected << 8 | *data.get(pos).ok_or("truncated RefPack size")? as usize;
        pos += 1;
    }
    if data[0] & 1 != 0 {
        pos += size_bytes;
    }
    if expected > max {
        return Err(format!(
            "RefPack output of {expected} bytes exceeds the cap"
        ));
    }
    let mut out: Vec<u8> = Vec::with_capacity(expected);
    while out.len() < expected {
        let control = *data.get(pos).ok_or("truncated RefPack command")? as usize;
        pos += 1;
        let literal: usize;
        let (mut distance, mut run) = (0usize, 0usize);
        if control < 0x80 {
            let b = *data.get(pos).ok_or("truncated RefPack command")?;
            pos += 1;
            literal = control & 3;
            distance = ((control >> 5 & 3) << 8) + b as usize + 1;
            run = (control >> 2 & 7) + 3;
        } else if control < 0xc0 {
            let b = data.get(pos..pos + 2).ok_or("truncated RefPack command")?;
            pos += 2;
            literal = (b[0] >> 6) as usize;
            distance = (((b[0] & 0x3f) as usize) << 8) + b[1] as usize + 1;
            run = (control & 0x3f) + 4;
        } else if control < 0xe0 {
            let b = data.get(pos..pos + 3).ok_or("truncated RefPack command")?;
            pos += 3;
            literal = control & 3;
            distance = ((control & 0x10) << 12) + ((b[0] as usize) << 8) + b[1] as usize + 1;
            run = ((control & 0x0c) << 6) + b[2] as usize + 5;
        } else if control < 0xfc {
            literal = ((control & 0x1f) + 1) * 4;
        } else {
            literal = control & 3;
        }
        if out.len() + literal + run > expected {
            return Err("RefPack command exceeds the output size".into());
        }
        out.extend_from_slice(
            data.get(pos..pos + literal)
                .ok_or("truncated RefPack command")?,
        );
        pos += literal;
        if run > 0 {
            if distance > out.len() {
                return Err("RefPack back reference out of range".into());
            }
            for _ in 0..run {
                let at = out.len() - distance;
                out.push(out[at]);
            }
        }
        if control >= 0xfc {
            break;
        }
    }
    if out.len() != expected {
        return Err("RefPack stream ended early".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_literals_and_back_references() {
        // 10 fb: 3-byte size; 8 bytes of output: one 4-literal command, one
        // back reference (run 4, distance 2) and the stop command.
        let s = [
            0x10, 0xfb, 0, 0, 8, 0xe0, b'a', b'b', b'c', b'd', 0x04, 0x01, 0xfc,
        ];
        assert_eq!(super::decode(&s, 1 << 20).unwrap(), b"abcdcdcd");
        // 4-byte size variant (bit 7 set), data flag (bit 0): the size is
        // followed by 4 more skipped bytes.
        let s = [0x81, 0xfb, 0, 0, 0, 2, 0, 0, 0, 0, 0xfe, b'a', b'b'];
        assert_eq!(super::decode(&s, 1 << 20).unwrap(), b"ab");
    }

    #[test]
    fn rejects_bad_streams() {
        assert!(super::decode(b"junk", 1 << 20).is_err());
        // Declared 4 bytes, first command announces 8: exceeds the output.
        let s = [0x10, 0xfb, 0, 0, 4, 0x34, b'a', b'b', b'c', b'd'];
        assert!(super::decode(&s, 1 << 20).is_err());
        // Cap: the header declares more than the caller allows.
        let s = [0x10, 0xfb, 0, 1, 0, 0xfc];
        assert!(super::decode(&s, 16).is_err());
        // Truncated stream: declared 8 bytes, the stop command ends it at 0.
        let s = [0x10, 0xfb, 0, 0, 8, 0xfc, b'a'];
        assert!(super::decode(&s, 1 << 20).is_err());
    }
}
