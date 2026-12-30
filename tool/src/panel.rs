//! `ihu panel`: a window with the unit's settings, its state and screen, and the tools.
//!
//! The panel does nothing the commands cannot: Start is `ihu run` with the settings it has just written to
//! ihu.toml, the tools are `ihu check` and the others, each as a process of its own whose output is shown.
use crate::conf::{self, err, Res, Settings};
use crate::qemu;
use crate::screen::Screen;
use slint::{ComponentHandle, Model, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use crate::sys::EndsWithUs;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

slint::include_modules!();

const NETWORKS: [&str; 5] = ["vcm", "closed", "open", "none", "filtered"];

fn fill(ui: &Panel, s: &Settings) {
    ui.set_processors_index((s.processors == 4) as i32);
    ui.set_window(s.window);
    ui.set_sound(s.sound != "off");
    ui.set_sound_file(if s.sound.ends_with(".wav") { s.sound.clone().into() } else { "".into() });
    match NETWORKS.iter().position(|n| *n == s.network) {
        Some(i) => ui.set_network_index(i as i32),
        None => {
            ui.set_network_other(s.network.as_str().into());
            ui.set_network_index(5);
        }
    }
    ui.set_latitude(s.latitude.to_string().into());
    ui.set_longitude(s.longitude.to_string().into());
    ui.set_route(s.route.as_str().into());
    ui.set_allow(s.allow.as_str().into());
    names(ui);
    ui.set_clock_after(s.clock_after as i32);
    ui.set_car_config(s.car_config.as_str().into());
    ui.set_graphics(s.graphics);
    ui.set_unit_limits(s.unit_limits);
    ui.set_hard_disk(s.hard_disk);
    ui.set_disk(s.disk.as_str().into());
    ui.set_disk_is_dump(s.disk_is_dump);
    ui.set_keep_on(!s.keep.is_empty());
    ui.set_keep(s.keep.as_str().into());
    ui.set_log_devices(s.log_devices as i32);
    ui.set_log_vehicle(s.log_vehicle);
    ui.set_log_ethernet(s.log_ethernet);
    ui.set_log_disk(s.log_disk);
    ui.set_minutes(minutes(s.seconds));
    lists(ui, &s.unit);
}

/// the names apps may reach, as the list shows them
fn names(ui: &Panel) {
    let list = crate::gate::names(&ui.get_allow());
    ui.set_allow_list(slint::ModelRc::new(slint::VecModel::from(list.into_iter().map(SharedString::from).collect::<Vec<_>>())));
}

/// The names that were asked for and not answered, of the panel's unit and of a tried app's, without those that are
/// allowed by now. The car maker's come last: no app asks for them.
fn refused(folders: &[PathBuf], since_when: SystemTime, allow: &str) -> Vec<Asked> {
    let allow = crate::gate::names(allow);
    let mut all: Vec<String> = vec![];
    for f in folders.iter().map(|o| crate::gate::asked_file(o)).filter(|f| since(f, since_when)) {
        for n in std::fs::read_to_string(f).unwrap_or_default().lines() {
            // (a name that cannot be on a list is nothing to offer)
            if crate::gate::check(n).is_ok() && !crate::gate::allowed(&allow, n) && !all.iter().any(|a| a == n) {
                all.push(n.to_string());
            }
        }
    }
    let mut all: Vec<Asked> = all.into_iter().map(|n| Asked { makers: crate::gate::makers(&n), name: n.into() }).collect();
    all.sort_by_key(|a| a.makers);
    all
}

/// the minutes the panel shows for a run of so many seconds
fn minutes(seconds: u64) -> i32 {
    (seconds / 60).clamp(1, 1440) as i32
}

/// the imported dumps and the apps on the hard disk, as they are now
fn lists(ui: &Panel, unit: &str) {
    let units = crate::unit::list();
    let current = crate::unit::open(unit).map(|u| u.name).unwrap_or_default();
    ui.set_unit_index(units.iter().position(|u| *u == current).map(|i| i as i32).unwrap_or(-1));
    ui.set_units(slint::ModelRc::new(slint::VecModel::from(units.into_iter().map(SharedString::from).collect::<Vec<_>>())));
    let file = Settings::load().unwrap_or_default();
    let (apps, list) = match crate::disk::apps(&conf::hdd(&file)) {
        Ok(a) if a.is_empty() => ("no apps yet".to_string(), Vec::new()),
        Ok(a) => (String::new(), a.iter().map(|x| SharedString::from(format!("{}  {}", x.id.replace("0x000000", "0x"), x.name))).collect()),
        Err(_) => ("no hard disk file yet: it is made at the first start".to_string(), Vec::new()),
    };
    ui.set_apps(apps.into());
    ui.set_app_list(slint::ModelRc::new(slint::VecModel::from(list)));
}

/// The settings as the panel shows them. They are not yet what may be written: see `to_write`.
fn collect(ui: &Panel) -> Res<Settings> {
    // what the panel does not show stays as the file has it
    let file = Settings::load().unwrap_or_default();
    let number = |text: SharedString, what: &str| text.trim().replace(',', ".").parse::<f64>().map_err(|_| format!("{what}: \"{text}\" is not a number"));
    let keep = ui.get_keep().trim().to_string();
    if ui.get_keep_on() && keep.is_empty() {
        return err("Remember what the unit writes: name a folder for it");
    }
    let units = crate::unit::list();
    let s = Settings {
        unit: units.get(ui.get_unit_index().max(0) as usize).cloned().unwrap_or(file.unit),
        disk: ui.get_disk().trim().to_string(),
        disk_is_dump: ui.get_disk_is_dump() && !ui.get_disk().trim().is_empty(),
        usb: String::new(),
        processors: if ui.get_processors_index() == 1 { 4 } else { 1 },
        window: ui.get_window(),
        sound: match (ui.get_sound(), ui.get_sound_file().trim()) {
            (false, _) => "off".into(),
            (true, "") => "on".into(),
            (true, file) => conf::root().join(file).to_string_lossy().into_owned(),
        },
        network: match ui.get_network_index() {
            i @ 0..=4 => NETWORKS[i as usize].to_string(),
            _ => ui.get_network_other().to_string(),
        },
        latitude: number(ui.get_latitude(), "Latitude")?,
        longitude: number(ui.get_longitude(), "Longitude")?,
        speed: file.speed,
        route: ui.get_route().trim().to_string(),
        allow: ui.get_allow().trim().to_string(),
        clock_after: ui.get_clock_after().max(0) as u32,
        odometer: file.odometer,
        fuel_use: file.fuel_use,
        car_config: ui.get_car_config().to_string(),
        graphics: ui.get_graphics(),
        unit_limits: ui.get_unit_limits(),
        hard_disk: ui.get_hard_disk(),
        keep: if ui.get_keep_on() { keep } else { String::new() },
        log_devices: ui.get_log_devices().max(0) as u32,
        log_vehicle: ui.get_log_vehicle(),
        log_ethernet: ui.get_log_ethernet(),
        log_disk: ui.get_log_disk(),
        // as the file has it (90 s, say) until the user changes the minutes: the panel shows whole minutes only
        seconds: if ui.get_minutes() == minutes(file.seconds) { file.seconds } else { ui.get_minutes().max(1) as u64 * 60 },
    };
    s.validate()?;
    Ok(s)
}

/// What of the shown settings goes to ihu.toml, and what to tell the user. A network with a way out is written
/// only when the box under it is ticked: every `ihu` command reads that file, so an unticked choice must not get
/// there. Until then the file keeps the network it has.
fn to_write(mut s: Settings, agreed: bool) -> (Settings, String) {
    if !s.goes_out() || agreed {
        return (s, String::new());
    }
    let saved = Settings::load().map(|f| f.network).unwrap_or_else(|_| Settings::default().network);
    let problem = format!("The way out to the internet is not agreed to: tick the box under the network, or choose another. Until then ihu.toml keeps network = \"{saved}\".");
    s.network = saved;
    (s, problem)
}

/// The debug log, read as it grows: only what is new each time, so that a long run costs no more than a short one.
#[derive(Default)]
struct LogWatch {
    at: u64,
    carry: Vec<u8>,
    exceptions: usize,
    watchdog: usize,
    started: bool,
    unit_ms: Option<u64>,
}

/// true if the file was written since `start`: a log of the run before is not this run's
fn since(file: &Path, start: SystemTime) -> bool {
    std::fs::metadata(file).and_then(|m| m.modified()).is_ok_and(|t| t >= start)
}

impl LogWatch {
    fn read(&mut self, file: &Path) {
        let Ok(mut f) = std::fs::File::open(file) else { return };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.at {
            *self = LogWatch::default(); // a new run has begun the file again
        }
        if f.seek(SeekFrom::Start(self.at)).is_err() {
            return;
        }
        let mut new = std::mem::take(&mut self.carry);
        let before = new.len();
        if f.take(8 << 20).read_to_end(&mut new).is_err() {
            return;
        }
        self.at += (new.len() - before) as u64;
        // whole lines only; the rest waits for its end
        let end = new.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
        self.carry = new.split_off(end);
        let count = |needle: &str| new.windows(needle.len()).filter(|w| *w == needle.as_bytes()).count();
        self.exceptions += count("Exception '");
        self.watchdog += count("ProcSanity Err");
        self.started |= conf::has(&new, "IsStartStatusAll ret[1]");
        if let Some(i) = new.windows(4).rposition(|w| w == b"HMI:") {
            let digits: String = new[i + 4..].iter().take_while(|b| b.is_ascii_digit()).map(|&b| b as char).collect();
            self.unit_ms = digits.parse().ok().or(self.unit_ms);
        }
    }
}

/// the modem stand-in's state: the last "state X" line of vcm.txt
fn modem_state(out: &Path) -> Option<String> {
    let t = std::fs::read_to_string(out.join("vcm.txt")).ok()?;
    let name = t.lines().rev().find_map(|l| l.split_once(" state ").map(|p| p.1.trim().to_string()))?;
    Some(match name.as_str() {
        "IDLE" => "modem: waiting",
        "HANDSHAKE" => "modem: Wi-Fi page open",
        "SETUP" => "modem: Wi-Fi switching on",
        "WIFI_SCANNING" => "modem: Wi-Fi on, a network offered",
        "WIFI_CONNECTING" => "modem: Wi-Fi connecting",
        "WIFI_CONNECTED" => "modem: Wi-Fi connected",
        _ => "modem: ?",
    }
    .to_string())
}

/// a P6 picture as QEMU writes it
enum Touch {
    Down(i32, i32),
    Move(i32, i32),
    Up,
    Whole(Vec<i32>), // qemu::touch
}

/// A finger on the unit's screen, from its press to its lifting. It holds a line to QEMU so long: the panel's own
/// (finger.sock), so that other commands still reach the unit meanwhile.
struct Finger {
    q: qemu::Qmp,
    from: (i32, i32),
    at: (i32, i32),
    moved: bool,
    since: Instant,
}
impl Finger {
    fn put(out: &Path, x: i32, y: i32) -> Res<Finger> {
        let mut q = qemu::Qmp::open_finger(out)?;
        q.finger(x as f64, y as f64, None)?;
        q.finger(x as f64, y as f64, Some(true))?;
        Ok(Finger { q, from: (x, y), at: (x, y), moved: false, since: Instant::now() })
    }
    fn to(&mut self, x: i32, y: i32) -> Res<()> {
        // a mouse trembles in a click: that is a tap still
        self.moved |= (x - self.from.0).abs() + (y - self.from.1).abs() > 12;
        if !self.moved || (x, y) == self.at {
            return Ok(());
        }
        self.at = (x, y);
        self.q.finger(x as f64, y as f64, None)
    }
    fn lift(mut self) -> Res<()> {
        // the unit's driver asks for the finger's place: a press shorter than this it might not see
        std::thread::sleep(Duration::from_millis(60).saturating_sub(self.since.elapsed()));
        self.q.finger(self.at.0 as f64, self.at.1 as f64, Some(false))
    }
}

fn ppm(d: &[u8]) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let mut fields = vec![];
    let mut i = 0;
    while fields.len() < 4 {
        while d.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while !d.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        fields.push(std::str::from_utf8(&d[start..i]).ok()?);
    }
    let (w, h): (u32, u32) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
    let pixels = d.get(i + 1..i + 1 + (w * h * 3) as usize)?;
    if fields[0] != "P6" || fields[3] != "255" || w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    Some(SharedPixelBuffer::clone_from_slice(pixels, w, h))
}

/// A picture as a PNG file, not packed: the pixels as they are, in "stored" blocks. Any viewer opens it.
fn png(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    fn crc(d: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in d {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let at = out.len();
        out.extend(name);
        out.extend(data);
        let c = crc(&out[at..]);
        out.extend(c.to_be_bytes());
    }
    // each line with a 0 before it ("no filter")
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for line in rgb.chunks(w as usize * 3) {
        raw.push(0);
        raw.extend(line);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for part in raw.chunks(5000) {
        for &x in part {
            a += u32::from(x);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, part) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        z.extend((part.len() as u16).to_le_bytes());
        z.extend((!(part.len() as u16)).to_le_bytes());
        z.extend(*part);
    }
    z.extend((b << 16 | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut head = w.to_be_bytes().to_vec();
    head.extend(h.to_be_bytes());
    head.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &head);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// the end of a log file, as text: whole lines, at most `most` bytes
/// the first bytes of a growing log
fn head(file: &Path, most: u64) -> String {
    let Ok(f) = std::fs::File::open(file) else { return format!("{} is not there yet.", file.display()) };
    let mut d = vec![];
    let _ = f.take(most).read_to_end(&mut d);
    let end = if (d.len() as u64) < most { d.len() } else { d.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(d.len()) };
    String::from_utf8_lossy(&d[..end]).chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect()
}

/// only the lines with a word; of many, the first or the last 400
fn with(text: String, word: &str, first: bool) -> String {
    let word = word.trim();
    if word.is_empty() {
        return text;
    }
    let lines: Vec<&str> = text.lines().filter(|l| l.contains(word)).collect();
    let part = if first { &lines[..lines.len().min(400)] } else { &lines[lines.len().saturating_sub(400)..] };
    part.iter().map(|l| format!("{l}\n")).collect()
}

fn tail(file: &Path, most: u64) -> String {
    let Ok(mut f) = std::fs::File::open(file) else { return format!("{} is not there yet.", file.display()) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(most);
    let mut d = vec![];
    if f.seek(SeekFrom::Start(from)).is_err() || f.take(most).read_to_end(&mut d).is_err() {
        return String::new();
    }
    let start = if from == 0 { 0 } else { d.iter().position(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0) };
    // the debug port has bytes that are no text; a text box wants none of them
    String::from_utf8_lossy(&d[start..]).chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect()
}

/// The driver display's board, as the window shows it. Pictures are loaded here: on the window's own thread.
fn show_board(ui: &Panel, b: &crate::dim::Board) {
    use crate::dim::Board;
    let picture = |file: &str| if file.is_empty() { None } else { slint::Image::load_from_path(Path::new(file)).ok() };
    let texts = |items: &[crate::dim::Item]| -> slint::ModelRc<SharedString> {
        slint::ModelRc::new(slint::VecModel::from(items.iter().filter(|i| !i.text.is_empty()).map(|i| SharedString::from(i.text.as_str())).collect::<Vec<_>>()))
    };
    ui.set_dim_connected(b.connected);
    let apps: Vec<DimApp> = b
        .apps
        .iter()
        .map(|s| DimApp {
            app: s.app as i32,
            id: s.id as i32,
            title: s.title.as_str().into(),
            rows: slint::ModelRc::new(slint::VecModel::from(
                Board::rows(&s.items)
                    .iter()
                    .map(|r| {
                        let p = picture(&r.picture);
                        DimRow { id: r.id as i32, text: r.text.as_str().into(), selectable: r.selectable != 0, has_picture: p.is_some(), picture: p.unwrap_or_default() }
                    })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();
    // the marked line stays where it is, as far as it still exists
    let app = ui.get_dim_app().clamp(0, (apps.len() as i32 - 1).max(0));
    let rows = apps.get(app as usize).map(|a| slint::Model::row_count(&a.rows)).unwrap_or(0) as i32;
    ui.set_dim_app(app);
    ui.set_dim_row(ui.get_dim_row().clamp(0, (rows - 1).max(0)));
    ui.set_dim_apps(slint::ModelRc::new(slint::VecModel::from(apps)));
    ui.set_dim_sound(texts(&b.sound));
    let cover = b.sound.iter().find_map(|i| picture(&i.picture));
    ui.set_has_dim_cover(cover.is_some());
    ui.set_dim_cover(cover.unwrap_or_default());
    ui.set_dim_turn(texts(&b.turn));
    match b.notes.last() {
        Some(n) => {
            ui.set_dim_note_title(if n.title.is_empty() { format!("Notification {}", n.id) } else { n.title.clone() }.into());
            ui.set_dim_note_lines(texts(&Board::rows(&n.items)));
        }
        None => {
            ui.set_dim_note_title("".into());
            ui.set_dim_note_lines(texts(&[]));
        }
    }
}

/// What the window keeps between its callbacks.
struct State {
    out: PathBuf,
    unit: Option<Child>,
    log: LogWatch,
    text: Arc<Mutex<String>>,
    busy: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    showing: Arc<AtomicBool>,
    /// when the unit was started: logs older than that are the run before's
    started: SystemTime,
    /// the same for the thread that reads the pictures and the driver display's board
    begun: Arc<Mutex<SystemTime>>,
    /// Stop was pressed once already
    stop_asked: bool,
    /// the speed the slider was last set to in this run
    speed: Option<i32>,
    /// how many tools have ended, and how many of them the window has taken note of
    done: Arc<AtomicUsize>,
    noted: usize,
}

fn say(text: &Arc<Mutex<String>>, line: &str) {
    let mut t = text.lock().unwrap();
    t.push_str(line);
    t.push('\n');
    // the last 300 lines are enough for a window
    let lines = t.lines().count();
    if lines > 300 {
        *t = t.lines().skip(lines - 300).map(|l| format!("{l}\n")).collect();
    }
}

fn ihu() -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap_or_else(|_| "ihu".into()));
    c.stdin(Stdio::null());
    // what we start ends with us
    c
}

/// The network for a unit that a tool starts: the modem stand-in, whatever ihu.toml says. A way out is agreed to
/// for one start of the panel's own unit, never for these.
fn closed() -> [String; 2] {
    ["--net".into(), "vcm".into()]
}

/// End the unit we started, and wait for it, but not for ever: asked through the machine's socket first; if that
/// is not there (the child is still preparing) or nothing comes of it, the child `ihu run` gets the signal itself
/// (the machine ends with it), and at last it is killed.
fn end(child: &mut Child, out: &Path) {
    let gone = |child: &mut Child, seconds: u64| {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(seconds) {
            if !matches!(child.try_wait(), Ok(None)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    };
    if qemu::quit(out).is_ok() && gone(child, 8) {
        return;
    }
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    if !gone(child, 5) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Run one of our commands as a process of its own; its output goes to the text box line by line.
/// False if it did not start: another one is still running, or it could not be started.
fn tool(ui: &Panel, state: &Rc<RefCell<State>>, title: &str, args: &[String]) -> bool {
    let mut c = ihu();
    c.args(args);
    job(ui, state, title, c)
}

/// the same for any program
fn job(ui: &Panel, state: &Rc<RefCell<State>>, title: &str, mut program: Command) -> bool {
    let (text, busy, done) = { (state.borrow().text.clone(), state.borrow().busy.clone(), state.borrow().done.clone()) };
    if busy.swap(true, Ordering::SeqCst) {
        return false;
    }
    // the buttons are off from the click on, not from the next turn of the timer
    ui.set_busy(true);
    // its output is what to look at now
    ui.set_log_index(0);
    ui.set_tab(5);
    say(&text, &format!("--- {title} ---"));
    let child = program.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn_ours();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            say(&text, &format!("could not start: {e}"));
            busy.store(false, Ordering::SeqCst);
            ui.set_busy(false);
            return false;
        }
    };
    let (out, errs) = (child.stdout.take(), child.stderr.take());
    let t2 = text.clone();
    std::thread::spawn(move || {
        if let Some(e) = errs {
            for l in BufReader::new(e).lines().map_while(Result::ok) {
                say(&t2, &l);
            }
        }
    });
    std::thread::spawn(move || {
        if let Some(o) = out {
            for l in BufReader::new(o).lines().map_while(Result::ok) {
                say(&text, &l);
            }
        }
        let code = child.wait().ok().and_then(|s| s.code());
        say(&text, &match code {
            Some(0) => "--- done ---".to_string(),
            Some(c) => format!("--- ended with {c} ---"),
            None => "--- ended ---".to_string(),
        });
        // counted, so that the window sees also a tool that began and ended between two turns of its timer
        done.fetch_add(1, Ordering::SeqCst);
        busy.store(false, Ordering::SeqCst);
    });
    true
}

/// where the driver display's own asset libraries are (ihu-dim draws from them; made by `ihu-dim import`)
fn dim_folder() -> PathBuf {
    std::env::var_os("IHU_DIM_ASSETS").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| conf::root().join("dim/assets"))
}

fn dim_assets() -> bool {
    dim_folder().join("swp5.lib").exists()
}

/// when they were made; None: there are none
fn dim_made() -> Option<SystemTime> {
    std::fs::metadata(dim_folder().join("swp5.lib")).and_then(|m| m.modified()).ok()
}

/// the paths in the field for the display's files: one, or several with `sys::AND` between them
fn paths(field: &str) -> Vec<String> {
    field.split(crate::sys::AND.trim()).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string).collect()
}

/// the window's size for the view it shows: the compact one is the unit's screen with a head and the speed
fn fit(ui: &Panel) {
    let (w, h) = if ui.get_compact() { (432.0, 806.0) } else { (1240.0, 820.0) };
    ui.window().set_size(slint::LogicalSize::new(w, h));
}

pub fn run(set: Settings, compact: bool) -> Res<()> {
    let ui = Panel::new().map_err(|e| e.to_string())?;
    ui.set_compact(compact);
    fit(&ui);
    {
        let weak = ui.as_weak();
        ui.on_compact_changed(move || {
            if let Some(ui) = weak.upgrade() {
                fit(&ui);
            }
        });
    }
    fill(&ui, &set);
    let state = Rc::new(RefCell::new(State {
        out: conf::root().join("out"),
        unit: None,
        log: LogWatch::default(),
        text: Arc::new(Mutex::new(String::new())),
        busy: Arc::new(AtomicBool::new(false)),
        running: Arc::new(AtomicBool::new(false)),
        showing: Arc::new(AtomicBool::new(false)),
        started: SystemTime::now(),
        begun: Arc::new(Mutex::new(SystemTime::now())),
        stop_asked: false,
        speed: None,
        done: Arc::new(AtomicUsize::new(0)),
        noted: 0,
    }));

    // a change: check it, and write it down if it can be used
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_changed(move || {
            let Some(ui) = weak.upgrade() else { return };
            let written = collect(&ui).and_then(|s| {
                let (s, problem) = to_write(s, ui.get_open_agreed());
                s.save().map(|_| problem)
            });
            match written {
                Ok(problem) => {
                    ui.set_problem(problem.into());
                    // the way out for apps is no matter of the next start: the running units take it at once
                    let on = match ui.get_network_index() {
                        4 => Some(crate::gate::names(&ui.get_allow())),
                        0 => None,
                        _ => return,
                    };
                    let now = on.as_ref().map_or("off".to_string(), |a| format!("on {}", a.join(" ")));
                    for o in [state.borrow().out.clone(), conf::root().join("out/try")] {
                        let is = std::fs::read_to_string(crate::gate::state_file(&o));
                        if is.is_ok_and(|s| s.trim() != now) && qemu::alive(&o).is_some() {
                            let _ = crate::gate::wish(&o, on.as_deref());
                        }
                    }
                }
                Err(e) => ui.set_problem(e.into()),
            }
        });
    }

    // the names apps may reach: one more, or one less
    {
        let weak = ui.as_weak();
        ui.on_allow_name(move |text| {
            let Some(ui) = weak.upgrade() else { return };
            match crate::gate::host(&text) {
                Ok(n) => {
                    let mut list = crate::gate::names(&ui.get_allow());
                    if !crate::gate::allowed(&list, &n) {
                        list.push(n);
                    }
                    ui.set_allow(list.join(" ").into());
                    ui.set_allow_new("".into());
                    ui.set_allow_problem("".into());
                    names(&ui);
                    ui.set_asked(slint::ModelRc::default());
                    ui.invoke_changed();
                }
                Err(e) => ui.set_allow_problem(e.into()),
            }
        });
        let weak = ui.as_weak();
        ui.on_drop_name(move |name| {
            let Some(ui) = weak.upgrade() else { return };
            let list: Vec<String> = crate::gate::names(&ui.get_allow()).into_iter().filter(|n| *n != name.as_str()).collect();
            ui.set_allow(list.join(" ").into());
            names(&ui);
            ui.invoke_changed();
        });
    }

    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_start_unit(move || {
            let Some(ui) = weak.upgrade() else { return };
            // nothing is written, and nothing started, with a way out that is not agreed to
            let set = match collect(&ui) {
                Ok(s) if s.goes_out() && !ui.get_open_agreed() => return ui.set_problem(to_write(s, false).1.into()),
                Ok(s) => s,
                Err(e) => return ui.set_problem(e.into()),
            };
            if let Err(e) = set.save() {
                return ui.set_problem(e.into());
            }
            let mut st = state.borrow_mut();
            if st.unit.is_some() {
                return;
            }
            let text = st.text.clone();
            // The panel's car starts standing, as its slider says: a speed in ihu.toml is for `ihu run`.
            // Taken a moment early, so that nothing this run writes is older than its start.
            let started = SystemTime::now() - Duration::from_millis(10);
            match ihu().args(["run", "--speed", "0"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn_ours() {
                Ok(mut child) => {
                    for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>)].into_iter().flatten() {
                        let t = text.clone();
                        std::thread::spawn(move || {
                            for l in BufReader::new(pipe).lines().map_while(Result::ok) {
                                say(&t, &l);
                            }
                        });
                    }
                    say(&text, "--- the unit starts ---");
                    st.unit = Some(child);
                    st.log = LogWatch::default();
                    st.started = started;
                    *st.begun.lock().unwrap() = started;
                    st.stop_asked = false;
                    st.speed = None;
                    st.running.store(true, Ordering::SeqCst);
                    st.showing.store(!set.window, Ordering::SeqCst);
                    ui.set_running(true);
                    ui.set_speed(0.0);
                    // the car is as the stand-in starts it: day, doors shut, mode 4
                    ui.set_car_night(false);
                    ui.set_car_doors(false);
                    ui.set_car_mode(4);
                    ui.set_car_dim(15.0);
                    ui.set_has_screen(false);
                    ui.set_has_dim(false);
                    ui.set_speed_now(0.0);
                    show_board(&ui, &crate::dim::Board::default());
                    ui.set_problem("".into());
                    ui.set_open_agreed(false);
                }
                // not a problem of the settings: that would keep Start off until one of them is changed
                Err(e) => {
                    say(&text, &format!("could not start: {e}"));
                    ui.set_status("Stopped".into());
                    ui.set_detail(format!("could not start: {e}").into());
                }
            }
        });
    }

    {
        let state = state.clone();
        ui.on_stop_unit(move || {
            let mut st = state.borrow_mut();
            let Some(pid) = st.unit.as_ref().map(|c| c.id()) else { return };
            // Through the machine's socket, so that it writes its counts. If it is not there yet (the child
            // `ihu run` is still preparing), or on a second press, the child gets the signal itself: the
            // machine ends with it. The timer sees the end; nothing waits here.
            if st.stop_asked || qemu::quit(&st.out).is_err() {
                unsafe { libc::kill(pid as i32, libc::SIGTERM) };
            }
            st.stop_asked = true;
        });
    }

    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_tool(move |name| {
            let Some(ui) = weak.upgrade() else { return };
            let root = conf::root();
            let mut args: Vec<String> = match name.as_str() {
                "doctor" => vec!["doctor".into()],
                // units of their own, each in its own folder, so they run beside the one of the panel
                "check" => vec!["check".into(), "-o".into(), root.join("out/check").to_string_lossy().into()],
                "wifi" => vec!["wifi".into()],
                "bench" => vec!["bench".into()],
                "tone" => vec!["tone".into()],
                "limits" => vec!["limits".into()],
                "off" => vec!["off".into(), "-o".into(), state.borrow().out.to_string_lossy().into()],
                "console-install" => vec!["console".into(), "install".into()],
                "console-open" => vec!["console".into(), "open".into(), "-o".into(), state.borrow().out.to_string_lossy().into()],
                _ => return,
            };
            if !name.starts_with("console") && name != "doctor" && name != "off" {
                args.extend(closed());
            }
            tool(&ui, &state, &name, &args);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_put(move || {
            let Some(ui) = weak.upgrade() else { return };
            tool(&ui, &state, "install an app on the hard disk", &["install".into(), ui.get_package().trim().to_string()]);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_try_app(move || {
            let Some(ui) = weak.upgrade() else { return };
            // A unit of its own, in a window of its own: it runs beside the panel's. The way out for apps is meant for
            // it too; the open internet never is.
            let [net, mut vcm] = closed();
            if ui.get_network_index() == 4 {
                vcm = "filtered".into();
            }
            tool(&ui, &state, "try an app", &["try".into(), ui.get_package().trim().to_string(), "600".into(), "--window".into(), net, vcm]);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_remove_app(move || {
            let Some(ui) = weak.upgrade() else { return };
            // the name stays in its box if nothing was removed because another tool was still running
            // a line of the list is "0xB6  Name": the id names the app
            let which = ui.get_remove_which().split_whitespace().next().unwrap_or_default().to_string();
            if tool(&ui, &state, "remove an app", &["remove".into(), which]) {
                ui.set_remove_which("".into());
            }
        });
    }
    {
        // a chooser of the desktop's own, in a thread of its own: the panel goes on meanwhile
        let weak = ui.as_weak();
        ui.on_browse(move |what| {
            let (what, weak) = (what.to_string(), weak.clone());
            std::thread::spawn(move || {
                let folder = matches!(what.as_str(), "dump-folder" | "keep" | "package" | "usb" | "dim-files-folder");
                let title = match what.as_str() {
                    "dim-files" | "dim-files-folder" => "The driver display's update files: .vbf files or one .zip",
                    "dump" | "dump-folder" => "The eMMC dump to import",
                    "route" => "A route: a GPX track or a list of positions",
                    "disk" => "A hard disk file",
                    "keep" => "The folder for what the unit writes",
                    "package" | "package-zip" => "The app to sideload",
                    _ => "What the USB stick holds",
                };
                let chosen = if what == "dim-files" { crate::sys::choose_files(title) } else { crate::sys::choose(folder, title) };
                let _ = weak.upgrade_in_event_loop(move |ui| match chosen {
                    Ok(None) => {}
                    Err(e) => ui.set_problem(e.into()),
                    Ok(Some(path)) => {
                        let path = SharedString::from(path);
                        match what.as_str() {
                            "dump" | "dump-folder" => ui.set_dump(path),
                            "dim-files" | "dim-files-folder" => ui.set_dim_files(path),
                            "route" => ui.set_route(path),
                            "disk" => ui.set_disk(path),
                            "keep" => ui.set_keep(path),
                            "package" | "package-zip" => ui.set_package(path),
                            _ => ui.set_usb_what(path),
                        }
                        // the settings among them are written as if typed
                        if matches!(what.as_str(), "route" | "disk" | "keep") {
                            ui.invoke_changed();
                        }
                    }
                });
            });
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_new_disk(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut args = vec!["disk".to_string(), "new".to_string()];
            if !ui.get_disk().trim().is_empty() {
                args.push(ui.get_disk().trim().to_string());
            }
            tool(&ui, &state, "a new hard disk", &args);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_import_dump(move || {
            let Some(ui) = weak.upgrade() else { return };
            tool(&ui, &state, "import a dump", &["import".into(), ui.get_dump().trim().to_string(), "--name".into(), ui.get_dump_name().trim().to_string()]);
        });
    }
    {
        // The display's own files are ihu-dim's to read: the panel only hands them over. When it is done, the timer
        // below sees the libraries and the display's view takes them.
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_import_dim(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut c = Command::new(conf::root().join("ihu-dim"));
            c.stdin(Stdio::null()).current_dir(conf::root()).arg("import").args(paths(&ui.get_dim_files())).arg("--to").arg(dim_folder());
            job(&ui, &state, "import the driver display's files", c);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_run_command(move || {
            let Some(ui) = weak.upgrade() else { return };
            let command = ui.get_command().trim().to_string();
            // the console of the running unit, if it is open there: an answer in a second or two
            let (out, text, live) = { let st = state.borrow(); (st.out.clone(), st.text.clone(), st.unit.is_some()) };
            if live && crate::console::state(&out).0 {
                ui.set_log_index(4);
                std::thread::spawn(move || {
                    if let Err(e) = crate::console::run(&out, &command, 70) {
                        say(&text, &format!("console: {e}"));
                    }
                });
                return;
            }
            // the flag first: what follows a command of the unit's is the command's
            let [net, vcm] = closed();
            tool(&ui, &state, &format!("in the unit: {command}"), &[net, vcm, "cmd".into(), command]);
        });
    }

    // the car's speed, while the unit runs
    {
        let state = state.clone();
        ui.on_speed_changed(move |kmh| {
            let mut st = state.borrow_mut();
            if st.unit.is_some() {
                // kept: the child removes a speed file it finds at its start, and the timer then writes this again
                st.speed = Some(kmh);
                let _ = std::fs::write(crate::drive::speed_file(&st.out), format!("{kmh}\n"));
            }
        });
    }

    // what the car tells the unit: the same words as `ihu car`
    {
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        let state = state.clone();
        ui.on_car(move |words| {
            if state.borrow().unit.is_none() {
                return;
            }
            let words: Vec<String> = words.split_whitespace().map(str::to_string).collect();
            let sent = crate::car::messages(&words).and_then(|ms| ms.iter().map(|m| crate::car::say(&out, m)).collect::<Result<Vec<_>, _>>());
            match sent {
                Ok(lines) => say(&text, &format!("car {}: sent {}", words.join(" "), lines.join(", "))),
                Err(e) => say(&text, &format!("car: {e}")),
            }
        });
    }
    // the steering wheel's keys: a choice, and the display's request for the screens
    {
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        ui.on_dim_pick(move |id, app, item, action| {
            let m = crate::dim::pick(id.clamp(0, 0xffff) as u16, app.clamp(0, 255) as u8, item.clamp(0, 255) as u8, action.clamp(0, 255) as u8);
            match crate::dim::ask(&out, &m) {
                Ok(()) => say(&text, &format!("steering wheel: item {item} of app {app} chosen (screen {id}); what the unit sends next is in the log \"Driver display\"")),
                Err(e) => say(&text, &format!("steering wheel: {e}")),
            }
        });
        // The driver display as its own program draws it (./ihu-dim, a program of its own): a window beside the
        // panel, on this unit's run folder. It ends with its window; a second press while one is open does nothing.
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        let window: std::cell::RefCell<Option<Child>> = std::cell::RefCell::new(None);
        ui.on_dim_window(move |map| {
            let mut w = window.borrow_mut();
            if w.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
                return say(&text, "driver display: its window is open already");
            }
            if !dim_assets() {
                return say(&text, "driver display: no display files for its own look. Import a driver display's update files: the tab Unit, \"Driver display\"");
            }
            let mut c = std::process::Command::new(conf::root().join("ihu-dim"));
            c.arg("window").arg("--board").arg("live").arg("-o").arg(&out);
            if map {
                c.arg("--map").arg("live").arg("--background").arg("2");
            }
            match c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn_ours() {
                Ok(child) => {
                    *w = Some(child);
                    say(&text, "driver display: a window with its own look (M opens the app menu, arrows and Enter choose); the first start builds it");
                }
                Err(e) => say(&text, &format!("driver display: ./ihu-dim did not start: {e}")),
            }
        });
        // The head-up display's picture, which the driver display draws: the same program, its second screen
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        let window: std::cell::RefCell<Option<Child>> = std::cell::RefCell::new(None);
        ui.on_hud_window(move |layout, mirror| {
            let mut w = window.borrow_mut();
            if w.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
                return say(&text, "head-up display: its window is open already");
            }
            if !dim_assets() {
                return say(&text, "head-up display: no display files. Import a driver display's update files: the tab Unit, \"Driver display\"");
            }
            let mut c = std::process::Command::new(conf::root().join("ihu-dim"));
            c.arg("window").arg("--hud").arg(layout.to_string()).arg("--board").arg("live").arg("-o").arg(&out);
            if mirror {
                c.arg("--hud-mirror");
            }
            match c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn_ours() {
                Ok(child) => {
                    *w = Some(child);
                    say(&text, "head-up display: a window with what the driver display would draw for it: the car's speed, and a turn or a call when the unit sends one");
                }
                Err(e) => say(&text, &format!("head-up display: ./ihu-dim did not start: {e}")),
            }
        });
        // The display's real look inside the panel: ihu-dim without a window writes its pictures into the run
        // folder (dim-look.ppm), the loop below shows them, and the keys go to it as words. It is a program of its
        // own on purpose: the panel holds no code and no asset of the display. No display files: the plain view.
        // A changed car configuration needs the unit's own one, which is learned from a running unit, once
        {
            let (out, text, weak) = (state.borrow().out.clone(), state.borrow().text.clone(), ui.as_weak());
            ui.on_car_config_wanted(move || {
                let Some(ui) = weak.upgrade() else { return };
                let name = crate::unit::list().get(ui.get_unit_index().max(0) as usize).cloned().unwrap_or_default();
                let Ok(unit) = crate::unit::open(&name) else { return };
                if crate::carconf::kept(&unit).is_ok() {
                    return say(&text, "car configuration: the change counts from the next start of the unit");
                }
                // without the unit's own block a start with the change would fail: the switch goes back
                let back = |ui: &Panel| {
                    ui.set_car_config("".into());
                    ui.invoke_changed();
                };
                if crate::qemu::alive(&out).is_none() {
                    back(&ui);
                    return say(&text, "car configuration: the unit's own one is not known yet, so this is off again. Start the unit as it is, wait for its home screen, and switch it on then (or: ./ihu carconfig read)");
                }
                let (out, text, weak) = (out.clone(), text.clone(), weak.clone());
                std::thread::spawn(move || match crate::carconf::read(&out, &unit) {
                    Ok(_) => say(&text, "car configuration: learned from the running unit; the change counts from the next start"),
                    Err(e) => {
                        say(&text, &format!("car configuration: {e}. The switch is off again"));
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.set_car_config("".into());
                                ui.invoke_changed();
                            }
                        });
                    }
                });
            });
        }
        // The head-up display's picture inside the panel, the same way: hud-look.ppm
        {
            let hud: RefCell<Option<Child>> = RefCell::new(None);
            let (out, text, weak) = (state.borrow().out.clone(), state.borrow().text.clone(), ui.as_weak());
            ui.on_hud_look_wanted(move |wanted, layout, mirror| {
                let mut l = hud.borrow_mut();
                if let Some(mut c) = l.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                let file = out.join("hud-look.ppm");
                let _ = std::fs::remove_file(&file);
                if let Some(ui) = weak.upgrade() {
                    ui.set_has_hud_look(false);
                }
                if !wanted || !dim_assets() {
                    return;
                }
                let mut c = std::process::Command::new(conf::root().join("ihu-dim"));
                c.arg("frames").arg(&file).arg("--hud").arg(layout.to_string()).arg("--board").arg("live").arg("-o").arg(&out);
                if mirror {
                    c.arg("--hud-mirror");
                }
                // its input stays open and unused: the program ends when it closes
                match c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn_ours() {
                    Ok(child) => *l = Some(child),
                    Err(e) => say(&text, &format!("head-up display: ./ihu-dim did not start: {e}")),
                }
            });
        }
        let look: Rc<RefCell<Option<Child>>> = Rc::new(RefCell::new(None));
        {
            let (out, text, look, weak) = (state.borrow().out.clone(), state.borrow().text.clone(), look.clone(), ui.as_weak());
            ui.on_dim_look_wanted(move |wanted, map| {
                let mut l = look.borrow_mut();
                if let Some(mut c) = l.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                let file = out.join("dim-look.ppm");
                let _ = std::fs::remove_file(&file);
                if let Some(ui) = weak.upgrade() {
                    ui.set_has_dim_look(false);
                }
                if !wanted || !dim_assets() {
                    return;
                }
                let mut c = std::process::Command::new(conf::root().join("ihu-dim"));
                c.arg("frames").arg(&file).arg("--board").arg("live").arg("-o").arg(&out);
                if map {
                    c.arg("--map").arg("live").arg("--background").arg("2");
                }
                match c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn_ours() {
                    Ok(child) => *l = Some(child),
                    Err(e) => say(&text, &format!("driver display: ./ihu-dim did not start: {e}")),
                }
            });
        }
        {
            let look = look.clone();
            ui.on_dim_key(move |key| {
                use std::io::Write;
                if let Some(stdin) = look.borrow_mut().as_mut().and_then(|c| c.stdin.as_mut()) {
                    let _ = writeln!(stdin, "{key}");
                }
            });
        }
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        ui.on_dim_again(move || {
            if let Err(e) = crate::dim::ask(&out, &crate::dim::again()) {
                say(&text, &format!("driver display: {e}"));
            }
        });
    }
    // the USB stick: in, out, and its files back
    {
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        let weak = ui.as_weak();
        ui.on_usb(move |what| {
            let Some(ui) = weak.upgrade() else { return };
            let (out, text, weak, what) = (out.clone(), text.clone(), weak.clone(), what.to_string());
            let given = ui.get_usb_what().trim().to_string();
            ui.set_usb_busy(true);
            std::thread::spawn(move || {
                let given = if given.is_empty() { crate::usb::image(&out) } else { conf::root().join(given) };
                let done = match what.as_str() {
                    "in" => crate::usb::plug(&out, &given),
                    "out" => crate::usb::unplug(&out),
                    _ => crate::usb::save(&out, &out.join("usb-files")),
                };
                // what is true now, whatever the answer was: a refused stick may still be in
                let is_in = out.join("monitor.sock").exists() && crate::usb::is_in(&out).unwrap_or(false);
                say(&text, &match done {
                    Ok(t) => t,
                    Err(e) => format!("USB stick: {e}"),
                });
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_usb_in(is_in);
                    ui.set_usb_busy(false);
                });
            });
        });
    }
    // both pictures as they are now, as PNG files in shots/
    {
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        let weak = ui.as_weak();
        ui.on_save_pictures(move || {
            let (out, text, weak) = (out.clone(), text.clone(), weak.clone());
            std::thread::spawn(move || {
                let folder = conf::root().join("shots");
                let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                // this PC's time of day in the name, as the unit's clock shows it
                let t = {
                    let (secs, mut tm) = (t as libc::time_t, unsafe { std::mem::zeroed::<libc::tm>() });
                    unsafe { libc::localtime_r(&secs, &mut tm) };
                    t as i64 + tm.tm_gmtoff
                };
                let (y, mo, day, h, m, s) = crate::vcm::civil(t.max(0) as u64);
                let tmp = out.join("save.ppm");
                let mut done = vec![];
                if std::fs::create_dir_all(&folder).is_ok() {
                    let shot = qemu::shot(&out, &tmp).ok().and_then(|_| std::fs::read(&tmp).ok());
                    for (name, d) in [("unit", shot), ("driver-display", std::fs::read(out.join("dim.ppm")).ok())] {
                        let Some(p) = d.as_deref().and_then(ppm) else { continue };
                        let file = folder.join(format!("{name}-{y:04}{mo:02}{day:02}-{h:02}{m:02}{s:02}.png"));
                        if std::fs::write(&file, png(p.width(), p.height(), p.as_bytes())).is_ok() {
                            done.push(file.display().to_string());
                        }
                    }
                }
                let _ = std::fs::remove_file(&tmp);
                let note = if done.is_empty() { "Screenshot: nothing could be saved".to_string() } else { format!("Saved: {}", done.join(", ")) };
                say(&text, &note);
                let _ = weak.upgrade_in_event_loop(move |ui| ui.set_shot_note(note.into()));
            });
        });
    }

    // a finger on the picture: a tap, or a drag if it moved
    {
        // One thread sends them, one after the other: a touch takes a third of a second, and two at once would
        // mix their presses and releases into something else (two quick taps read as a drag).
        let (out, text) = { (state.borrow().out.clone(), state.borrow().text.clone()) };
        // The mouse on the picture goes to the unit as it moves; the buttons below it send whole touches.
        let (send, touches) = std::sync::mpsc::channel::<Touch>();
        std::thread::spawn(move || {
            let mut down: Option<Finger> = None;
            let mut next = None;
            while let Some(t) = next.take().or_else(|| touches.recv().ok()) {
                let done = match t {
                    Touch::Whole(a) => down.take().map_or(Ok(()), |f| f.lift()).and_then(|_| qemu::touch(&out, &a)),
                    Touch::Down(x, y) => down.take().map_or(Ok(()), |f| f.lift()).and_then(|_| Finger::put(&out, x, y)).map(|f| down = Some(f)),
                    Touch::Move(mut x, mut y) => {
                        // only the newest place counts
                        loop {
                            match touches.try_recv() {
                                Ok(Touch::Move(a, b)) => (x, y) = (a, b),
                                Ok(other) => break next = Some(other),
                                Err(_) => break,
                            }
                        }
                        down.as_mut().map_or(Ok(()), |f| f.to(x, y))
                    }
                    Touch::Up => down.take().map_or(Ok(()), |f| f.lift()),
                };
                if let Err(e) = done {
                    down = None;
                    say(&text, &format!("touch: {e}"));
                }
            }
        });
        let live = send.clone();
        ui.on_finger(move |what, x, y| {
            let (x, y) = (x.clamp(0, 767), y.clamp(0, 1023));
            let _ = live.send(match what {
                1 => Touch::Down(x, y),
                0 => Touch::Move(x, y),
                _ => Touch::Up,
            });
        });
        ui.on_touch(move |x0, y0, x1, y1| {
            let clamp = |v: i32, max: i32| v.clamp(0, max);
            let (x0, y0, x1, y1) = (clamp(x0, 767), clamp(y0, 1023), clamp(x1, 767), clamp(y1, 1023));
            let moved = (x1 - x0).abs() + (y1 - y0).abs() > 24;
            let _ = send.send(Touch::Whole(if moved { vec![x0, y0, x1, y1] } else { vec![x0, y0] }));
        });
    }

    // the unit's screen, as fast as the machine paints it, while it runs without a window of its own
    let live = Arc::new(AtomicBool::new(false));
    {
        let weak = ui.as_weak();
        let (running, showing, out, live) = { (state.borrow().running.clone(), state.borrow().showing.clone(), state.borrow().out.clone(), live.clone()) };
        // a picture the window has not taken yet: no second one is sent after it
        let waiting = Arc::new(AtomicBool::new(false));
        std::thread::spawn(move || {
            let mut screen: Option<Screen> = None;
            let mut asked = Instant::now();
            loop {
                if !running.load(Ordering::SeqCst) || !showing.load(Ordering::SeqCst) {
                    screen = None;
                    live.store(false, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
                if screen.is_none() || asked.elapsed() > Duration::from_millis(250) {
                    asked = Instant::now();
                    if !screen.as_ref().is_some_and(|s| s.current()) {
                        screen = Screen::open(&out);
                    }
                    live.store(screen.is_some(), Ordering::SeqCst);
                    if let Some(s) = &screen {
                        s.ask();
                    } else {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                }
                if let (Some(s), false) = (&mut screen, waiting.load(Ordering::SeqCst)) {
                    // the 3 MB for a picture only when there is one to take: this loop turns 200 times a second
                    let mut picture = if s.changed() { SharedPixelBuffer::<Rgba8Pixel>::new(s.w, s.h) } else { SharedPixelBuffer::<Rgba8Pixel>::new(0, 0) };
                    if picture.width() > 0 && s.take(picture.make_mut_bytes()) {
                        waiting.store(true, Ordering::SeqCst);
                        let (weak, taken) = (weak.clone(), waiting.clone());
                        let sent = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                if ui.get_running() {
                                    ui.set_screen(slint::Image::from_rgba8_premultiplied(picture));
                                    ui.set_has_screen(true);
                                }
                            }
                            taken.store(false, Ordering::SeqCst);
                        });
                        if sent.is_err() {
                            return; // the window is gone
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
    }

    // what else the machine and the stand-ins leave in files; and the screen once a second, by QEMU's monitor, from
    // a machine built before it painted for us
    {
        let weak = ui.as_weak();
        let mut shot = Instant::now();
        let (running, showing, out) = { (state.borrow().running.clone(), state.borrow().showing.clone(), state.borrow().out.clone()) };
        let mut dim_seen = None;
        let mut look_seen = None;
        let mut hud_seen = None;
        let (mut board_seen, mut speed_seen) = (None, -1.0f32);
        let started = state.borrow().begun.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(100));
            if !running.load(Ordering::SeqCst) {
                (board_seen, speed_seen) = (None, -1.0);
                continue;
            }
            // what the unit told the driver display's stand-in: a file of this run that has changed
            let file = out.join("dim.state");
            let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok().filter(|t| *t >= *started.lock().unwrap());
            if at.is_some() && at != board_seen {
                if let Ok(t) = std::fs::read_to_string(&file) {
                    board_seen = at;
                    let board = crate::dim::Board::parse(&t);
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            if ui.get_running() {
                                show_board(&ui, &board);
                            }
                        }
                    });
                }
            }
            // the car's speed as it is now (1/256 m/s in the file the machine reads too)
            let kmh = std::fs::read_to_string(crate::drive::now_file(&out)).ok().and_then(|t| t.trim().parse::<f32>().ok()).map(|raw| raw / 256.0 * 3.6).unwrap_or(0.0);
            if (kmh - speed_seen).abs() >= 0.5 || (kmh == 0.0) != (speed_seen == 0.0) {
                speed_seen = kmh;
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        if ui.get_running() {
                            ui.set_speed_now(kmh);
                        }
                    }
                });
            }
            // the driver display's picture: the machine keeps it in a file, with or without a window
            let dim = std::fs::metadata(out.join("dim.ppm")).and_then(|m| m.modified()).ok();
            if dim.is_some() && dim != dim_seen {
                if let Some(picture) = std::fs::read(out.join("dim.ppm")).ok().and_then(|d| ppm(&d)) {
                    dim_seen = dim;
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            if ui.get_running() {
                                ui.set_dim(slint::Image::from_rgb8(picture));
                                ui.set_has_dim(true);
                            }
                        }
                    });
                }
            }
            // the display's real look, when ihu-dim draws it for us
            let look = std::fs::metadata(out.join("dim-look.ppm")).and_then(|m| m.modified()).ok();
            if look.is_some() && look != look_seen {
                if let Some(picture) = std::fs::read(out.join("dim-look.ppm")).ok().and_then(|d| ppm(&d)) {
                    look_seen = look;
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            if ui.get_running() && ui.get_dim_open() {
                                ui.set_dim_look(slint::Image::from_rgb8(picture));
                                ui.set_has_dim_look(true);
                            }
                        }
                    });
                }
            }
            let hud = std::fs::metadata(out.join("hud-look.ppm")).and_then(|m| m.modified()).ok();
            if hud.is_some() && hud != hud_seen {
                if let Some(picture) = std::fs::read(out.join("hud-look.ppm")).ok().and_then(|d| ppm(&d)) {
                    hud_seen = hud;
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            if ui.get_hud_wanted() {
                                ui.set_hud_look(slint::Image::from_rgb8(picture));
                                ui.set_has_hud_look(true);
                            }
                        }
                    });
                }
            }
            if !showing.load(Ordering::SeqCst) || live.load(Ordering::SeqCst) || shot.elapsed() < Duration::from_millis(800) {
                continue;
            }
            shot = Instant::now();
            let file = out.join("panel.ppm");
            let _ = std::fs::remove_file(&file);
            if qemu::monitor(&out, &format!("screendump {}", file.display()), 0.3).is_err() {
                continue;
            }
            let Some(picture) = std::fs::read(&file).ok().and_then(|d| ppm(&d)) else { continue };
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    if ui.get_running() {
                        ui.set_screen(slint::Image::from_rgb8(picture));
                        ui.set_has_screen(true);
                    }
                }
            });
        });
    }

    // once a second: is the unit still there, how is it, and what have the tools written
    let timer = Timer::default();
    let mut dim_were = dim_made();
    let opened = SystemTime::now();
    ui.set_has_dim_files(dim_were.is_some());
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        timer.start(TimerMode::Repeated, Duration::from_millis(1000), move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut again = false;
            let mut st = state.borrow_mut();
            let ended = match st.unit.as_mut().map(|c| c.try_wait()) {
                Some(Ok(Some(status))) => Some(status.code()),
                Some(Err(_)) => Some(None),
                _ => None,
            };
            if st.unit.is_some() {
                // not the log of the run before, which lies there until the machine begins its own
                let log = st.out.join("ser0.txt");
                if since(&log, st.started) {
                    st.log.read(&log);
                }
                // a speed set before the child was through its start: the child removed the file
                let file = crate::drive::speed_file(&st.out);
                if let (Some(kmh), false) = (st.speed, file.exists()) {
                    let _ = std::fs::write(&file, format!("{kmh}\n"));
                }
            }
            let st = &mut *st;
            let l = &st.log;
            let faults = if l.exceptions + l.watchdog == 0 { "no faults".to_string() } else { format!("{} exceptions, {} watchdog errors", l.exceptions, l.watchdog) };
            let clock = l.unit_ms.map(|ms| format!("{}:{:02}", ms / 60000, ms / 1000 % 60));
            if let Some(code) = ended {
                st.unit = None;
                st.running.store(false, Ordering::SeqCst);
                ui.set_running(false);
                ui.set_usb_in(false);
                ui.set_has_screen(false);
                ui.set_has_dim(false);
                ui.set_speed_now(0.0);
                show_board(&ui, &crate::dim::Board::default());
                ui.set_status(if l.started { "Stopped" } else { "Stopped before its start was complete" }.into());
                ui.set_detail(format!("last run: {}{}{}", clock.map(|c| format!("{c} by its own clock, ")).unwrap_or_default(), faults, if code == Some(2) { "; it could not start, see below" } else { "" }).into());
                ui.set_health(0);
            } else if st.unit.is_some() {
                ui.set_status(if l.started { "Running" } else { "Starting…" }.into());
                let modem = Some(st.out.join("vcm.txt")).filter(|f| since(f, st.started)).and_then(|_| modem_state(&st.out)).map(|m| format!(", {m}")).unwrap_or_default();
                ui.set_detail(format!("{}{faults}{modem}", clock.map(|c| format!("{c} by its own clock, ")).unwrap_or_default()).into());
                ui.set_health(if l.exceptions + l.watchdog > 0 { 2 } else if l.started { 1 } else { 0 });
            }
            // a tool has ended, however short it was: the dumps and the apps may be others now
            let done = st.done.load(Ordering::SeqCst);
            if done != st.noted {
                st.noted = done;
                lists(&ui, &Settings::load().map(|s| s.unit).unwrap_or_default());
                // other display files: the view that is open is drawn anew, from them
                let made = dim_made();
                if made != dim_were {
                    dim_were = made;
                    ui.set_has_dim_files(made.is_some());
                    if ui.get_look_wanted() {
                        again = true;
                    }
                }
            }
            ui.set_busy(st.busy.load(Ordering::SeqCst));
            // what the units asked for and did not get, and how the way out is in the panel's unit
            let list = refused(&[st.out.clone(), conf::root().join("out/try")], opened, &ui.get_allow());
            if ui.get_asked().iter().ne(list.iter().cloned()) {
                ui.set_asked(slint::ModelRc::new(slint::VecModel::from(list)));
            }
            let way = if st.unit.is_some() { std::fs::read_to_string(crate::gate::state_file(&st.out)).unwrap_or_default() } else { String::new() };
            ui.set_way_out(if way.starts_with("on") { 1 } else { 0 });
            ui.set_way_problem(way.trim().strip_prefix("off: ").unwrap_or_default().into());
            ui.set_console_on(st.unit.is_some() && crate::console::state(&st.out).0);
            let text = match ui.get_log_index() {
                1 => tail(&st.out.join("dim.txt"), 24 << 10),
                2 => tail(&st.out.join("vcm.txt"), 24 << 10),
                3 => with(tail(&st.out.join("ser0.txt"), if ui.get_log_word().is_empty() { 24 << 10 } else { 4 << 20 }), &ui.get_log_word(), false),
                4 => tail(&st.out.join("console.txt"), 24 << 10),
                5 => with(head(&st.out.join("ser0.txt"), if ui.get_log_word().is_empty() { 48 << 10 } else { 4 << 20 }), &ui.get_log_word(), true),
                _ => st.text.lock().unwrap().clone(),
            };
            if ui.get_output() != text.as_str() {
                ui.set_output(text.into());
            }
            if again {
                ui.invoke_dim_look_wanted(true, ui.get_dim_window_map());
            }
        });
    }

    let result = ui.run().map_err(|e| e.to_string());
    // closing the window ends the unit it started
    let mut st = state.borrow_mut();
    if let Some(mut child) = st.unit.take() {
        end(&mut child, &st.out);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_read_as_it_grows() {
        let f = std::env::temp_dir().join(format!("ihu-log-test-{}", std::process::id()));
        std::fs::write(&f, b"a\n#[HMI:0000012345] x\nException 'Data Ab").unwrap();
        let mut w = LogWatch::default();
        w.read(&f);
        assert_eq!((w.exceptions, w.unit_ms, w.started), (0, Some(12345), false)); // the last line is not whole yet
        std::fs::write(&f, b"a\n#[HMI:0000012345] x\nException 'Data Abort'\nIsStartStatusAll ret[1]\n\xff\xfe HMI:0000020000 \n").unwrap();
        w.read(&f);
        assert_eq!((w.exceptions, w.unit_ms, w.started), (1, Some(20000), true));
        w.read(&f);
        assert_eq!(w.exceptions, 1); // nothing new, nothing counted twice
        std::fs::write(&f, b"new run\n").unwrap();
        w.read(&f);
        assert_eq!((w.exceptions, w.started), (0, false));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn a_log_of_the_run_before_is_not_this_runs() {
        let f = std::env::temp_dir().join(format!("ihu-since-test-{}", std::process::id()));
        std::fs::write(&f, b"old\n").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let start = SystemTime::now();
        assert!(!since(&f, start) && !since(Path::new("/nonexistent/ser0.txt"), start));
        // the log's filter: the lines with a word, the first or the last 400 of them
        let many: String = (0..1000).map(|i| format!("{} line {i}\n", if i % 2 == 0 { "even" } else { "odd" })).collect();
        assert_eq!(with("a\nb x\nc\n".into(), " x ", true), "b x\n");
        assert_eq!(with("a\nb\n".into(), "", true), "a\nb\n");
        assert!(with(many.clone(), "even", true).starts_with("even line 0\n") && with(many.clone(), "even", true).lines().count() == 400);
        assert!(with(many, "even", false).ends_with("even line 998\n"));
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&f, b"new\n").unwrap();
        assert!(since(&f, start));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn the_displays_files_are_one_path_or_several() {
        assert_eq!(paths(" /a b/x.zip "), ["/a b/x.zip"]);
        assert_eq!(paths("/a/1.vbf | /a/2.vbf"), ["/a/1.vbf", "/a/2.vbf"]);
        assert!(paths(" | ").is_empty());
    }

    #[test]
    fn a_way_out_is_written_only_when_agreed() {
        let open = Settings { network: "open".into(), ..Settings::default() };
        assert_eq!(to_write(open.clone(), true), (open.clone(), String::new()));
        let (kept, problem) = to_write(open, false);
        assert!(problem.contains("not agreed") && kept.network == Settings::load().map(|f| f.network).unwrap_or("vcm".into()));
        let closed = Settings { network: "closed".into(), ..Settings::default() };
        assert_eq!(to_write(closed.clone(), false), (closed, String::new()));
        assert_eq!((minutes(90), minutes(3600), minutes(0), minutes(999_999)), (1, 60, 1, 1440));
    }

    #[test]
    fn a_png_is_whole_and_a_log_is_read_from_its_end() {
        // 300 x 100 is more than one stored block
        let rgb: Vec<u8> = (0..300 * 100 * 3).map(|i| (i % 251) as u8).collect();
        let d = png(300, 100, &rgb);
        assert_eq!(&d[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((&d[12..16], u32::from_be_bytes(d[16..20].try_into().unwrap()), u32::from_be_bytes(d[20..24].try_into().unwrap())), (&b"IHDR"[..], 300, 100));
        assert_eq!(&d[d.len() - 12..d.len() - 4], b"\0\0\0\0IEND");
        // the packed part says how long it is: 2 bytes head, 5 for each block, the lines, 4 bytes sum
        let lines = (300 * 3 + 1) * 100;
        assert_eq!(u32::from_be_bytes(d[33..37].try_into().unwrap()) as usize, 2 + 5 * 2 + lines + 4);
        let f = std::env::temp_dir().join(format!("ihu-tail-test-{}", std::process::id()));
        std::fs::write(&f, b"first line\nsecond \x01\xff line\nthird\n").unwrap();
        assert_eq!(tail(&f, 1000), "first line\nsecond \u{fffd} line\nthird\n");
        assert_eq!(tail(&f, 10), "third\n");
        assert!(tail(Path::new("/nonexistent/x.txt"), 10).contains("not there yet"));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn a_picture_is_read_and_a_broken_one_refused() {
        let mut d = b"P6\n2 1\n255\n".to_vec();
        d.extend([1, 2, 3, 4, 5, 6]);
        let p = ppm(&d).unwrap();
        assert_eq!((p.width(), p.height()), (2, 1));
        assert!(ppm(&d[..d.len() - 1]).is_none() && ppm(b"P6\n").is_none() && ppm(b"").is_none());
    }
}
