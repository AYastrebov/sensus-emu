//! `ihu-dim import FILE.vbf ...`: the asset libraries out of a driver display's update files.
//!
//! A user brings their own files; nothing of a display is part of this program. The way, all read from the bytes
//! of such files: a VBF is a text header, then blocks of {address, length, data, CRC-16}. A block of an asset
//! partition is packed twice: the VBF's own packing (data format 0x10: a bit-stream LZSS), and inside it a
//! "CMPF" container of LZ4 chunks laid out as on the display's flash. What comes out is the plain library that
//! `assetlib.rs` reads. The partition is told by the block's address: swp5 holds scenes and bitmaps, swp7 fonts.
use std::path::Path;

fn be32(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}
fn le32(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| "a container is cut short".to_string())
}

/// CRC-16/CCITT-FALSE, as a VBF stores it for each block
fn crc16(d: &[u8]) -> u16 {
    let mut c: u16 = 0xffff;
    for &b in d {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 };
        }
    }
    c
}

fn crc32(d: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in d {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// where the header's closing brace is: braces counted, texts in quotes and // comments passed over
fn header_end(raw: &[u8]) -> Option<usize> {
    let mut i = raw.windows(6).position(|w| w == b"header")?;
    i += raw[i..].iter().position(|&b| b == b'{')?;
    let mut depth = 0;
    while i < raw.len() {
        match raw[i] {
            b'/' if raw.get(i + 1) == Some(&b'/') => i += raw[i..].iter().position(|&b| b == b'\n')?,
            b'"' => i += 1 + raw[i + 1..].iter().position(|&b| b == b'"')?,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// a header field's value, as text
fn field(head: &str, name: &str) -> Option<String> {
    let at = head.find(name)?;
    let rest = head[at + name.len()..].trim_start().strip_prefix('=')?;
    Some(rest.split(';').next()?.trim().trim_matches('"').to_string())
}

/// The VBF's packing 0x10: a flag bit, 1 a byte as it is, 0 a place of 10 bits in a ring of 1024 bytes and a
/// length of 4 bits (plus 2). The ring starts as zeros and is written from place 1; place 0 ends the data.
fn unlzss(src: &[u8]) -> Vec<u8> {
    let (mut out, mut ring, mut r, mut bit) = (Vec::with_capacity(src.len() * 2), [0u8; 1024], 1usize, 0usize);
    let total = src.len() * 8;
    let get = |k: usize, bit: &mut usize| -> Option<usize> {
        if *bit + k > total {
            return None;
        }
        let mut v = 0;
        for _ in 0..k {
            v = v << 1 | (src[*bit >> 3] >> (7 - (*bit & 7)) & 1) as usize;
            *bit += 1;
        }
        Some(v)
    };
    while let Some(flag) = get(1, &mut bit) {
        if flag == 1 {
            let Some(c) = get(8, &mut bit) else { break };
            out.push(c as u8);
            ring[r] = c as u8;
            r = (r + 1) & 1023;
        } else {
            let Some(i) = get(10, &mut bit) else { break };
            if i == 0 {
                break;
            }
            let Some(j) = get(4, &mut bit) else { break };
            for k in 0..j + 2 {
                let c = ring[(i + k) & 1023];
                out.push(c);
                ring[r] = c;
                r = (r + 1) & 1023;
            }
        }
    }
    out
}

/// one LZ4 block onto `out`, whose last 64 KiB are its history
fn lz4(src: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    let bad = || "a packed chunk is damaged".to_string();
    let mut i = 0;
    let more = |i: &mut usize, n: &mut usize| -> Result<(), String> {
        loop {
            let b = *src.get(*i).ok_or_else(bad)?;
            *i += 1;
            *n += b as usize;
            if b != 255 {
                return Ok(());
            }
        }
    };
    while i < src.len() {
        let t = src[i];
        i += 1;
        let mut ll = (t >> 4) as usize;
        if ll == 15 {
            more(&mut i, &mut ll)?;
        }
        out.extend_from_slice(src.get(i..i + ll).ok_or_else(bad)?);
        i += ll;
        if i >= src.len() {
            break;
        }
        let off = *src.get(i).ok_or_else(bad)? as usize | (*src.get(i + 1).ok_or_else(bad)? as usize) << 8;
        i += 2;
        let mut ml = (t & 15) as usize;
        if ml == 15 {
            more(&mut i, &mut ml)?;
        }
        if off == 0 || off > out.len() {
            return Err(bad());
        }
        let s = out.len() - off;
        for k in 0..ml + 4 {
            out.push(out[s + k]);
        }
    }
    Ok(())
}

/// A "CMPF" container to the plain library. Head: 'CMPF', CRC-32 of the rest of the head, 11, the number of
/// entries, the table's size, the first data offset, the plain size; then for each entry {flash block of 128 KiB,
/// first page of 2 KiB in it, pages, CRC-32 of these pages}. Entry i is the plain bytes from i * 128 KiB on: chunks
/// of {length, one LZ4 block} that look back into the entry; an entry of a whole block is stored as it is.
fn uncmpf(d: &[u8]) -> Result<(Vec<u8>, usize, usize), String> {
    const PAGE: usize = 0x800;
    const ENTRY: usize = 0x20000;
    if d.get(..4) != Some(b"CMPF") {
        return Err("not an asset container (no 'CMPF' at its start)".into());
    }
    let (sum, count, total) = (le32(d, 4)?, le32(d, 12)? as usize, le32(d, 24)? as usize);
    if count > 1 << 16 || total > 1 << 30 || count * ENTRY < total {
        return Err("an asset container with a head that cannot be right".into());
    }
    if d.get(8..0x1c + 8 * count).map(crc32) != Some(sum) {
        return Err("an asset container whose head does not match its checksum".into());
    }
    let (mut out, mut right) = (Vec::with_capacity(total), 0);
    for i in 0..count {
        let row = 0x1c + 8 * i;
        let cut = || "a container is cut short".to_string();
        let r = d.get(row..row + 8).ok_or_else(cut)?;
        let (block, page, pages) = (u16::from_le_bytes([r[0], r[1]]) as usize, r[2] as usize, r[3] as usize);
        let (o, want) = ((block * 64 + page) * PAGE, ENTRY.min(total - i * ENTRY));
        let lies = d.get(o..o + pages * PAGE).ok_or_else(cut)?;
        right += (crc32(lies) == le32(d, row + 4)?) as usize;
        if pages == 64 {
            out.extend_from_slice(lies.get(..want).ok_or_else(cut)?);
            continue;
        }
        let (mut got, mut p) = (Vec::with_capacity(want), 0);
        while got.len() < want {
            let n = lies.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(cut)?;
            lz4(lies.get(p + 2..p + 2 + n).ok_or_else(cut)?, &mut got)?;
            p += 2 + n;
        }
        if got.len() != want {
            return Err(format!("entry {i} of an asset container unpacks to a wrong size"));
        }
        out.extend_from_slice(&got);
    }
    Ok((out, right, count))
}

/// the partition a block's address belongs to
fn partition(address: u32) -> Option<&'static str> {
    match address {
        0x1800_0000 => Some("swp5.lib"),
        0x2000_0000 => Some("swp7.lib"),
        0x1c00_0000 => Some("swp2.lib"),
        _ => None,
    }
}

/// The libraries of these update files into `to`. Says what it did with each file; an error if neither the
/// scenes' nor the fonts' library came out of them.
pub fn import(files: &[String], to: &Path) -> Result<(), String> {
    if files.is_empty() {
        return Err("ihu-dim import FILE.vbf ... [--to FOLDER]: the update files of a driver display (all of them is fine)".into());
    }
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut made = vec![];
    for f in files {
        let raw = std::fs::read(f).map_err(|e| format!("{f}: {e}"))?;
        let name = Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Some(end) = header_end(&raw) else {
            println!("{name}: not a VBF file, left out");
            continue;
        };
        let head = String::from_utf8_lossy(&raw[..end]).to_string();
        let packed = field(&head, "data_format_identifier").is_some_and(|v| v.trim_start_matches("0x").trim_start_matches('0') == "10");
        let (mut at, mut any) = (end, false);
        while let (Some(address), Some(len)) = (be32(&raw, at), be32(&raw, at + 4)) {
            let Some(data) = raw.get(at + 8..at + 8 + len as usize) else { break };
            let stored = raw.get(at + 8 + len as usize..at + 10 + len as usize).map(|b| u16::from_be_bytes([b[0], b[1]]));
            at += 10 + len as usize;
            let Some(lib) = partition(address) else { continue };
            any = true;
            let plain = if packed { unlzss(data) } else { data.to_vec() };
            // the block's check is taken over what it holds once unpacked
            if stored != Some(crc16(&plain)) && stored != Some(crc16(data)) {
                return Err(format!("{name}: the block at {address:#x} does not match its checksum: a damaged file"));
            }
            let (library, right, count) = uncmpf(&plain).map_err(|e| format!("{name}: {e}"))?;
            if right != count {
                return Err(format!("{name}: {} of {count} entries of its asset container do not match their checksums", count - right));
            }
            let file = to.join(lib);
            let part = file.with_extension("part");
            std::fs::write(&part, &library).and_then(|()| std::fs::rename(&part, &file)).map_err(|e| format!("{}: {e}", file.display()))?;
            println!("{name}: {lib}, {} bytes, {count} entries, all checks right", library.len());
            made.push(lib);
        }
        if !any {
            println!("{name}: no asset partition in it, left out");
        }
    }
    if !made.contains(&"swp5.lib") || !made.contains(&"swp7.lib") {
        return Err(format!("these files gave {}: the scenes (swp5.lib) and the fonts (swp7.lib) are both needed", if made.is_empty() { "no library".to_string() } else { made.join(", ") }));
    }
    println!("the display's assets are in {}", to.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checks_and_the_unpackers() {
        assert_eq!(crc16(b"123456789"), 0x29b1);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        // LZSS: a literal 'a' (1, 01100001), a copy from place 1 of length 2+1 (0, 0000000001, 0001), the end (0, place 0)
        let bits = "1" .to_string() + "01100001" + "0" + "0000000001" + "0001" + "0" + "0000000000";
        let mut bytes = vec![0u8; bits.len().div_ceil(8)];
        for (i, c) in bits.chars().enumerate() {
            bytes[i / 8] |= ((c == '1') as u8) << (7 - i % 8);
        }
        assert_eq!(unlzss(&bytes), b"aaaa");
        // LZ4: two literals "ab", then a match of 4 from 2 back
        let mut out = vec![];
        lz4(&[0x20, b'a', b'b', 2, 0], &mut out).unwrap();
        assert_eq!(out, b"ababab");
        assert!(lz4(&[0x00, 9, 0], &mut vec![]).is_err());
        assert_eq!(header_end(b"vbf_version = 2.6;\nheader { a = \"}\"; // }\n erase = { {1,2} }; }XX"), Some(63));
        assert_eq!(field("sw_part_type = DATA;\n data_format_identifier = 0x10;", "data_format_identifier").as_deref(), Some("0x10"));
        assert!(uncmpf(b"nope").is_err());
        assert_eq!(partition(0x1800_0000), Some("swp5.lib"));
    }
}
