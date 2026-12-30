//! ihu-dim: a stand-in for the Volvo driver display, drawn from a user's own asset library of that display.
//! ihu-dim render OUT.png [CAR] [--target NAME] [--raw]
//! ihu-dim window [CAR] [-o RUNFOLDER]     the display in a window, the needle on the emulator's speed
//! CAR, what the car reports: --speed KMH, --no-speed, --mph, --rpm N, --diesel, --fuel PERCENT, --low-fuel,
//!   --turn left|right|both, --right N (what the right dial holds: 0 rev counter, 1 eco guide, 5 a hybrid's rev
//!   counter, 6 a hybrid's power meter, 10 nothing), --power PERCENT, --battery PERCENT, --ready 12|13,
//!   --needle 1|2, --clock HH:MM, --temp DEGREES, --mode N (the display's mode: 6 full, 9 limited, 0 start-up),
//!   --background 0|1|2, --map FILE.ppm (the unit's picture for the display, `ihu dim FILE.ppm`; the map shows),
//!   --map live (the running unit's picture, from its run folder, as it changes)
//! --lib FILE, --fonts FILE: the two asset libraries; --raw: every window with all the library has switched on
//! ihu-dim list scenes|targets [--lib FILE]
mod anim;
mod assetlib;
mod bitmap;
mod board;
mod hud;
mod import;
mod layout;
mod model;
mod render;
mod scene;
mod text;
mod widgets;

use std::path::PathBuf;

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // the emulator's folder: IHU_ROOT (the launcher sets it to its own folder), else three folders above this program
    // (dim/target/release), else where it was built
    let root = std::env::var_os("IHU_ROOT")
        .filter(|r| !r.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
            exe.ancestors()
                .nth(4)
                .filter(|r| r.join("dim/Cargo.toml").exists())
                .map(PathBuf::from)
        });
    let root = root.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".."));
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    // the display's two asset libraries: --lib and --fonts, or the folder IHU_DIM_ASSETS (swp5.lib, swp7.lib),
    // or dim/assets, where `ihu-dim import` puts them
    let assets = std::env::var_os("IHU_DIM_ASSETS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("dim/assets"));
    if args.first().map(String::as_str) == Some("import") {
        let to = flag("--to")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("dim/assets"));
        // everything but --to and its folder
        let at = args.iter().position(|a| a == "--to").unwrap_or(args.len());
        let files: Vec<String> = args
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(i, _)| *i != at && *i != at + 1)
            .map(|(_, a)| a.clone())
            .collect();
        return import::import(&files, &to);
    }
    let lib = flag("--lib")
        .map(PathBuf::from)
        .unwrap_or_else(|| assets.join("swp5.lib"));
    if !lib.exists() {
        return Err(format!("no asset library at {}: make them from a driver display's update files with `ihu-dim import FILE ...` (.vbf files, a .zip or a folder), or name a folder that has swp5.lib and swp7.lib in IHU_DIM_ASSETS (dim/README.md)", lib.display()));
    }
    let has = |name: &str| args.iter().any(|a| a == name);
    // the emulated unit's run folder: its speed (speed.now) and its picture for the display (dim.ppm)
    let run = flag("-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("out"));
    let map_file = flag("--map").map(|f| {
        if f == "live" {
            run.join("dim.ppm")
        } else {
            PathBuf::from(f)
        }
    });
    let num = |name: &str| flag(name).and_then(|v| v.parse::<f32>().ok());
    let raw = has("--raw");
    let windows: Option<&[&str]> = None;
    // --hud [1|2|3]: the head-up display's picture (the display's second screen, 480x240) in place of the 12-inch
    // one, in the layout of that number (1 small, 2 big, 3 the third; 2 when none is given)
    let hud: Option<u8> = has("--hud").then(|| {
        flag("--hud")
            .and_then(|v| v.parse().ok())
            .filter(|n| (1..=3).contains(n))
            .unwrap_or(2)
    });
    // what the car says to the HUD, by hand: --hud-off, --hud-mirror (as the glass gets it), --hud-turn
    // "TEXT|ARROW.png|LANES.png", --hud-call "NAME|LEFT|RIGHT", --hud-cruise STATE, --hud-set KMH, --hud-gap 1..5,
    // --hud-alert 1..100; without --hud-turn and --hud-call the head unit's own turn and call show (--board live)
    let hud_state = hud.map(|layout| {
        let n = |name: &str| flag(name).and_then(|v| v.parse::<u32>().ok());
        let whole = |f: String| {
            if f.is_empty() {
                f
            } else {
                std::path::absolute(&f)
                    .map(|p| p.display().to_string())
                    .unwrap_or(f)
            }
        };
        hud::Hud {
            layout,
            on: !has("--hud-off"),
            unmirrored: !has("--hud-mirror"),
            cruise: n("--hud-cruise").unwrap_or(0) as u8,
            set_speed: n("--hud-set").map(|v| (v, 1)),
            time_gap: n("--hud-gap").unwrap_or(0) as u8,
            distance_alert: n("--hud-alert").unwrap_or(0) as u8,
            turn: flag("--hud-turn").map(|t| {
                let mut f = t.split('|').map(str::to_string);
                let (text, arrow, lanes) = (
                    f.next().unwrap_or_default(),
                    f.next().unwrap_or_default(),
                    f.next().unwrap_or_default(),
                );
                vec![
                    board::Item {
                        id: 8,
                        kind: 1,
                        text,
                        ..Default::default()
                    },
                    board::Item {
                        id: 9,
                        picture: whole(arrow),
                        ..Default::default()
                    },
                    board::Item {
                        id: 10,
                        picture: whole(lanes),
                        ..Default::default()
                    },
                ]
            }),
            call: flag("--hud-call").map(|t| {
                let mut f = t.split('|').map(str::to_string);
                [
                    f.next().unwrap_or_default(),
                    f.next().unwrap_or_default(),
                    f.next().unwrap_or_default(),
                ]
            }),
            ..Default::default()
        }
    });
    let (screen, sw, sh) = if hud.is_some() {
        ("Display_HUD", 480, 240)
    } else {
        ("Display_Volvo12Inch", 1440, 540)
    };
    let car = |speed: Option<f32>| {
        let d = model::Car::default();
        model::Car {
            display_mode: num("--mode").map_or(d.display_mode, |v| v as u8),
            driver_display: num("--right").map_or(d.driver_display, |v| v as u8),
            speed: if has("--no-speed") {
                None
            } else {
                speed.or(num("--speed")).or(d.speed)
            },
            mph: has("--mph"),
            needle: num("--needle").map(|v| v as u8),
            turn: match flag("--turn").as_deref() {
                Some("left") => 1,
                Some("right") => 2,
                Some("both") => 3,
                _ => 0,
            },
            rpm: num("--rpm").unwrap_or(0.0),
            max_rpm: if has("--diesel") { 5000.0 } else { 8000.0 },
            fuel: num("--fuel").or(d.fuel),
            low_fuel: has("--low-fuel"),
            power: num("--power").or(d.power),
            battery: num("--battery").or(d.battery),
            usage_mode: num("--ready").map_or(d.usage_mode, |v| v as u8),
            clock: flag("--clock").and_then(|t| {
                t.split_once(':')
                    .and_then(|(h, m)| Some((h.parse().ok()?, m.parse().ok()?)))
            }),
            outside: num("--temp"),
            eco: num("--eco").or(d.eco),
            gearbox: num("--gearbox").map_or(d.gearbox, |v| v as u8),
            gear: flag("--gear")
                .and_then(|g| {
                    "PRNDMB"
                        .find(g.to_uppercase().as_str())
                        .filter(|_| g.len() == 1)
                })
                .map_or(0, |i| i as u8 + 1),
            gear_number: num("--gear-number").map_or(0, |v| v as u8),
            odometer: num("--odo").map(|v| v as u32),
            trip: num("--trip"),
            consumption: num("--consumption"),
            range: num("--range").map(|v| v as u32),
            drive_mode: num("--drive-mode").map_or(0, |v| v as u8),
            lights: num("--lights").map_or(0, |v| v as u8),
            telltales: flag("--tell")
                .map(|t| t.split(',').map(str::to_string).collect())
                .unwrap_or_default(),
            cruise: num("--cruise"),
            // (ours: with something to play given and no word on the background, the mode is "now playing")
            background: if map_file.is_some() {
                2
            } else {
                num("--background").map_or(
                    u8::from(flag("--playing").is_some() || flag("--board").is_some()),
                    |v| v as u8,
                )
            },
            ..d
        }
    };
    // what the car says, onto the stage: the scenes shown and the widgets' values
    // --crank MS: the needles' sweep of a start at that time; the window's --sweep plays it (3400 ms)
    let crank = std::cell::Cell::new(num("--crank"));
    // --menu [TAB[:ROW]]: the app menu open in the right dial (tab 0 is the display's own, 1.. the unit's screens)
    let menu = std::cell::Cell::new(has("--menu").then(|| {
        let t = flag("--menu")
            .filter(|t| !t.starts_with("--"))
            .unwrap_or_else(|| "1".into());
        let (tab, row) = t.split_once(':').unwrap_or((&t, "0"));
        let row = row.parse().unwrap_or(0);
        model::Menu {
            tab: tab.parse().unwrap_or(1),
            row,
            top: row.saturating_sub(2),
        }
    }));
    let seen = std::cell::RefCell::new(board::Board::default());
    let put =
        |stage: &mut render::Stage, car: &model::Car| {
            if raw {
                return;
            }
            let mut shown = model::scenes(car);
            let mut values = model::values(car);
            // what the head unit sent: the running unit's (--board live), or a few texts given by hand
            // --board live: of the unit that runs now; --board last: whatever the run folder's file says
            let mut b = match flag("--board").as_deref() {
                Some("last") => board::Board::read(&run, false),
                Some(_) => board::Board::read(&run, true),
                None => board::Board::default(),
            };
            let items = |t: String, first: u32| -> Vec<board::Item> {
                t.split('|')
                    .enumerate()
                    .map(|(i, x)| board::Item {
                        id: first + i as u32,
                        kind: 1,
                        text: x.to_string(),
                        ..Default::default()
                    })
                    .collect()
            };
            if let Some(t) = flag("--playing") {
                b.sound = items(t, 1);
            }
            if let Some(t) = flag("--turn-text") {
                b.turn = items(t, 1);
            }
            if let Some(t) = flag("--note") {
                let (title, text) = t.split_once('|').unwrap_or((&t, ""));
                b.notes.push(board::Screen {
                    template: 21,
                    title: title.to_string(),
                    items: items(text.to_string(), 1),
                    ..Default::default()
                });
            }
            if let Some(t) = flag("--apps") {
                // "Media:FM,TuneIn;Phone:Recent,Contacts": screens with their rows, by hand
                b.apps =
                    t.split(';')
                        .enumerate()
                        .map(|(i, sc)| {
                            let (title, rows) = sc.split_once(':').unwrap_or((sc, ""));
                            let items = rows.split(',').filter(|r| !r.is_empty()).enumerate().map(
                                |(k, r)| board::Item {
                                    id: k as u32 + 1,
                                    group: k as u32 + 1,
                                    kind: 1,
                                    text: r.to_string(),
                                    ..Default::default()
                                },
                            );
                            board::Screen {
                                app: i as u32 + 1,
                                id: i as u32 + 1,
                                template: 1,
                                title: title.to_string(),
                                items: items.collect(),
                            }
                        })
                        .collect();
            }
            *seen.borrow_mut() = b.clone();
            // a route in the unit (the turn area's activation 1 or 2) puts the display into its map state (read)
            let routed = model::Car {
                background: 2,
                ..car.clone()
            };
            let car = if matches!(b.turn_on, Some(1 | 2)) {
                &routed
            } else {
                car
            };
            model::board(car, &b, &run, &mut values, &mut shown);
            if let Some(m) = menu.get() {
                model::menu(car, &b, &run, &m, &mut values, &mut shown);
            }
            if let Some(h) = &hud_state {
                hud::put(h, car.speed, car.mph, &b, &run, &mut values, &mut shown);
            }
            stage.shown = Some(shown);
            // the start-up animations' state for this display mode, as the program sets it; --crank MS: the needles' sweep
            anim::startup(stage, car.display_mode, crank.get(), &mut values);
            if let Some(a) = hud_state.as_ref().and_then(hud::cruise_animation) {
                anim::apply(stage, &a, "", None, &mut values);
            }
            // the map view ("extended mode"): the dials shrink and move apart (the animation's end; at its start else)
            if (3..=8).contains(&car.display_mode) {
                anim::apply(
                    stage,
                    "Animation_ExtendedMode",
                    "",
                    if car.background == 2 { None } else { Some(0.0) },
                    &mut values,
                );
            }
            // the app menu's picture slides up into the right dial and its groups switch on (the animation's end)
            let open = menu.get().is_some()
                && stage
                    .shown
                    .as_ref()
                    .is_some_and(|s| s.contains("Scene_AppsNormal"));
            anim::apply(
                stage,
                "Animation_AppScreen_Open",
                "",
                if open { None } else { Some(0.0) },
                &mut values,
            );
            widgets::apply(stage, &values);
            layout::run(stage);
            // the map: the unit's picture for the driver display, 640x480, behind the windows while the map shows
            stage.video = match (car.background, &map_file) {
                (2, Some(f)) => bitmap::read_ppm(f).ok().map(std::rc::Rc::new),
                _ => None,
            };
        };
    // the fonts are in another partition's library: beside the first by default
    let fonts = || {
        assetlib::Lib::open(
            &flag("--fonts")
                .map(PathBuf::from)
                .unwrap_or_else(|| lib.with_file_name("swp7.lib")),
        )
        .ok()
    };
    let t0 = std::time::Instant::now();
    match args.first().map(String::as_str) {
        Some("render") => {
            let out = args.get(1).filter(|a| !a.starts_with("--")).ok_or("render OUT.png")?;
            let mut stage = render::Stage::new(assetlib::Lib::open(&lib)?, fonts())?;
            put(&mut stage, &car(None));
            stage.begin();
            let t1 = std::time::Instant::now();
            let im = match flag("--target") {
                Some(t) => {
                    let full = stage.lib.names_of(assetlib::TARGET).iter().find(|n| scene::last(n) == t).map(|s| s.to_string()).ok_or(format!("no render target {t}"))?;
                    {
                        let t = stage.target(&full, 0).ok_or("that target has no size")?;
                        bitmap::Image { w: t.w, h: t.h, px: t.px.clone() }
                    }
                }
                None => stage.screen(screen, sw, sh, windows),
            };
            bitmap::write_png(std::path::Path::new(out), &im)?;
            for n in &stage.notes {
                eprintln!("note: {n}");
            }
            eprintln!("{out}: {}x{}, loaded in {:.2} s, drawn in {:.3} s", im.w, im.h, (t1 - t0).as_secs_f32(), t1.elapsed().as_secs_f32());
            Ok(())
        }
        #[cfg(not(feature = "window"))]
        Some("window") => Err("this build has no window (it was built without the feature `window`)".into()),
        // frames OUT.ppm: the same display without a window, for a program that shows it itself (the emulator's
        // panel). Each new picture replaces the file (P6, half size); the steering-wheel keys come as words on
        // the standard input (menu, left, right, up, down, ok), and its end ends this.
        #[allow(unreachable_patterns)] // "window" is taken above in a build without one
        Some(mode @ ("window" | "frames")) => {
            // The display in a window. The car's speed is the emulator's (OUT/speed.now, km/h, which `ihu speed`
            // moves), or --speed. The display's program does not damp the needle (read); the car's sender does.
            let fixed: Option<f32> = num("--speed");
            let lib = assetlib::Lib::open(&lib)?;
            let mut stage = render::Stage::new(lib, fonts())?;
            let (w, h) = (sw, sh);
            let frames_to = if mode == "frames" { Some(args.get(1).filter(|a| !a.starts_with("--")).map(PathBuf::from).ok_or("frames OUT.ppm")?) } else { None };
            let words = frames_to.is_some().then(|| {
                let (tx, rx) = std::sync::mpsc::channel::<String>();
                std::thread::spawn(move || {
                    for l in std::io::stdin().lines() {
                        let Ok(l) = l else { break };
                        if tx.send(l.trim().to_string()).is_err() {
                            break;
                        }
                    }
                });
                rx
            });
            #[cfg(feature = "window")]
            let mut win = match frames_to {
                Some(_) => None,
                None => {
                    let scale = if hud.is_some() { minifb::Scale::X2 } else { minifb::Scale::X1 };
                    let opts = minifb::WindowOptions { resize: true, scale, scale_mode: minifb::ScaleMode::AspectRatioStretch, ..Default::default() };
                    let mut win = minifb::Window::new(if hud.is_some() { "Head-up display (stand-in)" } else { "Driver display (stand-in)" }, w, h, opts).map_err(|e| e.to_string())?;
                    win.set_target_fps(30);
                    Some(win)
                }
            };
            #[cfg(feature = "window")]
            let mut buf = vec![0u32; w * h];
            let mut drawn = f32::NAN;
            let stamp = |f: &Option<PathBuf>| f.as_ref().and_then(|f| std::fs::metadata(f).ok()).and_then(|m| m.modified().ok());
            let mut map_seen = (None, None);
            let timing = has("--timing");
            let sweep = has("--sweep").then(std::time::Instant::now);
            // The steering wheel's right keys on the keyboard: M opens and closes the app menu, the arrows move in
            // it, Enter confirms. Beside a running unit (--board live) a move and a confirmation are reported to
            // the unit as the display does it (0A03: the screen's id, its app, the row's group, 0 moved / 1
            // confirmed), through the emulator's stand-in: a line of hex in the run folder's dim.ask.
            let report = |m: &model::Menu, action: u8| {
                let Some((id, app, group)) = m.chosen(&seen.borrow()) else { return };
                if flag("--board").is_none() || !run.join("ihu.pid").exists() {
                    return;
                }
                let msg = [0, 0xba, 0x0a, 0x03, 0, 0, 0, 0x0e, 0xba, 0x03, 0x01, 0, 0x02, 0x01, 0x01, 0xff, 0, (id >> 8) as u8, id as u8, app as u8, group as u8, action];
                // one whole line added at the file's end; the stand-in takes the file away before it reads it
                use std::io::Write;
                let line = msg.iter().map(|b| format!("{b:02x}")).collect::<String>() + "\n";
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(run.join("dim.ask")) {
                    let _ = f.write_all(line.as_bytes());
                }
            };
            let mut menu_drawn = menu.get();
            let mut closes = None;
            loop {
                // the keys of this round: (menu, right - left, down - up, confirm)
                let (mut key_menu, mut step, mut key_ok, mut over) = (false, (0i32, 0i32), false, false);
                if let Some(rx) = &words {
                    loop {
                        match rx.try_recv() {
                            Ok(word) => match word.as_str() {
                                "menu" => key_menu = true,
                                "left" => step.0 -= 1,
                                "right" => step.0 += 1,
                                "up" => step.1 -= 1,
                                "down" => step.1 += 1,
                                "ok" => key_ok = true,
                                _ => {}
                            },
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                over = true;
                                break;
                            }
                        }
                    }
                }
                #[cfg(feature = "window")]
                if let Some(win) = &win {
                    use minifb::{Key, KeyRepeat};
                    let press = |k: Key| win.is_key_pressed(k, KeyRepeat::Yes);
                    over = !win.is_open() || win.is_key_down(Key::Escape);
                    key_menu = win.is_key_pressed(Key::M, KeyRepeat::No);
                    step = (i32::from(press(Key::Right)) - i32::from(press(Key::Left)), i32::from(press(Key::Down)) - i32::from(press(Key::Up)));
                    key_ok = win.is_key_pressed(Key::Enter, KeyRepeat::No);
                }
                if over {
                    break;
                }
                // speed.now: what the car does now, in 1/256 m/s (the emulator's tool writes it for the machine)
                let now_file = || std::fs::read_to_string(run.join("speed.now")).ok().and_then(|t| t.split_whitespace().next().and_then(|v| v.parse::<f32>().ok())).map(|raw| raw / 256.0 * 3.6);
                let want = fixed.or_else(now_file).unwrap_or(0.0);
                let shown = want;
                let map_now = (stamp(&map_file), stamp(&Some(run.join("dim.state"))));
                let sweeping = sweep.map(|t| t.elapsed().as_secs_f32() * 1000.0).filter(|ms| *ms < 3500.0);
                let ending = sweeping.is_none() && crank.get().is_some() && sweep.is_some();
                crank.set(sweeping.or(if sweep.is_some() { None } else { crank.get() }));
                // the unit closes the app screen (it does after a confirmed choice): the menu goes
                // (counted from the first board that was read); a notification closes the menu too (read)
                if !drawn.is_nan() {
                    let now = seen.borrow().closes;
                    if closes.is_some_and(|c| c != now) || !seen.borrow().notes.is_empty() {
                        menu.set(None);
                    }
                    closes = Some(now);
                }
                let noted = !seen.borrow().notes.is_empty();
                if noted {
                    // the menu key does nothing while a notification is current
                } else if key_menu {
                    menu.set(if menu.get().is_some() { None } else { Some(model::Menu { tab: usize::from(!seen.borrow().apps.is_empty()), ..Default::default() }) });
                } else if let Some(mut m) = menu.get() {
                    if step != (0, 0) {
                        let before = m;
                        m.step(&seen.borrow(), step.0, step.1);
                        if m != before {
                            menu.set(Some(m));
                            report(&m, 0);
                        }
                    }
                    if key_ok {
                        report(&m, 1);
                    }
                }
                if shown != drawn || map_now != map_seen || sweeping.is_some() || ending || menu.get() != menu_drawn {
                    (drawn, map_seen, menu_drawn) = (shown, map_now, menu.get());
                    put(&mut stage, &car(Some(shown)));
                    stage.begin();
                    let t = std::time::Instant::now();
                    let im = stage.screen(screen, w, h, windows);
                    if timing {
                        eprintln!("{shown:6.1} km/h: {} targets drawn, {:.1} ms", stage.drawn, t.elapsed().as_secs_f32() * 1000.0);
                    }
                    if let Some(file) = &frames_to {
                        // half size, each point the mean of four; written beside and renamed, so a reader never
                        // sees half a picture
                        // (the head-up display's small picture goes out whole)
                        let k = if hud.is_some() { 1 } else { 2 };
                        let mut d = format!("P6\n{} {}\n255\n", w / k, h / k).into_bytes();
                        for y in 0..h / k {
                            for x in 0..w / k {
                                let at = |dx: usize, dy: usize| &im.px[(y * k + dy.min(k - 1)) * w + x * k + dx.min(k - 1)];
                                for ch in 0..3 {
                                    let v = (at(0, 0)[ch] + at(1, 0)[ch] + at(0, 1)[ch] + at(1, 1)[ch]) / 4.0;
                                    d.push((v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                                }
                            }
                        }
                        let tmp = file.with_extension("tmp");
                        std::fs::write(&tmp, d).and_then(|_| std::fs::rename(&tmp, file)).map_err(|e| format!("{}: {e}", file.display()))?;
                    }
                    #[cfg(feature = "window")]
                    if win.is_some() {
                        for (b, p) in buf.iter_mut().zip(&im.px) {
                            let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                            *b = c(p[0]) << 16 | c(p[1]) << 8 | c(p[2]);
                        }
                    }
                }
                #[cfg(feature = "window")]
                if let Some(win) = &mut win {
                    win.update_with_buffer(&buf, w, h).map_err(|e| e.to_string())?;
                }
                if frames_to.is_some() {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            Ok(())
        }
        Some("tree") => {
            // a scene as the library has it, with every property
            let part = args.get(1).ok_or("tree SCENENAMEPART")?;
            let stage = render::Stage::new(assetlib::Lib::open(&lib)?, fonts())?;
            fn show(n: &scene::Node, depth: usize) {
                let p = |v: &[(String, String)]| v.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
                println!("{}{:x} \"{}\" at {},{} rot {} pivot {},{}{} order {} {{{}}}", "  ".repeat(depth), n.kind, n.name, n.x, n.y, n.rot, n.px, n.py, if n.enabled { String::new() } else { " OFF".to_string() } + &if (n.sx, n.sy) == (1.0, 1.0) { String::new() } else { format!(" scale {},{}", n.sx, n.sy) }, n.order, p(&n.props));
                for e in &n.effects {
                    println!("{}  * {}: {}", "  ".repeat(depth), e.class, p(&e.props));
                }
                for c in &n.children {
                    show(c, depth + 1);
                }
            }
            for (name, sc) in stage.scenes.iter().filter(|(n, _)| n.contains(part.as_str())) {
                println!("== {name}");
                show(&sc.root, 0);
                for w in &sc.widgets {
                    println!("  widget {} ({}): {}", w.name, w.class, w.props.iter().map(|(k, v)| format!("{k}={}", v.rsplit('/').next().unwrap_or(v))).collect::<Vec<_>>().join(", "));
                }
            }
            Ok(())
        }
        Some("list") => {
            let l = assetlib::Lib::open(&lib)?;
            let ty = match args.get(1).map(String::as_str) {
                Some("scenes") => assetlib::SCENE,
                Some("targets") => assetlib::TARGET,
                Some("bitmaps") => assetlib::BITMAP,
                _ => return Err("list scenes, targets or bitmaps".into()),
            };
            for n in l.names_of(ty) {
                println!("{n}");
            }
            Ok(())
        }
        _ => Err("ihu-dim render OUT.png [--speed KMH] [--rpm N] [--turn left|right|both] [--right N] ...\nihu-dim window [-o RUNFOLDER]\nihu-dim frames OUT.ppm [-o RUNFOLDER]   (no window: pictures into the file, keys as words on stdin)\nihu-dim tree SCENEPART\nihu-dim list scenes|targets|bitmaps\n(all flags: the head of dim/src/main.rs, or dim/README.md)".into()),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ihu-dim: {e}");
        std::process::exit(1);
    }
}
