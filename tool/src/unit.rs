//! Units: one folder in units/ for each eMMC dump that was imported. The emulator ships without any dump; a user
//! brings their own (`ihu import`), and everything that depends on it is made then and kept there:
//!
//!   units/NAME/unit.toml   where the dump is, its size and hash, which OS image was taken
//!   units/NAME/image.nb0   that OS image, unpacked: what the machine starts
//!   units/NAME/image.tab   what the machine must know about this image (addresses for the graphics stand-in)
//!   units/NAME/emmc.img    the dump, only if it was put together from parts or copied on request
//!
//! All of it is from a car's unit: private, like the dump.
use crate::conf::{self, err, Res};
use crate::rom;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Info {
    /// what was given to `ihu import`
    pub source: String,
    /// the file the machine opens as the eMMC (never written: a unit that remembers works on a copy)
    pub emmc: String,
    pub emmc_size: u64,
    pub emmc_sha256: String,
    /// A, B, C by their order in the dump
    pub image: String,
    pub image_offset: u64,
    pub image_sha256: String,
    pub image_built: String,
    pub image_modules: usize,
    /// false: this image's display driver has no wake flag that was found, so touches will not arrive
    pub touch: bool,
    pub imported: String,
}

pub struct Unit {
    pub name: String,
    pub dir: PathBuf,
    pub info: Info,
}
impl Unit {
    pub fn emmc(&self) -> PathBuf {
        PathBuf::from(&self.info.emmc)
    }
    pub fn image(&self) -> PathBuf {
        self.dir.join("image.nb0")
    }
    pub fn table(&self) -> PathBuf {
        self.dir.join("image.tab")
    }
    /// what is missing or does not fit; empty if the unit can be started
    pub fn faults(&self, deep: bool) -> Vec<String> {
        let mut f = vec![];
        match std::fs::metadata(self.emmc()) {
            Err(_) => f.push(format!("its dump is gone: {} (import it again from where it is now)", self.info.emmc)),
            Ok(m) if m.len() != self.info.emmc_size => f.push(format!("its dump has another size than at the import: {}", self.info.emmc)),
            Ok(_) => {}
        }
        let table = std::fs::read_to_string(self.table()).unwrap_or_default();
        if !self.image().exists() {
            f.push("its OS image is gone (import again)".into());
        } else if !table.contains(&self.info.image_sha256) {
            f.push("its table is not of its image (import again)".into());
        } else if deep && crate::ops::sha256(&self.image()).ok().as_deref() != Some(&self.info.image_sha256) {
            f.push("its OS image has changed since the import (import again)".into());
        }
        f
    }
}

pub fn dir() -> PathBuf {
    conf::root().join("units")
}

/// a unit's name is a folder's name in units/ and nothing else: no way out of that folder, no hidden one
fn named(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn list() -> Vec<String> {
    // a folder of an import that is under way (.NAME.importing) has a unit.toml at its end and is no unit
    let mut v: Vec<String> = std::fs::read_dir(dir()).into_iter().flatten().flatten().filter(|e| e.path().join("unit.toml").exists()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| named(n)).collect();
    v.sort();
    v
}

/// The unit of that name; with an empty name the only one there is.
pub fn open(name: &str) -> Res<Unit> {
    let name = match (name, list().as_slice()) {
        ("", []) => return err("no unit yet. This program comes without one: give it the eMMC dump of your own unit with `ihu import DUMP` (a file, or the folder that ihu-dump wrote)"),
        ("", [one]) => one.clone(),
        ("", many) => return err(format!("there are {} units ({}): name one with --unit NAME, or unit = \"NAME\" in ihu.toml", many.len(), many.join(", "))),
        (n, _) => n.to_string(),
    };
    let d = dir().join(&name);
    let none = || format!("no unit \"{name}\" (there {}: {})", if list().len() == 1 { "is" } else { "are" }, if list().is_empty() { "none".into() } else { list().join(", ") });
    if !named(&name) {
        return err(none());
    }
    let text = std::fs::read_to_string(d.join("unit.toml")).map_err(|_| none())?;
    let info: Info = toml::from_str(&text).map_err(|e| format!("{}: {}", d.join("unit.toml").display(), e.message()))?;
    Ok(Unit { name, dir: d, info })
}

fn crc32(table: &[u32; 256], crc: u32, data: &[u8]) -> u32 {
    data.iter().fold(crc, |c, &b| table[((c ^ b as u32) & 255) as usize] ^ (c >> 8))
}
fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    for (i, x) in t.iter_mut().enumerate() {
        *x = (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 });
    }
    t
}

fn date(t: u64) -> String {
    let (y, m, d, ..) = crate::vcm::civil(t);
    format!("{y:04}-{m:02}-{d:02}")
}

/// What ihu-dump's manifest.txt says: the parts in their order (name, bytes, CRC-32). Every line must be one
/// that is known: a part left out because its line was damaged would give a dump with a hole that nothing shows.
///
///   ihu-dump 0.3  DSK0 (eMMC) image  2020-01-02 03:04:05Z          said about the dump: not read
///   total sectors 13434880 x 512 = 6560 MiB                         the parts must add up to it
///   read 4 sectors/IOCTL, ...   reassemble: cat ...   # ...         not read
///   DSK0.000  2097152 sectors  1073741824 bytes  crc32 5c3f2f8a     a part
fn manifest(text: &str) -> Res<Vec<(String, u64, u32)>> {
    let mut parts: Vec<(String, u64, u32)> = vec![];
    let mut total = None;
    for (n, l) in text.lines().enumerate() {
        let bad = |why: &str| format!("manifest.txt line {}: {why}: {}", n + 1, l.trim());
        let number = |t: &str| t.parse::<u64>().ok().filter(|_| t.bytes().all(|b| b.is_ascii_digit()));
        let w: Vec<&str> = l.split_whitespace().collect();
        match w.as_slice() {
            [] => {}
            [first, ..] if first.starts_with('#') || ["ihu-dump", "read", "reassemble:"].contains(first) => {}
            ["total", "sectors", count, "x", size, ..] => {
                let bytes = number(count).zip(number(size)).and_then(|(c, s)| c.checked_mul(s)).ok_or_else(|| bad("the dump's size is not understood"))?;
                if total.replace(bytes).is_some() {
                    return Err(bad("the dump's size is named twice"));
                }
            }
            [name, sectors, "sectors", bytes, "bytes", "crc32", crc] => {
                // a part is a file of the dump's folder: no path, nothing hidden, not the manifest itself
                if name.contains(['/', '\\']) || name.starts_with('.') || name.eq_ignore_ascii_case("manifest.txt") {
                    return Err(bad("a part must be a file of the dump's folder"));
                }
                if parts.iter().any(|p| p.0 == *name) {
                    return Err(bad("this part is named twice"));
                }
                let (Some(sectors), Some(bytes)) = (number(sectors), number(bytes)) else { return Err(bad("the part's size is not understood")) };
                if bytes == 0 || sectors.checked_mul(512) != Some(bytes) {
                    return Err(bad("the part's sectors and bytes do not agree"));
                }
                let crc = u32::from_str_radix(crc, 16).ok().filter(|_| crc.len() == 8 && crc.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(|| bad("the part's crc32 is not 8 hexadecimal digits"))?;
                parts.push((name.to_string(), bytes, crc));
            }
            _ => return Err(bad("this line is not understood (the manifest is damaged, or of an ihu-dump that this program does not know)")),
        }
    }
    if parts.is_empty() {
        return err("manifest.txt names no parts (lines like: DSK0.000  2097152 sectors  1073741824 bytes  crc32 5c3f2f8a)");
    }
    let sum = parts.iter().try_fold(0u64, |a, p| a.checked_add(p.1)).ok_or("manifest.txt: the parts' sizes are not sizes")?;
    if let Some(total) = total.filter(|t| *t != sum) {
        return err(format!("manifest.txt names parts of {sum} bytes in all, and a dump of {total} bytes: a part's line is missing, or the manifest is damaged"));
    }
    Ok(parts)
}

/// A dump as ihu-dump leaves it: a folder with manifest.txt and the parts it names, each with its size and CRC-32.
/// Every part is checked while it is written into one file; a part that does not match stops the import.
fn assemble(folder: &Path, to: &Path) -> Res<()> {
    let parts = manifest(&std::fs::read_to_string(folder.join("manifest.txt")).map_err(|e| format!("{}: {e}", folder.join("manifest.txt").display()))?)?;
    // before hours of copying: each part is there, a plain file (no link to elsewhere, no device), of its size
    for (name, bytes, _) in &parts {
        let file = folder.join(name);
        let m = std::fs::symlink_metadata(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        if !m.is_file() {
            return err(format!("{} is not a plain file", file.display()));
        }
        if m.len() != *bytes {
            return err(format!("{name} is {} bytes and manifest.txt says {bytes}: the copy of the dump is damaged", m.len()));
        }
    }
    let table = crc_table();
    let tmp = to.with_extension("part");
    let copied = (|| -> Res<()> {
        let mut out = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let mut buf = vec![0u8; 1 << 20];
        for (name, bytes, want) in &parts {
            eprintln!("  {name}: checking and copying {} MiB", bytes >> 20);
            // no more than the manifest says is read, whatever the file has become since it was looked at
            let mut f = std::fs::File::open(folder.join(name)).map_err(|e| format!("{}: {e}", folder.join(name).display()))?.take(*bytes);
            let (mut crc, mut n) = (!0u32, 0u64);
            loop {
                let k = f.read(&mut buf).map_err(|e| format!("{name}: {e}"))?;
                if k == 0 {
                    break;
                }
                crc = crc32(&table, crc, &buf[..k]);
                n += k as u64;
                out.write_all(&buf[..k]).map_err(|e| format!("{}: {e}", tmp.display()))?;
            }
            if n != *bytes || !crc != *want {
                return err(format!("{name} is not what manifest.txt says (size {n}, wanted {bytes}; crc32 {:08x}, wanted {want:08x}): the copy of the dump is damaged", !crc));
            }
        }
        out.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, to).map_err(|e| e.to_string())
    })();
    if copied.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    copied
}

pub struct Import {
    pub source: PathBuf,
    pub name: String,
    /// A, B, C; None: the fullest and newest
    pub image: Option<String>,
    pub copy: bool,
    pub replace: bool,
}

/// A, B, C by the order in the dump; a dump made to have more than 26 gets numbers
fn letter(i: usize) -> String {
    if i < 26 { ((b'A' + i as u8) as char).to_string() } else { format!("#{}", i + 1) }
}

/// Make a unit from a dump. Reads the dump, never writes it. Prints what it finds.
pub fn import(o: &Import) -> Res<Unit> {
    let name = if o.name.is_empty() { "unit".to_string() } else { o.name.clone() };
    if !named(&name) {
        return err("a unit's name is letters, digits, - and _");
    }
    let d = dir().join(&name);
    if !o.replace && d.join("unit.toml").exists() {
        return err(format!("there is a unit \"{name}\" already: another --name, or --replace"));
    }
    if !o.replace && d.exists() {
        // not made by an import, so not ours to remove unasked
        return err(format!("{} is there and is no unit: another --name, or --replace to put the unit in its place", d.display()));
    }
    let source = crate::sys::plain(o.source.canonicalize().map_err(|e| format!("{}: {e}", o.source.display()))?);
    std::fs::create_dir_all(dir()).map_err(|e| format!("{}: {e}", dir().display()))?;
    // one import of a name at a time. The lock is beside the folder it guards, and taken before that folder is
    // cleaned: a second import must not remove the first one's work under it.
    let _lock = conf::Lock::alone(&dir().join(format!(".{name}.lock")), "this import")?;
    // --replace removes the old unit's folder. If the dump is that unit's own copy, it is moved across at the
    // end; anything else in there would be lost with the folder, and is refused.
    let old = d.canonicalize().ok().map(crate::sys::plain);
    let kept = old.as_ref().is_some_and(|x| source == x.join("emmc.img")) && source.is_file();
    if old.as_ref().is_some_and(|x| source.starts_with(x)) && !kept {
        return err(format!("{} lies in the folder of the unit \"{name}\", which is replaced as a whole: move the dump out of it first", source.display()));
    }
    // everything is made beside the final place and moved there at the end: a failed import leaves no half unit
    let work = dir().join(format!(".{name}.importing"));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let done = (|| -> Res<Info> {
        let mut own = kept;
        let emmc = if source.is_dir() && source.join("manifest.txt").exists() {
            eprintln!("a folder of parts with a manifest: putting them together");
            assemble(&source, &work.join("emmc.img"))?;
            own = true;
            work.join("emmc.img")
        } else {
            let file = if source.is_dir() {
                let mut images: Vec<PathBuf> = std::fs::read_dir(&source).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x == "img" || x == "bin").unwrap_or(false)).collect();
                match images.len() {
                    1 => images.remove(0),
                    0 => return err("that folder has neither a manifest.txt with parts (ihu-dump) nor an .img file"),
                    _ => return err("that folder has several .img files: name the one that is the eMMC"),
                }
            } else {
                source.clone()
            };
            if o.copy && !kept {
                eprintln!("copying the dump");
                crate::sys::copy(&file, &work.join("emmc.img"))?;
                own = true;
                work.join("emmc.img")
            } else {
                file
            }
        };
        let size = std::fs::metadata(&emmc).map_err(|e| format!("{}: {e}", emmc.display()))?.len();
        if size < 64 << 20 || size % 512 != 0 {
            return err(format!("{} is {size} bytes: not a whole eMMC (a multiple of 512, several GiB)", emmc.display()));
        }
        let mut f = std::fs::File::open(&emmc).map_err(|e| format!("{}: {e}", emmc.display()))?;
        let mut mbr = [0u8; 512];
        f.read_exact(&mut mbr).map_err(|e| e.to_string())?;
        let parts = (0..4).filter(|i| mbr[446 + 16 * i + 4] != 0).count();
        if mbr[510..] != [0x55, 0xaa] || parts == 0 {
            return err("the file has no partition table at its start: it is not a dump of the whole eMMC (one partition alone is not enough: the OS images lie outside the partitions)");
        }
        eprintln!("{} MiB, {parts} partitions; looking for OS images", size >> 20);
        let (found, dropped) = rom::find(&mut f)?;
        for x in &dropped {
            eprintln!("  {x}");
        }
        if found.is_empty() {
            return err(format!(
                "no OS image {} in it (looked at every 4 MiB for packed Windows CE images). If the unit could not read parts of its eMMC, they may lie there",
                if dropped.is_empty() { "found" } else { "that can be taken" }
            ));
        }
        for (i, x) in found.iter().enumerate() {
            eprintln!("  image {} at {:#x}: {} MiB unpacked, {} modules, {} files, built {}", letter(i), x.offset, x.image.d.len() >> 20, x.image.modules.len(), x.image.files, date(x.image.built() as u64));
        }
        let pick = match &o.image {
            Some(l) => (0..found.len()).find(|&i| letter(i).eq_ignore_ascii_case(l)).ok_or(format!("no image {l} in this dump"))?,
            // the full system has several hundred modules, a recovery image fewer: the fullest, then the newest, then the last
            None => (0..found.len()).max_by_key(|&i| (found[i].image.modules.len(), found[i].image.built(), i)).unwrap(),
        };
        let x = &found[pick];
        // said, not only done: which of two full systems the unit itself starts is not known here
        let why = if o.image.is_some() {
            " (named with --image)".to_string()
        } else if found.len() == 1 {
            String::new()
        } else {
            let most = x.image.modules.len();
            let equals: Vec<usize> = (0..found.len()).filter(|&i| i != pick && found[i].image.modules.len() == most).collect();
            let among = match equals.as_slice() {
                [] => String::new(),
                e if e.iter().all(|&i| found[i].image.built() == x.image.built()) => format!("; {} has as many and is as new, and the last one is taken", e.iter().map(|&i| letter(i)).collect::<Vec<_>>().join(", ")),
                e => format!("; {} has as many, and this is the newest build", e.iter().map(|&i| letter(i)).collect::<Vec<_>>().join(", ")),
            };
            format!(": it has the most modules, {most}{among}. Another one with --image")
        };
        eprintln!("taking image {}{why}", letter(pick));
        let (table, notes) = x.image.table_noted().map_err(|e| format!("image {}: {e}", letter(pick)))?;
        let touch = table.contains("\nlvs_awake ");
        for n in &notes {
            eprintln!("  note: {n}");
        }
        std::fs::write(work.join("image.nb0"), &x.image.d).map_err(|e| e.to_string())?;
        std::fs::write(work.join("image.tab"), table).map_err(|e| e.to_string())?;
        eprintln!("taking the dump's hash, so that a later change of it is noticed");
        let hash = crate::ops::sha256(&emmc)?;
        let info = Info {
            source: source.to_string_lossy().into_owned(),
            emmc: if own { d.join("emmc.img").to_string_lossy().into_owned() } else { emmc.to_string_lossy().into_owned() },
            emmc_size: size,
            emmc_sha256: hash,
            image: letter(pick),
            image_offset: x.offset,
            image_sha256: x.image.sha256(),
            image_built: date(x.image.built() as u64),
            image_modules: x.image.modules.len(),
            touch,
            imported: date(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs()).unwrap_or(0)),
        };
        let head = "# A unit of `ihu`: made by `ihu import` from an eMMC dump. Private, like the dump.\n";
        std::fs::write(work.join("unit.toml"), format!("{head}{}", toml::to_string(&info).map_err(|e| e.to_string())?)).map_err(|e| e.to_string())?;
        Ok(info)
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_dir_all(&work);
        return Err(e);
    }
    // The new unit is whole in its work folder. Now the swap, each step undone if a later one fails: the old
    // unit goes aside under another name, the new one takes its place, and only then is the old one removed.
    let (own_copy, aside) = (work.join("emmc.img"), dir().join(format!(".{name}.replaced")));
    let moved = (|| -> Res<()> {
        if kept {
            std::fs::rename(&source, &own_copy).map_err(|e| format!("{}: {e}", source.display()))?;
        }
        let _ = std::fs::remove_dir_all(&aside);
        let had = d.exists();
        let swapped = (|| -> Res<()> {
            if had {
                std::fs::rename(&d, &aside).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::rename(&work, &d).map_err(|e| {
                if had {
                    let _ = std::fs::rename(&aside, &d);
                }
                format!("{}: {e}", d.display())
            })
        })();
        if swapped.is_err() && kept {
            let _ = std::fs::rename(&own_copy, &source);
        }
        swapped
    })();
    if let Err(e) = moved {
        let _ = std::fs::remove_dir_all(&work);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&aside);
    if d.join("emmc.img").exists() {
        // our own copy of the dump is still never written: say so to the file system too
        let _ = crate::sys::writable(&d.join("emmc.img"), false);
    }
    open(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_the_usual_one() {
        assert_eq!(!crc32(&crc_table(), !0, b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn names_stay_in_the_units_folder() {
        assert!(named("mine") && named("xc90_2019-a"));
        for n in ["", ".", "..", "../x", "a/b", ".mine.importing", "a b", "ü"] {
            assert!(!named(n), "{n}");
        }
        assert_eq!((letter(0), letter(25), letter(26), letter(300)), ("A".into(), "Z".into(), "#27".into(), "#301".into()));
    }

    const HEAD: &str = "ihu-dump 0.3  DSK0 (eMMC) image  2020-01-02 03:04:05Z\ntotal sectors 6 x 512 = 0 MiB\nread 4 sectors/IOCTL, 2 part(s) of up to 1024 MiB, 0 unreadable sector(s)\nreassemble: cat DSK0.000 DSK0.001 ... > DSK0.img\n\n";

    #[test]
    fn a_manifest_is_read_whole() {
        let good = format!("{HEAD}DSK0.000  4 sectors  2048 bytes  crc32 5c3f2f8a\r\nDSK0.001  2 sectors  1024 bytes  crc32 01D4ABF1\n# a remark\n");
        assert_eq!(manifest(&good).unwrap(), [("DSK0.000".to_string(), 2048, 0x5c3f_2f8a), ("DSK0.001".to_string(), 1024, 0x01d4_abf1)]);
        // without a total the parts are taken as they are
        assert_eq!(manifest("a.000 1 sectors 512 bytes crc32 00000000\n").unwrap().len(), 1);
    }

    #[test]
    fn a_damaged_manifest_stops_the_import() {
        let part = "DSK0.000  4 sectors  2048 bytes  crc32 5c3f2f8a\n";
        let refused = |text: &str, why: &str| {
            let e = manifest(text).unwrap_err();
            assert!(e.contains(why), "{e}");
        };
        refused(HEAD, "names no parts");
        refused(&format!("{HEAD}{part}"), "a part's line is missing"); // 4 of the 6 sectors
        refused(&format!("{HEAD}{part}DSK0.001  2 sectors  1024 bytes  crc32\n"), "line 7");
        refused(&format!("{HEAD}{part}DSK0.001  2 sectors  1024 byt"), "not understood");
        refused(&format!("{part}DSK0.001  2 sectors  1000 bytes  crc32 01d4abf1\n"), "do not agree");
        refused(&format!("{part}DSK0.001  2 sectors  1024 bytes  crc32 1d4abf1\n"), "8 hexadecimal digits");
        refused(&format!("{part}DSK0.001  2 sectors  1024 bytes  crc32 +1d4abf1\n"), "8 hexadecimal digits");
        refused(&format!("{part}{part}"), "twice");
        refused(&format!("{part}total sectors 4 x 512\ntotal sectors 4 x 512\n"), "twice");
        refused("something else\n", "not understood");
        for name in ["/dev/zero", "../DSK0.000", "sub/DSK0.000", ".hidden", "manifest.txt", "a\\b"] {
            refused(&format!("{name}  4 sectors  2048 bytes  crc32 5c3f2f8a\n"), "a file of the dump's folder");
        }
    }

    #[test]
    fn parts_are_put_together_only_if_they_are_what_the_manifest_says() {
        let dir = std::env::temp_dir().join(format!("ihu-test-{}-parts", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (vec![1u8; 1024], vec![2u8; 512]);
        let crc = |d: &[u8]| !crc32(&crc_table(), !0, d);
        std::fs::write(dir.join("p.000"), &a).unwrap();
        std::fs::write(dir.join("p.001"), &b).unwrap();
        let text = |crc_b: u32| format!("total sectors 3 x 512 = 0 MiB\np.000 2 sectors 1024 bytes crc32 {:08x}\np.001 1 sectors 512 bytes crc32 {crc_b:08x}\n", crc(&a));
        let to = dir.join("emmc.img");
        std::fs::write(dir.join("manifest.txt"), text(crc(&b))).unwrap();
        assemble(&dir, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), [a.clone(), b.clone()].concat());
        std::fs::remove_file(&to).unwrap();
        // a wrong checksum, a part that grew, a part that is a link: nothing is left behind
        std::fs::write(dir.join("manifest.txt"), text(1)).unwrap();
        assert!(assemble(&dir, &to).unwrap_err().contains("crc32"));
        std::fs::write(dir.join("manifest.txt"), text(crc(&b))).unwrap();
        std::fs::write(dir.join("p.001"), [b.clone(), b.clone()].concat()).unwrap();
        assert!(assemble(&dir, &to).unwrap_err().contains("1024 bytes"));
        std::fs::remove_file(dir.join("p.001")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("p.000"), dir.join("p.001")).unwrap();
            assert!(assemble(&dir, &to).unwrap_err().contains("not a plain file"));
        }
        assert!(!to.exists() && !to.with_extension("part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
