//! A USB stick for the unit: an image file on one of the machine's USB hosts (machine/ihu_usb.h). The unit mounts
//! it as \UH10, as it does a stick in the car's socket.
//!
//! Given a folder, a stick is made of it: OUT/usb.img, one FAT32 partition with the folder's files. That image is
//! ours and the unit writes it, so what an app leaves on the stick can be fetched (`ihu usb save`). Given an image
//! file, it is used as it is and never written: what the unit writes to it is forgotten at the end.
use crate::conf::{err, Res};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// the stick we make in a folder of logs
pub fn image(out: &Path) -> PathBuf {
    out.join("usb.img")
}
/// where the partition of a stick of ours begins
const START: u64 = 1 << 20;

fn run(tool: &str, args: &[&str], input: Option<&str>) -> Res<String> {
    run_in(None, tool, args, input)
}
fn run_in(folder: Option<&Path>, tool: &str, args: &[&str], input: Option<&str>) -> Res<String> {
    use std::io::Write;
    let mut c = Command::new(tool);
    if let Some(d) = folder {
        c.current_dir(d);
    }
    let mut c = c.args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{tool}: {e}"))?;
    if let (Some(text), Some(mut pipe)) = (input, c.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let out = c.wait_with_output().map_err(|e| format!("{tool}: {e}"))?;
    if !out.status.success() {
        return err(format!("{tool}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// the bytes of all files under a folder
fn size(folder: &Path) -> u64 {
    let Ok(list) = std::fs::read_dir(folder) else { return 0 };
    list.flatten().map(|e| match e.file_type() {
        Ok(t) if t.is_dir() => size(&e.path()),
        Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
        _ => 0,
    }).sum()
}

/// A stick with the files of `folder` (None: an empty one), written to `file`.
pub fn make(folder: Option<&Path>, file: &Path) -> Res<()> {
    // FAT32 wants some size; room for what the unit writes: half as much again, and 64 MiB
    let bytes = folder.map(size).unwrap_or(0);
    let mib = ((bytes + bytes / 2) >> 20) + 64;
    if mib > 16 << 10 {
        return err(format!("{} MiB of files: too much for a stick of ours (16 GiB)", bytes >> 20));
    }
    let tmp = file.with_extension("img.part");
    let made = (|| {
        let f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        crate::sys::sparse(&f);
        f.set_len((mib.max(260) << 20) + START).map_err(|e| e.to_string())?;
        drop(f);
        let t = tmp.to_string_lossy().into_owned();
        let all = std::fs::metadata(&tmp).map_err(|e| e.to_string())?.len() / 512 - START / 512;
        crate::mbr::write(&tmp, [0; 4], &[all])?;
        let part = format!("{t}@@{START}");
        run("mformat", &["-i", &part, "-F", "-v", "IHU", "::"], None)?;
        if let Some(folder) = folder {
            let files: Vec<String> = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?.flatten().map(|e| e.path().to_string_lossy().into_owned()).collect();
            if !files.is_empty() {
                let mut args = vec!["-i", &part, "-s", "-Q"];
                args.extend(files.iter().map(String::as_str));
                args.push("::");
                run("mcopy", &args, None)?;
            }
        }
        std::fs::rename(&tmp, file).map_err(|e| format!("{}: {e}", file.display()))
    })();
    if made.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    made
}

/// What was given as a stick, made ready: the image file, and whether the unit's writes to it are forgotten.
pub fn ready(given: &Path, out: &Path) -> Res<(PathBuf, bool)> {
    if given.is_dir() {
        make(Some(given), &image(out))?;
        return Ok((image(out), false));
    }
    let len = std::fs::metadata(given).map_err(|e| format!("--usb {}: {e} (a folder for a new stick, or an image file)", given.display()))?.len();
    if len < 1 << 20 || len % 512 != 0 {
        return err(format!("{} is no image of a stick (a whole number of sectors, a megabyte or more). A folder makes a stick with its files", given.display()));
    }
    // our own stick, from a run before: it goes on being written. Any other file is only read.
    let ours = given.canonicalize().ok().is_some_and(|g| image(out).canonicalize().ok() == Some(g));
    Ok((given.to_path_buf(), !ours))
}

/// a file name inside one of QEMU's option lists: a comma there is written twice
fn name(file: &Path) -> String {
    file.to_string_lossy().replace(',', ",,")
}
fn drive(file: &Path, forget: bool) -> String {
    format!("if=none,id=stick,file={},format=raw{}", name(file), if forget { ",snapshot=on" } else { "" })
}
/// the first host: the unit mounts a stick there as \UH10
const DEVICE: &str = "usb-storage,id=stick0,drive=stick,bus=usb-bus.0";

/// the machine's options for a stick that is in from the start
pub fn options(file: &Path, forget: bool) -> Vec<String> {
    vec!["-drive".into(), drive(file, forget), "-device".into(), DEVICE.into()]
}

pub fn is_in(out: &Path) -> Res<bool> {
    Ok(crate::qemu::monitor(out, "info usb", 5.0)?.contains("stick0"))
}

/// What the unit last said of its stick volume: mounted (\UH10 is there) or not. None: it never spoke of one.
fn mounted(log: &[u8]) -> Option<bool> {
    let key = b"Name=UH10,Attached=";
    let at = log.windows(key.len()).rposition(|w| w == key)?;
    Some(log.get(at + key.len()) == Some(&b'1'))
}

/// the end of the unit's debug log
fn log_end(out: &Path) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut d = vec![];
    if let Ok(mut f) = std::fs::File::open(out.join("ser0.txt")) {
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(256 << 10)));
        let _ = f.read_to_end(&mut d);
    }
    d
}

/// Wait until the unit has the stick as a volume and keeps it: `Some(true)`. The unit resets the port once more
/// after its first mount and mounts again; `Some(false)` is a stick it then lost, None one it never mounted.
fn settled(out: &Path, seconds: u64) -> Option<bool> {
    let t = std::time::Instant::now();
    let (mut state, mut since) = (None, std::time::Instant::now());
    while t.elapsed().as_secs() < seconds {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let now = mounted(&log_end(out));
        if now != state {
            (state, since) = (now, std::time::Instant::now());
        }
        if state == Some(true) && since.elapsed().as_secs() >= 4 {
            break;
        }
    }
    state
}

/// Put a stick into the running unit, and see that the unit takes it.
///
/// The unit mounts a new stick, resets its port again (its own doing, for charging detection by its log), and
/// mounts it a second time. That second mount sometimes does not come (PC: twice of three sticks put into a unit
/// that had had one before): the new disk arrives before the unit is done with the old one. Whether a car does
/// that too is not known. So the stick is pulled and put in again, up to three times, and the tries are told.
pub fn plug(out: &Path, given: &Path) -> Res<String> {
    if is_in(out)? {
        return err("a stick is in already: ihu usb out first");
    }
    let (file, forget) = ready(given, out)?;
    let what = format!("{}{}", file.display(), if forget { " (only read: what the unit writes to it is forgotten)" } else { "" });
    for attempt in 1..=3 {
        insert(out, &file, forget)?;
        match settled(out, 20) {
            Some(true) => return Ok(format!("stick in, mounted as \\UH10{}: {what}", if attempt > 1 { format!(" at try {attempt}") } else { String::new() })),
            // no word of a volume at all: the unit is not up yet, or has no USB; the stick stays in
            None => return Ok(format!("stick in: {what}\nThe unit has not mounted it (yet): its start may not be over")),
            Some(false) => {
                eprintln!("ihu: the unit mounted the stick and lost it at its own port reset (try {attempt}); pulled and put in again");
                unplug(out)?;
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }
    insert(out, &file, forget)?;
    err(format!("the unit did not keep the stick as \\UH10 in three tries; it is in: {what}"))
}

fn insert(out: &Path, file: &Path, forget: bool) -> Res<()> {
    for command in [format!("drive_add 0 {}", crate::qemu::word(&drive(file, forget))), format!("device_add {DEVICE}")] {
        let answer = crate::qemu::monitor(out, &command, 10.0)?;
        // the monitor repeats the command, says OK to the first, nothing to the second, and names an error
        if answer.lines().any(|l| l.contains("rror") || l.contains("could not") || l.contains("Could not") || l.contains("not found")) {
            let _ = crate::qemu::monitor(out, "drive_del stick", 5.0);
            return err(format!("the machine refused the stick: {}", answer.lines().filter(|l| !l.contains(command.as_str())).collect::<Vec<_>>().join(" ").trim()));
        }
    }
    Ok(())
}

/// Pull the stick out of the running unit.
pub fn unplug(out: &Path) -> Res<String> {
    if !is_in(out)? {
        return err("no stick is in");
    }
    crate::qemu::monitor(out, "device_del stick0", 10.0)?;
    let t = std::time::Instant::now();
    while is_in(out)? {
        if t.elapsed().as_secs() > 10 {
            return err("the stick did not come out within 10 s");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Ok("stick out".into())
}

/// The files of the stick we made in `out`, copied to a folder: what the unit and its apps wrote is among them.
pub fn save(out: &Path, to: &Path) -> Res<String> {
    let file = image(out);
    if !file.exists() {
        return err(format!("no stick of ours at {} (one is made by --usb FOLDER, or ihu usb in FOLDER)", file.display()));
    }
    if out.join("monitor.sock").exists() && is_in(out).unwrap_or(false) {
        return err("the stick is in the running unit, which may be writing it: ihu usb out first");
    }
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let part = format!("{}@@{START}", std::path::absolute(&file).map_err(|e| e.to_string())?.to_string_lossy());
    // -n: a file that is there already is replaced without a question. Into ".", from there: mtools takes a target like
    // C:\... for a drive of its own
    run_in(Some(to), "mcopy", &["-i", &part, "-s", "-n", "-Q", "::*", "."], None).or_else(|e| if e.contains("not found") || e.contains("No match") { Ok(String::new()) } else { Err(e) })?;
    Ok(format!("the stick's files are in {}:\n{}", to.display(), run("mdir", &["-i", &part, "-/", "-b", "::"], None).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_units_last_word_on_the_stick() {
        assert_eq!(mounted(b"x Name=UH10,Attached=1,Notification=FSD_MOUNT\n"), Some(true));
        assert_eq!(mounted(b"Name=UH10,Attached=1,N\nName=DSK1:,Attached=1\nName=UH10,Attached=0,N\nName=HDD,Attached=1"), Some(false));
        assert_eq!(mounted(b"Name=HDD,Attached=1"), None);
        assert_eq!(mounted(b"Name=UH10,Attached="), Some(false));
    }

    #[test]
    fn a_stick_is_made_of_a_folder_and_read_back() {
        let d = std::env::temp_dir().join(format!("ihu-usb-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("in/sub")).unwrap();
        std::fs::write(d.join("in/hello.txt"), b"hello").unwrap();
        std::fs::write(d.join("in/sub/deep.bin"), [7u8; 3000]).unwrap();
        assert_eq!(size(&d.join("in")), 3005);
        let (file, forget) = ready(&d.join("in"), &d).unwrap();
        assert!(file == image(&d) && !forget && !d.join("usb.img.part").exists());
        // a partition table with one FAT32 partition from 1 MiB on
        let img = std::fs::read(&file).unwrap();
        assert_eq!((&img[510..512], img[446 + 4], u32::from_le_bytes(img[446 + 8..446 + 12].try_into().unwrap())), (&[0x55, 0xaa][..], 0x0c, 2048));
        assert_eq!(&img[(START as usize) + 82..(START as usize) + 87], b"FAT32");
        let text = save(&d, &d.join("back")).unwrap();
        assert!(text.contains("hello.txt") && text.contains("deep.bin"), "{text}");
        assert_eq!(std::fs::read(d.join("back/hello.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(d.join("back/sub/deep.bin")).unwrap(), [7u8; 3000]);
        // our own stick again: still written. Another image: only read. A text file: no stick.
        assert_eq!(ready(&file, &d).unwrap(), (file.clone(), false));
        std::fs::copy(&file, d.join("other.img")).unwrap();
        assert_eq!(ready(&d.join("other.img"), &d).unwrap(), (d.join("other.img"), true));
        assert!(ready(&d.join("in/hello.txt"), &d).is_err() && ready(&d.join("nothing"), &d).is_err());
        assert_eq!(options(Path::new("/a,b/s.img"), true)[1], "if=none,id=stick,file=/a,,b/s.img,format=raw,snapshot=on");
        let _ = std::fs::remove_dir_all(&d);
    }
}
