//! ihu: runs and drives the emulated Sensus head unit. `ihu help` lists the commands.
mod conf;
mod console;
mod mbr;
#[cfg(feature = "mcp")]
mod mcp;
mod sys;
#[cfg(feature = "panel")]
mod screen;
mod dev;
mod dim;
mod disk;
mod drive;
mod ops;
#[cfg(feature = "panel")]
mod panel;
mod qemu;
mod rom;
mod unit;
mod car;
mod carconf;
mod pad;
mod usb;
mod gate;
mod vcm;
#[cfg(feature = "video")]
mod vdec;

use conf::{err, Res, Settings};
use std::path::PathBuf;

const HELP: &str = "\
ihu: the emulated Sensus head unit

  ihu panel                     a window with the settings and the buttons for all of this (-o DIR: its unit's
                                logs there and not in out/)
  ihu panel compact             the same, opened as its compact view: the screen, Start and Stop, the speed
  ihu run [SECONDS] [-- QEMU OPTIONS]
                                start the unit; logs in out/ (ser0.txt is its debug port, io.txt the
                                machine's own notes, vcm.txt the exchange with the modem stand-in). Status 1 if
                                the unit did not finish its start, met an exception, or the machine gave up
  ihu doctor                    is everything there that this needs, and does it fit together
  ihu check                     the unit to its home screen, then PASS or FAIL for each mark of its start; about 2 min
  ihu bench                     how long the start takes, to four marks (logs in out/bench)
  ihu wifi                      turn Wi-Fi on by taps and connect to the modem stand-in's network; about 3 min
  ihu tone                      the sound test: a program in the unit plays two seconds on the music output, and
                                what the machine took from the driver is compared with it; about 2 min
  ihu limits                    the graphics limits test: a program in the unit asks for the limits and tries what
                                the unit's chip refuses (--pc-limits shows what the PC would take); about 2 min
  ihu mcp                      an MCP server on stdin/stdout for coding agents: two tools, read and execute, that
                               run JavaScript against the object `ihu` (notes/mcp.md); -o DIR: its unit there
  ihu console [COMMAND]        a console in the running unit: install (once, onto its disk), open (after a start),
                               then a command, or none for a prompt
  ihu log [-f] [WORD]          the unit's boot log (its debug port); -f follows it, WORD keeps the lines with it
  ihu cmd 'COMMAND' ...         Windows CE console commands inside a unit of their own; about 100 s
                                (--put FILE copies a file into the carrier app's folder, --wait N seconds;
                                the unit is out/cmd, or --keep FOLDER; its logs are in FOLDER/work/run)
  ihu tap X Y [X2 Y2]           a finger on the screen (768 x 1024) of the running unit: a tap, or a drag
  ihu shot FILE.ppm             a picture of the running unit's screen
  ihu dim FILE.ppm              the picture the unit puts out for the driver display (640 x 480: the navigation's
                                map, or what an app draws on surface 1). The machine keeps it in OUT/dim.ppm.
                                What the unit sends the driver display as screens, texts and pictures is
                                written to OUT/dim.txt (pictures in OUT/dim/) by a stand-in for the display
  ihu dim pick ID APP ITEM ACT  a choice made at the steering wheel, sent to the unit by that stand-in
  ihu dim again                 the display's request to send the app screens again
  ihu usb in [FOLDER|IMAGE]     put a USB stick into the running unit: the unit mounts it as \\UH10. A folder: a stick
                                is made of its files (OUT/usb.img), and the unit may write it. An image file: only
                                read. Nothing named: the stick made last. At the start: ihu run --usb FOLDER|IMAGE
  ihu usb out                   pull it out          ihu usb save FOLDER  the stick's files, with what was written
  ihu pad in [EVENTFILE|script] an Xbox One S pad on the unit's USB, following the pad of this PC (Linux), or driven
                                by script. The unit itself has no driver for one: an app must bring it
  ihu pad press A right [MS]    press buttons: a b x y up down left right lb rb ls rs menu view, lt= rt= lx= ly= rx= ry=
  ihu pad hold [BUTTONS]        hold them until the next word (none: let go)          ihu pad out   pull it out
  ihu stop [now]                end the running unit, and wait until it is gone. A unit that remembers (--keep)
                                is switched off in order first, as by ihu off; now: at once, as a plug pulled
  ihu off                       switch the running unit off as the car does: it saves, ends its programs and lets
                                go of its power, and the machine ends; about 20 s. (stop pulls the plug.)
  ihu carconfig [read|N...]     what the car has, as the unit knows it. read: learn it from the running unit (once);
                                N: a parameter's value. The setting car_config changes values at a start.
  ihu car WHAT VALUE            what the car tells the running unit: night on|off, dim 0..15, mode 0..4 (4 is
                                driving), tyres KPA [KPA KPA KPA], range N [km|mi]|none, odometer KM, fuel ok|low|warn (two
                                flags: the unit gets no fuel level), average KMH, trip new, doors open|shut,
                                raw CMD BYTES... While the car drives the stand-in itself counts distance, fuel
                                (fuel_use), time and odometer for the unit's trip computer
  ihu speed KMH                 the car's speed, now, in the running unit: it gains or loses speed as a car does
                                and drives along its route (--route FILE at the start: a GPX track, or lines of
                                \"latitude, longitude\"; none: a round of 2 km through the set position). 0 stops it
  ihu internet on [NAMES]       the running unit's apps may reach these names by TCP, and no other (none: allow of
                                ihu.toml); at once. off: nothing leaves this PC. Alone: what is so, and which names
                                were asked for and refused
  ihu import DUMP               make a unit from the eMMC dump of your own head unit: a file, or the folder that
                                ihu-dump wrote (parts and manifest.txt). The dump is read, never written.
                                --name NAME (default: unit), --image A|B|C, --copy, --replace
  ihu units                     the units there are, and which one starts
  ihu try APP                   sideload an app and open it: a fresh disk with only this app, a unit on it, a tap
                                on its tile, then the app's own log lines as they come. APP: a package folder
                                (with ManifestFile.ini), an app's project folder, or a .zip. Add --window to see it.
  ihu install APP [DISK]        put an app on the hard disk (as \\HDD3\\Qt\\0x<PackageID>\\app), beside the others
                                (ihu put is the same)
  ihu apps [DISK]               the apps on the hard disk
  ihu remove ID|NAME [DISK]     take one off
  ihu disk                      the hard disk the unit gets: which file, its partitions, the apps on it
  ihu disk new [FILE]           a new, empty one (nine FAT32 partitions, \\HDD .. \\HDD9, the two libraries on \\HDD3);
                                with FILE it becomes the unit's disk
  ihu disk attach FILE          a dump of a real unit's disk as the unit's disk. It is never written: the unit's
                                writes are forgotten, install and remove refuse. --copy: a working copy of it
                                in disks/, which can be written
  ihu disk default              back to hdd.img
  ihu mkhdd [FILE]              a new, empty disk file and no change of the settings (default: the unit's disk)
  ihu essential [DISK]          the two libraries IVIExtension.dll needs onto a disk (mkhdd does it itself)
  ihu who ADDR ...              which module of the image holds an address
  ihu sample [N]                where the running unit's processor is, N samples
  ihu table                     what the machine is told about the unit's OS image (units/NAME/image.tab);
                                ihu gltab is the same
  ihu settings                  the settings as they are (ihu.toml), with what each one means: ihu help settings

Flags, before or after the command; each changes one setting for this call:
  --smp N         1 or 4 processors          --window        the screen in a window
  --sound on|F.wav  what the unit plays, on this PC or into a file (off: nowhere, the default)
  --net NAME      vcm, closed, open, none    --keep FOLDER   a unit that remembers what it writes
  --net filtered --allow \"NAMES\"   the unit reaches these names by TCP and no other (default: our apps' two)
  --phone         with --net vcm or filtered: the unit reaches, at the modem's address 198.18.32.1, this PC's port
                  5277 and no other. `adb forward tcp:5277 tcp:5277` leads from there to a phone on the cable that
                  waits for a head unit (Android Auto, developer menu: Start head unit server). Needs passt
  --no-hdd        a unit without hard disk   --pos LAT,LON   where the modem stand-in says the car is
  --speed KMH     the car drives from the start --route FILE  along this way (GPX, or lines of lat, lon)
  --unit NAME     which imported dump        --disk FILE     another hard disk file than hdd.img
  --log N         device accesses logged     -o FOLDER       logs and sockets there instead of out/
                                                             (two units at once need two folders)
The machine's variables that the settings decide (IHU_HDD, IHU_HDD_RO, IHU_NOR, IHU_TAB, IHU_SPEED, IHU_IOLOG,
IHU_TIME, IHU_GL, IHU_SUBLOG, IHU_ETHLOG, IHU_HDDLOG) are set by ihu; values in the environment are not passed on.
";

const SETTINGS_HELP: &str = "\
ihu.toml, beside the tool folder; written by `ihu panel`, or by hand:

  unit = \"\"             which imported dump to start (ihu units); empty: the only one.
  disk = \"\"             another hard disk file than hdd.img (ihu disk attach, ihu disk new).
  disk_is_dump = false  that file is a dump of a real disk: no tool of ours writes it.
  processors = 4        4 or 1. Four is the unit's own number. With one a start can hang when the PC is busy (the tool
                        then starts it once more) and sound has gaps; it needs less of the PC.
  window = false        the unit's screen in a window of QEMU's, the mouse as one finger.
  sound = \"off\"         what the unit plays: on this PC's sound (\"on\"), into a .wav file (its path), or nowhere.
  network = \"vcm\"       vcm: our stand-in for the car's modem; closed. closed: QEMU's network, also closed.
                        open: with the way out to the internet: the unit's programs then reach their servers
                        with what the dump knows about the car. none: no cable.
                        filtered: the stand-in, and the unit reaches by TCP the names in allow, and no other.
  allow = \"...\"         for filtered: the names, parted by spaces; a name stands for all below it, too.
                        What was asked for and refused is in vcm.txt (\"not on the list\").
  latitude, longitude   where the modem stand-in says the car is.
  speed = 0.0           km/h the car drives at from the start; ihu speed N changes it in a running unit.
  route = \"\"            the way it drives: a GPX file, or lines of \"latitude, longitude\". Empty: a round of
                        2 km through the position above.
  clock_after = 60      seconds after the start at which the unit gets date and time; 0: never (\"--:--\").
  car_config = \"\"       what the car has, where it shall differ from the unit's own car: \"PARAMETER=VALUE ...\".
                        \"158=4\" is a car with a head-up display. Needs `ihu carconfig read` once.
  odometer = 0          km the car has driven at the start; it counts on while the car drives.
  fuel_use = 7.0        l/100 km while it drives: what the unit's trip computer works its averages from.
  graphics = true       false: no drawing; the start then stops early. For comparison only.
  unit_limits = true    the graphics answer and refuse as the unit's chip: texture sizes, compressed formats,
                        samples, GLSL version; the back buffer is wiped after each frame. false: the PC's
                        limits, which are wider (--pc-limits for one run).
  hard_disk = true      hdd.img; what the unit writes to it is forgotten at the end.
  keep = \"\"             a folder: the unit then keeps its own eMMC copy, hard disk and flash there. A name
                        without a path is a folder beside ihu.toml. ihu cmd has a unit of its own (out/cmd).
  log_devices = 2       lines per device in io.txt; log_vehicle, log_ethernet, log_disk: true for more.
  seconds = 3600        how long `ihu run` and the panel let the unit run.
";

struct Args {
    set: Settings,
    out: Option<PathBuf>,
    rest: Vec<String>,
    extra: Vec<String>,
    put: Vec<String>,
    wait: u64,
    name: String,
    image: Option<String>,
    copy: bool,
    replace: bool,
    /// --keep was given on the line (the settings file's keep is not meant for every command)
    keep_given: bool,
    help: bool,
}

/// The line: flags change `set` and may stand anywhere, before the command too; what is no flag is the command
/// and what it takes, in `rest`.
fn parse(args: Vec<String>, set: Settings) -> Res<Args> {
    let mut a = Args { set, out: None, rest: vec![], extra: vec![], put: vec![], wait: 30, name: String::new(), image: None, copy: false, replace: false, keep_given: false, help: false };
    let mut it = args.into_iter();
    while let Some(x) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match x.as_str() {
            "--" => {
                a.extra = it.collect();
                break;
            }
            "--smp" => a.set.processors = value("--smp")?.parse().map_err(|_| "--smp takes a number")?,
            "--window" => a.set.window = true,
            // for this run only, and never from the settings file: see vcm::PHONE_PORT
            "--phone" => std::env::set_var("IHU_PHONE", "1"),
            "--sound" => {
                let v = value("--sound")?;
                a.set.sound = if v == "on" || v == "off" { v } else { absolute(PathBuf::from(v)).to_string_lossy().into_owned() };
            }
            "--net" => a.set.network = value("--net")?,
            "--allow" => a.set.allow = value("--allow")?,
            "--car-config" => a.set.car_config = value("--car-config")?,
            "-h" | "--help" => a.help = true,
            "--keep" => {
                a.set.keep = absolute(PathBuf::from(value("--keep")?)).to_string_lossy().into_owned();
                a.keep_given = true;
            }
            "--no-hdd" => a.set.hard_disk = false,
            "--pc-limits" => a.set.unit_limits = false,
            "--speed" => a.set.speed = value("--speed")?.parse().map_err(|_| "--speed takes km/h")?,
            "--usb" => a.set.usb = absolute(PathBuf::from(value("--usb")?)).to_string_lossy().into_owned(),
            "--route" => a.set.route = absolute(PathBuf::from(value("--route")?)).to_string_lossy().into_owned(),
            "--unit" => a.set.unit = value("--unit")?,
            "--disk" => a.set.disk = absolute(PathBuf::from(value("--disk")?)).to_string_lossy().into_owned(),
            "--name" => a.name = value("--name")?,
            "--image" => a.image = Some(value("--image")?),
            "--copy" => a.copy = true,
            "--replace" => a.replace = true,
            "--log" => a.set.log_devices = value("--log")?.parse().map_err(|_| "--log takes a number")?,
            "--pos" => {
                let v = value("--pos")?;
                let (lat, lon) = v.split_once(',').ok_or("--pos takes LAT,LON")?;
                a.set.latitude = lat.parse().map_err(|_| "--pos takes LAT,LON")?;
                a.set.longitude = lon.parse().map_err(|_| "--pos takes LAT,LON")?;
            }
            "-o" => a.out = Some(PathBuf::from(value("-o")?)),
            "--put" => a.put.push(value("--put")?),
            "--wait" => a.wait = value("--wait")?.parse().map_err(|_| "--wait takes seconds")?,
            _ => a.rest.push(x),
        }
    }
    Ok(a)
}

fn absolute(p: PathBuf) -> PathBuf {
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
    }
}

fn main() {
    crate::sys::prepare(&conf::root());
    qemu::watch_signals();
    match run(std::env::args().skip(1).collect()) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("ihu{e}");
            std::process::exit(2);
        }
    }
}

fn run(args: Vec<String>) -> Res<i32> {
    // a settings file that cannot be read must not stop the line from being understood: help, doctor and the
    // commands for a running unit work without it
    let loaded = Settings::load();
    let mut a = parse(args, loaded.clone().unwrap_or_default()).map_err(|e| format!(": {e}"))?;
    let command = if a.help || a.rest.is_empty() { "help".to_string() } else { a.rest.remove(0) };
    command_run(&command, a, loaded).map_err(|e| format!(" {command}: {e}"))
}

fn command_run(command: &str, a: Args, loaded: Res<Settings>) -> Res<i32> {
    if command == "help" {
        print!("{}", if a.rest.first().map(String::as_str) == Some("settings") { SETTINGS_HELP } else { HELP });
        return Ok(0);
    }
    if command == "doctor" {
        return Ok((ops::doctor() > 0) as i32);
    }
    // these talk to a unit that runs already, with whatever settings it was started; one of them ends it
    if !matches!(command, "stop" | "tap" | "shot" | "speed") {
        loaded?;
        a.set.validate()?;
    }
    let root = conf::root();
    let out = |name: &str| absolute(a.out.clone().unwrap_or_else(|| if name == "out" { conf::run_folder() } else { root.join(name) }));
    let disk_arg = |i: usize| a.rest.get(i).map(|d| absolute(PathBuf::from(d))).unwrap_or_else(|| conf::hdd(&a.set));
    match command {
        "settings" => print!("{}\n{}", toml::to_string(&a.set).map_err(|e| e.to_string())?, SETTINGS_HELP),
        "run" => {
            let mut r = qemu::Run::new(a.set.clone());
            r.out = out("out");
            if a.set.sound != "off" && a.set.processors == 1 {
                eprintln!("ihu: sound with one processor has gaps (measured: 70 to 240 ms of silence in two seconds); four have none");
            }
            if let Some(s) = a.rest.first() {
                r.seconds = s.parse().map_err(|_| "run takes a number of seconds")?;
            }
            r.extra = a.extra.clone();
            if r.set.goes_out() {
                eprintln!("ihu: network = \"{}\": this unit can reach the internet, and its programs will, as the car it was dumped from", r.set.network);
            }
            let mut m = qemu::Machine::start(&r)?;
            let well = m.wait_watching("NotifyFullFeatureEvent Send:ipi_aplid=11");
            let h = qemu::health(&r.out);
            println!("{h}\nlogs: {}", r.out.display());
            if !well {
                eprintln!("ihu: the machine ended by itself with an error; its last words are in {}", r.out.join("io.txt").display());
            }
            return Ok((!well || !h.started || h.exceptions + h.watchdog > 0) as i32);
        }
        "check" => {
            let fails = ops::check(a.set.clone(), &out("out"))?;
            return Ok((fails > 0) as i32);
        }
        "bench" => return ops::bench(a.set.clone(), &out("out/bench")),
        "wifi" => {
            let ok = ops::wifi(a.set.clone(), &out("out/wifi"))?;
            println!("{}", if ok { "PASS the unit is connected to the stand-in's network" } else { "FAIL not connected" });
            return Ok(!ok as i32);
        }
        "tone" => {
            let ok = ops::tone(a.set.clone(), &root.join("out/tone"), a.wait, a.rest.iter().any(|x| x == "one"))?;
            return Ok(!ok as i32);
        }
        "limits" => {
            let ok = ops::limits(a.set.clone(), &root.join("out/limits"), a.wait)?;
            return Ok(!ok as i32);
        }
        "cmd" => {
            if a.rest.is_empty() {
                return err("give at least one command, e.g. ihu cmd 'dir \\HDD3\\Qt' 'ver'");
            }
            if a.out.is_some() {
                return err("-o is not for cmd: its unit has a folder of its own (out/cmd, or --keep FOLDER), and the logs are in FOLDER/work/run");
            }
            // its own unit: the carrier app is put on that unit's disk, which must not happen to the unit that
            // the settings file keeps
            let keep = if a.keep_given { PathBuf::from(&a.set.keep) } else { root.join("out/cmd") };
            print!("{}", ops::cmd(a.set.clone(), &keep, &a.rest, &a.put, a.wait)?);
        }
        "console" => {
            let o = out("out");
            match a.rest.first().map(String::as_str) {
                Some("install") => println!("{}\nAt the unit's next start: ihu console open", console::install(&a.set)?),
                Some("open") => {
                    if !console::state(&o).0 {
                        // from the home screen to the apps view, and there the tile "Console": the Qt apps stand in
                        // the order of their PackageIDs, six in a row (seen with two apps; more than six is a guess)
                        let mut ids: Vec<u32> = disk::apps(&conf::hdd(&a.set))?.iter().filter_map(|p| u32::from_str_radix(p.id.trim_start_matches("0x"), 16).ok()).collect();
                        ids.sort();
                        let Some(i) = ids.iter().position(|id| *id == 0xb7) else {
                            return err("the console is not on this unit's hard disk: ihu console install, then start the unit again");
                        };
                        let tile = vec![90 + 116 * (i as i32 % 6), 650 + 116 * (i as i32 / 6)];
                        for p in [vec![400, 540], vec![720, 700, 60, 700], vec![400, 780, 400, 250], tile] {
                            qemu::touch(&o, &p)?;
                            std::thread::sleep(std::time::Duration::from_secs(3));
                        }
                        let t = std::time::Instant::now();
                        while !console::state(&o).0 && t.elapsed().as_secs() < 20 {
                            std::thread::sleep(std::time::Duration::from_millis(300));
                        }
                    }
                    if !console::state(&o).0 {
                        return err("the console did not answer: tap the tile \"Console\" in the unit's apps view yourself (ihu console install puts it there)");
                    }
                    println!("the console is open: ihu console 'dir \\HDD3', or ihu console for a prompt");
                }
                Some(line) => print!("{}", console::run(&o, &{ let _ = line; a.rest.join(" ") }, a.wait.max(70))?),
                None => console::talk(&o)?,
            }
        }
        "log" => {
            // the unit's debug port: the boot log. A word keeps the lines with it; `-f` in a.rest follows.
            let follow = a.rest.iter().any(|r| r == "-f");
            let word = a.rest.iter().find(|r| *r != "-f").cloned();
            let f = out("out").join("ser0.txt");
            let mut at = 0usize;
            loop {
                let d = std::fs::read(&f).map_err(|e| format!("{}: {e} (no unit was started here)", f.display()))?;
                let end = if follow { d.iter().rposition(|b| *b == b'\n').map(|i| i + 1).unwrap_or(0) } else { d.len() };
                if end < at {
                    at = 0; // a new start of the unit
                }
                for l in String::from_utf8_lossy(&d[at..end]).lines() {
                    if word.as_ref().is_none_or(|w| l.contains(w.as_str())) {
                        use std::io::Write;
                        if writeln!(std::io::stdout(), "{l}").is_err() {
                            return Ok(0); // the reader has gone (| head)
                        }
                    }
                }
                at = end;
                if !follow {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
        #[cfg(feature = "mcp")]
        "mcp" => {
            // the server and every command it runs work in one folder: -o DIR is handed on as IHU_OUT
            if a.out.is_some() {
                std::env::set_var("IHU_OUT", out("out"));
            }
            mcp::serve()?
        }
        #[cfg(not(feature = "mcp"))]
        "mcp" => return err("this build has no MCP server (it was built without the feature `mcp`)"),
        "tap" => {
            let p: Result<Vec<i32>, _> = a.rest.iter().map(|v| v.parse()).collect();
            qemu::touch(&out("out"), &p.map_err(|_| "tap takes X Y, or X Y X2 Y2")?)?;
        }
        "shot" => qemu::shot(&out("out"), &PathBuf::from(a.rest.first().ok_or("shot takes a file name")?))?,
        "dim" if a.rest.first().map(String::as_str) == Some("again") => {
            dim::ask(&out("out"), &dim::again())?;
            println!("asked: the unit sends its app screens again, see {}", out("out").join("dim.txt").display());
        }
        "dim" if a.rest.first().map(String::as_str) == Some("pick") => {
            // a choice at the steering wheel, as the display reports it: the stand-in of the running unit sends it
            let n: Vec<u32> = a.rest[1..].iter().map(|s| s.parse().map_err(|_| format!("dim pick: {s} is not a number"))).collect::<Result<_, _>>()?;
            let [id, app, item, action] = n[..] else { return err("dim pick takes four numbers: ID APP ROW ACTION (the id and app of a screen in dim.txt, the group number of one of its rows, 0 for a focus move or 1 for OK)") };
            if id > 0xffff || app > 255 || item > 255 || action > 255 {
                return err("dim pick: ID up to 65535, the others up to 255");
            }
            let o = out("out");
            dim::ask(&o, &dim::pick(id as u16, app as u8, item as u8, action as u8))?;
            println!("asked: the answer of the unit, if any, comes in {}", o.join("dim.txt").display());
        }
        "dim" => {
            // the machine keeps this picture itself, after each change: a copy of it
            let (from, to) = (out("out").join("dim.ppm"), PathBuf::from(a.rest.first().ok_or("dim takes a file name")?));
            if !from.exists() {
                return err(format!("no picture for the driver display yet in {}: nothing has set up that output (the unit does at its start), or no unit ran there", from.display()));
            }
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        "usb" => {
            let o = out("out");
            let folder = |i: usize| a.rest.get(i).map(|p| absolute(PathBuf::from(p)));
            println!("{}", match a.rest.first().map(String::as_str) {
                Some("in") => usb::plug(&o, &folder(1).unwrap_or_else(|| usb::image(&o)))?,
                Some("out") => usb::unplug(&o)?,
                Some("save") => usb::save(&o, &folder(1).ok_or("usb save takes a folder for the files")?)?,
                Some("new") => {
                    usb::make(folder(1).as_deref(), &usb::image(&o))?;
                    format!("a stick at {}", usb::image(&o).display())
                }
                _ => return err("usb in [FOLDER|IMAGE], usb out, usb save FOLDER, usb new [FOLDER]"),
            });
        }
        "pad" => {
            let o = out("out");
            println!("{}", match a.rest.first().map(String::as_str) {
                Some("in") => pad::plug(&o, a.rest.get(1).map(String::as_str))?,
                Some("out") => pad::unplug(&o)?,
                Some("press") => pad::press(&o, &a.rest[1..])?,
                Some("hold") => pad::hold(&o, &a.rest[1..])?,
                _ => return err("pad in [EVENTFILE|script], pad out, pad press BUTTON... [MS], pad hold [BUTTON...]"),
            });
        }
        "stop" => {
            let o = out("out");
            // a unit that remembers is switched off as the car does it, so that it saves; a plug pulled looks
            // like a crash to it at its next start
            if !a.rest.iter().any(|x| x == "now") && ops::off_first(&o) {
                return Ok(0);
            }
            qemu::quit(&o)?
        }
        "off" => {
            let ok = ops::off(&out("out"))?;
            return Ok(!ok as i32);
        }
        "carconfig" => {
            let unit = unit::open(&a.set.unit)?;
            let block = match a.rest.first().map(String::as_str) {
                Some("read") => {
                    let o = out("out");
                    if qemu::alive(&o).is_none() {
                        return err(format!("no unit is running with its logs in {}: start one, wait for its home screen, then read", o.display()));
                    }
                    let b = carconf::read(&o, &unit)?;
                    println!("the car configuration of unit \"{}\" is kept in {}", unit.name, carconf::file(&unit).display());
                    b
                }
                _ => carconf::kept(&unit)?,
            };
            let asked: Vec<u32> = a.rest.iter().filter_map(|w| w.parse().ok()).filter(|p| (1..=1792).contains(p)).collect();
            for p in if asked.is_empty() { vec![carconf::HUD] } else { asked } {
                println!("parameter {p}{}: {}", if p == carconf::HUD { " (head-up display; 2, 4 or 5: the car has one)" } else { "" }, carconf::value(&block, p));
            }
            let changes = carconf::pairs(&a.set.car_config)?;
            if !changes.is_empty() {
                println!("changed at each start (car_config): {}", a.set.car_config.trim());
            }
            match carconf::done(&out("out")) {
                Some(0) => println!("the running unit: its saved copy was NOT found in its memory, so its programs see the car's own values"),
                Some(n) => println!("the running unit: {n} bytes changed in its saved copy"),
                None => {}
            }
        }
        "car" => {
            let o = out("out");
            if qemu::alive(&o).is_none() {
                return err(format!("no unit is running with its logs in {}", o.display()));
            }
            for m in car::messages(&a.rest)? {
                println!("{}", car::say(&o, &m)?);
            }
        }
        "speed" => {
            let kmh: f64 = a.rest.first().ok_or("speed takes km/h")?.parse().map_err(|_| "speed takes a number of km/h")?;
            if !(0.0..=drive::TOP_KMH).contains(&kmh) {
                return err(format!("speed: 0 to {} km/h", drive::TOP_KMH));
            }
            let o = out("out");
            // by its process, not by a socket: one that was killed leaves the socket
            if qemu::alive(&o).is_none() {
                return err(format!("no unit is running with its logs in {}", o.display()));
            }
            std::fs::write(drive::speed_file(&o), format!("{kmh}\n")).map_err(|e| e.to_string())?;
        }
        "internet" => {
            let o = out("out");
            if qemu::alive(&o).is_none() {
                return err(format!("no unit is running with its logs in {} (for the next start: network and allow in ihu.toml, or --net filtered)", o.display()));
            }
            let Ok(now) = std::fs::read_to_string(gate::state_file(&o)) else {
                return err("this unit runs without the modem stand-in (--net vcm or filtered), which is what lets apps out");
            };
            match a.rest.first().map(String::as_str) {
                None => {
                    println!("{now}");
                    let allow = gate::wished(&now).flatten().unwrap_or_default();
                    for n in std::fs::read_to_string(gate::asked_file(&o)).unwrap_or_default().lines().filter(|n| !gate::allowed(&allow, n)) {
                        println!("asked for, not allowed: {n}{}", if gate::makers(n) { "  (the car's maker: the unit's own programs)" } else { "" });
                    }
                }
                Some("off") => gate::wish(&o, None)?,
                Some("on") => {
                    let given = if a.rest.len() > 1 { a.rest[1..].join(" ") } else { a.set.allow.clone() };
                    let list = given.split_whitespace().map(gate::host).collect::<Result<Vec<_>, _>>()?;
                    gate::wish(&o, Some(&list))?;
                    println!("the unit's apps may reach: {}", if list.is_empty() { "no name".to_string() } else { list.join(", ") });
                }
                _ => return err("internet takes on [NAMES], off, or nothing (what is so, and what was asked for)"),
            }
        }
        "import" => {
            let source = absolute(PathBuf::from(a.rest.first().ok_or("import takes the dump: a file, or the folder that ihu-dump wrote")?));
            let u = unit::import(&unit::Import { source, name: a.name.clone(), image: a.image.clone(), copy: a.copy, replace: a.replace })?;
            println!("unit \"{}\" is ready: image {} built {}, {} modules. Next: ihu doctor, then ihu run 600 --window, or ihu panel", u.name, u.info.image, u.info.image_built, u.info.image_modules);
        }
        "units" => {
            let all = unit::list();
            if all.is_empty() {
                println!("none. ihu import DUMP makes one from the eMMC dump of your own unit");
            }
            let starts = unit::open(&a.set.unit).map(|u| u.name).unwrap_or_default();
            for n in all {
                match unit::open(&n) {
                    Ok(u) => {
                        let f = u.faults(false);
                        println!("{} {n}: image {} built {}, dump {} ({} MiB){}", if n == starts { "*" } else { " " }, u.info.image, u.info.image_built, u.info.emmc, u.info.emmc_size >> 20, if f.is_empty() { String::new() } else { format!("  FAULT: {}", f.join("; ")) });
                    }
                    Err(e) => println!("  {n}: {e}"),
                }
            }
        }
        "try" => {
            let given = absolute(PathBuf::from(a.rest.first().ok_or("try takes an app: its package folder, its project folder, or a .zip")?));
            let seconds = a.rest.get(1).map(|s| s.parse().map_err(|_| "try takes a number of seconds after the app")).transpose()?.unwrap_or(a.set.seconds);
            return ops::try_app(a.set.clone(), &given, &out("out/try"), seconds);
        }
        "put" | "install" => {
            let pkg = disk::package(&absolute(PathBuf::from(a.rest.first().ok_or("install takes an app: its package folder, its project folder, or a .zip")?)))?;
            print!("{}", disk::put(&pkg, &disk_arg(1))?);
        }
        "apps" => {
            let all = disk::apps(&disk_arg(0))?;
            if all.is_empty() {
                println!("no apps on {}", disk_arg(0).display());
            }
            for app in all {
                println!("{}  {:<24} {}", app.id, app.name, app.exe);
            }
        }
        "remove" => println!("{}", disk::remove(&disk_arg(1), a.rest.first().ok_or("remove takes a PackageID or a name (ihu apps)")?)?),
        "disk" => {
            // these change the settings file itself, not this call's copy with its flags
            let mut set = Settings::load()?;
            let file = |i: usize| a.rest.get(i).map(|d| absolute(PathBuf::from(d)));
            match a.rest.first().map(String::as_str) {
                None => {
                    // a look only: this call's --disk FILE is shown, the settings file is left alone
                    let set = &a.set;
                    let d = conf::hdd(set);
                    println!("{}{}", if set.disk.is_empty() { "the default disk\n" } else if set.disk_is_dump { "an attached dump, never written\n" } else { "an attached disk\n" }, if d.exists() { disk::show(&d)? } else { format!("{}: not there yet; made at the first start\n", d.display()) });
                    return Ok(0);
                }
                Some(word) if a.set.disk != set.disk => return err(format!("--disk is not for disk {word}: the file is named after the word (ihu disk {word} FILE)")),
                Some("new") => {
                    let d = file(1).unwrap_or_else(conf::default_hdd);
                    disk::mkhdd(&d)?;
                    (set.disk, set.disk_is_dump) = (if d == conf::default_hdd() { String::new() } else { d.to_string_lossy().into_owned() }, false);
                }
                Some("attach") => {
                    let given = file(1).ok_or("disk attach takes the dump's file")?;
                    disk::looks_like_a_disk(&given)?;
                    if a.copy {
                        let dir = root.join("disks");
                        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                        let to = dir.join(given.file_name().ok_or("that is no file name")?);
                        if to.exists() {
                            return err(format!("{} is there already: remove it first, or attach it as it is", to.display()));
                        }
                        conf::copy_whole(&given, &to)?;
                        (set.disk, set.disk_is_dump) = (to.to_string_lossy().into_owned(), false);
                    } else {
                        (set.disk, set.disk_is_dump) = (given.to_string_lossy().into_owned(), true);
                    }
                }
                Some("default") => (set.disk, set.disk_is_dump) = (String::new(), false),
                Some(other) => return err(format!("disk {other}: new, attach or default")),
            }
            set.hard_disk = true;
            set.save()?;
            print!("{}", disk::show(&conf::hdd(&set))?);
        }
        "mkhdd" => {
            disk::mkhdd(&disk_arg(0))?;
            print!("{}", mbr::list(&disk_arg(0))?);
        }
        "essential" => print!("{}", disk::essential(&disk_arg(0))?),
        "who" => dev::who_all(&a.set.unit, &a.rest)?,
        "sample" => dev::sample(&a.set.unit, &out("out"), a.rest.first().and_then(|n| n.parse().ok()).unwrap_or(40))?,
        "table" | "gltab" => {
            let (table, notes) = rom::Image::parse(conf::read(&unit::open(&a.set.unit)?.image())?)?.table_noted()?;
            notes.iter().for_each(|n| eprintln!("note: {n}"));
            print!("{table}");
        }
        #[cfg(feature = "panel")]
        "panel" => panel::run(a.set.clone(), a.rest.iter().any(|x| x == "compact"), out("out"))?,
        #[cfg(not(feature = "panel"))]
        "panel" => return err("this build has no panel (cargo build --release --features panel)"),
        other => return err(format!("no such command: {other} (ihu help)")),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(words: &[&str]) -> Res<Args> {
        parse(words.iter().map(|w| w.to_string()).collect(), Settings::default())
    }

    #[test]
    fn flags_stand_before_or_after_the_command() {
        for words in [["--window", "run", "600", "--smp", "4"], ["run", "--smp", "4", "600", "--window"], ["--smp", "4", "--window", "run", "600"]] {
            let a = line(&words).unwrap();
            assert_eq!(a.rest, ["run", "600"], "{words:?}");
            assert!(a.set.window && a.set.processors == 4 && !a.help);
        }
        let a = line(&["cmd", "dir", "--", "-s", "-S"]).unwrap();
        assert_eq!((a.rest, a.extra), (vec!["cmd".to_string(), "dir".into()], vec!["-s".to_string(), "-S".into()]));
        assert!(line(&["--help"]).unwrap().help && line(&["run", "-h"]).unwrap().help && line(&[]).unwrap().rest.is_empty());
    }

    #[test]
    fn a_flag_without_its_value_is_said() {
        for flag in ["--smp", "--net", "--allow", "--keep", "--speed", "--route", "--usb", "--sound", "--unit", "--disk", "--name", "--image", "--log", "--pos", "-o", "--put", "--wait"] {
            assert_eq!(line(&["run", flag]).err().unwrap(), format!("{flag} needs a value"));
        }
        assert!(line(&["run", "--smp", "x"]).is_err() && line(&["run", "--pos", "57"]).is_err());
        let a = line(&["--pos", "-33.9,151.2", "tap", "-5", "3"]).unwrap();
        assert_eq!((a.set.latitude, a.set.longitude, a.rest), (-33.9, 151.2, vec!["tap".to_string(), "-5".into(), "3".into()]));
    }

    #[test]
    fn keep_on_the_line_is_told_from_keep_in_the_file() {
        let from_file = parse(vec!["cmd".into(), "ver".into()], Settings { keep: "mine".into(), ..Settings::default() }).unwrap();
        assert!(!from_file.keep_given && from_file.set.keep == "mine");
        let a = line(&["cmd", "ver", "--keep", "k"]).unwrap();
        assert!(a.keep_given && PathBuf::from(&a.set.keep).is_absolute());
    }

    #[test]
    fn a_broken_settings_file_stops_only_what_needs_it() {
        let broken = || -> Res<Settings> { err("ihu.toml: unknown field") };
        let args = |w: &[&str]| line(w).unwrap();
        assert_eq!(command_run("help", args(&[]), broken()), Ok(0));
        assert!(command_run("check", args(&[]), broken()).unwrap_err().contains("unknown field"));
        // the commands for a running unit get as far as looking for one
        let nowhere = std::env::temp_dir().join(format!("ihu-none-{}", std::process::id()));
        let e = command_run("speed", args(&["50", "-o", &nowhere.to_string_lossy()]), broken()).unwrap_err();
        assert!(e.contains("no unit is running"), "{e}");
        assert!(command_run("cmd", args(&["ver", "-o", "x"]), Ok(Settings::default())).unwrap_err().contains("-o is not for cmd"));
        assert!(command_run("run", args(&["0"]), Ok(Settings::default())).unwrap_err().contains("seconds = 0"));
    }
}
