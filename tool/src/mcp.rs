//! An MCP server for coding agents: `ihu mcp`, on stdin and stdout (JSON-RPC, a message a line).
//!
//! As in Signalbox's hub (its spec 34, Cloudflare's "code mode"): not a tool per method, but two tools that take
//! JavaScript. `read` runs code that may call the methods that change nothing; `execute` every method. The code
//! is the body of a function, has the object `ihu` (the methods), `spec` (their descriptions) and `console.log`,
//! and returns with `return`. One run does what would take a call per step, and the tool list stays small.
//!
//! - The engine is QuickJS inside this process, with a memory and a time limit and no file, network or module of
//!   its own: all the code can do is call a method by name. (The hub runs it in a process of its own, because it
//!   serves tokens over a network; here the only caller is the user's own agent on this PC.)
//! - It works on the default run folder (`out/`), the one of `ihu run` and the panel.
//! - **The network is never widened here.** `start` uses the settings as they are and refuses if they let the
//!   unit out to the internet: that is the user's own choice, made at the command line or in the panel.
//! - A picture taken in a run (`screen`, `output`, `display`) is given back as an image beside the result.
use crate::conf::{self, err, Res, Settings};
use crate::{car, console, dim, disk, drive, qemu};
use rquickjs::{CatchResultExt, Context, Function, Runtime};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const READY: &str = "NotifyFullFeatureEvent Send:ipi_aplid=11";
const HEAP: usize = 64 << 20;
const READ_TIME: u64 = 60;
const EXECUTE_TIME: u64 = 600;

/// (name, changes something, arguments, what it does)
const METHODS: &[(&str, bool, &str, &str)] = &[
    ("status", false, "()", "{running, ready, seconds_of_log, exceptions, watchdog_errors, console_open, speed_kmh, network, unit}: the unit of the default run folder"),
    ("log", false, "({word?, last?, first?})", "lines of the unit's boot log (debug port); with word only those that contain it; the last N (default 40) or the first N; at most 400"),
    ("modem", false, "(last = 40)", "the last lines of the modem stand-in's log (names asked, Wi-Fi, the console)"),
    ("display", false, "()", "what the unit has sent the driver display: {connected, sound: [lines], turn: [lines], apps: [{id, app, title, rows: [{group, text}]}], notes: [{id, title, lines}]}"),
    ("screen", false, "()", "a picture of the unit's screen (768x1024): {path}; the image comes with the result"),
    ("output", false, "()", "the picture the unit puts out for the driver display (640x480, the map area): {path}, with the image"),
    ("displayPicture", false, "({menu?})", "the driver display as its own program draws it (1440x540), from what the unit sent: {path}, with the image; menu: a tab number opens the app menu"),
    ("apps", false, "()", "the apps on the unit's hard disk: [{id, name, exe}]"),
    ("settings", false, "()", "the settings of ihu.toml that matter: {unit, processors, network, allow, sound, speed, keep, disk}"),
    ("start", true, "({seconds = 600, usb?, processors?, wait = true})", "start the unit (as `ihu run`); with wait it returns when the home screen is up (about 35 s) or throws after 150 s. Refuses if the settings let the unit out to the internet"),
    ("stop", true, "()", "end the running unit"),
    ("tap", true, "(x, y)", "a finger tap on the unit's screen (768x1024)"),
    ("drag", true, "(x, y, x2, y2)", "a swipe; (720,700 -> 60,700) from a home tile goes to the apps view, (384,5 -> 384,600) pulls the top view down"),
    ("sleep", true, "(seconds)", "wait, at most 30 s"),
    ("waitFor", true, "(word, seconds = 30)", "wait until a line with the word is written to the boot log after this run of code began; true if it came (at most 120 s)"),
    ("speed", true, "(kmh)", "the car drives at this speed along its route (0 stops it); the unit restricts from 7 km/h"),
    ("car", true, "(words)", "what the vehicle processor tells the unit, as `ihu car`: 'night on', 'dim 5', 'mode 4', 'doors open', 'tyres 240', 'range 520', 'raw AD96 00'"),
    ("consoleOpen", true, "()", "open the console in the running unit (taps its tile; `ihu console install` once before)"),
    ("console", true, "(command)", "a Windows CE console command in the running unit (cmd.exe), e.g. 'dir \\\\HDD3\\\\Qt': its output as text"),
    ("pick", true, "(id, app, row, action)", "a choice at the steering wheel, as the driver display reports it: id and app of a screen of display(), the row's group, action 0 moved / 1 confirmed"),
    ("usbIn", true, "(folder)", "put a USB stick made of the folder's files into the running unit (\\UH10)"),
    ("usbOut", true, "()", "pull the stick out"),
    ("padIn", true, "()", "put an Xbox One S pad driven by script into the running unit; an app must bring its driver"),
    ("padPress", true, "(buttons, ms = 150)", "press pad buttons together, e.g. 'a right' or 'lx=32767': a b x y up down left right lb rb ls rs menu view, lt rt lx ly rx ry with =VALUE"),
    ("padOut", true, "()", "pull the pad out"),
    ("put", true, "(folder)", "an app's package (the folder with ManifestFile.ini, or its project folder) onto the unit's hard disk; the unit must not run"),
    ("remove", true, "(id)", "take an app off the hard disk, by PackageID or name; the unit must not run"),
];

fn out() -> PathBuf {
    conf::root().join("out")
}

fn alive(out: &Path) -> bool {
    std::fs::read_to_string(out.join("ihu.pid")).ok().and_then(|t| t.trim().parse::<i32>().ok()).is_some_and(|p| p > 0 && unsafe { libc::kill(p, 0) } == 0)
}

fn log_text(out: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(out.join("ser0.txt")).unwrap_or_default()).chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect()
}

/// this program again, with other words; what it printed
fn cli(args: &[&str]) -> Res<String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let o = std::process::Command::new(exe).args(args).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let text: String = text.chars().rev().take(4000).collect::<Vec<_>>().into_iter().rev().collect();
    if o.status.success() { Ok(text) } else { err(text.trim().to_string()) }
}

struct Run {
    write: bool,
    /// the boot log's length when the code began
    log_at: usize,
    images: Vec<PathBuf>,
    called: Vec<String>,
}

fn picture(run: &mut Run, name: &str, make: impl FnOnce(&Path) -> Res<()>) -> Res<Value> {
    let dir = out().join("mcp");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let n = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    let raw = dir.join(format!("{name}-{n:04}.ppm"));
    make(&raw)?;
    let png = raw.with_extension("png");
    // ImageMagick packs it; without it the raw picture's path is still an answer
    let packed = if raw.extension().is_some_and(|e| e == "png") { true } else { std::process::Command::new("magick").arg(&raw).arg(&png).status().map(|s| s.success()).unwrap_or(false) };
    if packed {
        let _ = std::fs::remove_file(&raw);
        if run.images.len() < 3 {
            run.images.push(png.clone());
        }
        Ok(json!({ "path": png }))
    } else {
        Ok(json!({ "path": raw, "note": "no ImageMagick (magick): the picture is a .ppm and is not attached" }))
    }
}

fn number(args: &[Value], i: usize, name: &str) -> Res<f64> {
    args.get(i).and_then(Value::as_f64).ok_or(format!("{name} must be a number"))
}

fn text(args: &[Value], i: usize, name: &str) -> Res<String> {
    args.get(i).and_then(Value::as_str).map(str::to_string).ok_or(format!("{name} must be a text"))
}

fn display(out: &Path) -> Value {
    let state = std::fs::read_to_string(out.join("dim.state")).unwrap_or_default();
    let (mut sound, mut turn, mut apps, mut notes) = (vec![], vec![], Vec::<Value>::new(), Vec::<Value>::new());
    let mut connected = false;
    for l in state.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        match f.as_slice() {
            ["connected", v] => connected = *v == "1",
            ["sound", .., t] if f.len() >= 8 && !t.is_empty() => sound.push(json!(t)),
            ["turn", .., t] if f.len() >= 8 && !t.is_empty() => turn.push(json!(t)),
            ["app", app, id, _template, title] => apps.push(json!({ "app": app.parse::<u32>().unwrap_or(0), "id": id.parse::<u32>().unwrap_or(0), "title": title, "rows": [] })),
            ["appitem", app, _id, group, kind, _sel, _pic, t] if *kind == "1" => {
                if let Some(a) = apps.iter_mut().find(|a| a["app"].as_u64() == app.parse().ok()) {
                    a["rows"].as_array_mut().unwrap().push(json!({ "group": group.parse::<u32>().unwrap_or(0), "text": t }));
                }
            }
            ["note", _n, id, _template, title] => notes.push(json!({ "id": id.parse::<u32>().unwrap_or(0), "title": title, "lines": [] })),
            ["noteitem", .., t] if f.len() >= 8 && !t.is_empty() => {
                if let Some(n) = notes.last_mut() {
                    n["lines"].as_array_mut().unwrap().push(json!(t));
                }
            }
            _ => {}
        }
    }
    json!({ "connected": connected && alive(out), "sound": sound, "turn": turn, "apps": apps, "notes": notes })
}

fn status(out: &Path) -> Value {
    let log = log_text(out);
    let running = alive(out);
    let speed = std::fs::read_to_string(out.join("speed.now")).ok().and_then(|t| t.trim().parse::<f64>().ok()).map(|v| (v / 256.0 * 3.6 * 10.0).round() / 10.0);
    let set = Settings::load().unwrap_or_default();
    json!({
        "running": running,
        "ready": running && log.contains(READY),
        "log_lines": log.lines().count(),
        "exceptions": log.matches("Exception '").count(),
        "watchdog_errors": log.matches("Sanity Error").count(),
        "console_open": console::state(out).0,
        "speed_kmh": if running { speed } else { None },
        "network": set.network,
        "unit": set.unit,
    })
}

fn method(run: &mut Run, name: &str, args: &[Value]) -> Res<Value> {
    if name == "__spec" {
        let list: Vec<Value> = METHODS.iter().filter(|m| run.write || !m.1).map(|m| json!({ "name": m.0, "call": format!("ihu.{}{}", m.0, m.2), "changes": m.1, "does": m.3 })).collect();
        return Ok(json!({ "methods": list, "screen": "768x1024, portrait; home screen with four tiles; the apps view is one swipe left of an opened tile", "notes": "README.md, docs/ and notes/ in the emulator's folder describe the emulator" }));
    }
    let Some(m) = METHODS.iter().find(|m| m.0 == name) else { return err("no such method; spec.methods lists them") };
    if m.1 && !run.write {
        return err("this method changes something: use the tool `execute`");
    }
    run.called.push(name.to_string());
    let o = out();
    let needs_unit = |what: &str| if alive(&o) { Ok(()) } else { err(format!("{what}: no unit is running (ihu.start())")) };
    match name {
        "status" => Ok(status(&o)),
        "log" => {
            let a = args.first().cloned().unwrap_or(json!({}));
            let word = a["word"].as_str().unwrap_or("");
            let text = log_text(&o);
            let lines: Vec<&str> = text.lines().filter(|l| word.is_empty() || l.contains(word)).collect();
            let cut = |l: &&str| json!(l.chars().take(300).collect::<String>());
            Ok(if let Some(n) = a["first"].as_u64() {
                lines.iter().take(n.min(400) as usize).map(cut).collect()
            } else {
                let n = a["last"].as_u64().unwrap_or(40).min(400) as usize;
                lines[lines.len().saturating_sub(n)..].iter().map(cut).collect()
            })
        }
        "modem" => {
            let n = args.first().and_then(Value::as_u64).unwrap_or(40).min(400) as usize;
            let t = std::fs::read_to_string(o.join("vcm.txt")).unwrap_or_default();
            let lines: Vec<&str> = t.lines().collect();
            Ok(lines[lines.len().saturating_sub(n)..].iter().map(|l| json!(l.chars().take(300).collect::<String>())).collect())
        }
        "display" => Ok(display(&o)),
        "screen" => {
            needs_unit("screen")?;
            picture(run, "screen", |f| qemu::shot(&o, f))
        }
        "output" => picture(run, "output", |f| std::fs::copy(o.join("dim.ppm"), f).map(|_| ()).map_err(|e| format!("no picture of the driver display's output yet: {e}"))),
        "displayPicture" => {
            let menu = args.first().and_then(|a| a["menu"].as_u64());
            let dir = o.join("mcp");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let png = dir.join(format!("display-{:04}.png", std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0)));
            let mut c = std::process::Command::new(conf::root().join("ihu-dim"));
            c.arg("render").arg(&png).arg("--board").arg("last").arg("-o").arg(&o);
            if let Some(t) = menu {
                c.arg("--menu").arg(t.to_string());
            }
            if let Some(v) = status(&o)["speed_kmh"].as_f64() {
                c.arg("--speed").arg(v.to_string());
            }
            let r = c.output().map_err(|e| format!("./ihu-dim: {e}"))?;
            if !r.status.success() || !png.exists() {
                return err(format!("./ihu-dim did not draw: {}", String::from_utf8_lossy(&r.stderr).trim().chars().take(400).collect::<String>()));
            }
            if run.images.len() < 3 {
                run.images.push(png.clone());
            }
            Ok(json!({ "path": png }))
        }
        "apps" => Ok(disk::apps(&conf::hdd(&Settings::load()?))?.iter().map(|a| json!({ "id": a.id, "name": a.name, "exe": a.exe })).collect()),
        "settings" => {
            let s = Settings::load()?;
            Ok(json!({ "unit": s.unit, "processors": s.processors, "network": s.network, "allow": s.allow, "sound": s.sound, "speed": s.speed, "keep": s.keep, "disk": s.disk }))
        }
        "start" => {
            let a = args.first().cloned().unwrap_or(json!({}));
            let set = Settings::load()?;
            if set.goes_out() {
                return err(format!("the settings let the unit out to the internet (network = \"{}\"): that is your own choice, so start it at the command line or in the panel", set.network));
            }
            if alive(&o) {
                return err("a unit is running already (ihu.stop() first)");
            }
            let seconds = a["seconds"].as_u64().unwrap_or(600).clamp(30, 7200);
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut c = std::process::Command::new(exe);
            c.arg("run").arg(seconds.to_string());
            if let Some(u) = a["usb"].as_str() {
                c.arg("--usb").arg(u);
            }
            if let Some(p) = a["processors"].as_u64() {
                c.arg("--smp").arg(p.to_string());
            }
            let _ = std::fs::remove_file(o.join("ser0.txt"));
            c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map_err(|e| e.to_string())?;
            run.log_at = 0;
            if a["wait"].as_bool().unwrap_or(true) {
                let t = Instant::now();
                while !log_text(&o).contains(READY) {
                    if t.elapsed().as_secs() > 150 {
                        return err("the unit did not finish its start in 150 s (ihu.log() says how far it came)");
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                std::thread::sleep(Duration::from_secs(3)); // the home screen is drawn a moment after
            }
            Ok(status(&o))
        }
        "stop" => cli(&["stop"]).map(|t| json!(t.trim())),
        "tap" | "drag" => {
            needs_unit(name)?;
            let n = if name == "tap" { 2 } else { 4 };
            let p: Vec<i32> = (0..n).map(|i| number(args, i, "a coordinate").map(|v| v as i32)).collect::<Res<_>>()?;
            if p.iter().enumerate().any(|(i, v)| *v < 0 || *v > if i % 2 == 0 { 767 } else { 1023 }) {
                return err("the screen is 768x1024");
            }
            qemu::touch(&o, &p)?;
            Ok(Value::Null)
        }
        "sleep" => {
            std::thread::sleep(Duration::from_secs_f64(number(args, 0, "seconds")?.clamp(0.0, 30.0)));
            Ok(Value::Null)
        }
        "waitFor" => {
            let word = text(args, 0, "word")?;
            let most = args.get(1).and_then(Value::as_f64).unwrap_or(30.0).clamp(0.0, 120.0);
            let t = Instant::now();
            loop {
                let log = log_text(&o);
                if log.get(run.log_at.min(log.len())..).is_some_and(|l| l.contains(&word)) {
                    return Ok(json!(true));
                }
                if t.elapsed().as_secs_f64() >= most {
                    return Ok(json!(false));
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
        "speed" => {
            needs_unit("speed")?;
            let v = number(args, 0, "kmh")?.clamp(0.0, 250.0);
            std::fs::write(drive::speed_file(&o), format!("{v}\n")).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "car" => {
            needs_unit("car")?;
            let words: Vec<String> = text(args, 0, "words")?.split_whitespace().map(str::to_string).collect();
            let sent: Vec<String> = car::messages(&words)?.iter().map(|m| car::say(&o, m)).collect::<Res<_>>()?;
            Ok(json!(sent))
        }
        "consoleOpen" => {
            needs_unit("consoleOpen")?;
            cli(&["console", "open"]).map(|t| json!(t.trim()))
        }
        "console" => {
            needs_unit("console")?;
            console::run(&o, &text(args, 0, "command")?, 70).map(|t| json!(t))
        }
        "pick" => {
            needs_unit("pick")?;
            let n: Vec<f64> = (0..4).map(|i| number(args, i, "id, app, row and action")).collect::<Res<_>>()?;
            dim::ask(&o, &dim::pick(n[0] as u16, n[1] as u8, n[2] as u8, n[3] as u8))?;
            Ok(Value::Null)
        }
        "usbIn" => {
            needs_unit("usbIn")?;
            cli(&["usb", "in", &text(args, 0, "folder")?]).map(|t| json!(t.trim()))
        }
        "usbOut" => cli(&["usb", "out"]).map(|t| json!(t.trim())),
        "padIn" => {
            needs_unit("padIn")?;
            cli(&["pad", "in", "script"]).map(|t| json!(t.trim()))
        }
        "padPress" => {
            needs_unit("padPress")?;
            let ms = if args.len() > 1 { number(args, 1, "buttons and ms")? } else { 150.0 };
            let mut words: Vec<String> = text(args, 0, "buttons")?.split_whitespace().map(String::from).collect();
            words.push((ms as u64).to_string());
            crate::pad::press(&o, &words).map(|t| json!(t))
        }
        "padOut" => cli(&["pad", "out"]).map(|t| json!(t.trim())),
        "put" => cli(&["put", &text(args, 0, "folder")?]).map(|t| json!(t.trim())),
        "remove" => cli(&["remove", &text(args, 0, "id")?]).map(|t| json!(t.trim())),
        _ => err("not built"),
    }
}

/// run the code; (what it returned or why it stopped as JSON text, it failed, the pictures it took)
fn run_code(code: &str, write: bool) -> (String, bool, Vec<PathBuf>) {
    let run = std::rc::Rc::new(std::cell::RefCell::new(Run { write, log_at: log_text(&out()).len(), images: vec![], called: vec![] }));
    let done = (|| -> Result<String, String> {
        let engine = |e: rquickjs::Error| format!("The code couldn't run: {e}");
        let runtime = Runtime::new().map_err(engine)?;
        runtime.set_memory_limit(HEAP);
        runtime.set_max_stack_size(512 << 10);
        let until = Instant::now() + Duration::from_secs(if write { EXECUTE_TIME } else { READ_TIME });
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > until)));
        let context = Context::full(&runtime).map_err(engine)?;
        context.with(|ctx| {
            let inner = run.clone();
            let go = || -> rquickjs::Result<String> {
                let prelude: Function = ctx.eval(include_str!("mcp.js"))?;
                let call = Function::new(ctx.clone(), move |line: String| -> String {
                    let ask: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    let args = ask["args"].as_array().cloned().unwrap_or_default();
                    if Instant::now() > until {
                        return json!({ "error": "the run's time is over" }).to_string();
                    }
                    match method(&mut inner.borrow_mut(), ask["call"].as_str().unwrap_or(""), &args) {
                        Ok(v) => json!({ "ok": v }).to_string(),
                        Err(e) => json!({ "error": e }).to_string(),
                    }
                })?;
                prelude.call((code.to_string(), call))
            };
            go().catch(&ctx).map_err(|e| {
                let t = e.to_string();
                if t.contains("out of memory") { format!("The code ran out of memory ({} MB)", HEAP >> 20) } else if t.contains("interrupted") { "The code ran too long".to_string() } else { format!("The code stopped: {}", t.trim()) }
            })
        })
    })();
    let run = run.borrow();
    eprintln!("ihu mcp: {} called {}", if write { "execute" } else { "read" }, if run.called.is_empty() { "nothing".to_string() } else { run.called.join(", ") });
    match done {
        Ok(text) => {
            let failed = serde_json::from_str::<Value>(&text).map(|v| v.get("error").is_some()).unwrap_or(true);
            (text, failed, run.images.clone())
        }
        Err(e) => (json!({ "error": e, "logs": [] }).to_string(), true, run.images.clone()),
    }
}

fn base64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(d.len() * 4 / 3 + 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

fn tools() -> Value {
    let list = |write: bool| METHODS.iter().filter(|m| write || !m.1).map(|m| format!("ihu.{}{}", m.0, m.2)).collect::<Vec<_>>().join(", ");
    let input = json!({ "type": "object", "properties": { "code": { "type": "string", "description": "JavaScript: the body of a function. Synchronous: no await, no modules. `return` gives the result (JSON). `spec.methods` describes every method." } }, "required": ["code"] });
    json!([
        { "name": "read", "description": format!("Look at the emulated Volvo Sensus head unit by running JavaScript that calls methods which change nothing. Example: `return {{s: ihu.status(), last: ihu.log({{word: 'Exception', last: 5}})}}`. A picture taken (ihu.screen()) comes back as an image. Methods: {}. `return spec` gives what each does.", list(false)),
          "inputSchema": input, "annotations": { "readOnlyHint": true, "openWorldHint": false } },
        { "name": "execute", "description": format!("Drive the emulated head unit by running JavaScript that may call every method: start and stop it, touch its screen, drive the car, run console commands in it, put apps on its disk. One run can do many steps, e.g. `ihu.start(); ihu.tap(400,540); ihu.sleep(2); return ihu.screen()`. Up to 10 minutes a run. Also: {}.", list(true)),
          "inputSchema": input, "annotations": { "readOnlyHint": false, "destructiveHint": true, "openWorldHint": false } },
    ])
}

fn answer(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?; // a notification has none and gets no answer
    let result = match req["method"].as_str().unwrap_or("") {
        "initialize" => Ok(json!({
            "protocolVersion": req["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "ihu", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "The emulated Volvo Sensus head unit (Windows CE 7 in QEMU). Two tools take JavaScript: `read` looks, `execute` acts. In the code, `ihu` has the methods and `spec` describes them. The unit's network stays as the settings have it; this server never opens it.",
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let (name, code) = (req["params"]["name"].as_str().unwrap_or(""), req["params"]["arguments"]["code"].as_str());
            match (name, code) {
                ("read" | "execute", Some(code)) => {
                    let (text, failed, images) = run_code(code, name == "execute");
                    let mut content = vec![json!({ "type": "text", "text": text })];
                    for f in images {
                        if let Ok(d) = std::fs::read(&f) {
                            if d.len() < 3 << 20 {
                                content.push(json!({ "type": "image", "data": base64(&d), "mimeType": "image/png" }));
                            }
                        }
                    }
                    Ok(json!({ "content": content, "isError": failed }))
                }
                ("read" | "execute", None) => Err((-32602, "the argument `code` is missing")),
                _ => Err((-32602, "no such tool")),
            }
        }
        _ => Err((-32601, "no such method")),
    };
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    })
}

pub fn serve() -> Res<()> {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => answer(&req),
            Err(_) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "not JSON" } })),
        };
        if let Some(r) = reply {
            let mut o = std::io::stdout().lock();
            writeln!(o, "{r}").and_then(|()| o.flush()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_runs_reads_the_spec_and_cannot_change_anything_through_read() {
        let (text, failed, _) = run_code("return spec.methods.map(m => m.name).includes('start')", false);
        assert!(!failed && text.contains("\"result\":false"), "{text}");
        let (text, failed, _) = run_code("console.log('hi', {a: 1}); return 1 + 2", true);
        assert!(!failed && text.contains("\"result\":3") && text.contains("hi {\\\"a\\\":1}"), "{text}");
        let (text, failed, _) = run_code("ihu.tap(1, 2)", false);
        assert!(failed && text.contains("use the tool `execute`"), "{text}");
        let (text, failed, _) = run_code("ihu.nothing()", true);
        assert!(failed && text.contains("no such method"), "{text}");
        let (text, failed, _) = run_code("return typeof require + typeof fetch + typeof std + typeof os", true);
        assert!(!failed && text.contains("undefinedundefinedundefinedundefined"), "{text}");
        let (text, failed, _) = run_code("syntax error here", true);
        assert!(failed, "{text}");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn the_protocol_answers_and_lists_two_tools() {
        let r = answer(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } })).unwrap();
        assert_eq!(r["result"]["serverInfo"]["name"], "ihu");
        assert!(answer(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        let r = answer(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        let names: Vec<&str> = r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["read", "execute"]);
        let r = answer(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "read", "arguments": { "code": "return 7" } } })).unwrap();
        assert_eq!(r["result"]["isError"], false);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("\"result\":7"));
        assert_eq!(answer(&json!({ "jsonrpc": "2.0", "id": 4, "method": "nope" })).unwrap()["error"]["code"], -32601);
    }
}
