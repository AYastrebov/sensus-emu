//! What is done with a unit from its start to its end: the check, the timing, console commands, the Wi-Fi sequence.
use crate::conf::{self, err, has, Res, Settings};
use crate::disk;
use crate::qemu::{self, sleep, Machine, Run};
use regex::bytes::RegexBuilder;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use std::time::Instant;

/// the launcher has finished its start sequence: from here the apps view takes touches
const READY: &str = "NotifyFullFeatureEvent Send:ipi_aplid=11";

fn found(log: &[u8], pattern: &str) -> bool {
    // a pattern that does not compile is a fault of ours and must not read as "not in the log" (the test below)
    RegexBuilder::new(pattern).unicode(false).build().expect("a check pattern").is_match(log)
}

/// The lines of the debug port that show how far the start gets, in the order they come. Regular expressions.
const MARKS: &[&str] = &[
    r"Booting Windows CE version 7.00",
    r"DTD_Init Normal end",
    r"MLB_Init: \+------  end",
    r"XBD.DLL: TDRIVER_Init",
    r"RGX: Success to turn on RGX",
    r"FLAG = SNAPSHOT_FLG_FORCE_NORMAL_BOOT",
    r"CreateProcess Success: AppLoader.exe",
    r"Create Process Name \[HMIManager.exe\]",
    r"Create Process Name \[VehicleFunction.exe\]",
    r"MMC: BusWidth\[ 8 bit\]",
    r"MMC: SectorNum\[ 13434880 \]",
    r"eMMC Mount\[Part00\] success",
    r"eMMC Mount\[Part01\] success",
    r"eMMC Mount\[Part03\] success",
    r"\[SD2\] CheckFileDevMount OK",
    r"\[SD\] CheckFileDevMount OK",
    r"NEventWatcher @@@ EventWaitLoop",
    r"Create Process Name \[Startup.exe\]",
    r"Add app 17 \| .SD2.APL.QtArbiter.exe",
    r"Create Process Name \[.SD2.APL.TOM.exe\]",
    r"Create Process Name \[Navi.exe\]",
    r"Create Process Name \[.SD2.APL.RSM.exe\]",
    r"\[RSM\] WinMain Start",
    r"UI_FDBEventWatcher:",
    r"Create Process Name \[.SD2.APL.Player.exe\]",
    r"Create Process Name \[.SD2.APL.QtArbiter.exe\]",
    r"MainThread\(QTARBITER.EXE\)",
    r"<WatchDog> Start",
    r"CSDStatusIMOn::SetDisplayStatus",
    r"OnIPI_HMINotifyUserProfileSetFinEvent",
    r"\[ATAHDD\] Event\(HDD_EVENT_INIT_DONE",
    r"HDD3 Mounted",
    r"HDD9 Mounted",
    r"FELIC: PHYReset: GPIO PHY Reset Done",
    r"PollLink \[100 FULL on felic-PHY\]",
    r"OnResponseWlanMode",
    r"ResponseDownloadStatus.*status\[0\]",
    r"S-Time Y:20[2-9]",
    r"ChangeState\] state = 2 ---> state = 3",
    r"NotifyFullFeatureEvent Send:ipi_aplid=11",
    r"IsStartStatusAll ret\[1\]",
    r"OnNotifyGesturePressEvent",
    r"<Startup> WinMain End",
];

/// A line of the MMC driver that reports an error: the word in any case, and as a word ("NG" not inside "TUNING").
const MMC_ERROR: &str = r"(?i)MMC:.*\b(err|error|errors|fail|failed|failure|timeout|ng)\b";

/// Boots image C with the eMMC dump for 100 s and looks for the lines that show how far it gets, then makes sure
/// the dump is still the one of the ledger. All PASS, or the machine has lost ground. Prints each line; the
/// number of failures.
pub fn check(mut set: Settings, out: &Path) -> Res<u32> {
    set.window = false;
    set.log_devices = 0;
    set.keep.clear();
    // the marks are those of one unit: the modem stand-in on the cable, the default disk, drawing, the clock at
    // 60 s, the car standing. With other settings a FAIL would say nothing about the machine.
    let usual = Settings::default();
    (set.network, set.hard_disk, set.graphics, set.clock_after) = (usual.network, true, true, usual.clock_after);
    set.unit_limits = true;
    (set.disk, set.disk_is_dump, set.speed, set.route) = (String::new(), false, 0.0, String::new());
    set.car_config.clear();
    let unit_name = set.unit.clone();
    let screen = out.join("screen.ppm");
    let _ = std::fs::remove_file(&screen);
    // When the launcher is ready (about 65 s; a slow or busy PC gets up to 240 s) and has had 15 s more: a finger
    // on the third tile of the home screen, which opens it, 6 s later again, which closes it; then a picture.
    let (mut m, ready) = Machine::start_ready(&Run { set, out: out.to_path_buf(), seconds: 300, extra: vec![] }, READY, 240.0)?;
    if ready {
        sleep(15.0);
        let _ = m.tap(384, 552);
        sleep(6.0);
        let _ = m.tap(384, 280);
        sleep(9.0);
    }
    let _ = qemu::shot(out, &screen);
    m.stop();

    let log = conf::read(&out.join("ser0.txt"))?;
    let mut fails = 0;
    let mut line = |ok: bool, pass: &str, fail: &str| {
        println!("{} {}", if ok { "PASS" } else { "FAIL" }, if ok { pass } else { fail });
        fails += !ok as u32;
    };
    for t in MARKS {
        line(found(&log, t), t, t);
    }
    line(!found(&log, r"enterHDD\(\) failed|ATAWaitForDisk|Mount Failure"), "no error from the hard disk", "the hard disk driver or the mounter reports an error");
    line(!found(&log, r"Load Failure!\[.SD2.APL.IVIExtension.dll\]"), "QtArbiter loads IVIExtension.dll", "QtArbiter cannot load IVIExtension.dll (ihu essential)");
    line(!found(&log, MMC_ERROR), "no error from the MMC driver", "the MMC driver reports an error");
    line(!found(&log, r"Exception '|DDI_RenderingError"), "no exception, no rendering error", "an exception or a rendering error");
    // the unit's own screen: a picture with more than black in it
    let lit = std::fs::read(&screen).map(|d| d.len() > 2_000_000 && d[20..].iter().step_by(97).filter(|&&b| b > 40).count() > 500).unwrap_or(false);
    line(lit, "the screen shows a picture (screen.ppm)", "the screen is black or missing (screen.ppm)");
    let io = String::from_utf8_lossy(&conf::read(&out.join("io.txt"))?).into_owned();
    // The driver of the display's link is awake when it asks the display. (Its own line "LVS: Get brightness value
    // from CSD" was the mark before; the driver only prints it when it wakes before HMIManager has set a brightness,
    // LVS.dll state 0x20009, and a faster start turns the order round.)
    let asks = io.lines().find_map(|l| l.strip_prefix("lvs: ")?.split(' ').next()?.parse::<u64>().ok()).unwrap_or(0);
    line(asks > 100, "the display link's driver is awake and asks the display (io.txt)", "the display link's driver does not ask the display: no touch (io.txt)");
    let commands = io.lines().find_map(|l| l.strip_prefix("bt: ")?.split(' ').next()?.parse::<u64>().ok()).unwrap_or(0);
    line(commands > 40, "the Bluetooth stack has set up its chip (io.txt)", "the Bluetooth stack has not set up its chip: the phone's tiles stay at \"Loading...\" (io.txt)");
    let complaints = io.lines().filter(|l| l.contains("ihu-gl") && !l.contains("compiled for the PowerVR chip") && !l.contains("format 0x8c02")).count();
    line(complaints == 0, "no complaint from the graphics stand-in", "the graphics stand-in complains (io.txt)");
    let beyond = io.lines().filter(|l| l.contains("ihu-strict")).count();
    line(beyond == 0, "the unit's own programs stay within the unit's graphics limits", "the unit's own programs ask for more than the unit's graphics limits: the limits are wrong (io.txt, ihu-strict)");
    let acks = std::fs::read_to_string(out.join("vcm.txt")).map(|t| t.lines().filter(|l| l.contains("operation 0902 ack")).count()).unwrap_or(0);
    line(acks > 20, "the unit takes the position from the VCM stand-in (vcm.txt)", "the unit does not acknowledge the VCM stand-in's position (vcm.txt)");
    let dim = std::fs::read_to_string(out.join("dim.txt")).unwrap_or_default();
    line(dim.contains("the unit connects"), "DIMManager connects to the driver display's stand-in (dim.txt)", "DIMManager did not connect to the driver display's stand-in (dim.txt; the video link chip, machine/ihu_apix.h?)");
    let (screens, accepted) = (dim.matches("full app screen").count(), log.windows(15).filter(|w| *w == b"RequestCode:170").count());
    line(screens >= 3 && accepted >= 3 && !dim.contains("not read to its end") && !dim.contains("bytes more"), "the unit's screens for the driver display are read to their end and the unit takes our answers", "the unit's screens for the driver display: not read to the end, or our answer not taken (dim.txt, RequestCode:170 in ser0.txt)");
    // the dump must be as it was at its import: nothing here may write it
    let unit = crate::unit::open(&unit_name)?;
    let same = sha256(&unit.emmc()).map(|h| h == unit.info.emmc_sha256).unwrap_or(false);
    line(same, "the eMMC dump is unchanged", "the eMMC dump has changed since its import");
    Ok(fails)
}

pub fn sha256(file: &Path) -> Res<String> {
    let mut f = std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let (mut h, mut buf) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}


const BENCH_MARKS: [&str; 4] = ["CreateProcess Success: AppLoader.exe", "Create Process Name [Startup.exe]", "IsStartStatusAll ret[1]", "<Startup> WinMain End"];

/// The marks that are in the log now and were not before get the time `now`; which ones. Each mark by itself:
/// they do not come in one order on every unit, and one waited for after another got that one's time.
fn mark_times(log: &[u8], times: &mut [Option<f64>], now: f64) -> Vec<usize> {
    let new: Vec<usize> = (0..times.len()).filter(|&i| times[i].is_none() && has(log, BENCH_MARKS[i])).collect();
    for &i in &new {
        times[i] = Some(now);
    }
    new
}

/// How long the unit takes to its marks, by the PC's clock; then the unit's own clock (ms since its start).
/// 1 if a mark never came.
pub fn bench(mut set: Settings, out: &Path) -> Res<i32> {
    set.window = false;
    set.log_devices = 0;
    set.keep.clear();
    let t0 = Instant::now();
    let mut m = Machine::start(&Run { set, out: out.to_path_buf(), seconds: 200, extra: vec![] })?;
    let mut times = [None; 4];
    while times.iter().any(Option::is_none) {
        let log = std::fs::read(out.join("ser0.txt")).unwrap_or_default();
        for i in mark_times(&log, &mut times, t0.elapsed().as_secs_f64()) {
            println!("{:6.1} s  {}", times[i].unwrap_or_default(), BENCH_MARKS[i]);
        }
        if times.iter().any(Option::is_none) && (t0.elapsed().as_secs() > 200 || !m.running()) {
            for i in (0..times.len()).filter(|&i| times[i].is_none()) {
                println!("never: {}", BENCH_MARKS[i]);
            }
            m.stop();
            return Ok(1);
        }
        sleep(0.2);
    }
    if let Some(ms) = qemu::health(out).unit_ms {
        println!("{:6.1} s  by the unit's own clock", ms as f64 / 1000.0);
    }
    m.stop();
    Ok(0)
}

/// from the home screen to the apps view, and a tap on the first Qt app there
fn open_first_app(m: &Machine) {
    let _ = m.tap(400, 540); // open a home tile
    sleep(2.0);
    let _ = m.drag(720, 700, 60, 700); // swipe to the apps view
    sleep(3.0);
    let _ = m.drag(400, 780, 400, 250); // pull the list up
    sleep(3.0);
    let _ = m.tap(88, 650);
    sleep(8.0);
}

/// `try` makes a new hdd.img in its folder each time, and removes the last one: so its folder must be one where an
/// hdd.img can only be its own. Not the emulator's folder (hdd.img there is the unit's disk, with the apps put on
/// it), not a unit that remembers, not the folder of the disk the settings name.
fn try_folder(out: &Path, set: &Settings) -> Res<()> {
    let same = |a: &Path, b: &Path| a.canonicalize().is_ok() && a.canonicalize().ok() == b.canonicalize().ok();
    let hdd = out.join("hdd.img");
    let why = if same(out, &conf::root()) || same(out, &conf::root().join("..")) || same(out, &conf::root().join("../..")) {
        "it is the emulator's own folder, and hdd.img there is the unit's disk"
    } else if out.join("emmc.img").exists() || out.join("nor.bin").exists() {
        "it is a unit that remembers (--keep), and try would replace its hard disk"
    } else if same(&hdd, &conf::default_hdd()) || same(&hdd, &conf::hdd(set)) {
        "the hdd.img there is the unit's disk"
    } else if hdd.exists() && !out.join("ihu.lock").exists() {
        "the hdd.img there is not one that try made"
    } else {
        return Ok(());
    };
    err(format!("-o {}: {why}. try puts a new disk into its folder each time: give it one of its own (default: out/try)", out.display()))
}

/// Sideload an app and open it, in one step: a fresh hard disk with only this app (out/try/hdd.img), a unit on it,
/// the apps view by taps, a tap on the app's tile; then the app's own lines of the unit's debug port, as they
/// come, until the unit's time is over or it is stopped (`ihu stop -o out/try`, or closing its window).
/// Returns 1 if the app did not open or the unit met an exception.
pub fn try_app(mut set: Settings, given: &Path, out: &Path, seconds: u64) -> Res<i32> {
    let pkg = disk::package(given)?;
    let app = disk::describe(&disk::text(&pkg.join("ManifestFile.ini"))?)?;
    if app.exe.is_empty() || !pkg.join(&app.exe).is_file() {
        return err(format!("the manifest names the program \"{}\", which is not in {}", app.exe, pkg.display()));
    }
    try_folder(out, &set)?;
    conf::log_folder(out)?;
    let _busy = conf::Lock::alone(&out.join("ihu.lock"), "this folder of logs")?;
    let hdd = out.join("hdd.img");
    let _ = std::fs::remove_file(&hdd);
    disk::mkhdd(&hdd)?;
    disk::put(&pkg, &hdd)?;
    drop(_busy);
    eprintln!("{} {} ({}) is on a disk of its own; starting the unit, about a minute", app.id, app.name, app.exe);
    set.keep.clear();
    set.hard_disk = true;
    set.disk = hdd.to_string_lossy().into_owned();
    let (mut m, ready) = Machine::start_ready(&Run { set, out: out.to_path_buf(), seconds: seconds.max(150), extra: vec![] }, READY, 240.0)?;
    let log = out.join("ser0.txt");
    if !ready {
        m.stop();
        return err(format!("the unit did not finish its start (log: {})", log.display()));
    }
    let launched = format!("qtPackageID[{}]", app.id.to_lowercase());
    let mut opened = false;
    for _ in 0..3 {
        sleep(12.0);
        open_first_app(&m);
        if m.wait_for(&launched, 6.0) {
            opened = true;
            break;
        }
    }
    if !opened {
        eprintln!("the app's tile did not open by itself: the unit keeps running, open it by hand (apps view, a left swipe on the tile rows)");
    } else {
        eprintln!("the launcher started it; its lines follow");
    }
    // the app's lines: those of its process, whose id the unit's monitor prints beside the program's name
    let process = regex::bytes::Regex::new(&format!(r"(?i){}\s+:([0-9a-f]{{8}})", regex::escape(&app.exe))).map_err(|e| e.to_string())?;
    // faults count from the app's start on: what the unit's own start reports is not the app's doing
    let (mut at, mut pid, mut faults, mut started) = (0usize, None::<String>, 0u32, false);
    let mut held: Vec<String> = vec![];
    loop {
        let alive = m.running() && !m.over();
        let d = std::fs::read(&log).unwrap_or_default();
        // whole lines only, but for the last look: then also a line the unit did not finish
        let end = if alive { d.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0) } else { d.len() };
        if end > at {
            let new = &d[at..end];
            if pid.is_none() {
                pid = process.captures(new).map(|c| String::from_utf8_lossy(&c[1]).to_uppercase());
            }
            for l in String::from_utf8_lossy(new).lines() {
                let l = l.trim_end_matches('\r');
                started |= l.contains(&launched);
                let fault = started && (l.contains("Exception '") || l.contains("Load Failure!") || l.contains("ProcSanity Err"));
                faults += fault as u32;
                let own = l.contains("[host]") || l.to_lowercase().contains(&app.exe.to_lowercase()) && !l.contains("[APM]") && !l.contains("[AMI]");
                match &pid {
                    Some(p) if l.starts_with(&format!("PID:{p}")) || fault || own => println!("{l}"),
                    None if fault || own => println!("{l}"),
                    // before the process id is known its first lines cannot be told from others: keep the last few
                    None => {
                        held.push(l.to_string());
                        if held.len() > 400 {
                            held.remove(0);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(p) = &pid {
                for l in held.drain(..).filter(|l| l.starts_with(&format!("PID:{p}"))) {
                    println!("{l}");
                }
            }
            at = end;
        }
        if !alive {
            break;
        }
        sleep(0.5);
    }
    m.stop();
    let h = qemu::health(out);
    // what the unit's chip would have refused: the app passes here only as far as these lines say
    let refused = beyond_the_unit(out);
    if !refused.is_empty() {
        eprintln!("the unit's graphics would refuse ({}):", refused.len());
        for l in &refused {
            eprintln!("  {l}");
        }
    }
    eprintln!("{h}\nlogs: {}", out.display());
    if pid.is_none() {
        // the tile was tapped, but no line of the app's process came: it did not start in the time there was
        eprintln!("the app's process was not seen: it did not start (more time: ihu try APP SECONDS)");
    }
    Ok((!opened || faults > 0 || pid.is_none() || !refused.is_empty()) as i32)
}

/// The steps of a shutdown in the unit's log, in their order (notes/shutdown.md): what it is, the line's words.
const OFF_STEPS: &[(&str, &str)] = &[
    ("the unit takes the car's order", "UserInterface::ShutdownStart"),
    ("it asks its programs to save", "C:8103"),
    ("it has the vehicle processor's answer", "RecvCmd[8183]"),
    ("its programs have saved", "FinishBackupData"),
    ("it says its last word to the car", "C:8106"),
    ("it ends in order, not by its time-out", "HUShutdown Fin - Normal End"),
    ("it switches itself off", "NSystem::PowerOff"),
];

/// Which steps of a shutdown the log has, each after the one before it.
pub fn off_steps(log: &[u8]) -> Vec<bool> {
    let mut at = 0;
    OFF_STEPS
        .iter()
        .map(|(_, words)| match log[at..].windows(words.len()).position(|w| w == words.as_bytes()) {
            Some(i) => {
                at += i + words.len();
                true
            }
            None => false,
        })
        .collect()
}

/// Switch the running unit off as the car does: the vehicle processor's order 8185 with reason 0. The unit
/// saves, ends its programs and lets go of its power; the machine ends then by itself. True: every step was seen
/// and the machine is gone.
pub fn off(out: &Path) -> Res<bool> {
    if qemu::alive(out).is_none() {
        return err(format!("no unit is running with its logs in {}", out.display()));
    }
    let log = out.join("ser0.txt");
    let before = std::fs::metadata(&log).map(|m| m.len() as usize).unwrap_or(0);
    crate::car::say(out, &vec![0x81, 0x85, 0x00])?;
    eprintln!("the car's order to shut down is sent; the unit has 40 s by its own rule");
    let t = std::time::Instant::now();
    while qemu::alive(out).is_some() && t.elapsed().as_secs() < 90 {
        sleep(0.5);
    }
    let gone = qemu::alive(out).is_none();
    let d = std::fs::read(&log).unwrap_or_default();
    let seen = off_steps(&d[before.min(d.len())..]);
    let mut ok = true;
    for ((text, _), s) in OFF_STEPS.iter().zip(&seen) {
        println!("{} {text}", if *s { "PASS" } else { "FAIL" });
        ok &= *s;
    }
    println!("{} the machine ended by itself, {:.0} s after the order", if gone { "PASS" } else { "FAIL" }, t.elapsed().as_secs_f64());
    if !gone {
        eprintln!("the unit is still running: ihu stop ends it");
    }
    Ok(ok && gone)
}

/// For `ihu stop`: a unit that remembers (--keep) and has started is switched off in order, as the car does it.
/// True: it ended that way. False: it is no such unit, or it did not end in 45 s; the caller ends it then.
pub fn off_first(out: &Path) -> bool {
    let kept = std::fs::read_to_string(out.join("unit.name")).map(|t| t.lines().nth(1) == Some("kept")).unwrap_or(false);
    let ready = std::fs::read(out.join("ser0.txt")).map(|d| conf::has(&d, READY)).unwrap_or(false);
    if !kept || !ready || qemu::alive(out).is_none() || crate::car::say(out, &vec![0x81, 0x85, 0x00]).is_err() {
        return false;
    }
    eprintln!("a unit that remembers: switching it off in order first (ihu stop now pulls the plug)");
    let t = std::time::Instant::now();
    while qemu::alive(out).is_some() && t.elapsed().as_secs() < 45 {
        sleep(0.5);
    }
    let gone = qemu::alive(out).is_none();
    eprintln!("{}", if gone { format!("the unit switched itself off, {:.0} s after the order", t.elapsed().as_secs_f64()) } else { "it did not switch itself off in 45 s: ending it".into() });
    gone
}

/// The lines in which the graphics stand-in refused something as the unit's chip would (machine/ihu_gles.h).
pub fn beyond_the_unit(out: &Path) -> Vec<String> {
    let io = std::fs::read_to_string(out.join("io.txt")).unwrap_or_default();
    io.lines().filter_map(|l| l.split_once("ihu-strict: ")).map(|(_, what)| what.to_string()).collect()
}

/// What test/limits' program wrote, as name and value.
pub fn limits_said(text: &str) -> std::collections::BTreeMap<String, u64> {
    text.lines().filter_map(|l| l.trim().split_once(' ')).filter_map(|(k, v)| Some((k.to_string(), v.trim().parse().ok()?))).collect()
}

/// The graphics limits test: test/limits' program asks the unit's OpenGL ES for its limits and tries what the
/// unit's chip refuses. With the unit's limits on, every answer must be the unit's; with them off (--pc-limits)
/// the lines show what the PC takes, and the result says how many differ. About 100 s.
pub fn limits(set: Settings, keep: &Path, wait: u64) -> Res<bool> {
    let exe = conf::root().join("test/limits/build/limits.exe");
    if !exe.exists() {
        return err(format!("no {} (test/limits/build.sh makes it; it needs clang, lld and the kit's SDK)", exe.display()));
    }
    let as_unit = set.unit_limits;
    std::fs::create_dir_all(keep).map_err(|e| e.to_string())?;
    let app = "\\HDD3\\Qt\\0x000000B6\\app\\";
    let said = cmd(set, keep, &[format!("{app}limits.exe wipe"), format!("type {app}limits.txt")], &[exe.to_string_lossy().into_owned()], wait)?;
    let got = limits_said(&said);
    if !said.contains("done") {
        print!("{said}");
        return err("the program did not come to its end");
    }
    // name, the unit's answer, what it means
    const WANT: &[(&str, u64, &str)] = &[
        ("max-texture", 8192, "the largest texture is 8192"),
        ("max-renderbuffer", 8192, "the largest renderbuffer is 8192"),
        ("max-samples", 8, "at most 8 samples"),
        ("vertex-uniform-components", 1024, "1024 uniform components in a vertex shader"),
        ("compressed-formats", 17, "17 compressed texture formats"),
        ("lists-s3tc", 0, "S3TC is not among them"),
        ("lists-etc2", 1, "ETC2 is among them"),
        ("names-anisotropic", 0, "no anisotropic filtering among the extensions"),
        ("names-s3tc", 0, "no S3TC among the extensions"),
        ("s3tc-error", 0x500, "an S3TC texture is refused"),
        ("etc2-error", 0, "an ETC2 texture is taken"),
        ("texture-16384-error", 0x501, "a texture 16384 wide is refused"),
        ("texture-8192-error", 0, "a texture 8192 wide is taken"),
        ("anisotropy-error", 0x500, "anisotropic filtering is refused"),
        ("samples-16-error", 0x502, "a renderbuffer with 16 samples is refused"),
        ("samples-4-error", 0, "a renderbuffer with 4 samples is taken"),
        ("glsl-300-compiles", 1, "a shader in GLSL ES 3.00 compiles"),
        ("glsl-310-compiles", 0, "a shader in GLSL ES 3.10 does not"),
        ("before-swap-colour", 0x00ff00, "a window's back buffer holds what was drawn (green)"),
        ("after-swap-colour", 0xff00ff, "after a swap it holds that no more (wiped to magenta)"),
    ];
    let mut differ = 0;
    for (name, want, text) in WANT {
        let have = got.get(*name).copied();
        let same = have == Some(*want);
        differ += !same as u32;
        let have = have.map(|v| if (name.ends_with("-error") && v > 0) || name.ends_with("-colour") { format!("{v:#x}") } else { v.to_string() }).unwrap_or("nothing".into());
        match (as_unit, same) {
            (true, true) => println!("PASS {text}"),
            (true, false) => println!("FAIL {text}: got {have}"),
            (false, true) => println!("same {text}"),
            (false, false) => println!("PC   {text}: here {have}"),
        }
    }
    if !as_unit {
        println!("{differ} of {} answers differ from the unit's with the PC's limits", WANT.len());
        return Ok(true);
    }
    Ok(differ == 0)
}

/// What test/tone/tone.c plays, page by page (512 frames of 16 bits, stereo): a square wave of 440 Hz left and
/// 880 Hz right, 188 pages. The same arithmetic as in the program.
fn tone_made() -> Vec<Vec<u8>> {
    let (mut l, mut r) = (0u32, 0u32);
    (0..188)
        .map(|_| {
            let mut page = Vec::with_capacity(2048);
            for _ in 0..512 {
                for (phase, step) in [(&mut l, 39370534u32), (&mut r, 78741068)] {
                    page.extend((if *phase & 0x8000_0000 != 0 { -6000i16 } else { 6000 }).to_le_bytes());
                    *phase = phase.wrapping_add(step);
                }
            }
            page
        })
        .collect()
}

/// What came out of the machine against what the program made: (its pages found in their order, pages of
/// silence, pages that are neither).
pub fn tone_heard(dump: &[u8]) -> (usize, usize, usize) {
    let made = tone_made();
    let (mut next, mut silent, mut other) = (0, 0, 0);
    for page in dump.chunks(2048) {
        if page.iter().all(|b| *b == 0) {
            silent += 1;
        } else if next < made.len() && page == made[next].as_slice() {
            next += 1;
        } else {
            other += 1;
        }
    }
    (next, silent, other)
}

/// The sound test: test/tone's program plays two seconds on the music output of a unit with four processors, and
/// what the machine took from the driver must be the program's samples, in order, in two seconds. About 100 s.
pub fn tone(mut set: Settings, keep: &Path, wait: u64, one: bool) -> Res<bool> {
    let exe = conf::root().join("test/tone/build/tone.exe");
    if !exe.exists() {
        return err(format!("no {} (test/tone/build.sh makes it; it needs clang, lld and the kit's SDK)", exe.display()));
    }
    // with one processor a busy unit lets the program wait longer than the 43 ms it has queued (`ihu tone one` shows it)
    set.processors = if one { 1 } else { 4 };
    let prefix = keep.join("tone");
    let dump = keep.join("tone-ch0.s16");
    std::fs::create_dir_all(keep).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&dump);
    // the machine writes what it takes from the music driver to PREFIX-ch0.s16 (machine/ihu_snd.h)
    unsafe { std::env::set_var("IHU_SND_DUMP", &prefix) };
    let app = "\\HDD3\\Qt\\0x000000B6\\app\\";
    let said = cmd(set, keep, &[format!("{app}tone.exe"), format!("type {app}tone.txt")], &[exe.to_string_lossy().into_owned()], wait);
    unsafe { std::env::remove_var("IHU_SND_DUMP") };
    let said = said?;
    let ms: Option<u64> = said.split(" frames in ").nth(1).and_then(|t| t.split(' ').next()).and_then(|n| n.parse().ok());
    let (found, silent, other) = tone_heard(&std::fs::read(&dump).unwrap_or_default());
    let mut ok = true;
    let mut line = |good: bool, text: String| {
        println!("{} {text}", if good { "PASS" } else { "FAIL" });
        ok &= good;
    };
    line(said.contains("open output") && said.contains(": 0"), "the program opened the music output".into());
    line(ms.is_some_and(|ms| (1900..=2150).contains(&ms)), format!("it played its two seconds in {} ms", ms.map(|m| m.to_string()).unwrap_or("?".into())));
    // the last page or two are lost when the program closes: the driver gives a buffer back when it has copied it
    line(found >= 186 && other == 0, format!("{found} of 188 pages came out of the machine as the program made them, in order ({other} others)"));
    line(silent <= 3, format!("{silent} pages of silence between them (one at the start is the driver's)"));
    if !ok {
        print!("{said}");
    }
    Ok(ok)
}

/// Run Windows CE console commands inside the emulated unit and return what they wrote.
///
/// It starts a unit of its own (kept in `keep`, default out/cmd), waits for the launcher, opens the apps view
/// with the mouse and taps the one app on that unit's disk: a package whose program is ProcessRunner.exe of
/// sls13n's sensus-ihu, which runs cmd.exe on the commands. About 100 s a call. The carrier is Stopwatch's
/// package (repos/sensus-stopwatch/build/pkg; its manifest and icons), so that unit's disk has no real Stopwatch.
/// `files` are copied into the app's folder first (\HDD3\Qt\0x000000B6\app).
pub fn cmd(mut set: Settings, keep: &Path, commands: &[String], files: &[String], wait: u64) -> Res<String> {
    let (pkg, up) = (conf::carrier(), conf::sensus_ihu());
    let runner = up.join("ProcessRunner/bin/ARMv7/Release/ProcessRunner.exe");
    if !pkg.join("ManifestFile.ini").exists() {
        return err(format!("no {}", pkg.display()));
    }
    if !runner.exists() {
        return err(format!("no {}: git clone https://github.com/sls13n/sensus-ihu, and name its folder in IHU_SENSUS_IHU", runner.display()));
    }
    let hdd = keep.join("hdd.img");
    std::fs::create_dir_all(keep).map_err(|e| e.to_string())?;
    // one call at a time on this unit, from before anything of the last call is taken away: a second one once
    // removed the first one's sockets and logs
    let _busy = conf::Lock::alone(&keep.join("cmd.lock"), "this unit of ihu cmd")?;
    if !hdd.exists() {
        disk::mkhdd(&hdd)?;
    }
    let work = keep.join("work");
    let w = work.join("pkg");
    // the last call's package folder goes; it is ours if it has the script we write into it
    if w.exists() {
        let empty = std::fs::read_dir(&w).map(|mut d| d.next().is_none()).unwrap_or(false);
        if !empty && !w.join("run.cmd").exists() {
            return err(format!("{} has files and is not a folder that ihu cmd made: remove it or give another --keep", w.display()));
        }
        std::fs::remove_dir_all(&w).map_err(|e| format!("{}: {e}", w.display()))?;
    }
    std::fs::create_dir_all(&w).map_err(|e| e.to_string())?;
    let copy = |from: &Path, name: &str| std::fs::copy(from, w.join(name)).map(|_| ()).map_err(|e| format!("{}: {e}", from.display()));
    for f in ["ManifestFile.ini", "app_pane.png", "icon.png", "mini.png", "tile.png"] {
        copy(&pkg.join(f), f)?;
    }
    let manifest = disk::text(&pkg.join("ManifestFile.ini"))?;
    let exe = disk::manifest_value(&manifest, |k| k.contains("Exe")).filter(|v| v.ends_with(".exe")).unwrap_or("stopwatch.exe".into());
    copy(&runner, &exe)?;
    copy(&up.join("CopyFile/bin/ARM/Release/CopyFile.exe"), "CopyFile.exe")?;
    copy(&up.join("misc/WinCe7-console/cmd.exe"), "cmd.exe")?;
    copy(&up.join("misc/WinCe7-console/console.dll"), "console.dll")?;
    for f in files {
        let from = Path::new(f);
        copy(from, &from.file_name().ok_or("a file to put has no name")?.to_string_lossy())?;
    }
    let a = r"\HDD3\Qt\0x000000B6\app";
    let run_txt = format!("{a}\\CopyFile.exe,{a}\\console.dll \\Windows\\console.dll\r\n{a}\\cmd.exe,/C {a}\\run.cmd > \\HDD3\\cmdout.txt\r\n");
    std::fs::write(w.join("run.txt"), run_txt).map_err(|e| e.to_string())?;
    let mut script: String = commands.iter().map(|c| format!("{c}\r\n")).collect();
    script.push_str("echo IHU-CMD-DONE\r\n");
    std::fs::write(w.join("run.cmd"), script).map_err(|e| e.to_string())?;
    disk::put(&w, &hdd)?;
    disk::delete(&hdd, "cmdout.txt");

    set.window = false;
    set.log_devices = 0;
    set.keep = keep.to_string_lossy().into_owned();
    let out = work.join("run");
    let (mut m, ready) = Machine::start_ready(&Run { set, out: out.clone(), seconds: 400, extra: vec![] }, READY, 200.0)?;
    if !ready {
        return err(format!("the unit did not finish its start (log: {})", out.join("ser0.txt").display()));
    }
    let mut tries = 0;
    while !m.wait_for("Config: ", 0.0) {
        tries += 1;
        if tries > 3 {
            return err(format!("the app's tile did not start (log: {})", out.join("ser0.txt").display()));
        }
        sleep(12.0);
        open_first_app(&m);
    }
    let t = Instant::now();
    let done = loop {
        if disk::type_file(&hdd, "cmdout.txt").map(|t| t.contains("IHU-CMD-DONE")).unwrap_or(false) {
            break true;
        }
        if t.elapsed().as_secs() >= wait {
            break false;
        }
        sleep(2.0);
    };
    sleep(3.0);
    m.quit();
    let text: String = disk::type_file(&hdd, "cmdout.txt").unwrap_or_default().lines().filter(|l| !l.contains("IHU-CMD-DONE")).map(|l| format!("{l}\n")).collect();
    if done {
        Ok(text)
    } else {
        err(format!("no end mark after {wait} s; what there is:\n{text}"))
    }
}

/// The Wi-Fi sequence against the VCM stand-in, by taps: Settings > Communication > Wi-Fi, tick the box, tap the
/// network the stand-in offers ("testas"), type a password, confirm. The places of the taps are for the dump's
/// language and layout. About 3 min. True if the unit ends connected.
pub fn wifi(mut set: Settings, out: &Path) -> Res<bool> {
    set.window = false;
    set.log_devices = 0;
    set.keep.clear();
    set.network = "vcm".into();
    let (mut m, ready) = Machine::start_ready(&Run { set, out: out.to_path_buf(), seconds: 300, extra: vec![] }, READY, 240.0)?;
    if !ready {
        return err(format!("the unit did not finish its start (log: {})", out.join("ser0.txt").display()));
    }
    let steps: &[(&[i32], f64)] = &[
        (&[384, 5, 384, 600], 4.0), // the top view, pulled down
        (&[130, 66], 5.0),          // Settings
        (&[300, 526], 5.0),         // Communication
        (&[300, 608], 6.0),         // Wi-Fi
        (&[676, 190], 20.0),        // the box
        (&[300, 358], 6.0),         // the network in the list
    ];
    sleep(15.0);
    for (at, pause) in steps {
        qemu::touch(out, at)?;
        sleep(*pause);
    }
    for key in [[344, 716], [192, 716], [232, 800], [344, 716], [344, 716], [192, 716], [232, 800], [344, 716]] {
        qemu::touch(out, &key)?;
        sleep(1.0);
    }
    sleep(2.5); // the unit takes a press that follows a lifting too closely for part of the same touch
    m.tap(196, 626)?; // Confirm
    sleep(15.0);
    let _ = qemu::shot(out, &out.join("wifi.ppm"));
    m.quit();
    let vcm = std::fs::read_to_string(out.join("vcm.txt")).unwrap_or_default();
    for l in vcm.lines().filter(|l| ["state ", "password decoded", "DNS", "TCP"].iter().any(|k| l.contains(k))) {
        println!("{l}");
    }
    let log = conf::read(&out.join("ser0.txt"))?;
    Ok(ends_connected(&vcm, &log))
}

/// connected at the end: the last state the modem stand-in wrote, and the last status the unit's Wi-Fi program
/// was told. One that was connected and lost it again is not.
fn ends_connected(vcm: &str, log: &[u8]) -> bool {
    let key = b"Notify Connection Status[";
    let told = log.windows(key.len()).rposition(|w| w == key).and_then(|at| log.get(at + key.len())).copied();
    let state = vcm.lines().rfind(|l| l.contains("state ")).unwrap_or("");
    state.contains("state WIFI_CONNECTED") && told == Some(b'1')
}

/// What `ihu` needs, and whether it is there and fits together. Prints a line for each; the number of faults.
pub fn doctor() -> u32 {
    let root = conf::root();
    let mut faults = 0;
    let mut line = |ok: bool, what: &str, fix: &str| {
        println!("{} {what}{}", if ok { "ok  " } else { "FAULT" }, if ok { String::new() } else { format!(": {fix}") });
        faults += !ok as u32;
    };
    let newest = |dir: &Path| {
        // the machine's sources only: its C files
        let source = |e: &std::fs::DirEntry| matches!(e.path().extension().and_then(|x| x.to_str()), Some("c" | "h"));
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter(source).filter_map(|e| e.metadata().ok()?.modified().ok()).max()
    };
    let qemu = conf::qemu();
    line(qemu.exists(), "the machine is built (build/qemu-system-arm)", &format!("machine/setup.sh, then {}", crate::sys::NINJA));
    let built = std::fs::metadata(&qemu).and_then(|m| m.modified()).ok();
    line(built.is_some() && built >= newest(&root.join("machine")), "the build is not older than machine/", crate::sys::NINJA);
    // the unit: the user's own dump, imported
    let set = Settings::load();
    let units = crate::unit::list();
    line(!units.is_empty(), &format!("a unit is imported ({})", if units.is_empty() { "none".into() } else { units.join(", ") }), "ihu import DUMP: the eMMC dump of your own unit, a file or the folder ihu-dump wrote");
    if !units.is_empty() {
        match crate::unit::open(set.as_ref().map(|s| s.unit.as_str()).unwrap_or("")) {
            Ok(u) => {
                let f = u.faults(true);
                line(f.is_empty(), &format!("unit \"{}\": image {} built {}, its dump and its table are there and fit", u.name, u.info.image, u.info.image_built), &f.join("; "));
                if !u.info.touch {
                    println!("NOTE  unit \"{}\": no wake flag was found in its display driver, touches may not arrive", u.name);
                }
            }
            Err(e) => line(false, "the unit to start", &e),
        }
    }
    line(conf::libs().is_some(), "the two libraries apps need (Qt5Cored.dll, msvcr90d.dll in libs/)", "put them into libs/, then `ihu essential` for a disk made before; without them no sideloaded app can talk to the launcher");
    for tool in ["mformat", "mcopy", "mtype"] {
        let there = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).any(|d| d.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX)).exists())).unwrap_or(false);
        line(there, &format!("{tool} for the hard disk file"), "install mtools");
    }
    // no fault: the default disk is made at the first start, and a unit with another disk does not need it
    match &set {
        Ok(s) if !s.disk.is_empty() => line(Path::new(&s.disk).exists(), &format!("the hard disk file of the settings ({})", s.disk), "ihu disk shows the setting; ihu disk default goes back to hdd.img"),
        _ if conf::default_hdd().exists() => line(true, "the hard disk file (hdd.img)", ""),
        _ => println!("NOTE  no hard disk file yet (hdd.img): it is made at the first run, or: ihu mkhdd"),
    }
    // not faults: only `ihu cmd` and `ihu console` need them
    if !conf::sensus_ihu().join("ProcessRunner/bin/ARMv7/Release/ProcessRunner.exe").exists() {
        println!("NOTE  no console tools for `ihu cmd` and `ihu console`: git clone https://github.com/sls13n/sensus-ihu, and name its folder in IHU_SENSUS_IHU");
    }
    line(conf::carrier().join("ManifestFile.ini").exists(), "the carrier package for `ihu cmd` and `ihu console` (console/carrier)", "it is a part of the emulator's sources");
    match set {
        Ok(s) => {
            line(true, "the settings (ihu.toml)", "");
            if s.goes_out() {
                println!("NOTE  network = \"{}\": the unit can reach the internet, as the car it was dumped from", s.network);
            }
            if s.network == "filtered" {
                println!("NOTE  network = \"filtered\": the unit reaches by TCP {} and no other name (carried by {})", if s.allow.trim().is_empty() { "no name (allow is empty)" } else { s.allow.trim() }, if crate::gate::has_passt() { "passt" } else { "QEMU" });
            }
        }
        Err(e) => line(false, "the settings (ihu.toml)", &e),
    }
    faults
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_steps_of_a_shutdown_count_only_in_their_order() {
        let whole = b"x UserInterface::ShutdownStart\nS C:8103 D 02\nRecvCmd[8183] flg\nFinishBackupData()\nS C:8106\nHUShutdown Fin - Normal End\nFinishShutdown NSystem::PowerOff\n";
        assert!(super::off_steps(whole).iter().all(|s| *s));
        let timed_out = b"UserInterface::ShutdownStart\nC:8103\nC:8106\nHUShutdown Fin - TimeOut\nNSystem::PowerOff\n";
        assert_eq!(super::off_steps(timed_out), [true, true, false, false, true, false, true]);
    }

    #[test]
    fn the_limits_program_is_read() {
        let got = super::limits_said("max-texture 8192\r\ns3tc-error 1280\r\nno number here\r\ndone\r\n");
        assert_eq!((got.get("max-texture"), got.get("s3tc-error"), got.len()), (Some(&8192), Some(&1280), 2));
    }

    use super::*;

    #[test]
    fn every_check_pattern_compiles_and_finds_its_line() {
        for m in MARKS {
            found(b"", m);
        }
        assert!(found(b"x Add app 17 | \\SD2\\APL\\QtArbiter.exe", r"Add app 17 \| .SD2.APL.QtArbiter.exe"));
        assert!(found(b"[OTAMANAGER] ResponseDownloadStatus(1692):downloadstatus : status[0] listcount[0]", r"ResponseDownloadStatus.*status\[0\]"));
        assert!(found(b"CL: (S-Time Y:2026 M:12", r"S-Time Y:20[2-9]") && !found(b"CL: (S-Time Y:2011 M:1", r"S-Time Y:20[2-9]"));
        assert!(found(b"MainThread(QTARBITER.EXE)", r"MainThread\(QTARBITER.EXE\)"));
        for bad in ["MMC: Read TIMEOUT", "MMC: read error 5", "MMC: CMD18 failed", "MMC: Init Fail", "MMC: status NG", "MMC: Err[3]"] {
            assert!(found(bad.as_bytes(), MMC_ERROR), "{bad}");
        }
        for good in ["MMC: BusWidth[ 8 bit]", "MMC: HS200 TUNING done", "MMC: SectorNum[ 13434880 ]", "MMC: ErrCount", "SD: read error\nMMC: ok"] {
            assert!(!found(good.as_bytes(), MMC_ERROR), "{good}");
        }
        // a log is not text: bytes that are no UTF-8 must not stop a search
        assert!(found(b"\xff\xfe<Startup> WinMain End\xff", r"<Startup> WinMain End"));
    }

    #[test]
    fn each_bench_mark_gets_the_time_of_its_own_line() {
        let mut times = [None; 4];
        let mut log = b"x CreateProcess Success: AppLoader.exe\n".to_vec();
        assert_eq!(mark_times(&log, &mut times, 3.0), vec![0]);
        // the start status comes before Startup ends, though it is named after it here and there
        log.extend_from_slice(b"Create Process Name [Startup.exe]\nIsStartStatusAll ret[1]\n");
        assert_eq!(mark_times(&log, &mut times, 40.0), vec![1, 2]);
        assert!(mark_times(&log, &mut times, 41.0).is_empty());
        log.extend_from_slice(b"<Startup> WinMain End\n");
        assert_eq!(mark_times(&log, &mut times, 55.0), vec![3]);
        assert_eq!(times, [Some(3.0), Some(40.0), Some(40.0), Some(55.0)]);
    }

    #[test]
    fn wifi_passes_only_if_it_ends_connected() {
        let on = b"a Notify Connection Status[0]\nb Notify Connection Status[1]\n";
        let vcm = "the VCM is at 198.18.32.1, state IDLE\n  151.34 state WIFI_CONNECTING\n  152.09 state WIFI_CONNECTED\n  153.00 TCP x\n";
        assert!(ends_connected(vcm, on));
        assert!(!ends_connected(&format!("{vcm}  160.00 state IDLE\n"), on), "connected once, lost again");
        assert!(!ends_connected(vcm, b"Notify Connection Status[1]\nNotify Connection Status[0]\n"));
        assert!(!ends_connected("", on) && !ends_connected(vcm, b""));
    }

    #[test]
    fn try_takes_no_folder_whose_disk_is_not_its_own() {
        let set = Settings::default();
        assert!(try_folder(&conf::root(), &set).unwrap_err().contains("the emulator's own folder"));
        let t = std::env::temp_dir().join(format!("ihu-try-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(&t).unwrap();
        assert!(try_folder(&t, &set).is_ok() && try_folder(&t.join("new"), &set).is_ok());
        std::fs::write(t.join("hdd.img"), "a disk").unwrap();
        assert!(try_folder(&t, &set).unwrap_err().contains("not one that try made"));
        std::fs::write(t.join("ihu.lock"), "").unwrap();
        assert!(try_folder(&t, &set).is_ok(), "a folder try ran in before");
        assert!(try_folder(&t, &Settings { disk: t.join("hdd.img").to_string_lossy().into_owned(), ..Settings::default() }).unwrap_err().contains("the unit's disk"));
        std::fs::write(t.join("emmc.img"), "").unwrap();
        assert!(try_folder(&t, &set).unwrap_err().contains("a unit that remembers"));
        let _ = std::fs::remove_dir_all(&t);
    }
}

#[cfg(test)]
mod tone_tests {
    #[test]
    fn what_came_out_is_matched_against_what_was_played() {
        let made = super::tone_made();
        assert_eq!((made.len(), made[0].len()), (188, 2048));
        // the left channel is 440 Hz: 109 frames a period
        let left: Vec<i16> = made.concat().chunks(4).map(|f| i16::from_le_bytes([f[0], f[1]])).collect();
        let flips = left.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((1760..=1766).contains(&flips), "{flips}");
        let mut dump = made[0].clone();
        dump.extend(vec![0u8; 2048]); // the driver's silent page at the start
        dump.extend(made[1..187].concat()); // the last page lost at the close
        assert_eq!(super::tone_heard(&dump), (187, 1, 0));
        // a page twice, or out of order, is not the program's sound
        let mut twice = made[0].clone();
        twice.extend(made[0].clone());
        twice.extend(made[2].clone());
        assert_eq!(super::tone_heard(&twice), (1, 0, 2));
        assert_eq!(super::tone_heard(&[]), (0, 0, 0));
    }
}
