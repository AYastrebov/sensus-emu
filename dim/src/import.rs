//! `ihu-dim import FILE ...`: the asset libraries out of a driver display's update files.
//!
//! A user brings their own files; nothing of a display is part of this program. The way, all read from the bytes
//! of such files: a VBF is a text header, then blocks of {address, length, data, CRC-16}. A block of an asset
//! partition is packed twice: the VBF's own packing (data format 0x10: a bit-stream LZSS), and inside it a
//! "CMPF" container of LZ4 chunks laid out as on the display's flash. What comes out is the plain library that
//! `assetlib.rs` reads. The partition is told by the block's address: swp5 holds scenes and bitmaps, swp7 fonts.
use std::path::{Path, PathBuf};

fn be32(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}
fn le32(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "a container is cut short".to_string())
}

/// CRC-16/CCITT-FALSE, as a VBF stores it for each block
fn crc16(d: &[u8]) -> u16 {
    let mut c: u16 = 0xffff;
    for &b in d {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 {
                (c << 1) ^ 0x1021
            } else {
                c << 1
            };
        }
    }
    c
}

fn crc32(d: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in d {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xedb8_8320
            } else {
                c >> 1
            };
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
            b'/' if raw.get(i + 1) == Some(&b'/') => {
                i += raw[i..].iter().position(|&b| b == b'\n')?
            }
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
    let (mut out, mut ring, mut r, mut bit) = (
        Vec::with_capacity(src.len() * 2),
        [0u8; 1024],
        1usize,
        0usize,
    );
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
        let off = *src.get(i).ok_or_else(bad)? as usize
            | (*src.get(i + 1).ok_or_else(bad)? as usize) << 8;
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
        let (block, page, pages) = (
            u16::from_le_bytes([r[0], r[1]]) as usize,
            r[2] as usize,
            r[3] as usize,
        );
        let (o, want) = ((block * 64 + page) * PAGE, ENTRY.min(total - i * ENTRY));
        let lies = d.get(o..o + pages * PAGE).ok_or_else(cut)?;
        right += (crc32(lies) == le32(d, row + 4)?) as usize;
        if pages == 64 {
            out.extend_from_slice(lies.get(..want).ok_or_else(cut)?);
            continue;
        }
        let (mut got, mut p) = (Vec::with_capacity(want), 0);
        while got.len() < want {
            let n = lies
                .get(p..p + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
                .ok_or_else(cut)?;
            lz4(lies.get(p + 2..p + 2 + n).ok_or_else(cut)?, &mut got)?;
            p += 2 + n;
        }
        if got.len() != want {
            return Err(format!(
                "entry {i} of an asset container unpacks to a wrong size"
            ));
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

fn is(f: &Path, extension: &str) -> bool {
    f.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(extension))
}

/// the .vbf files in a folder and in the folders below it, in the order of their names
fn below(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut all: Vec<_> = std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .flatten()
        .collect();
    all.sort_by_key(|e| e.file_name());
    for e in all {
        // "._name" beside a file is a Mac's note about it, not the file; a link is not followed
        let Ok(kind) = e.file_type() else { continue };
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if kind.is_dir() && depth > 0 {
            below(&e.path(), depth - 1, found)?;
        } else if kind.is_file() && is(&e.path(), "vbf") {
            found.push(e.path());
        }
    }
    Ok(())
}

/// the .vbf files meant by what the user named: files, folders that hold them, .zip files (unpacked into `scratch`)
fn update_files(given: &[String], scratch: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = vec![];
    for (i, g) in given.iter().enumerate() {
        let (path, before) = (Path::new(g), files.len());
        if path.is_dir() {
            below(path, 4, &mut files)?;
        } else if !path.is_file() {
            return Err(format!("{g}: no such file"));
        } else if is(path, "vbf") {
            files.push(path.to_path_buf());
        } else if is(path, "zip") {
            let to = scratch.join(i.to_string());
            std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
            println!(
                "{}: unpacking",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            // the .vbf files only, however they are written; an empty password, so that it never waits for one
            let done = std::process::Command::new("unzip")
                .args(["-q", "-o", "-C", "-P", ""])
                .arg(std::path::absolute(path).map_err(|e| format!("{g}: {e}"))?)
                .arg("*.vbf")
                .arg("-d")
                .arg(&to)
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|e| {
                    format!("unzip: {e}: install it, or name the .vbf files themselves")
                })?;
            match done.status.code() {
                Some(0) => {}
                Some(11) => return Err(format!("{g}: no .vbf file in it")),
                _ => {
                    return Err(format!(
                        "{g}: cannot be unpacked: {}",
                        String::from_utf8_lossy(&done.stderr).trim()
                    ))
                }
            }
            below(&to, 8, &mut files)?;
        } else {
            return Err(format!("{g}: neither a .vbf nor a .zip nor a folder"));
        }
        if files.len() == before {
            return Err(format!("{g}: no .vbf file in it"));
        }
    }
    Ok(files)
}

/// The libraries of these update files (.vbf, a .zip or a folder of them) into `to`. Says what it did with each
/// file. The libraries that were there are replaced only when the scenes' and the fonts' both came out whole.
pub fn import(given: &[String], to: &Path) -> Result<(), String> {
    if given.is_empty() {
        return Err("ihu-dim import FILE ... [--to FOLDER]: the update files of a driver display: .vbf files (all of them is fine), or a .zip or a folder with them".into());
    }
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    // beside the libraries: what is written there is moved into place, not copied
    let scratch = to.join(format!(".import-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let done = update_files(given, &scratch)
        .and_then(|files| libraries(&files, &scratch))
        .and_then(|made| {
            for lib in made {
                std::fs::rename(scratch.join(lib), to.join(lib))
                    .map_err(|e| format!("{}: {e}", to.join(lib).display()))?;
            }
            println!("the display's assets are in {}", to.display());
            Ok(())
        });
    let _ = std::fs::remove_dir_all(&scratch);
    done
}

/// the libraries of these files, written into `to`: their names
fn libraries(files: &[PathBuf], to: &Path) -> Result<Vec<&'static str>, String> {
    let mut made = vec![];
    for f in files {
        let raw = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let Some(end) = header_end(&raw) else {
            println!("{name}: not a VBF file, left out");
            continue;
        };
        let head = String::from_utf8_lossy(&raw[..end]).to_string();
        let packed = field(&head, "data_format_identifier")
            .is_some_and(|v| v.trim_start_matches("0x").trim_start_matches('0') == "10");
        let (mut at, mut any) = (end, false);
        while let (Some(address), Some(len)) = (be32(&raw, at), be32(&raw, at + 4)) {
            let Some(data) = raw.get(at + 8..at + 8 + len as usize) else {
                break;
            };
            let stored = raw
                .get(at + 8 + len as usize..at + 10 + len as usize)
                .map(|b| u16::from_be_bytes([b[0], b[1]]));
            at += 10 + len as usize;
            let Some(lib) = partition(address) else {
                continue;
            };
            any = true;
            let plain = if packed { unlzss(data) } else { data.to_vec() };
            // the block's check is taken over what it holds once unpacked
            if stored != Some(crc16(&plain)) && stored != Some(crc16(data)) {
                return Err(format!(
                    "{name}: the block at {address:#x} does not match its checksum: a damaged file"
                ));
            }
            let (library, right, count) = uncmpf(&plain).map_err(|e| format!("{name}: {e}"))?;
            if right != count {
                return Err(format!("{name}: {} of {count} entries of its asset container do not match their checksums", count - right));
            }
            let file = to.join(lib);
            std::fs::write(&file, &library).map_err(|e| format!("{}: {e}", file.display()))?;
            println!(
                "{name}: {lib}, {} bytes, {count} entries, all checks right",
                library.len()
            );
            if !made.contains(&lib) {
                made.push(lib);
            }
        }
        if !any {
            println!("{name}: no asset partition in it, left out");
        }
    }
    if !made.contains(&"swp5.lib") || !made.contains(&"swp7.lib") {
        return Err(format!(
            "these files gave {}: the scenes (swp5.lib) and the fonts (swp7.lib) are both needed",
            if made.is_empty() {
                "no library".to_string()
            } else {
                made.join(", ")
            }
        ));
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checks_and_the_unpackers() {
        assert_eq!(crc16(b"123456789"), 0x29b1);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        // LZSS: a literal 'a' (1, 01100001), a copy from place 1 of length 2+1 (0, 0000000001, 0001), the end (0, place 0)
        let bits = "1".to_string() + "01100001" + "0" + "0000000001" + "0001" + "0" + "0000000000";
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
        assert_eq!(
            header_end(b"vbf_version = 2.6;\nheader { a = \"}\"; // }\n erase = { {1,2} }; }XX"),
            Some(63)
        );
        assert_eq!(
            field(
                "sw_part_type = DATA;\n data_format_identifier = 0x10;",
                "data_format_identifier"
            )
            .as_deref(),
            Some("0x10")
        );
        assert!(uncmpf(b"nope").is_err());
        assert_eq!(partition(0x1800_0000), Some("swp5.lib"));
    }

    /// a VBF with one asset block: a container of one entry that is stored as it is
    fn vbf(address: u32, fill: u8) -> Vec<u8> {
        const BLOCK: usize = 0x20000;
        let lies = vec![fill; BLOCK];
        let mut c = vec![0u8; BLOCK];
        c.extend_from_slice(&lies);
        let mut put = |at: usize, v: u32| c[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(8, 11);
        put(12, 1);
        put(24, BLOCK as u32);
        put(0x1c, 1 | 64 << 24);
        put(0x20, crc32(&lies));
        let sum = crc32(&c[8..0x24]);
        c[..4].copy_from_slice(b"CMPF");
        c[4..8].copy_from_slice(&sum.to_le_bytes());
        let mut f = b"vbf_version = 2.6; header { data_format_identifier = 0x00; }".to_vec();
        f.extend_from_slice(&address.to_be_bytes());
        f.extend_from_slice(&(c.len() as u32).to_be_bytes());
        f.extend_from_slice(&c);
        f.extend_from_slice(&crc16(&c).to_be_bytes());
        f
    }

    #[test]
    fn files_a_folder_or_a_zip_and_all_or_nothing() {
        let dir = std::env::temp_dir().join(format!("ihu-dim-import-{}", std::process::id()));
        let (src, to) = (dir.join("with space/deep"), dir.join("assets"));
        std::fs::create_dir_all(&src).unwrap();
        let text = |p: &Path| p.to_string_lossy().to_string();
        std::fs::write(src.join("a.vbf"), vbf(0x1800_0000, 1)).unwrap();
        std::fs::write(src.join("B.VBF"), vbf(0x2000_0000, 2)).unwrap();
        std::fs::write(src.join("._a.vbf"), b"a Mac's note").unwrap();
        std::fs::write(src.join("other.txt"), b"x").unwrap();
        let first = |lib: &str| std::fs::read(to.join(lib)).unwrap()[0];
        import(&[text(&src.join("a.vbf")), text(&src.join("B.VBF"))], &to).unwrap();
        assert_eq!((first("swp5.lib"), first("swp7.lib")), (1, 2));

        // a folder above them; the libraries are replaced
        std::fs::write(src.join("a.vbf"), vbf(0x1800_0000, 3)).unwrap();
        import(&[text(&dir.join("with space"))], &to).unwrap();
        assert_eq!(first("swp5.lib"), 3);

        // the second file is damaged, or missing: what was there stays, both of it, and nothing else is left
        std::fs::write(src.join("a.vbf"), vbf(0x1800_0000, 4)).unwrap();
        let mut bad = vbf(0x2000_0000, 5);
        let n = bad.len();
        bad[n - 100] ^= 1;
        std::fs::write(src.join("bad.vbf"), bad).unwrap();
        assert!(
            import(&[text(&src.join("a.vbf")), text(&src.join("bad.vbf"))], &to)
                .unwrap_err()
                .contains("checksum")
        );
        assert!(import(&[text(&src.join("a.vbf"))], &to)
            .unwrap_err()
            .contains("both needed"));
        assert!(
            import(&[text(&src.join("other.txt"))], &to).is_err()
                && import(&[text(&src.join("none.vbf"))], &to).is_err()
        );
        assert_eq!((first("swp5.lib"), first("swp7.lib")), (3, 2));
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 2);

        // a zip, where there is a program to make one
        std::fs::remove_file(src.join("bad.vbf")).unwrap();
        let zip = |name: &str, what: &str| {
            std::process::Command::new("zip")
                .args(["-q", "-r", name, what])
                .current_dir(&dir)
                .status()
                .is_ok_and(|s| s.success())
        };
        if zip("all [1].zip", "with space") && zip("none.zip", "with space/deep/other.txt") {
            import(&[text(&dir.join("all [1].zip"))], &to).unwrap();
            assert_eq!((first("swp5.lib"), first("swp7.lib")), (4, 2));
            assert!(import(&[text(&dir.join("none.zip"))], &to)
                .unwrap_err()
                .contains("no .vbf"));
            std::fs::write(dir.join("broken.zip"), b"not a zip").unwrap();
            assert!(import(&[text(&dir.join("broken.zip"))], &to)
                .unwrap_err()
                .contains("cannot be unpacked"));
            assert_eq!(std::fs::read_dir(&to).unwrap().count(), 2);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
