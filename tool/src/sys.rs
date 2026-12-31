//! What differs between operating systems, in one place: no other file of the tool names a system or calls
//! `libc`. Run on Linux and on macOS; a branch that was not run on its system says so (docs/macos.md). The
//! Windows branches were never run: they compile (docs/windows.md).
use crate::conf::Res;
use std::io::{Read, Seek, SeekFrom, Write};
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

/// Windows: not done. A job object that ends its programs when it is closed is the way there.
#[cfg(windows)]
pub fn guard(_parent: u32, _child: u32) -> Res<()> {
    Ok(())
}

/// The same where the kernel has no such thing: a small shell beside the two that ends `child` once `parent` is
/// gone, and itself once `child` is. Call it after the start, when `guarded()`.
#[cfg(unix)]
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

/// the command line of a running program, by PowerShell
#[cfg(windows)]
pub fn command_by_ps(pid: i32) -> Vec<u8> {
    let ask = format!("(Get-CimInstance Win32_Process -Filter \"ProcessId={pid}\").CommandLine");
    Command::new("powershell").args(["-NoProfile", "-Command", &ask]).stderr(Stdio::null()).output().map(|o| o.stdout).unwrap_or_default()
}

/// the command line of a running program, by `ps`: on every Unix
#[cfg(unix)]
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
    let fail = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut p = std::fs::metadata(file).map_err(fail)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.set_mode(if yes { p.mode() | 0o200 } else { p.mode() & !0o222 });
    }
    #[cfg(windows)]
    p.set_readonly(!yes);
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
pub fn roomy(sock: &Dgram) {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let size: libc::c_int = 1 << 20;
        unsafe { libc::setsockopt(sock.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVBUF, (&raw const size).cast(), std::mem::size_of_val(&size) as libc::socklen_t) };
    }
    let _ = sock;
}

/// the reader's queue is full, said at once (a Mac)
fn no_room(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    return e.raw_os_error() == Some(libc::ENOBUFS);
    #[cfg(windows)]
    return {
        let _ = e;
        false
    };
}

/// One frame to a local datagram socket. Ok(false): the reader's queue stayed full for `wait` and the frame is lost.
/// Linux waits by itself (the socket's write timeout, which must be `wait`); a Mac says ENOBUFS at once, so the
/// waiting is done here.
pub fn send_frame(sock: &Dgram, frame: &[u8], to: &Path, wait: Duration) -> std::io::Result<bool> {
    let t = Instant::now();
    loop {
        match dgram_to(sock, frame, to) {
            Ok(_) => return Ok(true),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Ok(false),
            Err(e) if no_room(&e) => {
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

// ---- the local lines between our programs and QEMU: sockets with a file's name on Unix. Windows has such
// sockets for streams only and Rust's library has none of them, so there a line is a port of 127.0.0.1 and the
// "socket file" is a small text file with the port's number in it.

#[cfg(unix)]
pub use std::os::unix::net::{UnixDatagram as Dgram, UnixStream as Stream};
#[cfg(windows)]
pub use std::net::{TcpStream as Stream, UdpSocket as Dgram};

/// the port a line's file names; `make`: a free one is taken and written there when the file has none
#[cfg(windows)]
fn port(at: &Path, make: bool) -> std::io::Result<u16> {
    if let Some(p) = std::fs::read_to_string(at).ok().and_then(|t| t.trim().parse().ok()) {
        return Ok(p);
    }
    if !make {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{}: no port in it", at.display())));
    }
    let p = std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
    std::fs::write(at, p.to_string())?;
    Ok(p)
}

#[cfg(unix)]
fn in_option(at: &Path) -> String {
    at.to_string_lossy().replace(',', ",,")
}

/// a line's address as QEMU's `-monitor` and `-qmp` take it, QEMU being the listener
pub fn chardev(at: &Path) -> Res<String> {
    #[cfg(unix)]
    return Ok(format!("unix:{},server,nowait", in_option(at)));
    #[cfg(windows)]
    return Ok(format!("tcp:127.0.0.1:{},server,nowait", port(at, true).map_err(|e| e.to_string())?));
}

/// a line's address as QEMU's `-netdev` takes it: `key` is "addr", "local" or "remote"
pub fn netdev_at(key: &str, at: &Path) -> Res<String> {
    #[cfg(unix)]
    return Ok(format!("{key}.type=unix,{key}.path={}", in_option(at)));
    #[cfg(windows)]
    return Ok(format!("{key}.type=inet,{key}.host=127.0.0.1,{key}.port={}", port(at, true).map_err(|e| e.to_string())?));
}

/// the listener of a line is there
pub fn up(at: &Path) -> bool {
    #[cfg(unix)]
    return at.exists();
    #[cfg(windows)]
    return connect(at).is_ok();
}

pub fn connect(at: &Path) -> std::io::Result<Stream> {
    #[cfg(unix)]
    return Stream::connect(at);
    #[cfg(windows)]
    return Stream::connect(("127.0.0.1", port(at, false)?));
}

/// our end of a line of single messages
pub fn dgram(at: &Path) -> std::io::Result<Dgram> {
    #[cfg(unix)]
    return Dgram::bind(at);
    #[cfg(windows)]
    return {
        let s = Dgram::bind(("127.0.0.1", 0))?;
        std::fs::write(at, s.local_addr()?.port().to_string())?;
        Ok(s)
    };
}

/// an end with no name, which only sends (the tests)
#[cfg(all(test, unix))]
pub fn dgram_unbound() -> std::io::Result<Dgram> {
    Dgram::unbound()
}

pub fn dgram_to(sock: &Dgram, frame: &[u8], to: &Path) -> std::io::Result<usize> {
    #[cfg(unix)]
    return sock.send_to(frame, to);
    #[cfg(windows)]
    return sock.send_to(frame, ("127.0.0.1", port(to, false)?));
}

/// What a stream has now, without waiting for more. Ok(0): the other end closed it.
pub fn read_now(s: &Stream, buf: &mut [u8]) -> std::io::Result<usize> {
    #[cfg(unix)]
    return {
        use std::os::fd::AsRawFd;
        // SAFETY: an open socket of ours, and a buffer of ours as long as we say
        let n = unsafe { libc::recv(s.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
        if n < 0 { Err(std::io::Error::last_os_error()) } else { Ok(n as usize) }
    };
    #[cfg(windows)]
    return {
        s.set_nonblocking(true)?;
        let n = (&*s).read(buf);
        s.set_nonblocking(false)?;
        n
    };
}

/// Wait up to `ms` for something to read on either. True: `sock` has (or may have) a message.
pub fn wait_either(sock: &Dgram, other: &Stream, ms: i32) -> bool {
    #[cfg(unix)]
    return {
        use std::os::fd::AsRawFd;
        let mut fds = [libc::pollfd { fd: sock.as_raw_fd(), events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: other.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
        // SAFETY: two descriptors of ours, in an array that lives through the call
        unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
        fds[0].revents != 0
    };
    // Windows: no waiting on two at once here; a short sleep, and the caller looks at both
    #[cfg(windows)]
    return {
        let _ = (sock, other, ms);
        std::thread::sleep(Duration::from_millis(2));
        true
    };
}

// ---- other programs, by their number

/// there is a program of that number
pub fn lives(pid: u32) -> bool {
    #[cfg(unix)]
    return pid > 0 && pid <= i32::MAX as u32 && unsafe { libc::kill(pid as i32, 0) } == 0;
    #[cfg(windows)]
    return Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!(" {pid} ")));
}

/// ask a program to end, as `kill` does
pub fn ask_to_end(pid: u32) {
    #[cfg(unix)]
    if pid > 0 && pid <= i32::MAX as u32 {
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    }
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// end a program that did not end when asked
pub fn end_now(pid: u32) {
    #[cfg(unix)]
    if pid > 0 && pid <= i32::MAX as u32 {
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    }
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// A program we started is gone: it can be collected now, or somebody of ours has collected it already.
pub fn collected(pid: u32) -> bool {
    #[cfg(unix)]
    return unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), libc::WNOHANG) } != 0;
    #[cfg(windows)]
    return !lives(pid);
}

// ---- Ctrl-C, a `kill`, a closed terminal: noted, so that a run can end its machine and take its files away
// (qemu::watch_signals does that) instead of just being gone. Windows: not done; Ctrl-C ends the tool at once.

static ASKED_TO_END: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(unix)]
extern "C" fn note_signal(_: libc::c_int) {
    ASKED_TO_END.store(true, std::sync::atomic::Ordering::SeqCst);
}
pub fn note_signals() {
    #[cfg(unix)]
    for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(s, note_signal as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }
}
pub fn asked_to_end() -> bool {
    ASKED_TO_END.load(std::sync::atomic::Ordering::SeqCst)
}

// ---- files

/// A lock on an open file that others of us respect, without waiting. False: somebody holds it.
pub fn lock(f: &std::fs::File, shared: bool) -> bool {
    if shared { f.try_lock_shared().is_ok() } else { f.try_lock().is_ok() }
}

/// what tells a file from another one of the same name that came after it
pub fn file_id(m: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    return std::os::unix::fs::MetadataExt::ino(m);
    #[cfg(windows)]
    return std::os::windows::fs::MetadataExt::creation_time(m);
}

/// A file in our memory, shared with the program that writes it. Windows: not done (None).
pub struct Shared {
    pub at: *mut u8,
    pub len: usize,
}
impl Shared {
    pub fn open(f: &std::fs::File, len: usize) -> Option<Shared> {
        #[cfg(unix)]
        return {
            use std::os::fd::AsRawFd;
            // SAFETY: a new mapping of an open file of ours; it is checked before it is used
            let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, f.as_raw_fd(), 0) };
            (p != libc::MAP_FAILED).then_some(Shared { at: p as *mut u8, len })
        };
        #[cfg(windows)]
        return {
            let _ = (f, len);
            None
        };
    }
}
impl Drop for Shared {
    fn drop(&mut self) {
        #[cfg(unix)]
        // SAFETY: the mapping made in open(), once
        unsafe {
            libc::munmap(self.at as *mut libc::c_void, self.len);
        }
    }
}

/// seconds this PC's clock is ahead of UTC at that moment. Windows: not done (0).
pub fn utc_offset(at: u64) -> i64 {
    #[cfg(unix)]
    return {
        let (secs, mut tm) = (at as libc::time_t, unsafe { std::mem::zeroed::<libc::tm>() });
        unsafe { libc::localtime_r(&secs, &mut tm) };
        tm.tm_gmtoff
    };
    #[cfg(windows)]
    return {
        let _ = at;
        0
    };
}

#[cfg(all(test, unix))]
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
    fn a_stream_is_read_without_waiting() {
        let (a, mut b) = Stream::pair().unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(read_now(&a, &mut buf).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        b.write_all(b"frame").unwrap();
        assert_eq!(read_now(&a, &mut buf).unwrap(), 5);
        assert_eq!(&buf[..5], b"frame");
        drop(b);
        assert_eq!(read_now(&a, &mut buf).unwrap(), 0, "a closed line reads as its end");
    }

    #[test]
    fn waiting_on_two_lines_says_which_has_something() {
        let dir = std::env::temp_dir().join(format!("ihu-sys-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ours = dgram(&dir.join("ours")).unwrap();
        let (a, mut b) = Stream::pair().unwrap();
        let t = Instant::now();
        assert!(!wait_either(&ours, &a, 60) && t.elapsed() >= Duration::from_millis(50), "nothing on either: the whole wait");
        b.write_all(b"x").unwrap();
        let t = Instant::now();
        assert!(!wait_either(&ours, &a, 2000) && t.elapsed() < Duration::from_millis(500), "the stream has something: back at once, and not the socket's turn");
        dgram_to(&dgram_unbound().unwrap(), b"frame", &dir.join("ours")).unwrap();
        assert!(wait_either(&ours, &a, 2000));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_is_known_by_its_number() {
        let mut c = Command::new("sleep").arg("60").spawn().unwrap();
        assert!(lives(c.id()) && !collected(c.id()));
        ask_to_end(c.id());
        let t = Instant::now();
        while c.try_wait().unwrap().is_none() {
            assert!(t.elapsed().as_secs() < 5, "it does not end when asked");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!lives(c.id()) && !lives(0));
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
