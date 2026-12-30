//! What differs between operating systems, in one place. Run on Linux and on macOS; a branch that was not
//! run on its system says so (docs/macos.md).
use crate::conf::Res;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// QEMU's window: GTK, and Cocoa on a Mac
pub const WINDOW: &str = if cfg!(target_os = "macos") { "cocoa" } else { "gtk" };

/// QEMU's sound output to the PC's own sound. `sink`: another output than the default one, where the system has
/// names for them (PipeWire; for a test, a null sink).
pub fn sound(sink: Option<&str>) -> String {
    if cfg!(target_os = "macos") {
        // opened without an error; nobody has listened to it yet
        "coreaudio,id=snd,out.frequency=48000".to_string()
    } else {
        let sink = sink.map(|s| format!(",out.name={}", s.replace(',', ",,"))).unwrap_or_default();
        format!("pipewire,id=snd,out.stream-name=ihu,out.frequency=48000{sink}")
    }
}

/// Whether a program we start gets a guard of its own (`guard`): everywhere but on Linux, where the kernel ends a
/// child with its parent; `IHU_GUARD=1` asks for it on Linux too, which is how it is tested.
pub fn guarded() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("IHU_GUARD").is_some_and(|v| v == "1")
}

/// What we start ends with us, also when we are killed: on Linux the kernel sees to it (unless the guard is
/// asked for, so that a test shows the guard alone).
pub fn end_with_us(c: &mut Command) {
    #[cfg(target_os = "linux")]
    if !guarded() {
        use std::os::unix::process::CommandExt;
        unsafe {
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
    let _ = c;
}

/// The same where the kernel has no such thing: a small shell beside the two that ends `child` once `parent` is
/// gone, and itself once `child` is. Call it after the start, when `guarded()`.
pub fn guard(parent: u32, child: u32) -> Res<()> {
    use std::os::unix::process::CommandExt;
    const WATCH: &str = r#"while kill -0 "$1" 2>/dev/null; do kill -0 "$2" 2>/dev/null || exit 0; sleep 1; done; kill "$2" 2>/dev/null"#;
    Command::new("/bin/sh")
        .args(["-c", WATCH, "ihu-guard", &parent.to_string(), &child.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0) // a Ctrl-C at the terminal must not take the guard first
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("the guard of a started program: {e}"))
}

/// `spawn`, with what makes the started program end with us on this system
pub trait EndsWithUs {
    fn spawn_ours(&mut self) -> std::io::Result<std::process::Child>;
}
impl EndsWithUs for Command {
    fn spawn_ours(&mut self) -> std::io::Result<std::process::Child> {
        end_with_us(self);
        let child = self.spawn()?;
        if guarded() {
            guard(std::process::id(), child.id()).map_err(std::io::Error::other)?;
        }
        Ok(child)
    }
}

/// Whether network = "filtered" can work here: its carrier, passt, is a Linux program.
pub const HAS_PASST: bool = cfg!(target_os = "linux");

/// the command line of a running program, by `ps`: on every Unix
pub fn command_by_ps(pid: i32) -> Vec<u8> {
    Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]).stderr(Stdio::null()).output().map(|o| o.stdout).unwrap_or_default()
}

/// the command line of a running program; empty when there is none of that number
pub fn command_of(pid: i32) -> Vec<u8> {
    if cfg!(target_os = "linux") {
        // its arguments, with zero bytes between them
        std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default()
    } else {
        command_by_ps(pid)
    }
}

/// whether the file's owner may write it
pub fn writable(file: &Path, yes: bool) -> Res<()> {
    use std::os::unix::fs::PermissionsExt;
    let fail = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut p = std::fs::metadata(file).map_err(fail)?.permissions();
    p.set_mode(if yes { p.mode() | 0o200 } else { p.mode() & !0o222 });
    std::fs::set_permissions(file, p).map_err(fail)
}

/// A copy of a big file that the owner may write, with the source's empty stretches left empty in it (a disk
/// file is mostly such), whatever the file system.
pub fn copy(from: &Path, to: &Path) -> Res<()> {
    const BLOCK: usize = 1 << 20;
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let mut src = std::fs::File::open(from).map_err(|e| fail(from, e))?;
    let len = src.metadata().map_err(|e| fail(from, e))?.len();
    let mut dst = std::fs::File::create(to).map_err(|e| fail(to, e))?;
    let (mut buf, mut at) = (vec![0u8; BLOCK], 0u64);
    while at < len {
        let want = BLOCK.min((len - at) as usize);
        src.read_exact(&mut buf[..want]).map_err(|e| fail(from, e))?;
        if buf[..want].iter().any(|&b| b != 0) {
            dst.seek(SeekFrom::Start(at)).and_then(|_| dst.write_all(&buf[..want])).map_err(|e| fail(to, e))?;
        }
        at += want as u64;
    }
    dst.set_len(len).map_err(|e| fail(to, e))?;
    drop(dst);
    writable(to, true)
}

/// Room for a burst of frames in a local datagram socket. A Mac gives such a socket 4 KB, two or three frames, and
/// QEMU throws a frame away that finds the queue full there.
pub fn roomy(sock: &UnixDatagram) {
    if cfg!(target_os = "macos") {
        use std::os::fd::AsRawFd;
        let size: libc::c_int = 1 << 20;
        unsafe { libc::setsockopt(sock.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVBUF, (&raw const size).cast(), std::mem::size_of_val(&size) as libc::socklen_t) };
    }
}

/// One frame to a local datagram socket. Ok(false): the reader's queue stayed full for `wait` and the frame is lost.
/// Linux waits by itself (the socket's write timeout, which must be `wait`); a Mac says ENOBUFS at once, so the
/// waiting is done here.
pub fn send_frame(sock: &UnixDatagram, frame: &[u8], to: &Path, wait: Duration) -> std::io::Result<bool> {
    let t = Instant::now();
    loop {
        match sock.send_to(frame, to) {
            Ok(_) => return Ok(true),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Ok(false),
            Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => {
                if t.elapsed() >= wait {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_micros(500));
            }
            Err(e) => return Err(e),
        }
    }
}

/// between the paths of several chosen files, in one line of text
pub const AND: &str = " | ";

/// Several files of the desktop's own chooser, with `AND` between them; else as `choose`.
pub fn choose_files(title: &str) -> Res<Option<String>> {
    let c = if cfg!(target_os = "macos") {
        let mut c = Command::new("osascript");
        for line in [
            "set picked to \"\"",
            &format!("repeat with f in (choose file with prompt \"{}\" with multiple selections allowed)", title.replace(['"', '\\'], "")),
            &format!("set picked to picked & POSIX path of f & \"{AND}\""),
            "end repeat",
            "picked",
        ] {
            c.arg("-e").arg(line);
        }
        c
    } else {
        let mut c = Command::new("zenity");
        c.args(["--file-selection", "--multiple"]).arg(format!("--separator={AND}")).arg(format!("--title={title}"));
        c
    };
    Ok(chosen(c)?.map(|t| t.trim_end_matches(AND.trim_end()).trim_end().to_string()))
}

/// The desktop's own chooser for a file or a folder: `zenity` on Linux, AppleScript on a Mac. None: nothing chosen.
/// An error: there is no chooser, and the path is typed instead.
pub fn choose(folder: bool, title: &str) -> Res<Option<String>> {
    let c = if cfg!(target_os = "macos") {
        let mut c = Command::new("osascript");
        c.arg("-e").arg(format!("POSIX path of (choose {} with prompt \"{}\")", if folder { "folder" } else { "file" }, title.replace(['"', '\\'], "")));
        c
    } else {
        let mut c = Command::new("zenity");
        c.arg("--file-selection").arg(format!("--title={title}"));
        if folder {
            c.arg("--directory");
        }
        c
    };
    chosen(c)
}

fn chosen(mut c: Command) -> Res<Option<String>> {
    let out = c.stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|_| "no file chooser on this system (zenity): type the path instead".to_string())?;
    let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok((out.status.success() && !chosen.is_empty()).then_some(chosen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_keeps_the_bytes_and_the_holes() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("ihu-sys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        let mut f = std::fs::File::create(&a).unwrap();
        f.set_len(64 << 20).unwrap();
        f.seek(SeekFrom::Start((40 << 20) + 5)).unwrap();
        f.write_all(b"here").unwrap();
        f.seek(SeekFrom::Start((64 << 20) - 3)).unwrap();
        f.write_all(b"end").unwrap();
        drop(f);
        writable(&a, false).unwrap();
        copy(&a, &b).unwrap();
        assert!(std::fs::read(&a).unwrap() == std::fs::read(&b).unwrap());
        let m = std::fs::metadata(&b).unwrap();
        assert!(m.blocks() * 512 < 8 << 20, "the copy takes {} bytes on the disk", m.blocks() * 512);
        assert_eq!(m.mode() & 0o200, 0o200);
        writable(&a, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ps_names_a_running_program() {
        let me = std::process::id() as i32;
        let (by_ps, own) = (command_by_ps(me), command_of(me));
        assert!(!by_ps.is_empty() && !own.is_empty());
        // both name this test program
        let name = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert!(String::from_utf8_lossy(&by_ps).contains(&name) && String::from_utf8_lossy(&own).contains(&name));
        assert!(command_by_ps(0x3fff_fff0).is_empty());
    }

    /// the guard ends the child when the parent is gone, and ends itself when the child is
    #[test]
    fn the_guard_ends_a_child_without_its_parent() {
        let mut parent = Command::new("sleep").arg("1").spawn().unwrap();
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        guard(parent.id(), child.id()).unwrap();
        parent.wait().unwrap();
        let t = std::time::Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(!status.success());
                break;
            }
            assert!(t.elapsed().as_secs() < 8, "the child lives on");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}
