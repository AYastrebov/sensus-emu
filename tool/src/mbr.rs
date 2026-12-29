//! The partition table of a disk file (the classic one, "dos"): reading it and writing ours. Own code, so that
//! no tool of one operating system is needed; what it writes is byte for byte what sfdisk wrote for the same
//! layout (a test compares them where sfdisk is installed).
use crate::conf::{err, Res};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const SECTOR: u64 = 512;
/// partitions start on a megabyte, and a logical one lies a megabyte behind its own small table
pub const ALIGN: u64 = 2048;

/// One row: where it starts and how long it is, in sectors; its type; whether it only holds the logical ones.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub start: u64,
    pub size: u64,
    pub kind: u8,
}
impl Part {
    pub fn container(&self) -> bool {
        matches!(self.kind, 0x05 | 0x0f | 0x85)
    }
    /// FAT of any kind: a disk of ours has type c, a real one may have another
    pub fn fat(&self) -> bool {
        matches!(self.kind, 0x01 | 0x04 | 0x06 | 0x0b | 0x0c | 0x0e)
    }
}

fn sector(f: &mut std::fs::File, at: u64) -> Option<[u8; 512]> {
    let mut b = [0u8; 512];
    f.seek(SeekFrom::Start(at.checked_mul(SECTOR)?)).ok()?;
    f.read_exact(&mut b).ok()?;
    (b[510] == 0x55 && b[511] == 0xaa).then_some(b)
}
fn row(b: &[u8; 512], n: usize) -> (u8, u64, u64) {
    let e = &b[446 + 16 * n..462 + 16 * n];
    (e[4], u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as u64, u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as u64)
}

/// The table's rows in its order: the primary ones (the container among them), then the logical ones.
/// Empty when the file has no table.
pub fn read(file: &Path) -> Res<Vec<Part>> {
    let mut f = std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let Some(first) = sector(&mut f, 0) else { return Ok(vec![]) };
    let mut parts = vec![];
    let mut outer = None;
    for n in 0..4 {
        let (kind, start, size) = row(&first, n);
        if kind == 0 || size == 0 {
            continue;
        }
        let p = Part { start, size, kind };
        if p.container() && outer.is_none() {
            outer = Some(start);
        }
        parts.push(p);
    }
    // the logical ones: a chain of small tables, each naming one partition and the next table
    if let Some(outer) = outer {
        let mut at = outer;
        for _ in 0..128 {
            let Some(b) = sector(&mut f, at) else { break };
            let (kind, start, size) = row(&b, 0);
            if kind != 0 && size != 0 {
                parts.push(Part { start: at + start, size, kind });
            }
            let (next_kind, next, _) = row(&b, 1);
            if next_kind == 0 || next == 0 {
                break;
            }
            at = outer + next;
        }
    }
    Ok(parts)
}

/// The partitions that hold data, in the table's order: the unit numbers them so (Part00 ..)
pub fn data(file: &Path) -> Res<Vec<Part>> {
    Ok(read(file)?.into_iter().filter(|p| !p.container()).collect())
}

/// cylinder, head, sector as the table wants them, for 255 heads and 63 sectors; what lies too far is the last
fn chs(lba: u64) -> [u8; 3] {
    let (c, h, s) = (lba / (255 * 63), (lba / 63) % 255, lba % 63 + 1);
    if c > 1023 {
        return [254, 0xff, 0xff];
    }
    [h as u8, (s as u8) | ((c >> 2) as u8 & 0xc0), c as u8]
}
fn entry(kind: u8, start: u64, size: u64, base: u64) -> [u8; 16] {
    let mut e = [0u8; 16];
    e[1..4].copy_from_slice(&chs(base + start));
    e[4] = kind;
    e[5..8].copy_from_slice(&chs(base + start + size - 1));
    e[8..12].copy_from_slice(&(start as u32).to_le_bytes());
    e[12..16].copy_from_slice(&(size as u32).to_le_bytes());
    e
}

/// A table of FAT partitions (type c) of these sizes in sectors, into a file that is long enough: up to three
/// primary ones; with more, the first three and a container over the rest of the file with the others in it.
/// Returns the partitions that hold data.
pub fn write(file: &Path, id: [u8; 4], sizes: &[u64]) -> Res<Vec<Part>> {
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let total = f.metadata().map_err(|e| e.to_string())?.len() / SECTOR;
    let primary = if sizes.len() > 4 { 3 } else { sizes.len() };
    let (mut made, mut at) = (vec![], ALIGN);
    let mut first = [0u8; 512];
    first[440..444].copy_from_slice(&id);
    for (n, &size) in sizes[..primary].iter().enumerate() {
        first[446 + 16 * n..462 + 16 * n].copy_from_slice(&entry(0x0c, at, size, 0));
        made.push(Part { start: at, size, kind: 0x0c });
        at += size;
    }
    let mut tables: Vec<(u64, [u8; 512])> = vec![];
    if primary < sizes.len() {
        let outer = at;
        if outer >= total {
            return err(format!("{}: too small for its partitions", file.display()));
        }
        first[446 + 16 * primary..462 + 16 * primary].copy_from_slice(&entry(0x05, outer, total - outer, 0));
        let logical = &sizes[primary..];
        let mut table = outer;
        for (n, &size) in logical.iter().enumerate() {
            let mut b = [0u8; 512];
            b[446..462].copy_from_slice(&entry(0x0c, ALIGN, size, table));
            made.push(Part { start: table + ALIGN, size, kind: 0x0c });
            let next = table + ALIGN + size;
            if let Some(&after) = logical.get(n + 1) {
                // the next small table, counted from the container's start; its length covers table and partition
                b[462..478].copy_from_slice(&entry(0x05, next - outer, ALIGN + after, outer));
            }
            b[510] = 0x55;
            b[511] = 0xaa;
            tables.push((table, b));
            table = next;
        }
        at = table;
    }
    if at > total {
        return err(format!("{}: too small for its partitions ({} sectors, {at} needed)", file.display(), total));
    }
    first[510] = 0x55;
    first[511] = 0xaa;
    tables.insert(0, (0, first));
    for (at, b) in tables {
        f.seek(SeekFrom::Start(at * SECTOR)).and_then(|_| f.write_all(&b)).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(made)
}

/// the table as text, a line for each row
pub fn list(file: &Path) -> Res<String> {
    let mut t = String::new();
    for (n, p) in read(file)?.iter().enumerate() {
        t += &format!("{:>2}  start {:>9}  {:>6} MiB  type {:x}{}\n", n + 1, p.start, p.size / 2048, p.kind, if p.container() { "  (holds the ones after it)" } else { "" });
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HDD: [u64; 9] = [1048576, 2097152, 4194304, 524288, 1048576, 1048576, 2097152, 524288, 524288];

    fn file(name: &str, sectors: u64) -> std::path::PathBuf {
        let f = std::env::temp_dir().join(format!("ihu-mbr-{}-{name}", std::process::id()));
        std::fs::File::create(&f).unwrap().set_len(sectors * 512).unwrap();
        f
    }

    #[test]
    fn what_is_written_is_read_again() {
        let f = file("own", 16777216);
        let made = write(&f, [1, 2, 3, 4], &HDD).unwrap();
        assert_eq!(made.len(), 9);
        assert_eq!(made.iter().map(|p| p.start).collect::<Vec<_>>(), [2048, 1050624, 3147776, 7344128, 7870464, 8921088, 9971712, 12070912, 12597248]);
        let all = read(&f).unwrap();
        assert_eq!(all.len(), 10);
        assert_eq!(all[3], Part { start: 7342080, size: 9435136, kind: 5 });
        assert_eq!(data(&f).unwrap(), made);
        // one partition, as a stick has
        let s = file("stick", 600000);
        assert_eq!(write(&s, [0; 4], &[600000 - 2048]).unwrap(), [Part { start: 2048, size: 597952, kind: 0x0c }]);
        assert!(write(&s, [0; 4], &[600000]).is_err());
        assert!(read(&file("empty", 100)).unwrap().is_empty());
        for n in ["own", "stick", "empty"] {
            let _ = std::fs::remove_file(std::env::temp_dir().join(format!("ihu-mbr-{}-{n}", std::process::id())));
        }
    }

    /// where sfdisk is installed: our table is its table, byte for byte
    #[test]
    fn the_same_bytes_as_sfdisk() {
        use std::io::Write as _;
        use std::process::{Command, Stdio};
        if Command::new("sfdisk").arg("--version").output().is_err() {
            return;
        }
        let (ours, theirs) = (file("a", 16777216), file("b", 16777216));
        let made = write(&ours, 0x1234_5678u32.to_le_bytes(), &HDD).unwrap();
        let layout = "label: dos\nlabel-id: 0x12345678\nsize=512M, type=c\nsize=1024M, type=c\nsize=2048M, type=c\ntype=5\nsize=256M, type=c\nsize=512M, type=c\nsize=512M, type=c\nsize=1024M, type=c\nsize=256M, type=c\nsize=256M, type=c\n";
        let mut c = Command::new("sfdisk").args(["-q", "--"]).arg(&theirs).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(layout.as_bytes()).unwrap();
        assert!(c.wait().unwrap().success());
        let (a, b) = (std::fs::File::open(&ours).unwrap(), std::fs::File::open(&theirs).unwrap());
        let get = |mut f: &std::fs::File, at: u64| {
            let mut s = [0u8; 512];
            f.seek(SeekFrom::Start(at * 512)).unwrap();
            f.read_exact(&mut s).unwrap();
            s.to_vec()
        };
        assert_eq!(get(&a, 0), get(&b, 0), "the first sector");
        for p in &made[3..] {
            assert_eq!(get(&a, p.start - ALIGN), get(&b, p.start - ALIGN), "the small table before {}", p.start);
        }
        let _ = (std::fs::remove_file(ours), std::fs::remove_file(theirs));
    }
}
