//! Tools for work on the machine itself: which module an address belongs to, where the processor is, and the
//! table the graphics stand-in needs.
use crate::conf::{self, Res};
use std::collections::BTreeMap;
use crate::qemu;
use std::path::Path;

/// the modules of the unit's image: (base, size, name)
fn modules(unit: &str) -> Res<Vec<(u64, u64, String)>> {
    let u = crate::unit::open(unit)?;
    let image = crate::rom::Image::parse(conf::read(&u.image())?)?;
    Ok(image.modules.iter().map(|m| (m.base as u64, m.size as u64, m.name.clone())).collect())
}

/// "ADDR module+offset": the module of image C that holds a virtual address
pub fn who(mods: &[(u64, u64, String)], addr: u64) -> String {
    let mut hits: Vec<_> = mods.iter().filter(|(b, s, _)| *b <= addr && addr < b + s + 0x10000).collect();
    hits.sort_by(|a, b| b.cmp(a));
    let names: Vec<String> = hits.iter().take(2).map(|(b, _, n)| format!("{n}+{:#x}", addr - b)).collect();
    format!("{addr:08x} {}", if names.is_empty() { "?".into() } else { names.join(", ") })
}

pub fn who_all(unit: &str, addrs: &[String]) -> Res<()> {
    let m = modules(unit)?;
    for a in addrs {
        let v = u64::from_str_radix(a.trim_start_matches("0x"), 16).map_err(|_| format!("{a}: not a hexadecimal address"))?;
        println!("{}", who(&m, v));
    }
    Ok(())
}

fn hex_after(text: &str, key: &str) -> Option<u64> {
    let at = text.find(key)? + key.len();
    u64::from_str_radix(text.get(at..at + 8)?, 16).ok()
}

fn plain(text: &str) -> String {
    // the monitor's cursor movements
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Where the emulated processor is: n samples through QEMU's monitor; then registers and the code addresses on the stack.
pub fn sample(unit: &str, out: &Path, n: u32) -> Res<()> {
    let m = modules(unit)?;
    let mut pcs: BTreeMap<u64, u32> = BTreeMap::new();
    for _ in 0..n {
        if let Some(pc) = hex_after(&plain(&qemu::monitor(out, "info registers", 2.0)?), "R15=") {
            *pcs.entry(pc).or_default() += 1;
        }
    }
    let mut by: Vec<_> = pcs.into_iter().collect();
    by.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (pc, count) in by.iter().take(8) {
        println!("{count} {}", who(&m, *pc));
    }
    // whatever goes wrong from here on, also with the stop itself, it is set going again
    let looked = qemu::monitor(out, "stop", 2.0).and_then(|_| stack(&m, out));
    let going = qemu::monitor(out, "cont", 2.0).map(|_| ());
    looked.and(going)
}

/// the registers and the code addresses on the stack of a machine that stands still
fn stack(m: &[(u64, u64, String)], out: &Path) -> Res<()> {
    let r = plain(&qemu::monitor(out, "info registers", 2.0)?);
    if let (Some(a), Some(b)) = (r.find("R00"), r.find("s00")) {
        println!("{}", &r[a..b.max(a)]);
    }
    let sp = hex_after(&r, "R13=").ok_or("no stack pointer in the monitor's answer")?;
    let x = plain(&qemu::monitor(out, &format!("x /120wx {sp:#x}"), 2.0)?);
    for line in x.lines() {
        let words = line.split_once(':').map(|p| p.1).unwrap_or("");
        for w in words.split_whitespace().filter_map(|w| u64::from_str_radix(w.trim_start_matches("0x"), 16).ok()) {
            let l = who(m, w);
            if w > 0x80000000 && !l.contains('?') && !l.contains("nk.exe+0x2") {
                println!("{l}");
            }
        }
    }
    Ok(())
}
