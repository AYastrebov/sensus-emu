//! The car configuration: 256 records of 8 bytes (an id, then seven parameters) that tell the unit what the car
//! has: a head-up display (parameter 158), the gearbox, the side of the wheel. The unit keeps the block of its
//! own car in its saved settings; the vehicle processor may send a whole new one at the start (message 0281),
//! and the unit takes it once. So a change of one value needs the whole block: `ihu carconfig read` finds it in
//! the memory of a running unit and keeps it in the unit's folder (private, like the dump it came from), and the
//! setting `car_config` changes values in it at each start (notes/car-config.md).
use crate::conf::{err, Res};
use crate::unit::Unit;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const SIZE: usize = 0x800;
/// records in one frame of 0281: the machine takes messages of up to 260 bytes
const FRAME: usize = 31;
/// the head-up display: 2, 4 or 5 is a car with one
pub const HUD: u32 = 158;

pub fn file(unit: &Unit) -> PathBuf {
    unit.dir.join("carconfig.bin")
}

/// where a parameter lies in the block: record (n - 1) / 7, after that record's id
fn place(parameter: u32) -> usize {
    let record = (parameter as usize - 1) / 7;
    record * 8 + (parameter as usize - record * 7)
}

/// "158=4 9=2": parameters and their new values
pub fn pairs(text: &str) -> Res<Vec<(u32, u8)>> {
    let mut v = vec![];
    for word in text.split_whitespace() {
        let bad = || format!("car_config: \"{word}\" is not PARAMETER=VALUE (parameters 1 to 1792, values 0 to 255; 158=4 is a head-up display)");
        let (p, x) = word.split_once('=').ok_or_else(bad)?;
        let (p, x): (u32, u8) = (p.parse().map_err(|_| bad())?, x.parse().map_err(|_| bad())?);
        if !(1..=1792).contains(&p) {
            return err(bad());
        }
        v.push((p, x));
    }
    Ok(v)
}

pub fn value(block: &[u8], parameter: u32) -> u8 {
    block[place(parameter)]
}

/// The parts of the block that the unit prints at its start ("CarConfigParameter 000-007[01 0A ...]"): where in
/// the block, and the bytes. They tell the block from other tables in the memory.
pub fn printed(log: &str) -> Vec<(usize, Vec<u8>)> {
    let mut v: Vec<(usize, Vec<u8>)> = vec![];
    for line in log.lines() {
        let Some((_, rest)) = line.split_once("CarConfigParameter ") else { continue };
        let (Some((range, hex)), true) = (rest.split_once('['), rest.as_bytes().first().is_some_and(u8::is_ascii_digit)) else { continue };
        let Some(at) = range.split('-').next().and_then(|a| a.parse::<usize>().ok()) else { continue };
        let bytes: Vec<u8> = hex.split(']').next().unwrap_or("").split_whitespace().filter_map(|x| u8::from_str_radix(x, 16).ok()).collect();
        if !bytes.is_empty() && at + bytes.len() <= SIZE && !v.iter().any(|(a, _)| *a == at) {
            v.push((at, bytes));
        }
    }
    v
}

/// The block in a file of the machine's memory: where the printed parts lie as printed; of those places the one
/// with the longest row of records whose ids count up from 1. Copies of it lie in several places; they must agree.
pub fn find(memory: &Path, printed: &[(usize, Vec<u8>)]) -> Res<Vec<u8>> {
    let Some(first) = printed.iter().find(|(at, b)| *at == 0 && b.len() >= 8) else {
        return err("the unit's log has no line \"CarConfigParameter 000-007[...]\": is this a start of the unit's own programs?");
    };
    let first = &first.1;
    let mut f = std::fs::File::open(memory).map_err(|e| format!("{}: {e}", memory.display()))?;
    const CHUNK: usize = 64 << 20;
    let mut buf = vec![0u8; CHUNK + SIZE];
    let mut kept = 0; // bytes of the chunk before, so that a block across two chunks is seen
    let mut best: (usize, Vec<Vec<u8>>) = (0, vec![]);
    loop {
        let mut n = kept;
        while n < buf.len() {
            match f.read(&mut buf[n..]).map_err(|e| e.to_string())? {
                0 => break,
                k => n += k,
            }
        }
        let end = n == kept || n < buf.len();
        let d = &buf[..n];
        let mut i = 0;
        while i + SIZE <= n {
            if d[i] == first[0] && d[i..].starts_with(first) && printed.iter().all(|(at, b)| d[i + at..].starts_with(b)) {
                let run = (0..255).take_while(|r| d[i + r * 8] == *r as u8 + 1).count();
                if run >= best.0 {
                    if run > best.0 {
                        best = (run, vec![]);
                    }
                    let block = d[i..i + SIZE].to_vec();
                    if !best.1.contains(&block) {
                        best.1.push(block);
                    }
                }
            }
            i += 1;
        }
        if end {
            break;
        }
        buf.copy_within(n - SIZE.., 0);
        kept = SIZE;
    }
    match best.1.len() {
        0 => err("no car configuration found in the unit's memory (has it reached its home screen?)"),
        1 => Ok(best.1.remove(0)),
        n => err(format!("{n} different car configurations of {} records in the unit's memory: none taken", best.0)),
    }
}

/// Learn the block from the unit that runs with its logs in `out`, and keep it in the unit's folder.
pub fn read(out: &Path, unit: &Unit) -> Res<Vec<u8>> {
    if std::fs::metadata(out.join("car.start")).map(|m| m.len() > 0).unwrap_or(false) {
        return err("this unit was started with a changed car configuration (car_config): start one without it to read the car's own");
    }
    // the block is filed under a unit's name: it must be the unit that runs, and one that forgets (a unit that
    // remembers may have saved a changed block at an earlier run)
    let runs = std::fs::read_to_string(out.join("unit.name")).unwrap_or_default();
    let mut runs = runs.lines();
    match runs.next() {
        Some(name) if name == unit.name => {}
        Some(name) => return err(format!("the unit running there is \"{name}\", not \"{}\": name it with --unit {name}", unit.name)),
        None => return err("which unit runs there is not known (started by an older ihu?): start it again"),
    }
    if runs.next() == Some("kept") {
        return err("this unit remembers what it writes (--keep), so its car configuration may be a changed one: read from a unit that forgets");
    }
    let log = String::from_utf8_lossy(&std::fs::read(out.join("ser0.txt")).map_err(|e| format!("the unit's log: {e}"))?).into_owned();
    if !log.contains("<Startup> WinMain End") {
        return err("the unit has not finished its start yet (its home screen): wait and read again");
    }
    let memory = out.join("memory.tmp");
    let _ = std::fs::remove_file(&memory);
    // the machine's memory: 2 GiB from 0x40000000
    crate::qemu::monitor(out, &format!("pmemsave 0x40000000 0x80000000 {}", crate::qemu::word(&memory.to_string_lossy())), 120.0)?;
    let whole = std::fs::metadata(&memory).map(|m| m.len()).unwrap_or(0) == 0x8000_0000;
    let block = if whole { find(&memory, &printed(&log)) } else { err("the machine did not hand out its whole memory: try again") };
    let _ = std::fs::remove_file(&memory);
    let block = block?;
    // one that was learned before stays unless it is the same: a different one would be another car
    if let Ok(old) = std::fs::read(file(unit)) {
        if old != block {
            return err(format!("unit \"{}\" has another car configuration on file than the one found now; delete {} if the new one is right", unit.name, file(unit).display()));
        }
    }
    std::fs::write(file(unit), &block).map_err(|e| format!("{}: {e}", file(unit).display()))?;
    Ok(block)
}

/// what the machine reported of the run in `out`: the bytes it changed in the unit's saved copy
pub fn done(out: &Path) -> Option<u32> {
    std::fs::read_to_string(out.join("car.block.done")).ok()?.trim().parse().ok()
}

pub fn kept(unit: &Unit) -> Res<Vec<u8>> {
    let f = file(unit);
    let block = std::fs::read(&f).map_err(|_| format!("the car configuration of unit \"{}\" is not known yet: start it without car_config and run `ihu carconfig read` once", unit.name))?;
    if block.len() != SIZE {
        return err(format!("{}: not {SIZE} bytes (run `ihu carconfig read` again)", f.display()));
    }
    Ok(block)
}

/// the block with the values changed
pub fn changed(block: &[u8], changes: &[(u32, u8)]) -> Vec<u8> {
    let mut b = block.to_vec();
    for (p, x) in changes {
        b[place(*p)] = *x;
    }
    b
}

/// The messages for the start: the whole block with the values changed, as lines of hex for the machine.
pub fn lines(block: &[u8], changes: &[(u32, u8)]) -> String {
    let b = changed(block, changes);
    // only the records the car has: the unit fills the rest with zeros itself
    let records = (0..256).rev().find(|r| b[r * 8..r * 8 + 8].iter().any(|x| *x != 0)).map_or(1, |r| r + 1);
    let total = records.div_ceil(FRAME);
    let mut text = String::new();
    for (k, part) in b[..records * 8].chunks(FRAME * 8).enumerate() {
        let hex: String = part.iter().map(|x| format!("{x:02X}")).collect();
        text += &format!("0281 {:02X} {total:02X} {:02X} {hex}\n", k + 1, part.len() / 8);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Vec<u8> {
        let mut b = vec![0u8; SIZE];
        for r in 0..164 {
            b[r * 8] = r as u8 + 1;
            b[r * 8 + 1] = (r * 3) as u8;
        }
        b
    }

    #[test]
    fn places_and_pairs() {
        assert_eq!((place(1), place(7), place(8), place(9), place(HUD)), (1, 7, 9, 10, 180));
        assert_eq!(pairs("158=4  9=2").unwrap(), [(158, 4), (9, 2)]);
        assert!(pairs("").unwrap().is_empty());
        for bad in ["158", "0=1", "1793=1", "158=256", "hud=4"] {
            assert!(pairs(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn frames_carry_the_whole_block() {
        let text = lines(&block(), &[(HUD, 4)]);
        let frames: Vec<&str> = text.lines().collect();
        assert_eq!(frames.len(), 6); // 164 records, 31 a frame
        let mut joined = vec![];
        for (k, f) in frames.iter().enumerate() {
            let w: Vec<&str> = f.split(' ').collect();
            assert_eq!((w[0], w[1], w[2]), ("0281", format!("{:02X}", k + 1).as_str(), "06"));
            assert!(f.len() < 590, "the machine reads lines of up to 600 characters");
            let data: Vec<u8> = (0..w[4].len() / 2).map(|i| u8::from_str_radix(&w[4][i * 2..i * 2 + 2], 16).unwrap()).collect();
            assert_eq!(data.len(), usize::from_str_radix(w[3], 16).unwrap() * 8);
            joined.extend(data);
        }
        let mut want = block();
        want[180] = 4;
        assert_eq!(joined, want[..164 * 8]);
    }

    #[test]
    fn found_in_memory_across_chunks() {
        let f = std::env::temp_dir().join(format!("ihu-carconf-{}.bin", std::process::id()));
        let mut memory = vec![0u8; 3000];
        memory.extend(&block()[..90 * 8]); // a short copy: not taken
        memory.extend((0..2048u32).map(|i| if i % 8 == 0 { (i / 8 + 1) as u8 } else { 0x55 })); // another table that counts
        memory.extend(vec![7u8; 5000]);
        memory.extend(block());
        memory.extend(vec![9u8; 100]);
        memory.extend(block());
        std::fs::write(&f, &memory).unwrap();
        let log = "x CarConfigParameter 000-007[01 00 00 00 00 00 00 00 ]\nPID:1 #[HMI:1] CarConfigParameter 080-087[0B 1E 00 00 00 00 00 00 ]\n\
                   CarConfigParameter ID[04][02 09] ID[18][00]\nCarConfigParameter 000-007[FF ]\n";
        let p = printed(log);
        assert_eq!(p, [(0, vec![1, 0, 0, 0, 0, 0, 0, 0]), (80, vec![11, 30, 0, 0, 0, 0, 0, 0])]);
        assert_eq!(find(&f, &p).unwrap(), block());
        assert!(find(&f, &[]).is_err());
        let mut other = block();
        other[180] = 9;
        memory.extend(other);
        std::fs::write(&f, &memory).unwrap();
        assert!(find(&f, &p).unwrap_err().contains("2 different"));
        std::fs::write(&f, vec![0u8; 5000]).unwrap();
        assert!(find(&f, &p).is_err());
        let _ = std::fs::remove_file(&f);
    }
}
