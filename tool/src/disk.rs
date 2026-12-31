//! The unit's hard disk as a file: making it, putting an app's package on it, the two libraries apps need.
//! The partition table is our own code (mbr.rs); the file systems are made and filled with mtools.
use crate::conf::{self, err, sh, Res};
use std::path::{Path, PathBuf};

fn p(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// "FILE@@OFFSET" of the n-th partition (1 = \HDD, 3 = \HDD3), the form mtools takes with -i. The unit counts
/// the partitions that hold data in the table's order (Part00 ..), whatever is in them, so they are counted
/// the same way here, without the container of the logical ones; the one that is meant must then be FAT.
pub fn part(file: &Path, n: usize) -> Res<String> {
    if p(file).contains("@@") {
        return err(format!("{}: mtools reads @@ in a file's name as the start of an offset; give the file another name", file.display()));
    }
    let parts = crate::mbr::data(file)?;
    match parts.get(n - 1) {
        // FAT of any kind: a disk of ours has type c, a real one may have another
        Some(part) if part.fat() => match part.start.checked_mul(512) {
            Some(_) => Ok(crate::sys::mtools_at(file, part.start)),
            None => err(format!("{}: partition {n} starts nowhere", file.display())),
        },
        Some(part) => err(format!("{}: partition {n} is not FAT (its type is {:x})", file.display(), part.kind)),
        None => err(format!("{}: no partition {n}", file.display())),
    }
}

/// one of mtools on a partition. It gets no keyboard: where it would ask (a name that is there already), it fails.
fn mtool(tool: &str, image: &str, args: &[&str]) -> Res<String> {
    let out = std::process::Command::new(tool).args(["-i", image]).args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{tool}: {e}"))?;
    if !out.status.success() {
        return err(format!("{tool} {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The disk identifier in the partition table of a disk that mkhdd made ("IHU1"): by it our tools know a disk
/// of ours from a dump of a real one, wherever the file lies.
const OURS: [u8; 4] = *b"IHU1";

fn marked(file: &Path) -> bool {
    let mut mbr = [0u8; 512];
    std::fs::File::open(file).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut mbr)).is_ok() && mbr[440..444] == OURS && mbr[510..] == [0x55, 0xaa]
}

/// The unit's hard disk: 8 GiB (sparse), nine FAT32 partitions labelled HDD, HDD2 .. HDD9, as NEventWatcher's
/// NHDDMounter looks for them (Part00 .. Part08). The sizes are ours; a unit's are not known.
pub fn mkhdd(file: &Path) -> Res<()> {
    if file.exists() {
        return err(format!("{} is there already: remove it first", file.display()));
    }
    // made under another name and moved at the end: a disk that is there is a whole one
    let making = PathBuf::from(format!("{}.making", p(file)));
    let _ = std::fs::remove_file(&making);
    if let Err(e) = partitions(&making) {
        let _ = std::fs::remove_file(&making);
        return Err(e);
    }
    // the two libraries IVIExtension.dll needs, where the unit looks for them; without them no app can talk to the launcher
    if let Err(e) = essential_files().and_then(|(o, _)| essential_on(&making, &o)) {
        eprintln!("ihu: the new disk has no \\HDD3\\Qt\\Essential ({e})");
    }
    std::fs::rename(&making, file).map_err(|e| {
        let _ = std::fs::remove_file(&making);
        format!("{}: {e}", file.display())
    })
}

/// the empty disk: its partitions, each with a file system
fn partitions(file: &Path) -> Res<()> {
    const MIB: u64 = 2048;
    let f = std::fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()))?;
    crate::sys::sparse(&f);
    f.set_len(8 << 30).map_err(|e| format!("{}: {e}", file.display()))?;
    drop(f);
    let sizes = [512, 1024, 2048, 256, 512, 512, 1024, 256, 256].map(|m| m * MIB);
    for (n, part) in crate::mbr::write(file, OURS, &sizes)?.iter().enumerate() {
        let label = if n == 0 { "HDD".to_string() } else { format!("HDD{}", n + 1) };
        format(file, part.start, part.size, &label)?;
    }
    Ok(())
}

/// an empty FAT32 file system with two sectors to a cluster in the partition at `start` (sectors), by mtools
pub fn format(file: &Path, start: u64, size: u64, label: &str) -> Res<()> {
    let at = crate::sys::mtools_at(file, start);
    sh("mformat", &["-i", &at, "-F", "-c", "2", "-v", label, "-T", &size.to_string(), "-H", &start.to_string(), "-h", "255", "-s", "63", "::"]).map(|_| ())
}

/// a text file of the unit's: UTF-16 with a mark, or plain
pub fn text(path: &Path) -> Res<String> {
    let d = conf::read(path)?;
    Ok(if d.starts_with(&[0xff, 0xfe]) {
        String::from_utf16_lossy(&d[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(&d).into_owned()
    })
}

/// the value of "Key = value" in a manifest
pub fn manifest_value(manifest: &str, key: impl Fn(&str) -> bool) -> Option<String> {
    manifest.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        key(k.trim()).then(|| v.trim().trim_end_matches('\r').to_string())
    })
}

/// Before one of our tools writes a disk file. Never a dump: not the hard disk that the settings name as one,
/// not a unit's eMMC (it has FAT partitions too), nothing that lies with the units or the firmware's files.
/// And only a disk of ours: one that mkhdd made (its mark), the disk of the settings, the default one, a copy
/// in disks/, or the hdd.img of a folder of logs or of a unit that remembers. Any other file may be somebody's
/// only copy of a real disk.
pub fn writable(file: &Path) -> Res<()> {
    let set = conf::Settings::load()?;
    let real = |f: &Path| f.canonicalize().ok();
    let refused = |why: &str| err(format!("{} {why} and is not written. For a disk to work on: ihu disk attach {} --copy", file.display(), file.display()));
    if set.disk_is_dump && !set.disk.is_empty() && real(Path::new(&set.disk)) == real(file) {
        return refused("is attached as a dump of a real disk");
    }
    let me = real(file).unwrap_or_else(|| file.to_path_buf());
    let under = |folder: PathBuf| real(&folder).is_some_and(|f| me.starts_with(f));
    let is = |other: &Path| real(other).is_some_and(|o| o == me);
    if under(crate::unit::dir()) || conf::readonly().into_iter().any(&under) || crate::unit::list().iter().filter_map(|n| crate::unit::open(n).ok()).any(|u| is(&u.emmc())) {
        return refused("is the dump of a unit, or lies with such dumps,");
    }
    let ours = marked(file)
        || is(&conf::default_hdd())
        || (!set.disk.is_empty() && is(Path::new(&set.disk)))
        || under(conf::root().join("disks"))
        || under(conf::root().join("out"))
        || file.file_name().is_some_and(|n| n == "hdd.img");
    if !ours {
        return refused("is not a hard disk that ihu made or was given");
    }
    Ok(())
}

/// What a disk file is: its size and partitions, and the apps on it.
pub fn show(file: &Path) -> Res<String> {
    let size = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?.len();
    let parts = crate::mbr::data(file).map(|p| p.len()).unwrap_or(0);
    let mut t = format!("{}: {} MiB, {parts} partitions\n", file.display(), size >> 20);
    match apps(file) {
        Ok(a) if a.is_empty() => t += "  no apps in \\HDD3\\Qt\n",
        Ok(a) => a.iter().for_each(|x| t += &format!("  {}  {:<24} {}\n", x.id, x.name, x.exe)),
        Err(e) => t += &format!("  its third FAT partition (\\HDD3) cannot be read: {e}\n"),
    }
    if let Ok(i) = part(file, 3) {
        let libs = mtool("mdir", &i, &["-b", "::/Qt/Essential"]).unwrap_or_default();
        t += if libs.contains("Qt5Cored.dll") && libs.contains("msvcr90d.dll") { "  \\HDD3\\Qt\\Essential has the two libraries apps need\n" } else { "  \\HDD3\\Qt\\Essential lacks the two libraries apps need (ihu essential puts them there)\n" };
    }
    Ok(t)
}

/// Check a file that is to be the unit's hard disk: whole sectors and a partition table.
pub fn looks_like_a_disk(file: &Path) -> Res<()> {
    let size = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?.len();
    let mut mbr = [0u8; 512];
    std::io::Read::read_exact(&mut std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?, &mut mbr).map_err(|e| format!("{}: {e}", file.display()))?;
    if size % 512 != 0 || mbr[510..] != [0x55, 0xaa] {
        return err(format!("{} is not an image of a whole disk (whole sectors, a partition table at the start); an image of one partition will not do", file.display()));
    }
    Ok(())
}

/// The package folder meant by what the user named: the folder with ManifestFile.ini itself, an app's project
/// folder (its build/pkg or the like), or a .zip of either.
pub fn package(given: &Path) -> Res<PathBuf> {
    let has = |d: &Path| d.join("ManifestFile.ini").is_file();
    let mut start = given.to_path_buf();
    if given.is_file() {
        if given.extension().map(|x| x.eq_ignore_ascii_case("zip")).unwrap_or(false) {
            let to = conf::root().join("out/unzipped").join(given.file_stem().unwrap_or_default());
            let _ = std::fs::remove_dir_all(&to);
            std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
            sh("unzip", &["-q", "-o", &p(given), "-d", &p(&to)])?;
            start = to;
        } else if given.file_name().map(|n| n == "ManifestFile.ini").unwrap_or(false) {
            start = given.parent().unwrap_or(Path::new(".")).to_path_buf();
        } else {
            return err(format!("{}: a package is a folder with ManifestFile.ini, an app's project folder, or a .zip of one (a .vbf is not read)", given.display()));
        }
    }
    if !start.is_dir() {
        return err(format!("{}: no such folder", start.display()));
    }
    if has(&start) {
        return Ok(start);
    }
    for known in ["build/pkg", "pkg", "dist/pkg", "package"] {
        if has(&start.join(known)) {
            return Ok(start.join(known));
        }
    }
    // else anything up to three folders down; one hit is taken, several are named
    let mut hits = vec![];
    let mut level = vec![start.clone()];
    for _ in 0..3 {
        let mut next = vec![];
        for d in &level {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let q = e.path();
                let hidden = e.file_name().to_string_lossy().starts_with('.');
                if q.is_dir() && !hidden && !matches!(e.file_name().to_str(), Some("kit" | "target" | "node_modules" | "third_party")) {
                    if has(&q) {
                        hits.push(q.clone());
                    }
                    next.push(q);
                }
            }
        }
        level = next;
    }
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => err(format!("no ManifestFile.ini in {} or up to three folders below it: build the app's package first (make dist)", start.display())),
        _ => err(format!("several packages below {}: name one of {}", start.display(), hits.iter().map(|h| p(h)).collect::<Vec<_>>().join(", "))),
    }
}

pub struct App {
    pub id: String,
    pub name: String,
    pub exe: String,
}

/// A PackageID as the unit's folders are named by it: 0x and one to eight hexadecimal digits, spelled as the
/// manifest spells it. Nothing else may come out of a manifest, which is somebody's file: the ID becomes a
/// folder's name for mtools, where * and ? and / would reach other folders.
fn valid_id(id: &str) -> bool {
    id.strip_prefix("0x").is_some_and(|h| (1..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}
pub fn package_id(manifest: &str) -> Res<String> {
    let value = manifest_value(manifest, |k| k == "PackageID").ok_or("no PackageID in the manifest")?;
    let id = value.split_whitespace().next().unwrap_or("");
    if !valid_id(id) {
        let shown: String = id.chars().take(24).map(|c| if c.is_ascii_graphic() { c } else { '?' }).collect();
        return err(format!("the PackageID in the manifest is \"{shown}\": it must be 0x and one to eight hexadecimal digits, like 0x000000B6"));
    }
    Ok(id.to_string())
}

/// what a package's manifest says of it
pub fn describe(manifest: &str) -> Res<App> {
    let unquote = |v: String| v.trim_matches('"').to_string();
    Ok(App {
        id: package_id(manifest)?,
        name: manifest_value(manifest, |k| k == "ApplicationName").map(unquote).unwrap_or_default(),
        exe: manifest_value(manifest, |k| k == "ViewProcessName").map(unquote).unwrap_or_default(),
    })
}

fn decode(d: &[u8]) -> String {
    if d.starts_with(&[0xff, 0xfe]) {
        String::from_utf16_lossy(&d[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(d).into_owned()
    }
}

/// the apps on a disk's \HDD3\Qt
pub fn apps(file: &Path) -> Res<Vec<App>> {
    let i = part(file, 3)?;
    let Ok(list) = mtool("mdir", &i, &["-b", "::/Qt"]) else { return Ok(vec![]) };
    let mut out = vec![];
    for id in list.lines().filter_map(|l| l.trim().trim_end_matches('/').rsplit('/').next()).filter(|n| valid_id(n)) {
        let raw = std::process::Command::new("mtype").args(["-i", &i, &format!("::/Qt/{id}/app/ManifestFile.ini")]).output().map_err(|e| format!("mtype: {e}"))?;
        let app = describe(&decode(&raw.stdout)).unwrap_or(App { id: id.to_string(), name: "(no manifest)".into(), exe: String::new() });
        out.push(App { id: id.to_string(), ..app });
    }
    Ok(out)
}

/// take an app off a disk, by its PackageID (0xB6, 0x000000B6, b6) or its name
pub fn remove(file: &Path, which: &str) -> Res<String> {
    let number = |t: &str| u32::from_str_radix(t.trim_start_matches("0x").trim_start_matches("0X"), 16).ok();
    let all = apps(file)?;
    let hit: Vec<&App> = all.iter().filter(|a| a.name.eq_ignore_ascii_case(which) || (number(which).is_some() && number(which) == number(&a.id))).collect();
    let app = match hit.as_slice() {
        [one] => one,
        [] => return err(format!("no app \"{which}\" on that disk (ihu apps lists them)")),
        _ => return err(format!("\"{which}\" fits several apps: use the PackageID")),
    };
    writable(file)?;
    let _lock = conf::Lock::alone(file, "the hard disk")?;
    mtool("mdeltree", &part(file, 3)?, &[&format!("::/Qt/{}", app.id)])?;
    Ok(format!("removed {} {}", app.id, app.name))
}

/// Put an app's package folder (the one with ManifestFile.ini, e.g. an app's build/pkg) on the disk as
/// \HDD3\Qt\0x<PackageID>\app, where QtArbiter looks at the unit's start. Not while a machine runs on the file.
pub fn put(package: &Path, file: &Path) -> Res<String> {
    let id = package_id(&text(&package.join("ManifestFile.ini"))?).map_err(|e| format!("{}/ManifestFile.ini: {e}", package.display()))?;
    writable(file)?;
    let _lock = conf::Lock::alone(file, "the hard disk")?; // not while a machine runs on it
    put_on(package, &id, &part(file, 3)?)
}

/// The copy goes to a folder of another name first and takes the app's place when it is whole: if it fails
/// (a full disk, a name FAT cannot hold), the app that was there stays.
fn put_on(package: &Path, id: &str, i: &str) -> Res<String> {
    const NEW: &str = "::/Qt/ihu-new";
    let _ = mtool("mmd", i, &["-D", "s", "::/Qt"]);
    let _ = mtool("mdeltree", i, &[NEW]);
    mtool("mmd", i, &[NEW])?;
    if let Err(e) = mtool("mcopy", i, &["-s", &p(package), &format!("{NEW}/app")]) {
        let _ = mtool("mdeltree", i, &[NEW]);
        return Err(e);
    }
    let _ = mtool("mdeltree", i, &[&format!("::/Qt/{id}")]);
    mtool("mmove", i, &[NEW, &format!("::/Qt/{id}")])?;
    Ok(format!("{id}:\n{}", mtool("mdir", i, &["-b", &format!("::/Qt/{id}/app")])?))
}

/// what a file on \HDD3 holds, if it is there
pub fn type_file(file: &Path, name: &str) -> Option<String> {
    let i = part(file, 3).ok()?;
    let out = std::process::Command::new("mtype").args(["-i", &i, &format!("::/{name}")]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).replace('\r', ""))
}

/// take a file off \HDD3; it is no fault if it is not there
pub fn delete(file: &Path, name: &str) {
    let done = (|| -> Res<()> {
        writable(file)?;
        let _lock = conf::Lock::alone(file, "the hard disk")?;
        let _ = mtool("mdel", &part(file, 3)?, &[&format!("::/{name}")]);
        Ok(())
    })();
    if let Err(e) = done {
        eprintln!("ihu: {name} stays on the disk: {e}");
    }
}

/// The two libraries that the unit's IVIExtension.dll imports and that are not on the eMMC: Qt5Cored.dll and
/// msvcr90d.dll, into \HDD3\Qt\Essential (the loader's SystemPath names that folder). The real two are in
/// libs/. Without them, or with IHU_STANDIN=1, stand-ins of ours are built (clang, lld needed).
pub fn essential(file: &Path) -> Res<String> {
    let (o, what) = essential_files()?;
    writable(file)?;
    let _lock = conf::Lock::alone(file, "the hard disk")?;
    Ok(format!("{what}\n{}", essential_on(file, &o)?))
}

/// the two libraries in out/essential, and which they are
fn essential_files() -> Res<(PathBuf, String)> {
    let o = conf::root().join("out/essential");
    std::fs::create_dir_all(&o).map_err(|e| e.to_string())?;
    let mut what = "the unit's own libraries".to_string();
    if let Some(real) = conf::libs().filter(|_| std::env::var_os("IHU_STANDIN").is_none()) {
        for f in ["Qt5Cored.dll", "msvcr90d.dll"] {
            let _ = std::fs::remove_file(o.join(f));
            std::fs::copy(real.join(f), o.join(f)).map_err(|e| e.to_string())?;
        }
    } else {
        what = standins(&o)?;
    }
    Ok((o, what))
}

/// them onto a disk that the caller may write
fn essential_on(file: &Path, o: &Path) -> Res<String> {
    let i = part(file, 3)?;
    let _ = mtool("mmd", &i, &["-D", "s", "::/Qt"]);
    let _ = mtool("mmd", &i, &["-D", "s", "::/Qt/Essential"]);
    mtool("mcopy", &i, &["-o", &p(&o.join("Qt5Cored.dll")), &p(&o.join("msvcr90d.dll")), "::/Qt/Essential/"])?;
    mtool("mdir", &i, &["-b", "::/Qt/Essential"])
}

/// Ours: Qt5Cored.dll passes each of the names IVIExtension.dll asks for on to the unit's Qt5Core.dll, which
/// exports them all, but for one that has code of ours (machine/qt5cored_str.c); msvcr90d.dll has the one
/// function asked for, _CrtDbgReportW, doing nothing.
fn standins(o: &Path) -> Res<String> {
    let Some(ivi) = conf::iviextension() else {
        return err("neither Qt5Cored.dll and msvcr90d.dll in libs/ nor a unit's IVIExtension.dll to build stand-ins from: put the two libraries into libs/ (libs/README.md), or name the unit's IVIExtension.dll in IHU_IVIEXTENSION");
    };
    // No entry point and no code that needs relocating: the unit's loader starts an entry in ARM state and
    // refused the linker's Thumb relocations (error 193). One data pointer keeps a relocation table of the plain kind.
    std::fs::write(o.join("crt.c"), "int ihu_word; int *ihu_ptr = &ihu_word;\nint _CrtDbgReportW(void) { return 0; }\n").map_err(|e| e.to_string())?;
    sh("clang", &["--target=thumbv7-pc-windows-msvc", "-O1", "-ffreestanding", "-fno-stack-protector", "-c", &p(&o.join("crt.c")), "-o", &p(&o.join("crt.o"))])?;
    sh(
        "lld-link",
        &["/machine:arm", "/dll", "/noentry", "/nodefaultlib", "/subsystem:windows", "/filealign:0x1000", "/opt:noref", "/include:ihu_ptr", "/export:_CrtDbgReportW", &format!("/out:{}", p(&o.join("msvcr90d.dll"))), &p(&o.join("crt.o"))],
    )?;
    // the names IVIExtension.dll imports from Qt5Cored.dll
    let dump = sh("llvm-objdump", &["-p", &p(&ivi)])?;
    let (mut names, mut ours) = (vec![], false);
    for l in dump.lines() {
        if l.contains("DLL Name:") {
            ours = l.contains("DLL Name: Qt5Cored.dll");
        } else if ours {
            let w: Vec<&str> = l.split_whitespace().collect();
            if w.len() == 2 && w[1].starts_with('?') {
                names.push(w[1].to_string());
            }
        }
    }
    names.sort();
    std::fs::write(o.join("names.txt"), names.join("\n") + "\n").map_err(|e| e.to_string())?;
    // one function has code of its own: plain ARM, as the unit's own libraries are
    let src = conf::root().join("machine/qt5cored_str.c");
    sh("clang", &["--target=armv7a-none-eabi", "-mcpu=cortex-a9", "-marm", "-O2", "-ffreestanding", "-fno-builtin", "-fPIC", "-c", &p(&src), "-o", &p(&o.join("str.o"))])?;
    sh("ld.lld", &["--image-base=0", "-Ttext=0", "-e", "entry", "-o", &p(&o.join("str.elf")), &p(&o.join("str.o"))])?;
    sh("llvm-objcopy", &["-O", "binary", "-j", ".text", &p(&o.join("str.elf")), &p(&o.join("str.bin"))])?;
    let code = conf::read(&o.join("str.bin"))?;
    let own = "?toStdString@QString@@QBA?AV?$basic_string@DU?$char_traits@D@std@@V?$allocator@D@2@@std@@XZ";
    std::fs::write(o.join("Qt5Cored.dll"), forwarder("Qt5Cored.dll", "Qt5Core", &names, Some((&code, own)))?).map_err(|e| e.to_string())?;
    // the linker's file as Windows CE wants it: machine "Thumb", subsystem CE 7 (the SDK's tool, as for our programs)
    let fix = conf::kit().join("OpenIHU/sdk/tools/ihu-cefix.py");
    sh("python3", &[&p(&fix), &p(&o.join("msvcr90d.dll"))])?;
    Ok(format!("stand-ins: {} names passed on to Qt5Core.dll", names.len()))
}

fn pad(mut b: Vec<u8>, to: usize) -> Vec<u8> {
    b.resize(b.len() + (to - b.len() % to) % to, 0);
    b
}
fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}
fn u16s(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A Windows CE 7 library (ARM) in which each name is an export passed on to TARGET.dll ("forwarder"). With code,
/// one export is that code instead (plain ARM, no fixed address, entered at its byte 8; its first word gets the
/// address of coredll's malloc). Written by hand because lld-link puts one forwarder a byte off and the unit's
/// loader wants the export tables aligned.
pub fn forwarder(dll: &str, target: &str, names: &[String], code: Option<(&[u8], &str)>) -> Res<Vec<u8>> {
    const RVA: u32 = 0x1000;
    let n = names.len();
    let (eat, npt, ordt) = (40, 40 + 4 * n, 40 + 8 * n);
    let strs = ordt + 2 * n + (4 - (2 * n) % 4) % 4;
    let mut blob: Vec<u8> = vec![];
    let mut put = |s: &str| -> u32 {
        let at = RVA + (strs + blob.len()) as u32;
        blob.extend(s.as_bytes());
        blob.push(0);
        at
    };
    let name_rva = put(dll);
    let nrv: Vec<u32> = names.iter().map(|x| put(x)).collect();
    let frv: Vec<u32> = names.iter().map(|x| put(&format!("{target}.{x}"))).collect();
    let mut ed = u32s(&[0, 0]);
    ed.extend(u16s(&[0, 0]));
    ed.extend(u32s(&[name_rva, 1, n as u32, n as u32, RVA + eat as u32, RVA + npt as u32, RVA + ordt as u32]));
    ed.extend(u32s(&frv));
    ed.extend(u32s(&nrv));
    ed.extend(u16s(&(0..n as u16).collect::<Vec<_>>()));
    let mut ed = pad(ed, 4);
    ed.extend(&blob);
    let esize = ed.len() as u32;
    let mut ed = pad(ed, 16);
    let mut dirs = [(0u32, 0u32); 16];
    if let Some((code, own)) = code {
        let crva = RVA + ed.len() as u32;
        ed.extend(pad(code.to_vec(), 16));
        let at = names.iter().position(|x| x == own).ok_or("the export with code of its own is not among the names")?;
        ed[eat + 4 * at..eat + 4 * at + 4].copy_from_slice(&(crva + 8).to_le_bytes());
        // import directory: coredll's malloc, its address to the code's first word
        let irva = RVA + ed.len() as u32;
        let hint = irva + 40 + 8;
        let nm = hint + 10;
        ed.extend(u32s(&[irva + 40, 0, 0, nm, crva]));
        ed.extend([0u8; 20]);
        ed.extend(u32s(&[hint, 0]));
        ed.extend(b"\0\0malloc\0\0");
        ed.extend(b"COREDLL.dll\0");
        dirs[1] = (irva, 40);
        dirs[12] = (crva, 8);
    }
    let vsize = ed.len() as u32;
    let ed = pad(ed, 0x1000);
    let mut rel = u32s(&[RVA, 12]);
    rel.extend(u16s(&[0, 0]));
    let rel = pad(rel, 0x1000);
    let rrva = RVA + ed.len() as u32;
    let mut dos = b"MZ".to_vec();
    dos.extend([0u8; 58]);
    dos.extend(0x80u32.to_le_bytes());
    let mut f = pad(dos, 0x80);
    f.extend(b"PE\0\0");
    f.extend(u16s(&[0x1c2, 2]));
    f.extend(u32s(&[0, 0, 0]));
    f.extend(u16s(&[0xe0, 0x2102]));
    f.extend(u16s(&[0x10b]));
    f.extend([9u8, 0]);
    f.extend(u32s(&[0, ed.len() as u32, 0, 0, 0, RVA, 0x10000000, 0x1000, 0x1000]));
    f.extend(u16s(&[7, 0, 0, 0, 7, 0]));
    f.extend(u32s(&[0, rrva + 0x1000, 0x1000, 0]));
    f.extend(u16s(&[9, 0]));
    f.extend(u32s(&[0x100000, 0x1000, 0x100000, 0x1000, 0, 16]));
    dirs[0] = (RVA, esize);
    dirs[5] = (rrva, 12);
    for (a, s) in dirs {
        f.extend(u32s(&[a, s]));
    }
    let section = |name: &[u8], vs: u32, rva: u32, raw: u32, at: u32, flags: u32| {
        let mut s = name.to_vec();
        s.resize(8, 0);
        s.extend(u32s(&[vs, rva, raw, at, 0, 0]));
        s.extend(u16s(&[0, 0]));
        s.extend(u32s(&[flags]));
        s
    };
    f.extend(section(b".text", vsize, RVA, ed.len() as u32, 0x1000, 0xe0000060));
    f.extend(section(b".reloc", 12, rrva, 0x1000, 0x1000 + ed.len() as u32, 0x42000040));
    let mut f = pad(f, 0x1000);
    f.extend(ed);
    f.extend(rel);
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_id_is_a_number_and_nothing_else() {
        let id = |v: &str| package_id(&format!("[Package]\r\nApplicationName = \"X\"\r\nPackageID = {v}\r\n"));
        assert_eq!(id("0x000000B6"), Ok("0x000000B6".into()));
        assert_eq!(id("0xb6 ; a remark"), Ok("0xb6".into()));
        assert_eq!(id("0x1"), Ok("0x1".into()));
        // what mtools would take for other folders, or for many
        for v in ["0x*", "0x??", "0x", "0xB6/../0xBA", "0x/..", "0x000000B6\\app", "0x123456789", "0xG1", "0XB6", "B6", "\"0xB6\"", "*", "", "0x+1", "0x\u{b6}"] {
            assert!(id(v).is_err(), "{v}");
            assert!(describe(&format!("PackageID = {v}\n")).is_err(), "{v}");
        }
        assert_eq!(package_id("ApplicationName = X\n"), Err("no PackageID in the manifest".into()));
        let app = describe("PackageID = 0xBA\nApplicationName = \"Files\"\nViewProcessName = \"files.exe\"\n").unwrap();
        assert_eq!((app.id.as_str(), app.name.as_str(), app.exe.as_str()), ("0xBA", "Files", "files.exe"));
    }

    /// A disk is made, an app put on it and replaced; a copy that fails leaves the app that was there. Needs
    /// mtools, as the program does; without it it checks nothing.
    #[test]
    fn a_failed_copy_keeps_the_old_app() {
        if ["mformat", "mcopy"].iter().any(|t| std::process::Command::new(t).arg("--version").output().is_err()) {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ihu-test-{}-disk it's", std::process::id())); // a name a shell would trip over
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pkg")).unwrap();
        let disk = dir.join("disk.img");
        partitions(&disk).unwrap();
        assert!(marked(&disk));
        std::fs::write(dir.join("pkg/ManifestFile.ini"), "PackageID = 0x000000B6\r\nApplicationName = \"One\"\r\n").unwrap();
        let i = part(&disk, 3).unwrap();
        assert!(part(&disk, 4).is_ok() && part(&disk, 9).is_ok() && part(&disk, 10).is_err());
        put_on(&dir.join("pkg"), "0x000000B6", &i).unwrap();
        std::fs::write(dir.join("pkg/ManifestFile.ini"), "PackageID = 0x000000B6\r\nApplicationName = \"Two\"\r\n").unwrap();
        std::fs::write(dir.join("pkg/more.txt"), "x").unwrap();
        let listed = put_on(&dir.join("pkg"), "0x000000B6", &i).unwrap();
        assert!(listed.contains("more.txt"), "{listed}");
        let names = |disk: &Path| apps(disk).unwrap().iter().map(|a| format!("{} {}", a.id, a.name)).collect::<Vec<_>>();
        assert_eq!(names(&disk), ["0x000000B6 Two"]);
        // a package that is not there: the copy fails, the app stays, nothing half-made is left
        assert!(put_on(&dir.join("none"), "0x000000B6", &i).is_err());
        assert_eq!(names(&disk), ["0x000000B6 Two"]);
        assert!(!mtool("mdir", &i, &["-b", "::/Qt"]).unwrap().contains("ihu-new"));
        // a file that is no disk of ours, and one with @@ in its name
        std::fs::write(dir.join("other.img"), [0u8; 1024]).unwrap();
        assert!(!marked(&dir.join("other.img")) && part(&dir.join("a@@b.img"), 3).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
