//! Starting the machine, and talking to a running one (touches, pictures, the monitor).
use crate::conf::{self, err, Lock, Res, Settings};
use crate::{disk, vcm};
use std::io::{BufRead, BufReader, Read, Write};
use crate::sys::Stream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub fn sleep(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds));
}

/// One run of the unit: its settings, where its logs go, how long it may run.
pub struct Run {
    pub set: Settings,
    /// serial ports (ser0.txt is the debug port), io.txt, vcm.txt and the two sockets
    pub out: PathBuf,
    pub seconds: u64,
    /// more options for QEMU
    pub extra: Vec<String>,
}

impl Run {
    pub fn new(set: Settings) -> Run {
        let seconds = set.seconds;
        Run { set, out: conf::root().join("out"), seconds, extra: vec![] }
    }
}

pub struct Machine {
    child: Child,
    vcm: Option<vcm::Handle>,
    car: Option<crate::drive::Handle>,
    pub out: PathBuf,
    deadline: Instant,
    /// the log folder and the disks, ours while the machine runs
    _locks: Vec<Lock>,
}

fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// What the machine reads of its environment and the settings decide. The program sets or removes each one for
/// the machine itself; a value inherited from the shell is not passed on: IHU_HDD from there once made the machine
/// write a disk file that no lock and no "never written" of ours knew about. (The machine's other IHU_* variables,
/// its extra logs, have no setting and still pass.)
const MACHINE_VARS: &[&str] = &["IHU_HDD", "IHU_HDD_RO", "IHU_NOR", "IHU_TAB", "IHU_SPEED", "IHU_SUBSEND", "IHU_SUBSTART", "IHU_CARBLOCK", "IHU_ODOMETER", "IHU_FUEL", "IHU_DIM", "IHU_SCREEN", "IHU_USB_SETTLE", "IHU_SND", "IHU_IOLOG", "IHU_TIME", "IHU_GL", "IHU_GLLIMITS", "IHU_SUBLOG", "IHU_ETHLOG", "IHU_HDDLOG"];

/// the machines of this process: (process number, folder of logs), for the end by a signal
static RUNNING: std::sync::Mutex<Vec<(u32, PathBuf)>> = std::sync::Mutex::new(Vec::new());

/// what a run leaves in its folder that is of no use once the machine is gone: sockets, numbers
fn tidy(out: &Path) {
    // the sound file of this run: QEMU writes its two lengths only when it ends by itself
    if let Ok(file) = std::fs::read_to_string(out.join("sound.file")) {
        finish_wav(Path::new(file.trim()));
    }
    let _ = std::fs::remove_file(out.join("sound.file"));
    for f in ["screen.map", "qemu.sock", "vcm.sock", "monitor.sock", "qmp.sock", "finger.sock", "ihu.pid", "speed", "speed.now", "speed.now.tmp", "dim.ppm.tmp", "dim.ask", "dim.ask.tmp"] {
        let _ = std::fs::remove_file(out.join(f));
    }
}

/// A WAV file whose lengths were left at 0 gets them: of the RIFF chunk at byte 4, of the data at byte 40
/// (QEMU's header is 44 bytes). A file that has them, or is no such file, stays as it is.
pub fn finish_wav(file: &Path) {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(file) else { return };
    let mut head = [0u8; 44];
    let Ok(len) = f.metadata().map(|m| m.len()) else { return };
    if f.read_exact(&mut head).is_err() || &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" || &head[36..40] != b"data" || head[40..44] != [0; 4] {
        return;
    }
    let sizes = [(4u64, (len - 8).min(u32::MAX as u64) as u32), (40, (len - 44).min(u32::MAX as u64) as u32)];
    for (at, v) in sizes {
        if f.seek(SeekFrom::Start(at)).is_err() || f.write_all(&v.to_le_bytes()).is_err() {
            return;
        }
    }
}

/// From here on Ctrl-C, `kill` and a closed terminal end the machines of this process as `stop` does, take their
/// sockets away and then end the program (status 130). Without it the machine did end (it is told when we die),
/// but ihu.pid, the sockets and speed.now stayed.
pub fn watch_signals() {
    conf::note_signals();
    std::thread::spawn(|| loop {
        if conf::asked_to_end() {
            let all = RUNNING.lock().map(|r| r.clone()).unwrap_or_default();
            for (pid, _) in &all {
                crate::sys::ask_to_end(*pid);
            }
            for (pid, out) in &all {
                let t = Instant::now();
                // gone when it can be collected, or when the main thread has collected it already
                while !crate::sys::collected(*pid) {
                    if t.elapsed() > Duration::from_secs(5) {
                        crate::sys::end_now(*pid);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                tidy(out);
            }
            std::process::exit(130);
        }
        std::thread::sleep(Duration::from_millis(50));
    });
}

impl Machine {
    pub fn start(run: &Run) -> Res<Machine> {
        let (set, o) = (&run.set, &run.out);
        set.validate()?;
        if run.seconds == 0 {
            return err("seconds = 0: the unit would not run");
        }
        if !conf::qemu().exists() {
            return err(format!("no {} (machine/setup.sh, then {})", conf::qemu().display(), crate::sys::NINJA));
        }
        conf::log_folder(o)?;
        // one machine per folder: a second one would take the first one's sockets and mix its logs into them
        let mut locks = vec![Lock::alone(&o.join("ihu.lock"), "this folder of logs")?];
        // the last run's logs go now, with the lock held: nothing that waits for a line may find it in an old log
        conf::clean_run_files(o);
        let mut c = Command::new(conf::qemu());
        let inherited: Vec<&str> = MACHINE_VARS.iter().copied().filter(|v| std::env::var_os(v).is_some()).collect();
        if !inherited.is_empty() {
            eprintln!("ihu: {} in the environment: not passed on, the settings and flags say what the machine gets", inherited.join(", "));
        }
        for v in MACHINE_VARS {
            c.env_remove(v);
        }
        let unit = crate::unit::open(&set.unit)?;
        if let Some(fault) = unit.faults(false).first() {
            return err(format!("unit \"{}\": {fault}", unit.name));
        }
        // IMG: another image file, for work on the machine; it has no table, so it runs without graphics
        let image = std::env::var("IMG").map(PathBuf::from).unwrap_or_else(|_| unit.image());
        if !image.exists() {
            return err(format!("no OS image at {}", image.display()));
        }
        if std::env::var_os("IMG").is_none() {
            c.env("IHU_TAB", unit.table());
        }
        c.args(["-M", "ihu-h2", "-kernel", &path(&image), "-display", if set.window { crate::sys::WINDOW } else { "none" }]);

        // The eMMC dump; snapshot=on keeps every write in a temporary file, so the dump is never changed.
        // A unit that remembers has a copy of its own in its folder, with a hard disk and a flash file.
        let mut emmc = match std::env::var("DISK") {
            Ok(d) => d,
            Err(_) => path(&unit.emmc()),
        };
        let mut snapshot = "on";
        let mut hdd = if set.hard_disk { Some((conf::hdd(set), true)) } else { None };
        if !set.keep.is_empty() {
            // a folder named in the settings file is meant from the root, wherever ihu is called from
            let k = conf::from_root(&set.keep);
            std::fs::create_dir_all(&k).map_err(|e| format!("{}: {e}", k.display()))?;
            if !k.join("emmc.img").exists() {
                if !Path::new(&emmc).exists() {
                    return err(format!("no eMMC image at {emmc}"));
                }
                // under another name until it is whole: an interrupted copy must not be the unit's eMMC next time
                conf::copy_whole(Path::new(&emmc), &k.join("emmc.img"))?;
            }
            emmc = path(&k.join("emmc.img"));
            snapshot = "off";
            if set.hard_disk {
                // a unit that remembers writes its disk: of an attached disk it gets a copy, never the file itself
                if !set.disk.is_empty() && !k.join("hdd.img").exists() {
                    conf::copy_whole(Path::new(&set.disk), &k.join("hdd.img"))?;
                }
                hdd = Some((k.join("hdd.img"), false));
            }
            c.env("IHU_NOR", k.join("nor.bin"));
        }
        if !emmc.is_empty() {
            if !Path::new(&emmc).exists() {
                return err(format!("no eMMC image at {emmc}"));
            }
            if snapshot == "off" {
                // only a kept unit's own copy is ever written; the dump itself never is
                if Path::new(&emmc).canonicalize().ok() == unit.emmc().canonicalize().ok() {
                    return err("refusing to open the eMMC dump for writing");
                }
                locks.push(Lock::alone(Path::new(&emmc), "this unit's eMMC")?);
            }
            c.args(["-drive", &format!("if=sd,file={emmc},format=raw,snapshot={snapshot}")]);
        }
        if let Some((file, forget)) = &hdd {
            if !file.exists() {
                if !set.disk.is_empty() && set.keep.is_empty() {
                    return err(format!("no hard disk file at {} (ihu disk shows the setting; ihu disk default goes back to hdd.img)", file.display()));
                }
                disk::mkhdd(file)?;
            }
            // a disk that is written belongs to one machine; one whose writes are forgotten can be shared
            locks.push(if *forget { Lock::shared(file, "the hard disk")? } else { Lock::alone(file, "this unit's hard disk")? });
            c.env("IHU_HDD", file);
            if *forget {
                c.env("IHU_HDD_RO", "1");
            }
        } else {
            c.env("IHU_HDD", "");
        }
        for i in 0..5 {
            c.args(["-serial", &format!("file:{}/ser{i}.txt", path(o))]);
        }
        // What the unit plays (machine/ihu_snd.h): to PipeWire, or into a file. QEMU's wav writer takes the
        // sound at the PC's pace, so a file is right in length only while the unit keeps up with the clock.
        match set.sound.as_str() {
            "off" | "" => {}
            "on" => {
                // IHU_SOUND_SINK: a PipeWire sink other than the default one (for a test: a null sink)
                c.args(["-audiodev", &crate::sys::sound(std::env::var("IHU_SOUND_SINK").ok().as_deref())]);
                c.env("IHU_SND", "snd");
            }
            file => {
                let _ = std::fs::write(o.join("sound.file"), file);
                c.args(["-audiodev", &format!("wav,id=snd,path={},out.frequency=48000", file.replace(',', ",,"))]);
                c.env("IHU_SND", "snd");
            }
        }
        // a USB stick that is in from the start
        if !set.usb.is_empty() {
            let (file, forget) = crate::usb::ready(Path::new(&set.usb), o)?;
            eprintln!("ihu: a USB stick is in: {}{}", file.display(), if forget { " (only read)" } else { "" });
            c.args(crate::usb::options(&file, forget));
        }

        // The network behind the unit's Ethernet port (the unit is 198.18.34.1/16 and expects the car's modem at
        // 198.18.32.1). vcm: only our stand-in is on the cable. filtered: the same, and the stand-in lets TCP out
        // to the names in `allow` (src/gate.rs). closed: QEMU's own network, nothing leaves this
        // PC. open: the same with the way out to the internet: the unit's own programs then reach their servers
        // with what the dump knows about the car, so that is the user's own choice.
        // the car: where it is and how fast, for the modem's position and the vehicle processor's speed
        let car = crate::drive::start(set, o)?;
        c.env("IHU_SPEED", crate::drive::now_file(o));
        // what the car says besides (ihu car ...): the machine sends each line of this file once
        c.env("IHU_SUBSEND", crate::car::file(o));
        c.env("IHU_ODOMETER", set.odometer.to_string());
        c.env("IHU_FUEL", ((set.fuel_use * 10.0).round() as u32).to_string());
        // what the car has, where it shall differ from the unit's own car: sent at the start, as the whole block
        let begin = o.join("car.start");
        let _ = std::fs::remove_file(&begin);
        let _ = std::fs::remove_file(o.join("car.block.done"));
        // which unit runs here, and whether it remembers: `ihu carconfig read` asks
        let _ = std::fs::write(o.join("unit.name"), format!("{}\n{}", unit.name, if set.keep.is_empty() { "" } else { "kept\n" }));
        let changes = crate::carconf::pairs(&set.car_config)?;
        if !changes.is_empty() {
            let block = crate::carconf::kept(&unit)?;
            std::fs::write(&begin, crate::carconf::lines(&block, &changes)).map_err(|e| format!("{}: {e}", begin.display()))?;
            c.env("IHU_SUBSTART", &begin);
            // the unit reads the copy it saved at an earlier run, and here it saves nothing: the machine changes
            // that copy in the unit's memory (machine/ihu_sub.h, sub_car_kept); it gets the block as it was and as
            // it shall be
            let both = o.join("car.block");
            std::fs::write(&both, [block.clone(), crate::carconf::changed(&block, &changes)].concat()).map_err(|e| format!("{}: {e}", both.display()))?;
            c.env("IHU_CARBLOCK", &both);
        }
        // a USB stick answers 500 ms after a reset of its port, as a real one needs a moment (machine/qemu-usb-settle.patch)
        c.env("IHU_USB_SETTLE", std::env::var("IHU_SETTLE_MS").unwrap_or_else(|_| "500".into()));
        // the second display output, the picture for the driver display: the machine keeps it in this file
        c.env("IHU_DIM", o.join("dim.ppm"));
        // the unit's screen, for the panel (screen.rs)
        c.env("IHU_SCREEN", o.join("screen.map"));
        let user = "user,net=198.18.0.0/16,host=198.18.32.1,dns=198.18.32.3,dhcpstart=198.18.34.1";
        let mut modem = None;
        // of the run before: only a unit with the stand-in has these
        for old in [crate::gate::state_file(o), crate::gate::wish_file(o), crate::gate::asked_file(o)] {
            let _ = std::fs::remove_file(old);
        }
        match set.network.as_str() {
            "vcm" | "filtered" => {
                let (ours, theirs) = (o.join("vcm.sock"), o.join("qemu.sock"));
                let allow = (set.network == "filtered").then(|| crate::gate::names(&set.allow));
                modem = Some(vcm::start(&ours, &theirs, &o.join("vcm.txt"), car.drive.clone(), allow, std::env::var_os("IHU_PHONE").is_some())?);
                let dev = format!("dgram,id=n0,{},{}", crate::sys::netdev_at("local", &theirs)?, crate::sys::netdev_at("remote", &ours)?);
                c.args(["-netdev", &dev, "-net", "nic,netdev=n0"]);
            }
            "closed" => drop(c.args(["-nic", &format!("{user},restrict=on")])),
            "open" => drop(c.args(["-nic", user])),
            other => drop(c.args(["-nic", other])),
        }
        if set.processors > 1 {
            c.args(["-smp", &set.processors.to_string()]);
        }
        let (mon, qmp) = (o.join("monitor.sock"), o.join("qmp.sock"));
        let _ = std::fs::remove_file(&mon);
        let _ = std::fs::remove_file(&qmp);
        c.args(["-monitor", &crate::sys::chardev(&mon)?, "-qmp", &crate::sys::chardev(&qmp)?]);
        // a second such line, the panel's for a finger that stays down (Qmp::open_finger)
        let finger = o.join("finger.sock");
        let _ = std::fs::remove_file(&finger);
        c.args(["-qmp", &crate::sys::chardev(&finger)?]);
        let mut d = "guest_errors,unimp".to_string();
        if let Ok(more) = std::env::var("QLOG") {
            d = format!("{d},{more}");
        }
        c.args(["-d", &d, "-D", &path(&o.join("qemu.log"))]);
        c.args(&run.extra);

        c.env("IHU_IOLOG", set.log_devices.to_string());
        // the video decoder's other half; a unit without it runs as before, without pictures from the decoder
        #[cfg(feature = "video")]
        match crate::vdec::start(&o.join("vdec.txt")) {
            Ok(port) => drop(c.env("IHU_VDEC", port.to_string())),
            Err(e) => eprintln!("ihu: {e}"),
        }
        c.env("IHU_TIME", set.clock_after.to_string());
        if !set.graphics {
            c.env("IHU_GL", "off");
        }
        if !set.unit_limits {
            c.env("IHU_GLLIMITS", "pc");
        }
        for (on, name) in [(set.log_vehicle, "IHU_SUBLOG"), (set.log_ethernet, "IHU_ETHLOG"), (set.log_disk, "IHU_HDDLOG")] {
            if on {
                c.env(name, "1");
            }
        }
        let io = std::fs::File::create(o.join("io.txt")).map_err(|e| e.to_string())?;
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(io);
        // the machine ends with us, also when we are killed
        let child = crate::sys::EndsWithUs::spawn_ours(&mut c).map_err(|e| format!("{}: {e}", conf::qemu().display()))?;
        let _ = std::fs::write(o.join("ihu.pid"), child.id().to_string());
        if let Ok(mut r) = RUNNING.lock() {
            r.push((child.id(), o.clone()));
        }
        let mut m = Machine { child, vcm: modem, car: Some(car), out: o.clone(), deadline: Instant::now() + Duration::from_secs(run.seconds), _locks: locks };
        // it is up when its socket is there; if it ends before that, say why
        let t = Instant::now();
        while !crate::sys::up(&qmp) {
            if !m.running() {
                let io = std::fs::read_to_string(o.join("io.txt")).unwrap_or_default();
                let why: Vec<&str> = io.lines().rev().take(3).collect();
                return err(format!("the machine ended at its start: {}", why.into_iter().rev().collect::<Vec<_>>().join(" | ")));
            }
            if t.elapsed() > Duration::from_secs(10) {
                m.stop();
                return err("the machine did not open its control socket in 10 s");
            }
            sleep(0.05);
        }
        Ok(m)
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// ask the machine to end (as `timeout` did: QEMU then writes its counts to io.txt), and wait for it
    pub fn stop(&mut self) {
        if self.running() {
            crate::sys::ask_to_end(self.child.id());
            let t = Instant::now();
            while self.running() && t.elapsed() < Duration::from_secs(5) {
                sleep(0.05);
            }
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(v) = &mut self.vcm {
            v.stop();
        }
        if let Some(c) = &mut self.car {
            c.stop();
        }
        let pid = self.child.id();
        if let Ok(mut r) = RUNNING.lock() {
            r.retain(|(p, _)| *p != pid);
        }
        tidy(&self.out);
    }

    /// end it through its own protocol, as `ihu stop` does from outside, so that it closes its disks itself
    pub fn quit(&mut self) {
        let _ = Qmp::open(&self.out).and_then(|mut q| q.cmd(r#"{"execute":"quit"}"#));
        let t = Instant::now();
        while self.running() && t.elapsed() < Duration::from_secs(5) {
            sleep(0.05);
        }
        self.stop();
    }

    /// true once its time is over
    pub fn over(&self) -> bool {
        Instant::now() >= self.deadline
    }

    /// Wait for the unit's start to be done (`mark` in the debug port's log), at most `seconds`. A start whose
    /// log stays as it is for `QUIET` seconds has stopped: a healthy one writes all the time (longest pause
    /// measured: 1 s), and the rare one that stops early in the unit's own debugger writes nothing more.
    pub fn wait_ready(&mut self, mark: &str, seconds: f64) -> Began {
        let (log, t) = (self.out.join("ser0.txt"), Instant::now());
        let mut quiet = Quiet::new(t);
        loop {
            let size = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
            if std::fs::read(&log).map(|d| conf::has(&d, mark)).unwrap_or(false) {
                return Began::Ready;
            }
            if !self.running() {
                return Began::Ended;
            }
            if quiet.stalled(size, Instant::now()) {
                return Began::Stalled;
            }
            if t.elapsed().as_secs_f64() > seconds {
                return Began::Late;
            }
            sleep(0.5);
        }
    }

    /// A unit that has done its start, at the second try if the first one stopped on the way: that one's logs
    /// are set aside (`set_aside`) and it is said. False with the machine: the second did not get there either;
    /// its logs are set aside too, and it runs on for the caller to look at.
    pub fn start_ready(run: &Run, mark: &str, seconds: f64) -> Res<(Machine, bool)> {
        let mut m = Machine::start(run)?;
        let how = m.wait_ready(mark, seconds);
        if how == Began::Ready {
            return Ok((m, true));
        }
        m.stop();
        let kept = set_aside(&run.out, how);
        drop(m); // its locks, before the next one takes them
        eprintln!("ihu: the unit {}; that run's logs are kept in {}. Starting it once more", how.words(), kept.display());
        let mut m = Machine::start(run)?;
        let how = m.wait_ready(mark, seconds);
        if how != Began::Ready {
            let kept = set_aside(&run.out, how);
            eprintln!("ihu: the unit {} again; logs in {}", how.words(), kept.display());
        }
        Ok((m, how == Began::Ready))
    }

    /// Let it run to the end of its time, or until it ends by itself. False if it ended by itself and badly:
    /// QEMU gave up, or something killed it. (Ended by `ihu stop` or by closing its window it ends well.)
    /// A start that stops on the way is said once and its logs are set aside; the unit is left as it is, to be
    /// looked at.
    pub fn wait_watching(&mut self, mark: &str) -> bool {
        let log = self.out.join("ser0.txt");
        let (mut quiet, mut settled) = (Quiet::new(Instant::now()), false);
        while self.running() && Instant::now() < self.deadline {
            if !settled {
                let size = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
                if std::fs::read(&log).map(|d| conf::has(&d, mark)).unwrap_or(false) {
                    settled = true;
                } else if quiet.stalled(size, Instant::now()) {
                    settled = true;
                    let kept = set_aside(&self.out, Began::Stalled);
                    eprintln!("ihu: the unit {}; its logs so far are kept in {}. It is left as it is: `ihu stop`, then start it again", Began::Stalled.words(), kept.display());
                }
            }
            sleep(if settled { 0.1 } else { 0.5 });
        }
        let ended = self.child.try_wait().ok().flatten();
        self.stop();
        ended.map(|s| s.success()).unwrap_or(true)
    }

    /// wait until the debug port's log has `mark`, at most `seconds`; false if it did not come
    pub fn wait_for(&mut self, mark: &str, seconds: f64) -> bool {
        let (log, t) = (self.out.join("ser0.txt"), Instant::now());
        loop {
            if std::fs::read(&log).map(|d| conf::has(&d, mark)).unwrap_or(false) {
                return true;
            }
            if t.elapsed().as_secs_f64() > seconds || !self.running() {
                return false;
            }
            sleep(0.5);
        }
    }

    pub fn tap(&self, x: i32, y: i32) -> Res<()> {
        touch(&self.out, &[x, y])
    }
    pub fn drag(&self, x: i32, y: i32, x2: i32, y2: i32) -> Res<()> {
        touch(&self.out, &[x, y, x2, y2])
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// how a start went
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Began {
    Ready,
    /// its log went quiet before the start was done
    Stalled,
    /// still writing, but not done in the time it had
    Late,
    /// the machine ended
    Ended,
}
impl Began {
    pub fn words(self) -> &'static str {
        match self {
            Began::Ready => "has done its start",
            Began::Stalled => "stopped in the middle of its start (its log went quiet)",
            Began::Late => "did not finish its start in time",
            Began::Ended => "ended during its start",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Began::Ready => "ready",
            Began::Stalled => "stalled",
            Began::Late => "late",
            Began::Ended => "ended",
        }
    }
}

/// seconds without a new byte in the debug log that mean a start has stopped
pub const QUIET: f64 = 20.0;

/// the debug log's size, and since when it is that
struct Quiet {
    size: u64,
    since: Instant,
}
impl Quiet {
    fn new(now: Instant) -> Quiet {
        Quiet { size: 0, since: now }
    }
    fn stalled(&mut self, size: u64, now: Instant) -> bool {
        if size != self.size {
            (self.size, self.since) = (size, now);
        }
        now.duration_since(self.since).as_secs_f64() >= QUIET
    }
}

/// The logs of a run that went wrong, copied to a folder of their own in `stalls/` before the next run writes
/// over them: the one thing that can say why. Returns the folder. Nothing in `stalls/` is ever removed by us.
pub fn set_aside(out: &Path, how: Began) -> PathBuf {
    let now = std::time::SystemTime::now().duration_since(std::time::SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, mo, d, h, mi, s) = vcm::civil((now as i64 + crate::sys::utc_offset(now)).max(0) as u64);
    let to = conf::root().join("stalls").join(format!("{y:04}-{mo:02}-{d:02}_{h:02}{mi:02}{s:02}-{}", how.word()));
    if std::fs::create_dir_all(&to).is_ok() {
        for f in ["ser0.txt", "ser1.txt", "ser2.txt", "ser3.txt", "ser4.txt", "io.txt", "vcm.txt", "qemu.log"] {
            let _ = std::fs::copy(out.join(f), to.join(f));
        }
    }
    to
}

/// QEMU's machine protocol on OUT/qmp.sock
pub struct Qmp {
    r: BufReader<Stream>,
    w: Stream,
}
impl Qmp {
    pub fn open(out: &Path) -> Res<Qmp> {
        Qmp::open_at(out.join("qmp.sock"))
    }
    /// The panel's own line for a finger that stays down: qmp.sock has one user at a time, and held through a press
    /// it would keep `ihu tap` and the MCP server waiting. A machine started before there was such a line has none:
    /// then the common one.
    pub fn open_finger(out: &Path) -> Res<Qmp> {
        let own = out.join("finger.sock");
        if own.exists() { Qmp::open_at(own) } else { Qmp::open(out) }
    }
    fn open_at(p: PathBuf) -> Res<Qmp> {
        let s = crate::sys::connect(&p).map_err(|e| format!("{}: {e} (is a machine running with its logs there?)", p.display()))?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let mut q = Qmp { r: BufReader::new(s.try_clone().map_err(|e| e.to_string())?), w: s };
        // QEMU serves one client at a time on this socket: a second one connects and then hears nothing
        let mut hello = String::new();
        if !matches!(q.r.read_line(&mut hello), Ok(n) if n > 0) {
            return err(format!("no greeting on {}: another ihu command is talking to this unit (or its machine is stuck); try again", p.display()));
        }
        q.cmd(r#"{"execute":"qmp_capabilities"}"#)?;
        Ok(q)
    }
    pub fn cmd(&mut self, json: &str) -> Res<String> {
        self.w.write_all(format!("{json}\n").as_bytes()).map_err(|e| e.to_string())?;
        loop {
            let mut line = String::new();
            if self.r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return err("the machine closed the connection");
            }
            if line.contains("\"return\"") {
                return Ok(line);
            }
            if line.contains("\"error\"") {
                return err(line.trim().to_string());
            }
        }
    }
    /// the finger is at x y; `button`: it is put down or lifted there
    pub fn finger(&mut self, x: f64, y: f64, button: Option<bool>) -> Res<()> {
        let (ax, ay) = ((x * 32767.0 / 767.0) as i64, (y * 32767.0 / 1023.0) as i64);
        let b = match button {
            Some(down) => format!(r#",{{"type":"btn","data":{{"button":"left","down":{down}}}}}"#),
            None => String::new(),
        };
        self.cmd(&format!(
            r#"{{"execute":"input-send-event","arguments":{{"events":[{{"type":"abs","data":{{"axis":"x","value":{ax}}}}},{{"type":"abs","data":{{"axis":"y","value":{ay}}}}}{b}]}}}}"#
        ))?;
        Ok(())
    }
    fn at(&mut self, x: f64, y: f64, button: Option<bool>) -> Res<()> {
        self.finger(x, y, button)?;
        sleep(0.05);
        Ok(())
    }
}

/// A finger on the unit's screen (768 x 1024): a tap at x y, or a drag from x y to x2 y2.
pub fn touch(out: &Path, a: &[i32]) -> Res<()> {
    if a.len() != 2 && a.len() != 4 {
        return err("a touch is X Y, or X Y X2 Y2");
    }
    let mut q = Qmp::open(out)?;
    let p: Vec<f64> = a.iter().map(|&v| v as f64).collect();
    q.at(p[0], p[1], None)?;
    q.at(p[0], p[1], Some(true))?;
    if p.len() == 4 {
        for i in 1..=10 {
            let f = i as f64 / 10.0;
            q.at(p[0] + (p[2] - p[0]) * f, p[1] + (p[3] - p[1]) * f, None)?;
            // a finger takes its time: the unit hears of the press where it was made, and a jump from there to
            // the end within one question of its driver is no swipe to it
            sleep(0.03);
        }
    }
    sleep(0.3);
    q.at(p[p.len() - 2], p[p.len() - 1], Some(false))
}

/// the process number of the machine that runs with its logs in `out`, if it lives
pub fn alive(out: &Path) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(out.join("ihu.pid")).ok()?.trim().parse().ok()?;
    // the number may be another program's by now: ours has the machine's name on its command line
    conf::has(&crate::sys::command_of(pid), "ihu-h2").then_some(pid)
}

/// End a running machine: through its socket, or, if that does not answer, by its process number, after
/// making sure that number still is our machine. Returns when it is gone and the `ihu` that ran it has let go
/// of the folder, so that a start right after finds it free.
pub fn quit(out: &Path) -> Res<()> {
    let pid = alive(out);
    if Qmp::open(out).and_then(|mut q| q.cmd(r#"{"execute":"quit"}"#)).is_err() {
        let Some(pid) = pid else {
            let _ = std::fs::remove_file(out.join("ihu.pid"));
            return err(format!("no running unit with its logs in {}", out.display()));
        };
        crate::sys::ask_to_end(pid as u32);
    }
    let (t, lock) = (Instant::now(), out.join("ihu.lock"));
    loop {
        let machine_gone = alive(out).is_none() && !out.join("qmp.sock").exists();
        if machine_gone && (!lock.exists() || Lock::shared(&lock, "").is_ok()) {
            return Ok(());
        }
        if t.elapsed() > Duration::from_secs(10) {
            return err(if machine_gone { format!("the unit ended, but the ihu that ran it still holds {}", lock.display()) } else { "the unit did not end in 10 s".to_string() });
        }
        sleep(0.1);
    }
}

/// How a run went, from its debug log: exceptions, watchdog errors, and the unit's own clock at the end (ms).
pub struct Health {
    pub exceptions: usize,
    pub watchdog: usize,
    pub unit_ms: Option<u64>,
    pub started: bool,
}
pub fn health(out: &Path) -> Health {
    let log = std::fs::read(out.join("ser0.txt")).unwrap_or_default();
    let count = |needle: &str| log.windows(needle.len()).filter(|w| *w == needle.as_bytes()).count();
    let unit_ms = log.windows(4).rposition(|w| w == b"HMI:").and_then(|at| {
        let digits: String = log[at + 4..].iter().take_while(|b| b.is_ascii_digit()).map(|&b| b as char).collect();
        digits.parse().ok()
    });
    Health { exceptions: count("Exception '"), watchdog: count("ProcSanity Err"), unit_ms, started: conf::has(&log, "IsStartStatusAll ret[1]") }
}
impl std::fmt::Display for Health {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let clock = self.unit_ms.map(|ms| format!("{:.0} s by its own clock", ms as f64 / 1000.0)).unwrap_or("no clock line".into());
        let start = if self.started { "start complete" } else { "start NOT complete" };
        write!(f, "{start}, {clock}, {} exceptions, {} watchdog errors", self.exceptions, self.watchdog)
    }
}

/// read from the monitor until it shows its prompt and is quiet, at most `limit` seconds; what came, and whether
/// the prompt did
fn to_prompt(s: &mut Stream, limit: f64) -> (String, bool) {
    let (t, mut text, mut buf) = (Instant::now(), String::new(), vec![0u8; 1 << 16]);
    loop {
        match s.read(&mut buf) {
            Ok(0) => return (text, false),
            Ok(n) => text.push_str(&String::from_utf8_lossy(&buf[..n])),
            // nothing for a moment: done if the last thing it wrote is the prompt
            Err(_) if text.trim_end_matches(['\x1b', '[', 'K', 'D']).ends_with("(qemu) ") => return (text, true),
            Err(_) => {}
        }
        if t.elapsed().as_secs_f64() > limit {
            return (text, false);
        }
    }
}

/// One command for QEMU's monitor on OUT/monitor.sock; what it printed. It returns when the monitor shows its
/// prompt again, which is when the command is done (a picture is written, the registers are printed), and waits
/// for that at most `wait` seconds, 5 at least.
pub fn monitor(out: &Path, command: &str, wait: f64) -> Res<String> {
    let p = out.join("monitor.sock");
    let mut s = crate::sys::connect(&p).map_err(|e| format!("{}: {e} (is a machine running with its logs there?)", p.display()))?;
    s.set_read_timeout(Some(Duration::from_millis(100))).ok();
    // QEMU serves one client at a time here: a second one connects and gets no prompt until the first is done
    if !to_prompt(&mut s, 5.0).1 {
        return err(format!("no prompt on {}: another ihu command is talking to this unit (or its machine is stuck); try again", p.display()));
    }
    s.write_all(format!("{command}\n").as_bytes()).map_err(|e| e.to_string())?;
    Ok(to_prompt(&mut s, wait.max(5.0)).0)
}

/// One word of a monitor command, whatever is in it: a path with a space ends at the space without quotes, and
/// inside them a backslash (Windows) is the monitor's sign for a special character.
pub fn word(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// a picture of the unit's screen, as a PPM file
pub fn shot(out: &Path, file: &Path) -> Res<()> {
    let file = if file.is_absolute() { file.to_path_buf() } else { std::env::current_dir().map_err(|e| e.to_string())?.join(file) };
    let _ = std::fs::remove_file(&file);
    monitor(out, &format!("screendump {}", word(&file.to_string_lossy())), 20.0)?;
    if file.exists() {
        Ok(())
    } else {
        err(format!("no picture at {}", file.display()))
    }
}

#[cfg(test)]
mod wav_tests {
    #[test]
    fn a_wav_file_gets_its_lengths() {
        let f = std::env::temp_dir().join(format!("ihu-wav-{}.wav", std::process::id()));
        let mut d = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data\0\0\0\0".to_vec();
        d.extend([1u8; 400]);
        std::fs::write(&f, &d).unwrap();
        super::finish_wav(&f);
        let got = std::fs::read(&f).unwrap();
        assert_eq!((&got[4..8], &got[40..44], got.len()), (&436u32.to_le_bytes()[..], &400u32.to_le_bytes()[..], 444));
        super::finish_wav(&f); // a second time changes nothing
        assert_eq!(std::fs::read(&f).unwrap(), got);
        let other = b"not a sound file, and longer than a header of forty-four bytes";
        std::fs::write(&f, other).unwrap();
        super::finish_wav(&f);
        assert_eq!(std::fs::read(&f).unwrap(), other);
        let _ = std::fs::remove_file(&f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_one_word_of_the_monitor() {
        assert_eq!(word("/a b/out/screen.ppm"), r#""/a b/out/screen.ppm""#);
        assert_eq!(word(r"C:\a b\s.ppm"), r#""C:\\a b\\s.ppm""#);
        assert_eq!(word(r#"/a"b"#), r#""/a\"b""#);
    }

    #[test]
    fn a_start_is_stalled_when_its_log_stays_as_it_is() {
        let t = Instant::now();
        let at = |s: f64| t + Duration::from_secs_f64(s);
        let mut q = Quiet::new(t);
        assert!(!q.stalled(0, at(5.0)) && !q.stalled(100, at(19.0)));
        // it grew at 19 s: quiet is counted from there
        assert!(!q.stalled(100, at(38.9)) && q.stalled(100, at(39.0)));
        // and a new byte ends it
        assert!(!q.stalled(101, at(60.0)));
        // nothing at all from the first moment is a stall too
        let mut q = Quiet::new(t);
        assert!(!q.stalled(0, at(QUIET - 0.1)) && q.stalled(0, at(QUIET)));
    }
}
