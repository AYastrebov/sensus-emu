//! What the car tells the unit besides speed and place: the messages its vehicle processor sends unasked. `ihu car`
//! adds them, as hex, to OUT/car.send, and the machine's stand-in sends each line once (machine/ihu_sub.h,
//! `sub_said`). The layouts are read from the unit's programs (notes/subcpu-car-state.md); what the emulated unit
//! did with each is in the README.
use crate::conf::{err, Res};
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn file(out: &Path) -> PathBuf {
    out.join("car.send")
}

/// One message: the command and its data.
pub type Message = Vec<u8>;

fn number(what: &str, text: Option<&String>, low: u32, high: u32) -> Res<u32> {
    let n: u32 = text.ok_or(format!("{what} takes a number, {low} to {high}"))?.parse().map_err(|_| format!("{what} takes a number, {low} to {high}"))?;
    if !(low..=high).contains(&n) {
        return err(format!("{what}: {low} to {high}"));
    }
    Ok(n)
}

/// The messages for `ihu car WHAT VALUE...`.
pub fn messages(words: &[String]) -> Res<Vec<Message>> {
    let what = words.first().map(String::as_str).unwrap_or("");
    let value = words.get(1);
    let on = |yes: &str, no: &str| match value.map(String::as_str) {
        Some(v) if v == yes => Ok(true),
        Some(v) if v == no => Ok(false),
        _ => err(format!("car {what}: {yes} or {no}")),
    };
    Ok(match what {
        // two messages of opposite sense: AD96 (0 night) is for the apps and the brightness, B281 (1 night) for
        // the launcher and what GetNightMode gives
        "night" => {
            let night = on("on", "off")?;
            vec![vec![0xad, 0x96, !night as u8], vec![0xb2, 0x81, night as u8]]
        }
        "dim" => vec![vec![0xad, 0x97, number("car dim", value, 0, 15)? as u8]],
        // on/off, ignition, back light, infotainment on, usage mode, car mode, two more
        "mode" => vec![vec![0x85, 0x85, 1, 1, 1, 1, number("car mode", value, 0, 4)? as u8, 0, 0, 0]],
        // AE86 to AE89, one wheel each, in steps of 2.5 kPa
        "tyres" => {
            let mut kpa = Vec::new();
            for i in 1..words.len().min(5) {
                kpa.push(number("car tyres (kPa)", words.get(i), 0, 635)?);
            }
            if kpa.is_empty() {
                return err("car tyres takes one pressure for all wheels or four, in kPa (240)");
            }
            (0..4u8).map(|w| vec![0xae, 0x86 + w, (kpa[(w as usize).min(kpa.len() - 1)] as f64 / 2.5).round() as u8, 0, 0]).collect()
        }
        // u16 big-endian, then the unit: 0 km, else miles; FFFF is "no value" (notes/car-values.md)
        "range" => {
            if value.map(String::as_str) == Some("none") {
                return Ok(vec![vec![0xb3, 0x8e, 0xff, 0xff, 0]]);
            }
            let n = number("car range", value, 0, 65534)?;
            let miles = match words.get(2).map(String::as_str) {
                None | Some("km") => 0,
                Some("mi") => 1,
                _ => return err("car range N [km|mi], or car range none"),
            };
            vec![vec![0xb3, 0x8e, (n >> 8) as u8, n as u8, miles]]
        }
        // km, 3 bytes low first; the stand-in counts on from it while the car drives
        "odometer" => {
            let n = number("car odometer (km)", value, 0, 999_999)?;
            vec![vec![0xad, 0x94, n as u8, (n >> 8) as u8, (n >> 16) as u8]]
        }
        // the two low-fuel flags: the indication, and the warning after it
        "fuel" => {
            let (low, warn) = match value.map(String::as_str) {
                Some("ok") => (0, 0),
                Some("low") => (1, 0),
                Some("warn") => (1, 1),
                _ => return err("car fuel: ok, low or warn (the unit gets no fuel level, only these two flags)"),
            };
            vec![vec![0xae, 0x99, low], vec![0xae, 0x9a, warn]]
        }
        // km/h; the stand-in sends its own while the car drives
        "average" => {
            let n = number("car average (km/h)", value, 0, 400)?;
            vec![vec![0x12, 0x90, (n >> 8) as u8, n as u8, 0]]
        }
        "trip" => match value.map(String::as_str) {
            Some("new") => vec![vec![0xaf, 0x87, 1]],
            _ => return err("car trip new: the trip computer starts a new trip"),
        },
        "doors" => {
            let open = on("open", "shut")?;
            vec![vec![0x53, 0x86, if open { 0x11 } else { 0 }, if open { 0x11 } else { 0 }, 0]]
        }
        "raw" => {
            let mut m = Vec::new();
            for w in &words[1..] {
                if w.len() % 2 != 0 || !w.chars().all(|c| c.is_ascii_hexdigit()) {
                    return err(format!("car raw: {w} is not hex bytes (AD96 00)"));
                }
                for i in (0..w.len()).step_by(2) {
                    m.push(u8::from_str_radix(&w[i..i + 2], 16).unwrap());
                }
            }
            if m.len() < 2 || m.len() > 250 {
                return err("car raw takes the command and its data as hex: ihu car raw AD96 00");
            }
            vec![m]
        }
        _ => return err("car: night on|off, dim 0..15, mode 0..4, tyres KPA [KPA KPA KPA], range N [km|mi]|none, odometer KM, fuel ok|low|warn, average KMH, trip new, doors open|shut, raw CMD BYTES..."),
    })
}

/// Hand one message to the machine of the run in `out`; returns it as it was written.
pub fn say(out: &Path, m: &Message) -> Res<String> {
    let line = m.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file(out)).map_err(|e| e.to_string())?;
    // one write for a line: the machine takes only whole lines
    f.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())?;
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(words: &[&str]) -> Res<Vec<Message>> {
        messages(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_messages_are_as_the_note_has_them() {
        assert_eq!(m(&["night", "on"]).unwrap(), vec![vec![0xad, 0x96, 0], vec![0xb2, 0x81, 1]]);
        assert_eq!(m(&["night", "off"]).unwrap(), vec![vec![0xad, 0x96, 1], vec![0xb2, 0x81, 0]]);
        assert_eq!(m(&["dim", "10"]).unwrap(), vec![vec![0xad, 0x97, 10]]);
        assert_eq!(m(&["mode", "4"]).unwrap(), vec![vec![0x85, 0x85, 1, 1, 1, 1, 4, 0, 0, 0]]);
        assert_eq!(m(&["tyres", "240"]).unwrap()[3], vec![0xae, 0x89, 0x60, 0, 0]);
        assert_eq!(m(&["tyres", "240", "250", "180", "0"]).unwrap().iter().map(|t| t[2]).collect::<Vec<_>>(), vec![96, 100, 72, 0]);
        assert_eq!(m(&["range", "520"]).unwrap(), vec![vec![0xb3, 0x8e, 2, 8, 0]]);
        assert_eq!(m(&["raw", "AD96", "00"]).unwrap(), vec![vec![0xad, 0x96, 0]]);
        assert_eq!(m(&["range", "none"]).unwrap(), vec![vec![0xb3, 0x8e, 0xff, 0xff, 0]]);
        assert_eq!(m(&["range", "300", "mi"]).unwrap(), vec![vec![0xb3, 0x8e, 1, 0x2c, 1]]);
        assert_eq!(m(&["odometer", "123456"]).unwrap(), vec![vec![0xad, 0x94, 0x40, 0xe2, 0x01]]);
        assert_eq!(m(&["fuel", "warn"]).unwrap(), vec![vec![0xae, 0x99, 1], vec![0xae, 0x9a, 1]]);
        assert_eq!(m(&["fuel", "ok"]).unwrap(), vec![vec![0xae, 0x99, 0], vec![0xae, 0x9a, 0]]);
        assert_eq!(m(&["average", "60"]).unwrap(), vec![vec![0x12, 0x90, 0, 60, 0]]);
        assert_eq!(m(&["trip", "new"]).unwrap(), vec![vec![0xaf, 0x87, 1]]);
    }

    #[test]
    fn what_is_not_a_value_is_refused() {
        for bad in [&["night"][..], &["night", "maybe"], &["dim", "16"], &["mode", "13"], &["tyres"], &["tyres", "9000"], &["raw", "A"], &["raw", "zz00"], &["fuel", "1"], &["range", "5", "yards"], &["odometer", "1000000"], &["trip"], &[]] {
            assert!(m(bad).is_err(), "{bad:?}");
        }
    }
}
