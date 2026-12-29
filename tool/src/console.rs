//! A console into the running unit. A small program of ours inside the unit (console/ihucon.c, started by a tap on
//! its tile "Console") asks the modem stand-in once a second for a command, runs it with cmd.exe and sends back
//! what it wrote. Here: the stand-in's side, and the commands `ihu console ...`. Protocol in notes/console.md.
//! Files in the run's folder: console.ask (commands, a line each, appended), console.txt (commands and answers),
//! console.state (when the agent was last heard, how many commands were taken and how many are done).
use crate::conf::{self, err, Res, Settings};
use crate::disk;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PORT: u16 = 50023;
const PACKAGE: &str = "0x000000B7"; // "trial apps of the tests" in the kit's ids.md: never published

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// the stand-in's side
pub struct Console {
    dir: PathBuf,
    queue: VecDeque<(u32, String)>,
    taken: u32,
    done: u32,
    /// the command whose answer is coming, and the next piece of it
    coming: (u32, u16),
    said: u64,
}

impl Console {
    pub fn new(dir: &Path) -> Console {
        for f in ["console.ask", "console.taken", "console.state", "console.txt"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        Console { dir: dir.to_path_buf(), queue: VecDeque::new(), taken: 0, done: 0, coming: (0, 0), said: 0 }
    }
    fn write(&self, text: &str) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("console.txt")) {
            let _ = f.write_all(text.as_bytes());
        }
    }
    fn state(&mut self, force: bool) {
        let t = now();
        if force || t != self.said {
            self.said = t;
            let _ = std::fs::write(self.dir.join("console.state"), format!("seen {t}\ntaken {}\ndone {}\n", self.taken, self.done));
        }
    }
    /// commands asked for since the last look (the file is taken away first, so a line added meanwhile is not lost)
    pub fn take(&mut self) {
        let taken = self.dir.join("console.taken");
        if std::fs::rename(self.dir.join("console.ask"), &taken).is_ok() {
            let text = std::fs::read_to_string(&taken).unwrap_or_default();
            let _ = std::fs::remove_file(&taken);
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                self.taken += 1;
                self.queue.push_back((self.taken, line.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(1000).collect()));
            }
        }
    }
    /// a packet of the agent's; what to send back, if anything
    pub fn packet(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        match data {
            [b'H', a, b, c, d] => {
                let done = u32::from_be_bytes([*a, *b, *c, *d]);
                while self.queue.front().is_some_and(|q| q.0 == done) {
                    self.queue.pop_front();
                }
                if done > self.done && done <= self.taken {
                    self.done = done;
                    self.state(true);
                } else {
                    self.state(false);
                }
                let (id, line) = self.queue.front()?;
                if self.coming.0 != *id {
                    self.coming = (*id, 0);
                    self.write(&format!("\\> {line}\n"));
                }
                let mut p = vec![b'C'];
                p.extend(id.to_be_bytes());
                p.extend(line.as_bytes());
                Some(p)
            }
            [b'O', a, b, c, d, s1, s2, _last, text @ ..] => {
                let (id, seq) = (u32::from_be_bytes([*a, *b, *c, *d]), u16::from_be_bytes([*s1, *s2]));
                if (id, seq) == self.coming {
                    self.coming.1 += 1;
                    self.write(&String::from_utf8_lossy(text).replace('\r', ""));
                }
                None
            }
            _ => None,
        }
    }
}

/// (the agent was heard in the last 5 s, commands taken, commands done)
pub fn state(out: &Path) -> (bool, u32, u32) {
    let text = std::fs::read_to_string(out.join("console.state")).unwrap_or_default();
    let n = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
    (now().saturating_sub(n("seen ")) <= 5 && out.join("ihu.pid").exists(), n("taken ") as u32, n("done ") as u32)
}

pub fn ask(out: &Path, line: &str) -> Res<()> {
    let f = out.join("console.ask");
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&f).map_err(|e| format!("{}: {e}", f.display()))?;
    file.write_all(format!("{}\n", line.trim()).as_bytes()).map_err(|e| e.to_string())
}

/// one command in the running unit; what it wrote
pub fn run(out: &Path, line: &str, wait: u64) -> Res<String> {
    let (on, taken, done) = state(out);
    if !on {
        return err("the console is not open in this unit: ihu console open (once: ihu console install)");
    }
    let log = out.join("console.txt");
    let from = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0) as usize;
    ask(out, line)?;
    let want = taken.max(done) + 1;
    let t = Instant::now();
    while state(out).2 < want {
        if t.elapsed().as_secs() > wait {
            return err(format!("no answer in {wait} s; what came is in {}", log.display()));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    std::thread::sleep(Duration::from_millis(250)); // the last pieces are written after the count
    let text = std::fs::read(&log).unwrap_or_default();
    let text = String::from_utf8_lossy(text.get(from..).unwrap_or_default()).into_owned();
    Ok(text.lines().filter(|l| !l.starts_with("\\> ")).map(|l| format!("{l}\n")).collect())
}

/// The package "Console" onto the unit's hard disk: our agent under two names, and the console of sls13n's sensus-ihu.
pub fn install(set: &Settings) -> Res<String> {
    let root = conf::root();
    let (pkg, up) = (conf::carrier(), conf::sensus_ihu().join("misc/WinCe7-console"));
    let agent = root.join("console/build/ihucon.exe");
    if !agent.exists() {
        return err(format!("no {} (console/build.sh)", agent.display()));
    }
    if !pkg.join("ManifestFile.ini").exists() {
        return err(format!("no {} for the manifest and icons", pkg.display()));
    }
    if !up.join("cmd.exe").exists() {
        return err(format!("no {} (cmd.exe and console.dll, the unit's console): git clone https://github.com/sls13n/sensus-ihu, and name its folder in IHU_SENSUS_IHU", up.display()));
    }
    let w = root.join("out/console-pkg");
    let _ = std::fs::remove_dir_all(&w);
    std::fs::create_dir_all(&w).map_err(|e| e.to_string())?;
    let copy = |from: &Path, name: &str| std::fs::copy(from, w.join(name)).map(|_| ()).map_err(|e| format!("{}: {e}", from.display()));
    for f in ["app_pane.png", "icon.png", "mini.png", "tile.png"] {
        copy(&pkg.join(f), f)?;
    }
    copy(&agent, "ihucon.exe")?;
    copy(&agent, "ihuserve.exe")?;
    copy(&up.join("cmd.exe"), "cmd.exe")?;
    copy(&up.join("console.dll"), "console.dll")?;
    std::fs::write(w.join("ManifestFile.ini"), manifest(&disk::text(&pkg.join("ManifestFile.ini"))?)).map_err(|e| e.to_string())?;
    disk::put(&w, &conf::hdd(set))
}

/// another app's manifest as ours: its id, its name, its program; UTF-16 with a mark, as the unit wants it
fn manifest(of: &str) -> Vec<u8> {
    let mut text = String::new();
    for line in of.lines() {
        let key = line.split('=').next().unwrap_or("").trim();
        text.push_str(&match key {
            "PackageID" => format!("PackageID = {PACKAGE}"),
            "PartNumber" => "PartNumber = \"99000187AA\"".to_string(),
            "ApplicationName" | "LegacyName" => format!("{key} = \"Console\""),
            "ViewProcessName" => "ViewProcessName = \"ihucon.exe\"".to_string(),
            _ => line.to_string(),
        });
        text.push('\n');
    }
    let mut d = vec![0xff, 0xfe];
    d.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    d
}

/// lines from the keyboard, each run in the unit
pub fn talk(out: &Path) -> Res<()> {
    if !state(out).0 {
        return err("the console is not open in this unit: ihu console open (once: ihu console install)");
    }
    println!("Windows CE console of the running unit (cmd.exe; each line is a command of its own, so cd does not last). An empty line or Ctrl-D ends.");
    let mut line = String::new();
    loop {
        print!("\\> ");
        let _ = std::io::stdout().flush();
        line.clear();
        if std::io::stdin().read_line(&mut line).map_err(|e| e.to_string())? == 0 || line.trim().is_empty() {
            return Ok(());
        }
        match run(out, &line, 70) {
            Ok(text) => print!("{text}"),
            Err(e) => println!("{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_goes_out_until_it_is_done_and_its_answer_is_kept_in_order() {
        let dir = std::env::temp_dir().join(format!("ihu-console-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut c = Console::new(&dir);
        assert_eq!(c.packet(b"H\0\0\0\0"), None);
        ask(&dir, "dir \\HDD3").unwrap();
        ask(&dir, "ver").unwrap();
        c.take();
        let first = c.packet(b"H\0\0\0\0").unwrap();
        assert_eq!(first, b"C\0\0\0\x01dir \\HDD3");
        assert_eq!(c.packet(b"H\0\0\0\0").unwrap(), first); // again until the agent says it is done
        assert_eq!(c.packet(b"O\0\0\0\x01\0\0\0one\r\n"), None);
        assert_eq!(c.packet(b"O\0\0\0\x01\0\0\0one\r\n"), None); // a piece twice is written once
        assert_eq!(c.packet(b"O\0\0\0\x01\0\x01\x01"), None);
        assert_eq!(c.packet(b"H\0\0\0\x01").unwrap(), b"C\0\0\0\x02ver");
        assert_eq!(std::fs::read_to_string(dir.join("console.txt")).unwrap(), "\\> dir \\HDD3\none\n\\> ver\n");
        let text = std::fs::read_to_string(dir.join("console.state")).unwrap();
        assert!(text.contains("taken 2") && text.contains("done 1"), "{text}");
        assert_eq!(c.packet(b"H\0\0\0\x02"), None);
        let m = manifest("PackageID = 0x000000B6\nApplicationName = \"Stopwatch\"\nViewProcessName = \"stopwatch.exe\"\nIconPath = \"a.png\"\n");
        let m = String::from_utf16_lossy(&m[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
        assert_eq!(m, "PackageID = 0x000000B7\nApplicationName = \"Console\"\nViewProcessName = \"ihucon.exe\"\nIconPath = \"a.png\"\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
