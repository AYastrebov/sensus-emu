//! The way out for `network = "filtered"`: the unit's apps reach the internet, the unit's own programs do not.
//!
//! The rule is a list of names (`allow` in ihu.toml, `--allow`), not a list of what is forbidden: the unit's own
//! programs talk to many servers (the maker's, and those of radio, music and map services), and nobody has the
//! whole list. So:
//! - A name the unit asks for (DNS, at the modem's address) is answered only if it is on the list, or below a name
//!   on it. Every other name gets "no such name", and is written to the log once: that is where to see what an app
//!   needs.
//! - Only TCP goes out, and only to an address that such an answer has named. So a program that knows an address
//!   without asking does not get out either.
//! - An address of this PC, of the home network or of the car's own network is never named and never reached,
//!   whatever a name resolves to.
//!
//! The packets themselves are carried by a program of its own (user-mode networking, no privileges): we hand it the
//! unit's Ethernet frames that pass the rule, and it makes ordinary connections of this PC out of them. That is
//! `passt` where it is installed (Linux), else a second QEMU without a machine, only its user network and a socket:
//! both speak the same on it, a length of 4 bytes and the frame. It runs for this one unit and ends with it. Its
//! socket lies in the user's runtime folder (see `start`).
use crate::sys::EndsWithUs;
use std::collections::HashMap;
use std::io::Write;
use std::net::{SocketAddr, ToSocketAddrs};
use crate::sys::Stream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// the longest frame we take from the carrier: more is a fault, and ends the way out
const MAX_FRAME: usize = 65_600;

pub struct Gate {
    allow: Vec<String>,
    child: Child,
    link: Option<Stream>,
    socket: PathBuf,
    inbuf: Vec<u8>,
    /// the Ethernet address of the unit that the carrier has been told
    told: Option<[u8; 6]>,
    /// the addresses that answers of ours have named, and the name each was given for
    named: HashMap<[u8; 4], String>,
    tx: mpsc::Sender<Resolved>,
    rx: mpsc::Receiver<Resolved>,
    /// names being looked up, so a repeated question does not start a second lookup
    asking: HashMap<String, Instant>,
}

struct Resolved {
    query: Vec<u8>,
    port: u16,
    name: String,
    found: Result<Vec<[u8; 4]>, String>,
}

/// What `poll` hands back: frames for the unit, DNS answers for it (the unit's port, the message), lines for the log.
#[derive(Default)]
pub struct Got {
    pub frames: Vec<Vec<u8>>,
    pub answers: Vec<(u16, Vec<u8>)>,
    pub notes: Vec<String>,
}

/// "a.b" and ".a.b." and "*.a.b" all mean the name a.b and every name below it
pub fn names(list: &str) -> Vec<String> {
    list.split(|c: char| c.is_whitespace() || c == ',')
        .map(|n| n.trim_start_matches("*.").trim_matches('.').to_lowercase())
        .filter(|n| !n.is_empty())
        .collect()
}

/// What a user typed or pasted as a name: an address of a page gives the name in it. An error: not a name we take.
pub fn host(text: &str) -> Result<String, String> {
    let t = text.trim();
    let t = t.split_once("://").map_or(t, |(_, rest)| rest);
    let t = t.split(['/', '?', '#']).next().unwrap_or_default();
    let t = t.rsplit('@').next().unwrap_or_default();
    let t = t.split(':').next().unwrap_or_default();
    match names(t).as_slice() {
        [one] if check(one).is_ok() => Ok(one.clone()),
        _ => Err(format!("\"{}\" is not a name like example.org", text.trim())),
    }
}

/// a name of the list as `names` gives it: two parts at least, so that nobody lets all of "com" through
pub fn check(name: &str) -> Result<(), String> {
    let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if name.contains('.') && name.split('.').all(label) && !name.split('.').all(|l| l.chars().all(|c| c.is_ascii_digit())) {
        return Ok(());
    }
    Err(format!("\"{name}\": names like example.org (a name stands for all below it, too; a whole ending like \"com\" is not taken, nor an address of numbers)"))
}

/// A name of the car's maker: the unit's own programs ask for it, never an app. (Not the whole list: nobody has it.)
pub fn makers(name: &str) -> bool {
    name.to_lowercase().split('.').any(|l| l.contains("volvo"))
}

/// the names that were asked for and not answered in the run whose folder this is, the oldest first
pub fn asked_file(out: &Path) -> PathBuf {
    out.join("asked.txt")
}
/// "on NAMES" or "off", for the running stand-in: it takes the file away and does it
pub fn wish_file(out: &Path) -> PathBuf {
    out.join("internet.ask")
}
/// what is so now: "on NAMES", "off", or "off: why it could not be switched on"
pub fn state_file(out: &Path) -> PathBuf {
    out.join("internet.now")
}

/// Ask the running stand-in for the way out to these names, or for none. In force within a second.
pub fn wish(out: &Path, allow: Option<&[String]>) -> Result<(), String> {
    let text = allow.map_or("off".to_string(), |a| format!("on {}", a.join(" ")));
    let (file, part) = (wish_file(out), out.join("internet.part"));
    std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &file)).map_err(|e| format!("{}: {e}", file.display()))
}

/// what `wish` wrote: None: not such a text
pub fn wished(text: &str) -> Option<Option<Vec<String>>> {
    match text.trim().split_once(' ').unwrap_or((text.trim(), "")) {
        ("off", _) => Some(None),
        ("on", list) => Some(Some(names(list).into_iter().filter(|n| check(n).is_ok()).collect())),
        _ => None,
    }
}

/// whether `passt` is installed; if not, QEMU carries the packets
pub fn has_passt() -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("passt").is_file()))
}

pub fn allowed(allow: &[String], name: &str) -> bool {
    let name = name.trim_end_matches('.').to_lowercase();
    allow.iter().any(|a| name == *a || name.ends_with(&format!(".{a}")))
}

/// An address out in the internet: not this PC, not a private or shared network, not the car's own
/// (198.18.0.0/15), not multicast or reserved.
pub fn public(a: [u8; 4]) -> bool {
    !matches!(a, [0, ..] | [10, ..] | [127, ..] | [169, 254, ..] | [192, 168, ..] | [192, 0, 0, _] | [198, 18 | 19, ..])
        && !(a[0] == 100 && (64..128).contains(&a[1]))
        && !(a[0] == 172 && (16..32).contains(&a[1]))
        && a[0] < 224
}

/// The question of a DNS message: its name, its type, and where it ends. None: not a single plain question.
pub fn question(q: &[u8]) -> Option<(String, u16, usize)> {
    if q.len() < 17 || q[2] & 0xf8 != 0 || u16::from_be_bytes([q[4], q[5]]) != 1 {
        return None;
    }
    let (mut labels, mut i) = (vec![], 12);
    loop {
        let n = *q.get(i)? as usize;
        if n == 0 {
            break;
        }
        if n > 63 {
            return None;
        }
        labels.push(String::from_utf8_lossy(q.get(i + 1..i + 1 + n)?).to_lowercase());
        i += 1 + n;
    }
    let kind = u16::from_be_bytes([*q.get(i + 1)?, *q.get(i + 2)?]);
    q.get(i + 4)?;
    Some((labels.join("."), kind, i + 5))
}

/// The answer to `query`: `code` 0 with the addresses (none: "the name is there, no such record"), 3: no such name.
pub fn answer(query: &[u8], end: usize, code: u8, found: &[[u8; 4]]) -> Vec<u8> {
    let mut r = query[..2].to_vec();
    r.extend([0x81 | (query[2] & 1), 0x80 | code]);
    r.extend([0, 1]);
    r.extend((found.len() as u16).to_be_bytes());
    r.extend([0, 0, 0, 0]);
    r.extend(&query[12..end]);
    for a in found {
        // the question's name again, an address for the internet, good for a minute
        r.extend([0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        r.extend(a);
    }
    r
}

impl Gate {
    /// `unit`: the unit's address; `modem` and `mac`: whom it takes for its gateway
    pub fn start(allow: Vec<String>, unit: [u8; 4], modem: [u8; 4], mac: [u8; 6]) -> Result<Gate, String> {
        Gate::start_as(allow, unit, modem, mac, false)
    }

    /// The carrier for `--phone` (see `Vcm::phone`): the same program, but here the gateway's address IS this PC, so
    /// that a connection to the modem's address arrives at this PC's own port of that number. It is given nothing but
    /// the frames `to_this_pc` passes. Only with `passt`.
    pub fn start_to_this_pc(unit: [u8; 4], modem: [u8; 4], mac: [u8; 6]) -> Result<Gate, String> {
        if !has_passt() {
            return Err("--phone needs the program passt, which is not installed".into());
        }
        Gate::start_as(vec![], unit, modem, mac, true)
    }

    /// A frame of the unit's for this PC's own port: it has gone (the caller has checked address and port).
    pub fn to_this_pc(&mut self, frame: &[u8]) {
        self.carry(frame);
    }

    fn start_as(allow: Vec<String>, unit: [u8; 4], modem: [u8; 4], mac: [u8; 6], this_pc: bool) -> Result<Gate, String> {
        // Not in the run's folder: where SELinux confines passt (Fedora), it may make its socket in the user's runtime folder
        // or in /tmp and nowhere else, and it then ends without a word.
        let run = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
        let socket = run.join(format!("ihu-{}-{}.sock", if this_pc { "phone" } else { "out" }, std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let ip = |a: [u8; 4]| format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3]);
        let mac = mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":");
        // one client (us), IPv4, no services of its own, no ports of this PC opened towards the unit, and the
        // gateway's address is not this PC (passt would else let the unit reach this PC's own services there)
        let passt = has_passt();
        let child = if passt {
            let mut c = Command::new("passt");
            c.args(["--foreground", "--quiet", "--one-off", "--ipv4-only", "--no-dhcp", "--no-udp", "--no-icmp"]);
            if !this_pc {
                c.arg("--no-map-gw");
            }
            c
                .args(["--tcp-ports", "none", "--address", &ip(unit), "--netmask", "16", "--gateway", &ip(modem), "--mac-addr", &mac])
                .arg("--socket")
                .arg(&socket);
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        } else {
            // no machine, no processor: a user network and our socket on one hub. No port of this PC is opened.
            // (At the gateway's address it would reach this PC's own services: `out` never lets a frame to it.)
            let net = format!("user,id=u,ipv6=off,net=198.18.0.0/16,host={},dns=198.18.32.3,dhcpstart={}", ip(modem), ip(unit));
            let s = format!("stream,id=s,server=on,{}", crate::sys::netdev_at("addr", &socket)?);
            Command::new(crate::conf::qemu())
                .args(["-M", "none", "-nodefaults", "-display", "none", "-monitor", "none", "-serial", "none", "-netdev", &net, "-netdev", &s])
                .args(["-netdev", "hubport,id=a,hubid=0,netdev=u", "-netdev", "hubport,id=b,hubid=0,netdev=s"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn_ours()
        };
        let child = child.map_err(|e| format!("the way out to the internet ({}) does not start: {e}", if passt { "passt" } else { "QEMU" }))?;
        let (tx, rx) = mpsc::channel();
        let mut g = Gate { allow, child, link: None, socket, inbuf: vec![], told: None, named: HashMap::new(), tx, rx, asking: HashMap::new() };
        let t0 = Instant::now();
        while g.link.is_none() {
            match crate::sys::connect(&g.socket) {
                Ok(s) => g.link = Some(s),
                Err(e) if t0.elapsed() > Duration::from_secs(5) || matches!(g.child.try_wait(), Ok(Some(_))) => {
                    return Err(format!("the way out to the internet ({}) does not take our connection at {} ({e})", if passt { "passt" } else { "QEMU" }, g.socket.display()));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        // a write never waits long: a frame is lost then, as on a cable
        let _ = g.link.as_ref().map(|s| s.set_write_timeout(Some(Duration::from_millis(200))));
        Ok(g)
    }

    /// Another list, in force at once: an address that was named for a name no longer on it is refused from now on.
    pub fn allow(&mut self, allow: Vec<String>) {
        self.named.retain(|_, name| allowed(&allow, name));
        self.allow = allow;
    }

    pub fn link(&self) -> Option<&Stream> {
        self.link.as_ref()
    }

    pub fn list(&self) -> String {
        if self.allow.is_empty() { "no name at all (allow is empty)".into() } else { self.allow.join(", ") }
    }

    /// A DNS question of the unit's, from its port `port`. Some: the answer, at once. None: no answer (not a
    /// question we read), or the answer comes later through `poll`.
    pub fn ask(&mut self, query: &[u8], port: u16, notes: &mut Vec<String>) -> Option<Vec<u8>> {
        let (name, kind, end) = question(query)?;
        if !allowed(&self.allow, &name) {
            notes.push(format!("once:DNS: {name} is not on the list (allow): answered \"no such name\""));
            return Some(answer(query, end, 3, &[]));
        }
        if kind != 1 {
            // only addresses for IPv4: any other record of an allowed name "is not there"
            return Some(answer(query, end, 0, &[]));
        }
        if self.asking.get(&name).is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            return None;
        }
        self.asking.insert(name.clone(), Instant::now());
        let (tx, query) = (self.tx.clone(), query[..end].to_vec());
        // this PC's own resolver, which can take seconds: not in the modem's thread
        std::thread::spawn(move || {
            let found = (name.as_str(), 0u16).to_socket_addrs().map_err(|e| e.to_string()).map(|a| {
                let mut v: Vec<[u8; 4]> = a.filter_map(|a| if let SocketAddr::V4(a) = a { Some(a.ip().octets()) } else { None }).collect();
                v.dedup();
                v.truncate(8);
                v
            });
            let _ = tx.send(Resolved { query, port, name, found });
        });
        None
    }

    /// May this frame of the unit's (TCP to `to`) go out? Then it has gone.
    pub fn out(&mut self, frame: &[u8], to: [u8; 4]) -> bool {
        if frame.len() < 34 || !self.named.contains_key(&to) || !public(to) {
            return false;
        }
        self.carry(frame);
        true
    }

    fn carry(&mut self, frame: &[u8]) {
        let Some(link) = self.link.as_mut() else { return };
        let mut m = vec![];
        let mac: [u8; 6] = frame[6..12].try_into().unwrap();
        if self.told != Some(mac) {
            // the carrier learns where the unit is from its ARP, and we pass on TCP only: "this address is mine"
            self.told = Some(mac);
            m.extend(42u32.to_be_bytes());
            m.extend([0xff; 6]);
            m.extend(mac);
            m.extend([8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
            m.extend(mac);
            m.extend(&frame[26..30]);
            m.extend([0; 6]);
            m.extend(&frame[26..30]);
        }
        m.extend((frame.len() as u32).to_be_bytes());
        m.extend(frame);
        if link.write_all(&m).is_err() {
            // half a frame may be written: the stream is of no use any more
            self.link = None;
        }
    }

    /// what has come back: frames from the internet's side, and lookups that are done
    pub fn poll(&mut self) -> Got {
        let mut got = Got::default();
        while let Ok(r) = self.rx.try_recv() {
            self.asking.remove(&r.name);
            let end = r.query.len();
            match r.found {
                Ok(all) => {
                    let (good, bad): (Vec<_>, Vec<_>) = all.into_iter().partition(|a| public(*a));
                    if !bad.is_empty() {
                        got.notes.push(format!("DNS: {} has addresses that are not in the internet ({} of them): not passed on", r.name, bad.len()));
                    }
                    // the list may have become another while this was looked up
                    for a in good.iter().filter(|_| allowed(&self.allow, &r.name)) {
                        self.named.insert(*a, r.name.clone());
                    }
                    let list = good.iter().map(|a| format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3])).collect::<Vec<_>>().join(", ");
                    got.notes.push(format!("once:DNS: {} is on the list: {}", r.name, if good.is_empty() { "no address".to_string() } else { list }));
                    got.answers.push((r.port, answer(&r.query, end, if good.is_empty() { 3 } else { 0 }, &good)));
                }
                Err(e) => {
                    got.notes.push(format!("DNS: {} is on the list, but this PC cannot find it ({e})", r.name));
                    got.answers.push((r.port, answer(&r.query, end, 2, &[])));
                }
            }
        }
        let Some(link) = self.link.as_ref() else { return got };
        let mut buf = [0u8; 65536];
        let ended = loop {
            match crate::sys::read_now(link, &mut buf) {
                Ok(0) => break true,
                Ok(n) => self.inbuf.extend(&buf[..n]),
                Err(e) => break e.kind() != std::io::ErrorKind::WouldBlock,
            }
        };
        if ended {
            got.notes.push("the way out has ended: its program closed our connection".into());
            self.link = None;
        }
        while self.inbuf.len() >= 4 {
            let n = u32::from_be_bytes(self.inbuf[..4].try_into().unwrap()) as usize;
            if n > MAX_FRAME {
                got.notes.push(format!("the way out has ended: its program sent a frame of {n} bytes"));
                self.link = None;
                self.inbuf.clear();
                break;
            }
            if self.inbuf.len() < 4 + n {
                break;
            }
            let f: Vec<u8> = self.inbuf.drain(..4 + n).skip(4).collect();
            // IPv4 only (and the carrier's ARP for the unit's address, which QEMU's cable carries to the unit)
            if f.len() >= 14 && (f[12..14] == [8, 0] || f[12..14] == [8, 6]) {
                got.frames.push(f);
            }
        }
        got
    }

    /// the name an address was given for, for the log
    pub fn name_of(&self, a: [u8; 4]) -> Option<&str> {
        self.named.get(&a).map(|s| s.as_str())
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.link = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(name: &str, kind: u16) -> Vec<u8> {
        let mut q = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in name.split('.') {
            q.push(l.len() as u8);
            q.extend(l.as_bytes());
        }
        q.push(0);
        q.extend(kind.to_be_bytes());
        q.extend([0, 1]);
        q
    }

    #[test]
    fn a_name_is_allowed_with_all_below_it_and_nothing_beside_it() {
        let a = names("github.com, *.Open-Meteo.com  .example.org.");
        assert_eq!(a, ["github.com", "open-meteo.com", "example.org"]);
        assert!(allowed(&a, "github.com") && allowed(&a, "RAW.github.com.") && allowed(&a, "api.open-meteo.com"));
        assert!(!allowed(&a, "notgithub.com") && !allowed(&a, "github.com.evil.net") && !allowed(&a, "com") && !allowed(&a, ""));
        assert!(!allowed(&names(""), "github.com"));
    }

    #[test]
    fn a_name_is_taken_from_what_was_pasted() {
        for (text, name) in [(" Example.org ", "example.org"), ("https://api.example.org:8443/v1?x=a.b", "api.example.org"), ("*.example.org", "example.org"), ("http://me@example.org", "example.org")] {
            assert_eq!(host(text).as_deref(), Ok(name));
        }
        for bad in ["", "com", "https://", "a b.org", "192.168.1.1", "ex_ample.org", "a..b"] {
            assert!(host(bad).is_err(), "{bad}");
        }
        assert!(makers("x.VolvoCars.com") && !makers("example.org"));
        assert_eq!(wished("off"), Some(None));
        assert_eq!(wished("on a.org  com b.org\n"), Some(Some(vec!["a.org".to_string(), "b.org".into()])));
        assert_eq!((wished("on"), wished("x")), (Some(Some(vec![])), None));
    }

    #[test]
    fn only_addresses_out_in_the_internet_are_public() {
        for a in [[10, 0, 0, 1], [127, 0, 0, 1], [192, 168, 1, 1], [172, 16, 0, 1], [172, 31, 255, 255], [169, 254, 1, 1], [100, 64, 0, 1], [198, 18, 32, 1], [198, 19, 0, 1], [224, 0, 0, 1], [255, 255, 255, 255], [0, 0, 0, 0]] {
            assert!(!public(a), "{a:?}");
        }
        for a in [[1, 1, 1, 1], [172, 15, 0, 1], [172, 32, 0, 1], [100, 63, 0, 1], [100, 128, 0, 1], [198, 17, 0, 1], [198, 20, 0, 1], [185, 199, 108, 133]] {
            assert!(public(a), "{a:?}");
        }
    }

    #[test]
    fn a_question_is_read_and_answered() {
        let q = query("api.Open-Meteo.com", 1);
        let (name, kind, end) = question(&q).unwrap();
        assert_eq!((name.as_str(), kind, end), ("api.open-meteo.com", 1, q.len()));
        let r = answer(&q, end, 0, &[[1, 2, 3, 4], [5, 6, 7, 8]]);
        assert_eq!(&r[..12], &[0x12, 0x34, 0x81, 0x80, 0, 1, 0, 2, 0, 0, 0, 0]);
        assert_eq!(&r[12..end], &q[12..]);
        assert_eq!(&r[end..], &[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4, 0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 5, 6, 7, 8]);
        let no = answer(&q, end, 3, &[]);
        assert_eq!((no[3] & 15, no.len()), (3, end));
        // not a question, two questions, a name that runs out, a label too long: not read
        let mut two = q.clone();
        two[5] = 2;
        let mut reply = q.clone();
        reply[2] = 0x81;
        assert!(question(&two).is_none() && question(&reply).is_none() && question(&q[..20]).is_none() && question(&[0; 12]).is_none());
        let mut long = q.clone();
        long[12] = 200;
        assert!(question(&long).is_none());
    }
}
