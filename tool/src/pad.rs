//! An Xbox One S pad on the unit's USB (machine/ihu_pad.h), for work on a driver for it. It follows a pad of this
//! PC, or is driven from here: `ihu pad press A`.
use crate::conf::{err, Res};
use std::path::{Path, PathBuf};

/// the first host's OHCI: a pad is a full speed device
const DEVICE: &str = "ihu-pad,id=pad,bus=usb-bus.1";
/// button, byte of the report, bit
const BUTTONS: &[(&str, usize, u8)] = &[
    ("menu", 0, 0x04), ("view", 0, 0x08), ("a", 0, 0x10), ("b", 0, 0x20), ("x", 0, 0x40), ("y", 0, 0x80),
    ("up", 1, 0x01), ("down", 1, 0x02), ("left", 1, 0x04), ("right", 1, 0x08), ("lb", 1, 0x10), ("rb", 1, 0x20), ("ls", 1, 0x40), ("rs", 1, 0x80),
];
/// analogue control, byte of the report, smallest and largest value
const AXES: &[(&str, usize, i32, i32)] = &[("lt", 2, 0, 1023), ("rt", 4, 0, 1023), ("lx", 6, -32768, 32767), ("ly", 8, -32768, 32767), ("rx", 10, -32768, 32767), ("ry", 12, -32768, 32767)];

/// The report for what is held: names of buttons, and NAME=VALUE for triggers and sticks (up and right are positive).
fn report(held: &[String]) -> Res<[u8; 14]> {
    let mut r = [0; 14];
    for word in held {
        let w = word.to_lowercase();
        if let Some((name, value)) = w.split_once('=') {
            let Some(&(_, at, low, high)) = AXES.iter().find(|a| a.0 == name) else { return err(format!("{word}: lt, rt (0 to 1023), lx, ly, rx or ry (-32768 to 32767)")) };
            let v: i32 = value.parse().map_err(|_| format!("{word}: not a number"))?;
            if v < low || v > high {
                return err(format!("{word}: {low} to {high}"));
            }
            r[at..at + 2].copy_from_slice(&(v as i16).to_le_bytes());
        } else {
            let Some(&(_, at, bit)) = BUTTONS.iter().find(|b| b.0 == w) else {
                return err(format!("{word}: no such button. {}; or lt=, rt=, lx=, ly=, rx=, ry=", BUTTONS.iter().map(|b| b.0).collect::<Vec<_>>().join(" ")));
            };
            r[at] |= bit;
        }
    }
    Ok(r)
}

/// the pads of this PC that Linux has a driver for
fn pads() -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir("/dev/input/by-id").map(|d| d.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with("-event-joystick")).collect()).unwrap_or_default();
    l.sort();
    l
}

fn is_in(out: &Path) -> Res<bool> {
    Ok(crate::qemu::monitor(out, "info usb", 5.0)?.contains("ID: pad"))
}

/// Put the pad in. `given`: a pad of this PC to follow (its event file), "script" for none, nothing for the first there is.
pub fn plug(out: &Path, given: Option<&str>) -> Res<String> {
    if is_in(out)? {
        return err("the pad is in already: ihu pad out first");
    }
    let follow = match given {
        Some("script") => None,
        Some(p) => Some(PathBuf::from(p)),
        None => pads().into_iter().next(),
    };
    let command = format!("device_add {DEVICE}{}", follow.as_ref().map(|p| format!(",evdev={}", p.to_string_lossy().replace(',', ",,"))).unwrap_or_default());
    let answer = crate::qemu::monitor(out, &command, 10.0)?;
    if !is_in(out)? {
        return err(format!("the machine refused the pad: {}", answer.lines().filter(|l| l.contains("rror")).collect::<Vec<_>>().join(" ").trim()));
    }
    Ok(match follow {
        Some(p) => format!("pad in, following {}", p.display()),
        None => "pad in, driven by ihu pad press and ihu pad hold".into(),
    })
}

pub fn unplug(out: &Path) -> Res<String> {
    if !is_in(out)? {
        return err("no pad is in");
    }
    crate::qemu::monitor(out, "device_del pad", 10.0)?;
    let t = std::time::Instant::now();
    while is_in(out)? {
        if t.elapsed().as_secs() > 10 {
            return err("the pad did not come out within 10 s");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Ok("pad out".into())
}

/// Hold these until the next word; nothing named: all let go.
pub fn hold(out: &Path, held: &[String]) -> Res<String> {
    let hex: Vec<String> = report(held)?.iter().map(|b| format!("{b:02x}")).collect();
    let answer = crate::qemu::monitor(out, &format!("qom-set /machine/peripheral/pad report {}", hex.join(" ")), 5.0)?;
    if answer.lines().any(|l| l.contains("rror")) {
        return err("no pad is in: ihu pad in first");
    }
    Ok(if held.is_empty() { "all let go".into() } else { format!("held: {}", held.join(" ")) })
}

/// Hold these for a moment (a number at the end: milliseconds, else 150), then let go.
pub fn press(out: &Path, words: &[String]) -> Res<String> {
    let ms = words.last().and_then(|w| w.parse::<u64>().ok());
    let held = &words[..words.len() - ms.is_some() as usize];
    if held.is_empty() {
        return err("pad press BUTTON... [MS]");
    }
    hold(out, held)?;
    std::thread::sleep(std::time::Duration::from_millis(ms.unwrap_or(150).min(30_000)));
    hold(out, &[])?;
    Ok(format!("pressed: {}", held.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_of_what_is_held() {
        let r = |s: &str| report(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert_eq!(r("").unwrap(), [0; 14]);
        assert_eq!(r("A right").unwrap()[..2], [0x10, 0x08]);
        assert_eq!(r("menu lx=-32768 ry=32767 rt=1023").unwrap(), [4, 0, 0, 0, 0xff, 3, 0, 0x80, 0, 0, 0, 0, 0xff, 0x7f]);
        assert!(r("c").is_err() && r("lx=32768").is_err() && r("lt=-1").is_err() && r("a=1").is_err() && r("lx=").is_err());
    }
}
