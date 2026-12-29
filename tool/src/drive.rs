//! The car's movement: where it is, which way it points and how fast it goes, at any moment of a run.
//!
//! One source for both stand-ins: the modem's position messages (vcm.rs) and the vehicle processor's speed message
//! (machine/ihu_sub.h, which reads the file this writes). The car follows a route at the speed that is set, and
//! changes speed as a car does, not at once. Standing still is speed 0: the car stays where it is on the route.
//! It does not move before the machine is up (`Drive::go`), so a speed given at the start is not driven while
//! there is no unit to hear of it.
//!
//! Time here is this PC's. The unit's own clock runs slower (a tenth with four processors, more with much
//! logging), so speed times the unit's time is less than the way the car has gone. The position and the time of
//! the modem's messages agree with each other; nothing is done about the rest.
//!
//!   OUT/speed       km/h, written by `ihu speed N` or the panel while the unit runs; read here twice a second
//!   OUT/speed.now   what the car does now, for the machine: speed in 1/256 m/s, as a number
use crate::conf::{err, Res, Settings};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// a longitude brought back between -180 and 180
fn wrap(lon: f64) -> f64 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

const EARTH: f64 = 6_371_000.0;
/// how fast the speed changes, m/s each second: a brisk car, a firm brake
const GAIN: f64 = 2.5;
const BRAKE: f64 = 4.0;
pub const TOP_KMH: f64 = 250.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fix {
    pub lat: f64,
    pub lon: f64,
    /// degrees from north, clockwise
    pub heading: f64,
    /// m/s
    pub speed: f64,
}

fn metres(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la, lb) = (a.0.to_radians(), b.0.to_radians());
    let h = ((lb - la) / 2.0).sin().powi(2) + la.cos() * lb.cos() * ((b.1 - a.1).to_radians() / 2.0).sin().powi(2);
    2.0 * EARTH * h.sqrt().min(1.0).asin()
}
fn bearing(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la, lb, dl) = (a.0.to_radians(), b.0.to_radians(), (b.1 - a.1).to_radians());
    (dl.sin() * lb.cos()).atan2(la.cos() * lb.sin() - la.sin() * lb.cos() * dl.cos()).to_degrees().rem_euclid(360.0)
}

/// A way to drive: points in order. Closed (the last point is the first again) it is driven round and round;
/// open, the car turns at each end and drives back.
#[derive(Clone, Debug)]
pub struct Route {
    points: Vec<(f64, f64)>,
    /// distance from the start to each point
    at: Vec<f64>,
    closed: bool,
}
impl Route {
    pub fn new(mut points: Vec<(f64, f64)>) -> Res<Route> {
        points.dedup();
        if points.len() < 2 {
            return err("a route needs two different points at least");
        }
        if let Some(p) = points.iter().find(|p| !(-90.0..=90.0).contains(&p.0) || !(-180.0..=180.0).contains(&p.1)) {
            return err(format!("a route point {}, {} is not on the earth (latitude first, then longitude)", p.0, p.1));
        }
        // ends less than 30 m apart: meant as a round
        let closed = points.len() > 2 && metres(points[0], *points.last().unwrap()) < 30.0;
        if closed {
            *points.last_mut().unwrap() = points[0];
        }
        let mut at = vec![0.0];
        for w in points.windows(2) {
            at.push(at.last().unwrap() + metres(w[0], w[1]));
        }
        if *at.last().unwrap() < 20.0 {
            return err("the route is shorter than 20 m");
        }
        Ok(Route { points, at, closed })
    }
    /// a round of 2 km through a place, starting there towards the east: what the car drives when no route is given
    pub fn round(lat: f64, lon: f64) -> Route {
        let r = 2000.0 / std::f64::consts::TAU;
        // at a pole there is no room north or south of the place: the round is then drawn a little away from it
        let lat = lat.clamp(-89.9, 89.9);
        let centre = (lat + (r / EARTH).to_degrees(), lon);
        let n = 72;
        let points = (0..=n)
            .map(|i| {
                // from the south point of the circle, counter-clockwise: east first
                let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * i as f64 / n as f64;
                // at the date line the round goes over it: 180.003 is -179.997
                (centre.0 + (r * a.sin() / EARTH).to_degrees(), wrap(centre.1 + (r * a.cos() / (EARTH * centre.0.to_radians().cos().max(0.01))).to_degrees()))
            })
            .collect();
        Route::new(points).expect("a circle is a route")
    }
    /// from a file: a GPX track or route, or lines of "latitude, longitude" (decimal degrees; # starts a comment)
    pub fn read(file: &Path) -> Res<Route> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("route {}: {e}", file.display()))?;
        let mut points = vec![];
        if text.contains("<gpx") {
            let tag = regex::Regex::new(r#"<(?:trkpt|rtept)\b([^>]*)>"#).unwrap();
            let attr = |a: &str, name: &str| regex::Regex::new(&format!(r#"\b{name}\s*=\s*["']([-+0-9.eE]+)["']"#)).unwrap().captures(a).and_then(|c| c[1].parse::<f64>().ok());
            for c in tag.captures_iter(&text) {
                match (attr(&c[1], "lat"), attr(&c[1], "lon")) {
                    (Some(lat), Some(lon)) => points.push((lat, lon)),
                    _ => return err(format!("route {}: a point without lat and lon", file.display())),
                }
            }
            if points.is_empty() {
                return err(format!("route {}: a GPX file with no track or route points (waypoints alone give no order)", file.display()));
            }
        } else {
            for (n, l) in text.lines().enumerate() {
                let l = l.split('#').next().unwrap().trim();
                if l.is_empty() {
                    continue;
                }
                // exactly two numbers: with anything more or less the line means something else than we would
                // read ("57,7 11,97" with decimal commas would become the place 57, 7)
                let words: Vec<&str> = l.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|x| !x.is_empty()).collect();
                let v: Vec<f64> = words.iter().filter_map(|x| x.parse().ok()).collect();
                if words.len() != 2 || v.len() != 2 {
                    return err(format!(
                        "route {} line {}: \"{l}\" is not \"latitude, longitude\": two numbers with decimal points, as in 57.7089, 11.9746",
                        file.display(),
                        n + 1
                    ));
                }
                points.push((v[0], v[1]));
            }
        }
        Route::new(points).map_err(|e| format!("route {}: {e}", file.display()))
    }
    pub fn length(&self) -> f64 {
        *self.at.last().unwrap()
    }
    /// the place and the direction after `d` metres of driving
    pub fn place(&self, d: f64) -> (f64, f64, f64) {
        let total = self.length();
        let (along, back) = if self.closed {
            (d.rem_euclid(total), false)
        } else {
            let x = d.rem_euclid(2.0 * total);
            if x <= total { (x, false) } else { (2.0 * total - x, true) }
        };
        let i = self.at.partition_point(|&a| a <= along).clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[i - 1], self.points[i]);
        let part = ((along - self.at[i - 1]) / (self.at[i] - self.at[i - 1]).max(1e-9)).clamp(0.0, 1.0);
        let heading = if back { bearing(b, a) } else { bearing(a, b) };
        // the short way round the earth: from 179.9 to -179.9 is 0.2 degrees, not 359.8
        let east = wrap(b.1 - a.1);
        (a.0 + (b.0 - a.0) * part, wrap(a.1 + east * part), heading)
    }
}

struct Moving {
    distance: f64,
    speed: f64,
    target: f64,
    /// the machine is up: time counts from the next `now`
    going: bool,
    last: Option<Instant>,
}

pub struct Drive {
    route: Route,
    state: Mutex<Moving>,
}
impl Drive {
    pub fn new(route: Route, kmh: f64) -> Drive {
        Drive { route, state: Mutex::new(Moving { distance: 0.0, speed: 0.0, target: kmh.clamp(0.0, TOP_KMH) / 3.6, going: false, last: None }) }
    }
    /// The machine is up: from the next `now` on the car's time runs. Before that it stands at the route's start,
    /// whatever speed is set. More than one call does no harm.
    pub fn go(&self) {
        self.state.lock().unwrap().going = true;
    }
    pub fn set_kmh(&self, kmh: f64) {
        self.state.lock().unwrap().target = kmh.clamp(0.0, TOP_KMH) / 3.6;
    }
    /// let `dt` seconds pass: the speed moves towards the one that is set, the car along its route
    fn step(m: &mut Moving, dt: f64) {
        let before = m.speed;
        let rate = if m.target > before { GAIN } else { BRAKE };
        // the part of dt in which the speed still changes; the rest is driven at the speed that is set
        let changing = ((m.target - before).abs() / rate).min(dt);
        m.speed = if changing < dt { m.target } else if m.target > before { before + GAIN * dt } else { before - BRAKE * dt };
        m.distance += (before + m.speed) / 2.0 * changing + m.speed * (dt - changing);
    }
    pub fn now(&self) -> Fix {
        let mut m = self.state.lock().unwrap();
        if m.going {
            let dt = m.last.map(|l| l.elapsed().as_secs_f64().min(5.0)).unwrap_or(0.0);
            m.last = Some(Instant::now());
            Drive::step(&mut m, dt);
        }
        let (lat, lon, heading) = self.route.place(m.distance);
        Fix { lat, lon, heading, speed: m.speed }
    }
}

pub struct Handle {
    pub drive: Arc<Drive>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Handle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn speed_file(out: &Path) -> PathBuf {
    out.join("speed")
}
pub fn now_file(out: &Path) -> PathBuf {
    out.join("speed.now")
}

/// the route of these settings: a file, or the round through the set position
pub fn route(set: &Settings) -> Res<Route> {
    if set.route.is_empty() { Ok(Route::round(set.latitude, set.longitude)) } else { Route::read(Path::new(&set.route)) }
}

/// Start the car of a run. A thread keeps OUT/speed.now current for the machine and takes a new speed from OUT/speed.
pub fn start(set: &Settings, out: &Path) -> Res<Handle> {
    let drive = Arc::new(Drive::new(route(set)?, set.speed));
    let _ = std::fs::remove_file(speed_file(out));
    // The machine is up when its control socket is there: from then on the car's time runs. One left by a run
    // that was killed would say so too early (the start removes it as well, a moment after this).
    let up = out.join("qmp.sock");
    let _ = std::fs::remove_file(&up);
    let stop = Arc::new(AtomicBool::new(false));
    let (d, flag, out) = (drive.clone(), stop.clone(), out.to_path_buf());
    let thread = std::thread::spawn(move || {
        let mut said = String::new();
        let mut going = false;
        while !flag.load(Ordering::Relaxed) {
            if !going && up.exists() {
                d.go();
                going = true;
            }
            if let Ok(t) = std::fs::read_to_string(speed_file(&out)) {
                if t != said {
                    if let Ok(kmh) = t.trim().parse::<f64>() {
                        d.set_kmh(kmh);
                    }
                    said = t;
                }
            }
            let raw = (d.now().speed * 256.0).round() as u32;
            // written beside and moved into place: the machine never reads half a number
            let tmp = out.join("speed.now.tmp");
            if std::fs::write(&tmp, raw.to_string()).is_ok() {
                let _ = std::fs::rename(&tmp, now_file(&out));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let _ = std::fs::remove_file(now_file(&out));
    });
    Ok(Handle { drive, stop, thread: Some(thread) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_and_directions() {
        let (a, north, east) = ((57.7, 11.97), (57.709, 11.97), (57.7, 11.99));
        assert!((metres(a, north) - 1000.8).abs() < 2.0);
        assert!(bearing(a, north).abs() < 0.01 && (bearing(a, east) - 90.0).abs() < 0.1 && (bearing(north, a) - 180.0).abs() < 0.01);
    }

    #[test]
    fn the_default_round_starts_at_the_place_and_comes_back() {
        let r = Route::round(57.7089, 11.9746);
        assert!((r.length() - 2000.0).abs() < 5.0, "{}", r.length());
        let (lat, lon, heading) = r.place(0.0);
        assert!(metres((lat, lon), (57.7089, 11.9746)) < 1.0 && (heading - 90.0).abs() < 5.0, "{heading}");
        let half = r.place(r.length() / 2.0);
        assert!((metres((half.0, half.1), (57.7089, 11.9746)) - 636.6).abs() < 5.0 && (half.2 - 270.0).abs() < 5.0);
        let again = r.place(r.length() * 3.0 + 1.0);
        assert!(metres((again.0, again.1), (57.7089, 11.9746)) < 2.0);
    }

    #[test]
    fn an_open_route_is_driven_back() {
        let r = Route::new(vec![(57.7, 11.97), (57.709, 11.97)]).unwrap();
        let out = r.place(600.0);
        let back = r.place(r.length() + 400.0);
        assert!(out.2.abs() < 0.01 && (back.2 - 180.0).abs() < 0.01);
        assert!(metres((out.0, out.1), (back.0, back.1)) < 2.0);
        assert!(Route::new(vec![(57.7, 11.97)]).is_err() && Route::new(vec![(157.7, 11.97), (57.0, 11.0)]).is_err());
    }

    #[test]
    fn the_car_gains_and_loses_speed_like_a_car() {
        let mut m = Moving { distance: 0.0, speed: 0.0, target: 50.0 / 3.6, going: true, last: None };
        Drive::step(&mut m, 2.0);
        assert!((m.speed - 5.0).abs() < 1e-9 && (m.distance - 5.0).abs() < 1e-9);
        Drive::step(&mut m, 60.0);
        assert!((m.speed - 50.0 / 3.6).abs() < 1e-9);
        m.target = 0.0;
        Drive::step(&mut m, 1.0);
        assert!((m.speed - (50.0 / 3.6 - 4.0)).abs() < 1e-9);
        Drive::step(&mut m, 10.0);
        assert_eq!(m.speed, 0.0);
    }

    /// the speed that is set is reached inside the step: the rest of the step is driven at that speed
    #[test]
    fn a_long_step_counts_the_way_rightly() {
        let mut m = Moving { distance: 0.0, speed: 0.0, target: 1.0, going: true, last: None };
        Drive::step(&mut m, 5.0);
        // 0.4 s to 1 m/s (0.2 m), then 4.6 s at 1 m/s
        assert!((m.speed - 1.0).abs() < 1e-9 && (m.distance - 4.8).abs() < 1e-9, "{}", m.distance);
        m.target = 0.0;
        Drive::step(&mut m, 5.0);
        // 0.25 s to a stand (0.125 m), then standing
        assert!(m.speed == 0.0 && (m.distance - 4.925).abs() < 1e-9, "{}", m.distance);
        Drive::step(&mut m, 5.0);
        assert!((m.distance - 4.925).abs() < 1e-9);
    }

    #[test]
    fn the_car_stands_until_the_machine_is_up() {
        let d = Drive::new(Route::round(57.7089, 11.9746), 100.0);
        let start = d.now();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(d.now(), start);
        assert_eq!(start.speed, 0.0);
        d.go();
        d.now();
        std::thread::sleep(Duration::from_millis(30));
        let later = d.now();
        assert!(later.speed > 0.0 && later.speed < 1.0, "{}", later.speed);
    }

    #[test]
    fn the_round_at_extreme_places() {
        for (lat, lon) in [(90.0, 0.0), (-90.0, 180.0), (89.999, -180.0), (0.0, 180.0), (57.7, -180.0), (57.7, 179.999), (-89.95, 12.0)] {
            let r = Route::round(lat, lon);
            assert!(r.length() > 200.0 && r.length() < 2100.0, "{lat} {lon}: {}", r.length());
            let mut before = r.place(0.0);
            for i in 1..=200 {
                let p = r.place(r.length() * i as f64 / 200.0);
                assert!((-90.0..=90.0).contains(&p.0) && (-180.0..=180.0).contains(&p.1), "{lat} {lon}: {p:?}");
                // no jump round the earth between two places 10 m apart
                assert!(metres((before.0, before.1), (p.0, p.1)) < 30.0, "{lat} {lon}: {before:?} {p:?}");
                before = p;
            }
        }
        let (lat, lon, _) = Route::round(0.0, 180.0).place(0.0);
        assert!(metres((lat, lon), (0.0, 180.0)) < 1.0);
    }

    #[test]
    fn a_route_over_the_date_line_goes_the_short_way() {
        let r = Route::new(vec![(0.0, 179.9), (0.0, -179.9)]).unwrap();
        assert!((r.length() - 22239.0).abs() < 50.0, "{}", r.length());
        let half = r.place(r.length() / 2.0);
        assert!(half.1.abs() > 179.99 && (half.2 - 90.0).abs() < 0.01, "{half:?}");
        let quarter = r.place(r.length() / 4.0);
        assert!((quarter.1 - 179.95).abs() < 0.001, "{quarter:?}");
    }

    #[test]
    fn routes_from_files() {
        let d = std::env::temp_dir().join(format!("ihu-route-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), "# home to work\n57.7, 11.97\n57.709 11.97  # north\n\n57.709;11.99\n").unwrap();
        assert!((Route::read(&d.join("a.txt")).unwrap().length() - 2190.0).abs() < 15.0);
        std::fs::write(d.join("a.gpx"), "<gpx><trk><trkseg><trkpt lat=\"57.7\" lon=\"11.97\"><ele>3</ele></trkpt>\n<trkpt lon='11.97' lat='57.709'/></trkseg></trk></gpx>").unwrap();
        assert!((Route::read(&d.join("a.gpx")).unwrap().length() - 1000.8).abs() < 2.0);
        std::fs::write(d.join("b.txt"), "57.7, 11.97\nnorth of it\n").unwrap();
        assert!(Route::read(&d.join("b.txt")).unwrap_err().contains("line 2"));
        // decimal commas, a third number, one number, a word beside two numbers: all refused, with the line
        for (n, bad) in ["57,7 11,97", "57.7, 11.97, 30", "57.7", "57.7, 11.97 north", "1: 57.7 11.97"].iter().enumerate() {
            std::fs::write(d.join("d.txt"), format!("57.7, 11.97\n57.71, 11.97\n{bad}\n")).unwrap();
            let e = Route::read(&d.join("d.txt")).unwrap_err();
            assert!(e.contains("line 3") && e.contains("decimal points"), "{n}: {e}");
        }
        std::fs::write(d.join("e.txt"), "57.7\t11.97\n  57.71 ; 11.97 # with a comment\n").unwrap();
        assert!(Route::read(&d.join("e.txt")).is_ok());
        std::fs::write(d.join("c.gpx"), "<gpx><wpt lat=\"1\" lon=\"2\"/></gpx>").unwrap();
        assert!(Route::read(&d.join("c.gpx")).is_err() && Route::read(&d.join("none")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
