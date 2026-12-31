//! What differs between operating systems, in one place: no other file of the tool names a system or calls
//! `libc` or `windows-sys`. Run on Linux, on macOS (docs/macos.md) and on Windows (docs/windows.md); a branch that
//! was not run on its system says so.
use crate::conf::Res;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, AsRawSocket};
#[cfg(windows)]
use windows_sys::Win32::Foundation as wf;
#[cfg(windows)]
use windows_sys::Win32::System::{Console as wcon, JobObjects as wjob, Memory as wmem, Threading as wthr, Time as wtime, IO as wio};
#[cfg(windows)]
use windows_sys::Win32::{Networking::WinSock as wsock, Storage::FileSystem as wfs};

/// Once at the program's start. Windows: what we start (QEMU with its libraries, mtools, unzip) lies in MSYS2's folders,
/// which are on no path outside its own shell: they are put on ours. `IHU_MSYS2` names another place than runtime/ here (a package) or C:\msys64.
pub fn prepare(root: &Path) {
    #[cfg(windows)]
    {
        let msys = std::env::var_os("IHU_MSYS2").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
        // a package brings what it needs of MSYS2 along (machine/package-win.sh)
        let msys = msys.or_else(|| Some(root.join("runtime")).filter(|p| p.is_dir())).unwrap_or_else(|| r"C:\msys64".into());
        let old = std::env::var_os("PATH").unwrap_or_default();
        // its programs first: a library of the same name from elsewhere must not get into QEMU. Its Unix tools last:
        // some have the names of Windows' own
        let all = std::iter::once(msys.join(r"ucrt64\bin")).chain(std::env::split_paths(&old)).chain([msys.join(r"usr\bin")]);
        if let Ok(path) = std::env::join_paths(all) {
            std::env::set_var("PATH", path);
        }
        // for ihu-dim, which has no launcher in between here
        if std::env::var_os("IHU_ROOT").is_none_or(|r| r.is_empty()) {
            std::env::set_var("IHU_ROOT", root);
        }
    }
    let _ = root;
}

/// The program of the driver display: its launcher, a shell script, which also builds it; on Windows the program itself.
pub fn dim_program(root: &Path) -> std::path::PathBuf {
    root.join(if cfg!(windows) { "dim/target/release/ihu-dim.exe" } else { "ihu-dim" })
}

/// A path as other programs take it: Rust's `canonicalize` writes \\?\C:\... on Windows, which few understand.
pub fn plain(p: std::path::PathBuf) -> std::path::PathBuf {
    #[cfg(windows)]
    if let Some(rest) = p.to_str().and_then(|t| t.strip_prefix(r"\\?\")).filter(|t| t.as_bytes().get(1) == Some(&b':')) {
        return rest.into();
    }
    p
}

/// how the machine is built; ninja knows the program by its whole name only
pub const NINJA: &str = if cfg!(windows) { "ninja -C build qemu-system-arm.exe" } else { "ninja -C build qemu-system-arm" };

/// QEMU's window: GTK, and Cocoa on a Mac
pub const WINDOW: &str = if cfg!(target_os = "macos") { "cocoa" } else { "gtk" };

/// QEMU's sound output to the PC's own sound. `sink`: another output than the default one, where the system has
/// names for them (PipeWire; for a test, a null sink).
pub fn sound(sink: Option<&str>) -> String {
    if cfg!(target_os = "macos") {
        // opened without an error; nobody has listened to it yet
        "coreaudio,id=snd,out.frequency=48000".to_string()
    } else if cfg!(windows) {
        "dsound,id=snd,out.frequency=48000".to_string()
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

/// Windows: a job object of ours, which ends every program in it when its last handle is closed. The system closes
/// it with us, however we end.
#[cfg(windows)]
pub fn guard(_parent: u32, child: u32) -> Res<()> {
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let fail = |what: &str| Err(format!("the guard of a started program: {what}: {}", std::io::Error::last_os_error()));
    // SAFETY: handles made here and checked; the job's stays open for as long as we live, which is its purpose
    unsafe {
        let job = *JOB.get_or_init(|| {
            let job = wjob::CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut limit: wjob::JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limit.BasicLimitInformation.LimitFlags = wjob::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = std::mem::size_of_val(&limit) as u32;
            if !job.is_null() && wjob::SetInformationJobObject(job, wjob::JobObjectExtendedLimitInformation, (&raw const limit).cast(), size) == 0 {
                return 0;
            }
            job as usize
        }) as wf::HANDLE;
        if job.is_null() {
            return fail("no job object");
        }
        let p = wthr::OpenProcess(wthr::PROCESS_SET_QUOTA | wthr::PROCESS_TERMINATE, 0, child);
        if p.is_null() {
            return fail("the program is gone already");
        }
        let done = wjob::AssignProcessToJobObject(job, p) != 0;
        let gone = !done && !lives(child);
        let said = if done || gone { Ok(()) } else { fail("not taken into the job") };
        wf::CloseHandle(p);
        said
    }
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

/// the command line of a running program, from the system
#[cfg(windows)]
pub fn command_by_ps(pid: i32) -> Vec<u8> {
    use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
    const COMMAND_LINE: i32 = 60; // ProcessCommandLineInformation: a UNICODE_STRING, its text behind it (Windows 8.1 on)
    let mut buf = vec![0u64; 9000]; // the longest there is: 32767 characters
    let mut size = 0u32;
    // SAFETY: a buffer of ours with its true size; the string is read within what the system says it wrote there
    unsafe {
        let p = wthr::OpenProcess(wthr::PROCESS_QUERY_LIMITED_INFORMATION | wthr::PROCESS_SYNCHRONIZE, 0, pid as u32);
        if p.is_null() {
            return vec![];
        }
        let r = NtQueryInformationProcess(p, COMMAND_LINE, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut size);
        let over = wthr::WaitForSingleObject(p, 0) != wf::WAIT_TIMEOUT; // ended, and only a handle keeps its number
        wf::CloseHandle(p);
        if r < 0 || over {
            return vec![];
        }
        let s = &*(buf.as_ptr() as *const wf::UNICODE_STRING);
        let (from, len) = (s.Buffer as usize, s.Length as usize);
        let (first, last) = (buf.as_ptr() as usize, buf.as_ptr() as usize + buf.len() * 8);
        if from < first || from + len > last {
            return vec![];
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(s.Buffer, len / 2)).into_bytes()
    }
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
    sparse(&dst);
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

/// "FILE@@OFFSET" of a partition that begins at a sector, the form mtools takes with -i. The offset is in bytes; on
/// Windows in sectors ("S"), because mtools there refuses a number near 4 GB.
pub fn mtools_at(file: &Path, sector: u64) -> String {
    let at = if cfg!(windows) { format!("{sector}S") } else { (sector * 512).to_string() };
    format!("{}@@{at}", file.to_string_lossy())
}

/// Say of a new file that what is never written in it shall take no room on the disk: Unix does so by itself,
/// Windows only when asked (and writes the zeros out otherwise). No fault if the file system cannot.
pub fn sparse(f: &std::fs::File) {
    #[cfg(windows)]
    // SAFETY: an open file of ours, no buffers
    unsafe {
        let mut n = 0u32;
        wio::DeviceIoControl(f.as_raw_handle(), windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut());
    }
    let _ = f;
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
    // Windows: 64 KB by itself
    #[cfg(windows)]
    {
        let size: i32 = 1 << 20;
        unsafe { wsock::setsockopt(sock.as_raw_socket() as _, wsock::SOL_SOCKET, wsock::SO_RCVBUF, (&raw const size).cast(), 4) };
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
    let c = if cfg!(windows) {
        windows_dialog("$d = New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect = $true; $d.Title = $env:IHU_TITLE; if ($d.ShowDialog($o) -eq 'OK') { $d.FileNames -join $env:IHU_AND }", title)
    } else if cfg!(target_os = "macos") {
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

/// a dialog of Windows, by PowerShell; its owner is a window on top, or the dialog may open behind the panel
fn windows_dialog(script: &str, title: &str) -> Command {
    let mut c = Command::new("powershell");
    let all = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; $o = New-Object System.Windows.Forms.Form -Property @{{TopMost = $true}}; {script}");
    c.args(["-NoProfile", "-STA", "-Command", &all]).env("IHU_TITLE", title).env("IHU_AND", AND);
    c
}

/// The desktop's own chooser for a file or a folder: `zenity` on Linux, AppleScript on a Mac, PowerShell on Windows. None: nothing chosen.
/// An error: there is no chooser, and the path is typed instead.
pub fn choose(folder: bool, title: &str) -> Res<Option<String>> {
    let c = if cfg!(windows) {
        windows_dialog(if folder {
            "$d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = $env:IHU_TITLE; if ($d.ShowDialog($o) -eq 'OK') { $d.SelectedPath }"
        } else {
            "$d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = $env:IHU_TITLE; if ($d.ShowDialog($o) -eq 'OK') { $d.FileName }"
        }, title)
    } else if cfg!(target_os = "macos") {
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
    // none twice: a port taken here is free again until QEMU has opened it
    static GIVEN: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
    let mut given = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    let p = loop {
        // free for both kinds of line
        let udp = Dgram::bind(("127.0.0.1", 0))?;
        let p = udp.local_addr()?.port();
        if !given.contains(&p) && std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
            break p;
        }
    };
    given.push(p);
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
    return {
        // Windows tries a port that nobody listens on for two seconds; a listener on this PC answers at once
        let s = Stream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port(at, false)?).into(), Duration::from_millis(300))?;
        s.set_nodelay(true)?;
        Ok(s)
    };
}

/// our end of a line of single messages
pub fn dgram(at: &Path) -> std::io::Result<Dgram> {
    #[cfg(unix)]
    return Dgram::bind(at);
    #[cfg(windows)]
    return {
        let s = Dgram::bind(("127.0.0.1", 0))?;
        // a message to a port nobody reads yet must not come back to us as an error of our next read
        let (off, mut n) = (0u32, 0u32);
        // SAFETY: an open socket of ours, and four bytes in
        unsafe { wsock::WSAIoctl(s.as_raw_socket() as _, wsock::SIO_UDP_CONNRESET, (&raw const off).cast(), 4, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut(), None) };
        std::fs::write(at, s.local_addr()?.port().to_string())?;
        Ok(s)
    };
}

/// whether a frame that found the reader's queue full is known to be lost: a port of 127.0.0.1 (Windows) drops it silently
#[cfg(test)]
pub const TELLS_LOSS: bool = cfg!(unix);

/// an end with no name, which only sends (the tests)
#[cfg(test)]
pub fn dgram_unbound() -> std::io::Result<Dgram> {
    #[cfg(unix)]
    return Dgram::unbound();
    #[cfg(windows)]
    return Dgram::bind(("127.0.0.1", 0));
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
    #[cfg(windows)]
    return {
        let mut fds = [wsock::WSAPOLLFD { fd: sock.as_raw_socket() as _, events: wsock::POLLRDNORM, revents: 0 }, wsock::WSAPOLLFD { fd: other.as_raw_socket() as _, events: wsock::POLLRDNORM, revents: 0 }];
        // SAFETY: two sockets of ours, in an array that lives through the call
        unsafe { wsock::WSAPoll(fds.as_mut_ptr(), 2, ms) };
        fds[0].revents != 0
    };
}

// ---- other programs, by their number

/// there is a program of that number
pub fn lives(pid: u32) -> bool {
    #[cfg(unix)]
    return pid > 0 && pid <= i32::MAX as u32 && unsafe { libc::kill(pid as i32, 0) } == 0;
    #[cfg(windows)]
    return unsafe {
        let p = if pid == 0 { std::ptr::null_mut() } else { wthr::OpenProcess(wthr::PROCESS_SYNCHRONIZE, 0, pid) };
        // one that has ended keeps its number while somebody holds a handle of it
        !p.is_null() && {
            let r = wthr::WaitForSingleObject(p, 0);
            wf::CloseHandle(p);
            r == wf::WAIT_TIMEOUT
        }
    };
}

/// The event by which a program of ours is asked to end on Windows, which has no SIGTERM: the machine waits for its
/// own (machine/ihu_h2.c, ihu_end_init), an `ihu` that notes signals too (`note_signals`).
#[cfg(windows)]
fn end_event(pid: u32) -> Vec<u16> {
    format!("Local\\ihu-end-{pid}\0").encode_utf16().collect()
}

/// Ask a program to end, as `kill` does. Windows: one that does not listen is ended.
pub fn ask_to_end(pid: u32) {
    #[cfg(unix)]
    if pid > 0 && pid <= i32::MAX as u32 {
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    }
    #[cfg(windows)]
    // SAFETY: a name of ours with its end, and a handle that is checked
    unsafe {
        let e = wthr::OpenEventW(wthr::EVENT_MODIFY_STATE, 0, end_event(pid).as_ptr());
        if e.is_null() {
            return end_now(pid);
        }
        wthr::SetEvent(e);
        wf::CloseHandle(e);
    }
}

/// end a program that did not end when asked
pub fn end_now(pid: u32) {
    #[cfg(unix)]
    if pid > 0 && pid <= i32::MAX as u32 {
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    }
    #[cfg(windows)]
    // SAFETY: a handle that is checked
    unsafe {
        let p = if pid == 0 { std::ptr::null_mut() } else { wthr::OpenProcess(wthr::PROCESS_TERMINATE, 0, pid) };
        if !p.is_null() {
            wthr::TerminateProcess(p, 1);
            wf::CloseHandle(p);
        }
    }
}

/// A program we started is gone: it can be collected now, or somebody of ours has collected it already.
pub fn collected(pid: u32) -> bool {
    #[cfg(unix)]
    return unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), libc::WNOHANG) } != 0;
    #[cfg(windows)]
    return !lives(pid);
}

// ---- Ctrl-C, a `kill`, a closed terminal: noted, so that a run can end its machine and take its files away
// (qemu::watch_signals does that) instead of just being gone.

static ASKED_TO_END: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(unix)]
extern "C" fn note_signal(_: libc::c_int) {
    ASKED_TO_END.store(true, std::sync::atomic::Ordering::SeqCst);
}
#[cfg(windows)]
unsafe extern "system" fn note_console(what: u32) -> windows_sys::core::BOOL {
    ASKED_TO_END.store(true, std::sync::atomic::Ordering::SeqCst);
    // a closed console, the end of the session: we are ended as soon as this returns, so the cleaning gets its time
    if what != wcon::CTRL_C_EVENT && what != wcon::CTRL_BREAK_EVENT {
        std::thread::sleep(Duration::from_secs(8));
    }
    1
}
pub fn note_signals() {
    #[cfg(windows)]
    // SAFETY: a handler that only stores a flag; an event of ours, which a thread waits for and nobody closes
    unsafe {
        wcon::SetConsoleCtrlHandler(Some(note_console), 1);
        let e = wthr::CreateEventW(std::ptr::null(), 1, 0, end_event(std::process::id()).as_ptr()) as usize;
        if e != 0 {
            std::thread::spawn(move || {
                if wthr::WaitForSingleObject(e as wf::HANDLE, wthr::INFINITE) == wf::WAIT_OBJECT_0 {
                    ASKED_TO_END.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            });
        }
    }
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
    // Windows holds everybody to a lock, also the machine we start on a locked disk file: there it lies on one byte
    // far behind any file's end, where only we look
    #[cfg(windows)]
    return {
        let mut at: wio::OVERLAPPED = unsafe { std::mem::zeroed() };
        at.Anonymous.Anonymous.OffsetHigh = 0x4000_0000;
        let how = wfs::LOCKFILE_FAIL_IMMEDIATELY | if shared { 0 } else { wfs::LOCKFILE_EXCLUSIVE_LOCK };
        // SAFETY: an open file of ours; it is no overlapped one, so the call is over when it returns
        unsafe { wfs::LockFileEx(f.as_raw_handle(), how, 0, 1, 0, &mut at) != 0 }
    };
    #[cfg(unix)]
    return if shared { f.try_lock_shared().is_ok() } else { f.try_lock().is_ok() };
}

/// what tells a file from another one of the same name that came after it
pub fn file_id(at: &Path) -> Option<u64> {
    #[cfg(unix)]
    return std::fs::metadata(at).ok().map(|m| std::os::unix::fs::MetadataExt::ino(&m));
    // its number in the file system: a new file of an old one's name gets that one's time of making for a while
    #[cfg(windows)]
    return {
        let f = std::fs::File::open(at).ok()?;
        // SAFETY: an open file of ours, and a struct of ours to fill
        unsafe {
            let mut i: wfs::BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            (wfs::GetFileInformationByHandle(f.as_raw_handle(), &mut i) != 0).then_some((i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64)
        }
    };
}

/// A file in our memory, shared with the program that writes it.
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
        // SAFETY: a new view of an open file of ours, checked before it is used; it stays when the mapping's handle goes
        return unsafe {
            let m = wmem::CreateFileMappingW(f.as_raw_handle(), std::ptr::null(), wmem::PAGE_READWRITE, 0, 0, std::ptr::null());
            if m.is_null() {
                return None;
            }
            let v = wmem::MapViewOfFile(m, wmem::FILE_MAP_WRITE, 0, 0, len);
            wf::CloseHandle(m);
            (!v.Value.is_null()).then_some(Shared { at: v.Value as *mut u8, len })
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
        #[cfg(windows)]
        // SAFETY: the view made in open(), once
        unsafe {
            wmem::UnmapViewOfFile(wmem::MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at.cast() });
        }
    }
}

/// seconds this PC's clock is ahead of UTC at that moment
pub fn utc_offset(at: u64) -> i64 {
    #[cfg(unix)]
    return {
        let (secs, mut tm) = (at as libc::time_t, unsafe { std::mem::zeroed::<libc::tm>() });
        unsafe { libc::localtime_r(&secs, &mut tm) };
        tm.tm_gmtoff
    };
    #[cfg(windows)]
    return {
        const EPOCH: u64 = 11_644_473_600; // seconds from Windows' year 1601 to 1970
        let ticks = (at + EPOCH) * 10_000_000;
        // SAFETY: structs of ours; no time zone given means this PC's
        unsafe {
            let from = wf::FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
            let (mut utc, mut local, mut to) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed::<wf::FILETIME>());
            if wtime::FileTimeToSystemTime(&from, &mut utc) == 0 || wtime::SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 || wtime::SystemTimeToFileTime(&local, &mut to) == 0 {
                return 0;
            }
            let there = (to.dwHighDateTime as u64) << 32 | to.dwLowDateTime as u64;
            (there as i64 - ticks as i64) / 10_000_000
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// two ends of a stream
    fn pair() -> (Stream, Stream) {
        #[cfg(unix)]
        return Stream::pair().unwrap();
        #[cfg(windows)]
        return {
            let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let a = Stream::connect(l.local_addr().unwrap()).unwrap();
            (a, l.accept().unwrap().0)
        };
    }
    /// a program that runs for a minute
    fn sleeper() -> std::process::Child {
        #[cfg(unix)]
        return Command::new("sleep").arg("60").spawn().unwrap();
        #[cfg(windows)]
        return Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    }
    /// bytes a file takes on the disk
    fn on_disk(at: &Path) -> u64 {
        #[cfg(unix)]
        return std::os::unix::fs::MetadataExt::blocks(&std::fs::metadata(at).unwrap()) * 512;
        #[cfg(windows)]
        return {
            let name: Vec<u16> = at.to_str().unwrap().encode_utf16().chain([0]).collect();
            let mut high = 0u32;
            let low = unsafe { wfs::GetCompressedFileSizeW(name.as_ptr(), &mut high) };
            (high as u64) << 32 | low as u64
        };
    }

    #[test]
    fn a_lock_is_felt_by_us_and_by_nobody_else() {
        let at = std::env::temp_dir().join(format!("ihu-sys-lock-{}", std::process::id()));
        std::fs::write(&at, b"disk").unwrap();
        let open = || std::fs::OpenOptions::new().read(true).write(true).open(&at).unwrap();
        let (a, b, mut other) = (open(), open(), open());
        assert!(lock(&a, false));
        assert!(!lock(&b, false) && !lock(&b, true));
        // the machine reads and writes a disk file that we hold the lock of
        other.write_all(b"DISK").unwrap();
        assert_eq!(std::fs::read(&at).unwrap(), b"DISK");
        drop(a);
        // another test may be starting a program just now: until that one runs, it holds a copy of `a`, lock and all
        let free = Instant::now();
        while !lock(&b, true) && free.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(lock(&b, true) && lock(&other, true));
        drop((b, other));
        let _ = std::fs::remove_file(&at);
    }

    #[test]
    fn a_shared_file_shows_what_the_other_side_writes() {
        let at = std::env::temp_dir().join(format!("ihu-sys-map-{}", std::process::id()));
        std::fs::write(&at, vec![0u8; 8192]).unwrap();
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&at).unwrap();
        let (a, b) = (Shared::open(&f, 8192).unwrap(), Shared::open(&f, 8192).unwrap());
        unsafe { a.at.add(5000).write_volatile(77) };
        assert_eq!(unsafe { b.at.add(5000).read_volatile() }, 77);
        drop((a, b, f));
        let id = file_id(&at);
        assert!(id.is_some() && id == file_id(&at));
        let _ = std::fs::remove_file(&at);
    }

    #[test]
    fn this_pcs_clock_is_within_a_day_of_utc() {
        assert!(utc_offset(1_790_000_000).abs() <= 14 * 3600);
        assert_eq!(utc_offset(1_790_000_000) % 900, 0);
    }

    #[test]
    fn a_copy_keeps_the_bytes_and_the_holes() {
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
        assert!(on_disk(&b) < 8 << 20, "the copy takes {} bytes on the disk", on_disk(&b));
        assert!(!std::fs::metadata(&b).unwrap().permissions().readonly());
        writable(&a, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stream_is_read_without_waiting() {
        let (a, mut b) = pair();
        let mut buf = [0u8; 16];
        assert_eq!(read_now(&a, &mut buf).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        b.write_all(b"frame").unwrap();
        assert_eq!(read_now(&a, &mut buf).unwrap(), 5);
        assert_eq!(&buf[..5], b"frame");
        drop(b);
        // a program that another test starts just now holds a copy of `b` until it runs: the end shows a moment later
        let closed = Instant::now();
        while read_now(&a, &mut buf).is_err() && closed.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(read_now(&a, &mut buf).unwrap(), 0, "a closed line reads as its end");
    }

    #[test]
    fn waiting_on_two_lines_says_which_has_something() {
        let dir = std::env::temp_dir().join(format!("ihu-sys-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ours = dgram(&dir.join("ours")).unwrap();
        let (a, mut b) = pair();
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
        let mut c = sleeper();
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

    /// the guard ends the child when the parent is gone, and ends itself when the child is. (Windows: the parent is
    /// this test program itself; docs/windows.md says how it was tried.)
    #[cfg(unix)]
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
