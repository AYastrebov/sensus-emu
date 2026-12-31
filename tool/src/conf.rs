//! Where things are, and the settings of the emulated unit (ihu.toml beside the program's folder).
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub type Res<T> = Result<T, String>;

/// The emulator's folder. IHU_ROOT if set (the launcher sets it to its own folder); else the folder this program lies in, as
/// tool/target/release/ihu, so that a copied or moved folder works on itself and not on the one it was built in;
/// else the folder it was built in.
pub fn root() -> PathBuf {
    if let Some(r) = std::env::var_os("IHU_ROOT").filter(|r| !r.is_empty()) {
        return PathBuf::from(r);
    }
    static FOUND: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let built_in = || Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
            std::env::current_exe().ok().and_then(|e| root_of(&e)).unwrap_or_else(built_in)
        })
        .clone()
}
/// the root a program at ROOT/tool/target/<profile>/ihu belongs to, if that folder looks like one
pub fn root_of(exe: &Path) -> Option<PathBuf> {
    let exe = exe.canonicalize().ok()?;
    let r = exe.ancestors().nth(4)?;
    (exe.ancestors().nth(3)?.file_name()? == "tool" && r.join("machine").is_dir()).then(|| crate::sys::plain(r.to_path_buf()))
}
/// a path of the settings file, which is not written against any working folder: against the root
pub fn from_root(p: &str) -> PathBuf {
    if Path::new(p).is_absolute() { PathBuf::from(p) } else { root().join(p) }
}
/// a folder that a variable of the environment names, else one of that name beside this folder
fn elsewhere(var: &str, beside: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| root().join("..").join(beside))
}
/// the SDK for programs that run in the unit (github.com/AYastrebov/sensus-kit): `IHU_KIT`
pub fn kit() -> PathBuf {
    elsewhere("IHU_KIT", "sensus-kit")
}
/// sls13n's console tools for the unit (github.com/sls13n/sensus-ihu; no licence, so never a part of this): `IHU_SENSUS_IHU`
pub fn sensus_ihu() -> PathBuf {
    elsewhere("IHU_SENSUS_IHU", "sensus-ihu")
}
/// a manifest and icons for the packages that carry our own programs into the unit (console, cmd)
pub fn carrier() -> PathBuf {
    root().join("console/carrier")
}
/// folders that are never written, whatever a command names: `IHU_READONLY`, separated as in PATH (colons; on Windows semicolons; where dumps lie)
pub fn readonly() -> Vec<PathBuf> {
    std::env::var_os("IHU_READONLY").map(|v| std::env::split_paths(&v).filter(|p| !p.as_os_str().is_empty()).collect()).unwrap_or_default()
}
/// a unit's own IVIExtension.dll, from which `ihu essential` reads the names its stand-ins must have: `IHU_IVIEXTENSION`
pub fn iviextension() -> Option<PathBuf> {
    std::env::var_os("IHU_IVIEXTENSION").filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.exists())
}
/// Qt5Cored.dll and msvcr90d.dll, which every app's link to the launcher needs and no eMMC has: in libs/ here,
/// or in the folder `IHU_LIBS` names.
pub fn libs() -> Option<PathBuf> {
    let named = std::env::var_os("IHU_LIBS").filter(|v| !v.is_empty()).map(PathBuf::from);
    [Some(root().join("libs")), named].into_iter().flatten().find(|d| d.join("Qt5Cored.dll").exists() && d.join("msvcr90d.dll").exists())
}
/// The machine's program. `IHU_QEMU` names another build of it, for comparing builds (docs/development.md).
pub fn qemu() -> PathBuf {
    match std::env::var_os("IHU_QEMU") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => root().join(format!("build/qemu-system-arm{}", std::env::consts::EXE_SUFFIX)),
    }
}
pub fn default_hdd() -> PathBuf {
    root().join("hdd.img")
}
/// the hard disk file of these settings
pub fn hdd(set: &Settings) -> PathBuf {
    if set.disk.is_empty() { default_hdd() } else { PathBuf::from(&set.disk) }
}
/// The folder of the running unit and its logs: out/, or IHU_OUT (what -o DIR is for one command).
pub fn run_folder() -> PathBuf {
    std::env::var_os("IHU_OUT").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| root().join("out"))
}
pub fn settings_file() -> PathBuf {
    // IHU_SETTINGS: another file than ihu.toml, for a test that must leave the owner's settings as they are
    std::env::var_os("IHU_SETTINGS").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| root().join("ihu.toml"))
}

/// What the unit is given at a start. `ihu panel` edits this; flags of `ihu run` change it for one run. The
/// machine reads them as IHU_* variables, which the program sets itself (qemu.rs: MACHINE_VARS).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// which imported dump to start (a folder of units/); empty: the only one there is
    pub unit: String,
    /// 1 or 4 (four: the unit's own number; no faster, its clock a tenth slow)
    pub processors: u32,
    /// the unit's screen in a window of QEMU's; without it pictures come from `ihu shot`
    pub window: bool,
    /// what the unit plays: "off" nowhere, "on" on this PC's sound (PipeWire), or a .wav file to write
    pub sound: String,
    /// vcm: our stand-in for the car's modem (closed). closed: QEMU's own network, closed.
    /// open: the same with the way out to the internet. none: no cable. Anything else: a value for -nic.
    /// filtered: the stand-in, and the names in `allow` can be reached by TCP (src/gate.rs).
    pub network: String,
    /// for network = "filtered": the names the unit may reach, with all below them, parted by spaces
    pub allow: String,
    /// where the modem stand-in says the car is
    pub latitude: f64,
    pub longitude: f64,
    /// km/h the car drives at from the start; 0: it stands. `ihu speed N` changes it while the unit runs
    pub speed: f64,
    /// the way it drives: a GPX file or lines of "latitude, longitude"; empty: a round of 2 km through the position
    pub route: String,
    /// seconds after the start at which the vehicle processor sends date and time; 0: never
    pub clock_after: u32,
    /// values of the car configuration other than the unit's own car has, "PARAMETER=VALUE ..." ("158=4": a
    /// head-up display); needs `ihu carconfig read` once
    pub car_config: String,
    /// km the car has driven when the unit starts; the odometer counts on from there while the car drives
    pub odometer: u32,
    /// l/100 km the car uses while it drives (the trip computer's fuel counters)
    pub fuel_use: f64,
    /// drawing on the PC's OpenGL; off: the unit's start stops early (for comparison)
    pub graphics: bool,
    /// the graphics answer and refuse as the unit's chip does (texture sizes, formats, samples, GLSL version; the
    /// back buffer is wiped after each frame); off: as the PC's OpenGL does, which takes more
    pub unit_limits: bool,
    /// the SATA disk (hdd.img, its writes forgotten); off: a unit without one
    pub hard_disk: bool,
    /// another hard disk file than hdd.img; empty: hdd.img
    pub disk: String,
    /// that file is a dump of a real disk: our tools never write it (the unit's writes are forgotten anyway)
    pub disk_is_dump: bool,
    /// a USB stick that is in from the start (a folder or an image; `--usb`). Of one run: never in ihu.toml.
    #[serde(skip)]
    pub usb: String,
    /// a folder for a unit that remembers (its own copy of the eMMC, a disk, a flash file); empty: forgets
    pub keep: String,
    /// lines of device accesses written to io.txt per device (IHU_IOLOG)
    pub log_devices: u32,
    pub log_vehicle: bool,
    pub log_ethernet: bool,
    pub log_disk: bool,
    /// how long `ihu run` and the panel let the unit run, in seconds
    pub seconds: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            unit: String::new(),
            // four, as the unit has: with one, HMIManager is ready only about 85 ms before Startup's one-shot signal
            // and a busy PC makes the start hang (notes/start-race.md); sound has gaps with one, too
            processors: 4,
            window: false,
            sound: "off".into(),
            network: "vcm".into(),
            // what our own apps ask for (the showcase's Online page)
            allow: "raw.githubusercontent.com api.open-meteo.com".into(),
            latitude: 57.7089,
            longitude: 11.9746,
            speed: 0.0,
            route: String::new(),
            clock_after: 60,
            car_config: String::new(),
            odometer: 0,
            fuel_use: 7.0,
            graphics: true,
            unit_limits: true,
            hard_disk: true,
            disk: String::new(),
            disk_is_dump: false,
            usb: String::new(),
            keep: String::new(),
            log_devices: 2,
            log_vehicle: false,
            log_ethernet: false,
            log_disk: false,
            seconds: 3600,
        }
    }
}

impl Settings {
    /// the settings file, or the defaults if there is none; a file that cannot be understood is an error, not
    /// a silent fall back to the defaults (a wrong network setting must not become another one)
    pub fn load() -> Res<Settings> {
        let f = settings_file();
        match std::fs::read_to_string(&f) {
            Ok(t) => Settings::parse(&t).map_err(|e| format!("{}: {e}", f.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => err(format!("{}: {e}", f.display())),
        }
    }
    pub fn parse(text: &str) -> Res<Settings> {
        let s: Settings = toml::from_str(text).map_err(|e| e.message().to_string())?;
        s.validate()?;
        Ok(s)
    }
    /// what the machine cannot run with, said before it starts
    pub fn validate(&self) -> Res<()> {
        crate::carconf::pairs(&self.car_config)?;
        if self.odometer > 999_999 {
            return err("odometer: 0 to 999999 km");
        }
        if !(0.0..=50.0).contains(&self.fuel_use) {
            return err("fuel_use: 0 to 50 l/100 km");
        }
        if self.processors != 1 && self.processors != 4 {
            return err(format!("processors = {}: the unit has 4 (the default here), or 1", self.processors));
        }
        if !(-90.0..=90.0).contains(&self.latitude) || !(-180.0..=180.0).contains(&self.longitude) {
            return err(format!("position {}, {}: latitude is -90 to 90, longitude -180 to 180", self.latitude, self.longitude));
        }
        if !(0.0..=crate::drive::TOP_KMH).contains(&self.speed) {
            return err(format!("speed = {}: 0 to {} km/h", self.speed, crate::drive::TOP_KMH));
        }
        if self.network.is_empty() {
            return err("network is empty: vcm, filtered, closed, open or none");
        }
        if let Some(e) = crate::gate::names(&self.allow).iter().find_map(|n| crate::gate::check(n).err()) {
            return err(format!("allow has {e}"));
        }
        if !matches!(self.sound.as_str(), "off" | "on") && !self.sound.to_lowercase().ends_with(".wav") {
            return err(format!("sound = \"{}\": off, on, or a file that ends in .wav", self.sound));
        }
        if self.seconds == 0 {
            return err("seconds = 0: the unit would not run");
        }
        Ok(())
    }
    /// true if the unit can reach the internet with this setting
    pub fn goes_out(&self) -> bool {
        // "filtered" is not counted: only the names its user listed are reached, and no program of the unit's own
        // learns their addresses
        !matches!(self.network.as_str(), "vcm" | "filtered" | "closed" | "none") && !self.network.contains("restrict=on")
    }
    pub fn save(&self) -> Res<()> {
        let head = "# The emulated unit's settings: written by `ihu panel`, read by every `ihu` command.\n\
                    # What each one means: `ihu help settings`.\n";
        let body = toml::to_string(self).map_err(|e| e.to_string())?;
        std::fs::write(settings_file(), format!("{head}{body}")).map_err(|e| e.to_string())
    }
}

/// A lock on a file, held until dropped: so that two of us do not use one folder or one disk at a time.
/// Advisory: it holds between `ihu` processes, which is where the clashes came from.
pub struct Lock(#[allow(dead_code)] std::fs::File);
impl Lock {
    fn take(path: &Path, shared: bool, what: &str) -> Res<Lock> {
        let f = std::fs::OpenOptions::new().read(true).write(!shared).create(!shared).open(path).or_else(|_| std::fs::File::open(path));
        let f = f.map_err(|e| format!("{}: {e}", path.display()))?;
        if !crate::sys::lock(&f, shared) {
            return err(format!("{what}: {} is in use by another ihu (a running unit? `ihu stop`, or give this one its own with -o or --keep)", path.display()));
        }
        Ok(Lock(f))
    }
    /// alone on it: a folder of logs and sockets, a disk that is written
    pub fn alone(path: &Path, what: &str) -> Res<Lock> {
        Lock::take(path, false, what)
    }
    /// with others: a disk whose writes are forgotten
    pub fn shared(path: &Path, what: &str) -> Res<Lock> {
        Lock::take(path, true, what)
    }
}

pub fn err<T>(text: impl Into<String>) -> Res<T> {
    Err(text.into())
}

pub use crate::sys::{asked_to_end, note_signals};

/// Copy a big file so that the name `to` only ever holds a whole copy: an interrupted one leaves a file of
/// another name, which the next try replaces.
pub fn copy_whole(from: &Path, to: &Path) -> Res<()> {
    let part = PathBuf::from(format!("{}.part", to.display()));
    let _ = std::fs::remove_file(&part);
    let done = crate::sys::copy(from, &part)
        .and_then(|_| std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display())));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done.map(|_| ())
}

/// The files one run of the unit writes into its folder of logs. Only these are ever removed from one.
pub const RUN_FILES: &[&str] = &[
    "ser0.txt", "ser1.txt", "ser2.txt", "ser3.txt", "ser4.txt", "io.txt", "vcm.txt", "qemu.log", "qemu.sock", "vcm.sock", "monitor.sock", "qmp.sock", "finger.sock", "ihu.pid", "speed", "speed.now", "car.send",
    "speed.now.tmp", "screen.map", "dim.ppm", "dim.ppm.tmp", "dim.txt", "dim.ask", "dim.ask.tmp", "usb.img.part", "sound.file",
];
/// A folder for logs: it is made, or it is one of ours already (it has a lock file or a debug log), or it is
/// empty. Anything else is somebody's folder, which we do not fill and never clean.
pub fn log_folder(out: &Path) -> Res<()> {
    if out.is_dir() {
        let ours = out.join("ihu.lock").exists() || out.join("ser0.txt").exists();
        // what does not make it somebody's: the Finder's note of its window, and folders of logs of ours
        // (out/bench and out/check are there before anything is in out itself), and out/essential (disk.rs)
        let empty = std::fs::read_dir(out).map(|d| d.flatten().all(|e| e.file_name() == ".DS_Store" || e.file_name() == "essential" || e.path().join("ihu.lock").exists())).unwrap_or(false);
        if !ours && !empty {
            return err(format!("{} has files and is no folder of logs of ours (no ihu.lock, no ser0.txt): give an empty or a new folder", out.display()));
        }
        return Ok(());
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))
}
/// take the last run's files out of a folder of logs; call it with the folder's lock held
pub fn clean_run_files(out: &Path) {
    for f in RUN_FILES {
        let _ = std::fs::remove_file(out.join(f));
    }
}

/// run a program to its end; its output, or what went wrong
pub fn sh(program: &str, args: &[&str]) -> Res<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return err(format!("{program} {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn read(path: &Path) -> Res<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn has(haystack: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    !n.is_empty() && haystack.windows(n.len()).any(|w| w == n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_checked() {
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
        assert_eq!(Settings::parse("processors = 1\nnetwork = \"none\"").unwrap().processors, 1);
        assert_eq!(Settings::default().processors, 4);
        assert!(Settings::parse("processors = 3").unwrap_err().contains("4 (the default here), or 1"));
        assert!(Settings::parse("netwrok = \"open\"").unwrap_err().contains("unknown field"));
        assert!(Settings::parse("latitude = 123.0").is_err());
        assert!(Settings::default().validate().is_ok());
    }

    #[test]
    fn only_named_networks_are_closed() {
        let net = |n: &str| Settings { network: n.into(), ..Settings::default() }.goes_out();
        assert!(!net("vcm") && !net("closed") && !net("none") && !net("user,restrict=on") && !net("filtered"));
        let allow = |a: &str| Settings { allow: a.into(), ..Settings::default() }.validate().is_ok();
        assert!(allow("") && allow("example.org *.a-b.example.net") && !allow("com") && !allow("exa mple.org/x") && !allow("*"));
        assert!(net("open") && net("user") && net("tap,ifname=tap0"));
    }

    #[test]
    fn the_root_is_where_the_program_lies() {
        let t = std::env::temp_dir().join(format!("ihu-root-test-{}", std::process::id()));
        let bin = t.join("tool/target/release");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("ihu"), "").unwrap();
        assert_eq!(root_of(&bin.join("ihu")), None, "no machine/ there: not a root");
        std::fs::create_dir_all(t.join("machine")).unwrap();
        assert_eq!(root_of(&bin.join("ihu")), Some(crate::sys::plain(t.canonicalize().unwrap())));
        // a program somewhere else (cargo's own target folder) belongs to no root
        std::fs::create_dir_all(t.join("a/b/c/d")).unwrap();
        std::fs::write(t.join("a/b/c/d/ihu"), "").unwrap();
        assert_eq!(root_of(&t.join("a/b/c/d/ihu")), None);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn only_a_folder_of_logs_is_cleaned() {
        let t = std::env::temp_dir().join(format!("ihu-logs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        assert!(log_folder(&t).is_ok() && t.is_dir(), "a new folder is made");
        assert!(log_folder(&t).is_ok(), "an empty one is taken");
        std::fs::create_dir(t.join("essential")).unwrap();
        assert!(log_folder(&t).is_ok(), "the two libraries for apps are put there before the first run");
        std::fs::write(t.join("thesis.txt"), "mine").unwrap();
        assert!(log_folder(&t).unwrap_err().contains("no folder of logs of ours"));
        std::fs::write(t.join("ser0.txt"), "old").unwrap();
        assert!(log_folder(&t).is_ok());
        clean_run_files(&t);
        assert!(!t.join("ser0.txt").exists() && t.join("thesis.txt").exists(), "only a run's own files go");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_lock_keeps_a_second_one_out() {
        let f = std::env::temp_dir().join(format!("ihu-lock-test-{}", std::process::id()));
        let a = Lock::alone(&f, "test").unwrap();
        assert!(Lock::alone(&f, "test").is_err() && Lock::shared(&f, "test").is_err());
        drop(a);
        // Another test may be starting a program at this moment: between its fork and its exec the new process
        // holds a copy of our open file, and the lock with it, for an instant.
        let t = std::time::Instant::now();
        let b = loop {
            match Lock::shared(&f, "test") {
                Ok(b) => break b,
                Err(e) if t.elapsed().as_secs() >= 2 => panic!("{e}"),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
            }
        };
        assert!(Lock::shared(&f, "test").is_ok() && Lock::alone(&f, "test").is_err());
        drop(b);
        let _ = std::fs::remove_file(&f);
    }
}
