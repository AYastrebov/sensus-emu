//! A stand-in for the driver display (DIM) on the unit's network: it listens where `DIMManager.exe` connects
//! (198.18.24.1, TCP 50000), takes the screens, notifications and pictures the unit sends for the driver display,
//! writes down what they say (OUT/dim.txt, pictures in OUT/dim/), and gives each full app screen the answer the
//! unit waits for. The message format is in notes/dim-link.md: read from the unit's and the display's programs.
//!
//! The network here is a socket of whole Ethernet frames (vcm.rs owns it), so this file has the little of TCP the
//! unit's side needs: one connection at a time, data in order, an acknowledgement for each segment, our few bytes
//! sent again until acknowledged. No windows to manage (we are always ready), no options but the segment size.
use std::path::{Path, PathBuf};

pub const IP: [u8; 4] = [198, 18, 24, 1];
pub const MAC: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x24, 0x01];
pub const PORT: u16 = 50000;
const FIN: u8 = 1;
const SYN: u8 = 2;
const RST: u8 = 4;
const PSH: u8 = 8;
const ACK: u8 = 16;
/// more than the unit may send in one message (409600), with room: beyond it the stream is not a message's
const MOST: usize = 1 << 20;

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// One TCP segment of ours, without the IP head: vcm.rs wraps and sends it.
#[allow(clippy::too_many_arguments)] // the fields of a TCP head, in its order
pub fn segment(sport: u16, dport: u16, seq: u32, ack: u32, flags: u8, data: &[u8], src: [u8; 4], dst: [u8; 4]) -> Vec<u8> {
    let syn = flags & SYN != 0;
    let mut s = sport.to_be_bytes().to_vec();
    s.extend(dport.to_be_bytes());
    s.extend(seq.to_be_bytes());
    s.extend(ack.to_be_bytes());
    s.extend([if syn { 0x60 } else { 0x50 }, flags, 0xff, 0xff, 0, 0, 0, 0]);
    if syn {
        s.extend([2, 4, 0x05, 0xb4]); // the largest segment we take: 1460
    }
    s.extend(data);
    // the sum covers a head that is not sent: both addresses, the protocol and the length
    let mut p = src.to_vec();
    p.extend(dst);
    p.extend([0, 6]);
    p.extend((s.len() as u16).to_be_bytes());
    p.extend(&s);
    let mut sum = 0u32;
    for c in p.chunks(2) {
        sum += u32::from(c[0]) << 8 | u32::from(*c.get(1).unwrap_or(&0));
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    let c = (!(sum as u16)).to_be_bytes();
    s[16] = c[0];
    s[17] = c[1];
    s
}

#[derive(Default)]
struct Conn {
    peer: [u8; 4],
    port: u16,
    /// the next byte we expect, and the next of ours
    theirs: u32,
    ours: u32,
    open: bool,
    /// our bytes not yet acknowledged, from `sent` on, and when they last went out
    waiting: Vec<u8>,
    sent: u32,
    at: f64,
    tries: u32,
    stream: Vec<u8>,
}

/// What a reader of a field gets: a cursor over a message's data.
struct Rd<'a>(&'a [u8], usize);
impl<'a> Rd<'a> {
    fn n(&mut self, bytes: usize) -> Option<u32> {
        let d = self.0.get(self.1..self.1 + bytes)?;
        self.1 += bytes;
        Some(d.iter().fold(0, |a, &b| a << 8 | u32::from(b)))
    }
    /// a text or a picture: four bytes of length, then the bytes
    fn blob(&mut self) -> Option<&'a [u8]> {
        let len = self.n(4)? as usize;
        let d = self.0.get(self.1..self.1.checked_add(len)?)?;
        self.1 += len;
        Some(d)
    }
    fn left(&self) -> usize {
        self.0.len() - self.1
    }
}

/// One item of a screen, as the unit sent it.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Item {
    pub id: u32,
    pub group: u32,
    pub kind: u32,
    pub selectable: u32,
    /// a picture's file, if the item's data was one
    pub picture: String,
    pub text: String,
}
/// A screen: one of the apps' (media, phone, navigation), a notification, or a hit list.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Screen {
    pub app: u32,
    pub id: u32,
    pub template: u32,
    pub title: String,
    pub items: Vec<Item>,
}
/// What the driver display has been told to show, as of now. Kept in OUT/dim.state for the panel.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Board {
    pub connected: bool,
    pub sound: Vec<Item>,
    pub turn: Vec<Item>,
    /// the turn area's activation as the unit sent it: 0 no route (the display's template 12), 1 or 2 a route (11)
    pub turn_on: u32,
    /// how often the unit has closed the app screen: a notification message that deactivates 0x1f (a display
    /// closes its app menu on it, read from its program; the unit sends it after a confirmed choice: PC)
    pub closes: u32,
    pub apps: Vec<Screen>,
    /// notifications and hit lists that are shown, the newest last
    pub notes: Vec<Screen>,
}

fn flat(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

impl Board {
    /// as lines of fields with tabs between: a text is the last field of its line
    pub fn text(&self) -> String {
        let item = |what: &str, owner: u32, i: &Item| format!("{what}\t{owner}\t{}\t{}\t{}\t{}\t{}\t{}\n", i.id, i.group, i.kind, i.selectable, flat(&i.picture), flat(&i.text));
        let mut t = format!("connected\t{}\n", u8::from(self.connected));
        t.extend(self.sound.iter().map(|i| item("sound", 0, i)));
        t.extend(self.turn.iter().map(|i| item("turn", 0, i)));
        t += &format!("turnon\t{}\n", self.turn_on);
        t += &format!("closes\t{}\n", self.closes);
        for (what, list) in [("app", &self.apps), ("note", &self.notes)] {
            for s in list {
                t += &format!("{what}\t{}\t{}\t{}\t{}\n", s.app, s.id, s.template, flat(&s.title));
                t.extend(s.items.iter().map(|i| item(&format!("{what}item"), s.app, i)));
            }
        }
        t
    }
    /// What `text` wrote. A line that is not understood is left out: the file may be from another version.
    #[cfg_attr(not(any(feature = "panel", feature = "mcp")), allow(dead_code))]
    pub fn parse(t: &str) -> Board {
        let mut b = Board::default();
        for line in t.lines() {
            let f: Vec<&str> = line.splitn(8, '\t').collect();
            let n = |i: usize| f.get(i).and_then(|v| v.parse::<u32>().ok());
            let item = || Some(Item { id: n(2)?, group: n(3)?, kind: n(4)?, selectable: n(5)?, picture: f.get(6)?.to_string(), text: f.get(7)?.to_string() });
            let screen = || {
                let f: Vec<&str> = line.splitn(5, '\t').collect();
                Some(Screen { app: f.get(1)?.parse().ok()?, id: f.get(2)?.parse().ok()?, template: f.get(3)?.parse().ok()?, title: f.get(4)?.to_string(), items: vec![] })
            };
            match f[0] {
                "connected" => b.connected = f.get(1) == Some(&"1"),
                "sound" => b.sound.extend(item()),
                "turn" => b.turn.extend(item()),
                "turnon" => b.turn_on = n(1).unwrap_or(0),
                "closes" => b.closes = n(1).unwrap_or(0),
                "app" => b.apps.extend(screen()),
                "note" => b.notes.extend(screen()),
                "appitem" => {
                    if let (Some(s), Some(i)) = (b.apps.last_mut(), item()) {
                        s.items.push(i);
                    }
                }
                "noteitem" => {
                    if let (Some(s), Some(i)) = (b.notes.last_mut(), item()) {
                        s.items.push(i);
                    }
                }
                _ => {}
            }
        }
        b
    }
    /// The lines of a screen as a display lists them: one for each group of items, with the group's text and its
    /// picture. A row's `id` is what a choice at the steering wheel names: the display reports the GROUP number of
    /// the row (read from its program), not an item's id; an item without a group keeps its own id.
    pub fn rows(items: &[Item]) -> Vec<Item> {
        let mut rows: Vec<Item> = vec![];
        for i in items {
            match rows.iter_mut().find(|r| r.group == i.group && i.group != 0) {
                Some(r) => {
                    if r.text.is_empty() {
                        r.text = i.text.clone();
                    }
                    if r.picture.is_empty() {
                        r.picture = i.picture.clone();
                    }
                    if r.selectable == 0 && i.selectable != 0 {
                        r.selectable = i.selectable;
                    }
                }
                None => rows.push(Item { id: if i.group != 0 { i.group } else { i.id }, ..i.clone() }),
            }
        }
        rows.retain(|r| !r.text.is_empty() || !r.picture.is_empty());
        rows
    }
}

pub struct Dim {
    board: Board,
    told: Board,
    state_file: PathBuf,
    conn: Option<Conn>,
    log: Option<std::fs::File>,
    t0: std::time::Instant,
    pictures: PathBuf,
    saved: u32,
    seq0: u32,
    /// messages for the unit that wait for a connection (`ihu dim pick`)
    pub queue: Vec<Vec<u8>>,
    told_waiting: bool,
}

impl Dim {
    /// `folder`: the run's log folder
    pub fn new(folder: &Path) -> Dim {
        let _ = std::fs::remove_dir_all(folder.join("dim"));
        let _ = std::fs::remove_file(folder.join("dim.state"));
        Dim {
            board: Board::default(),
            told: Board { connected: true, ..Board::default() },
            state_file: folder.join("dim.state"),
            conn: None,
            log: std::fs::File::create(folder.join("dim.txt")).ok(),
            t0: std::time::Instant::now(),
            pictures: folder.join("dim"),
            saved: 0,
            seq0: 0x4449_4d00,
            queue: vec![],
            told_waiting: false,
        }
    }
    fn say(&mut self, text: &str) {
        use std::io::Write;
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "{:8.2} {text}", self.t0.elapsed().as_secs_f64());
        }
    }
    /// the board to its file, if it is another than last time
    fn publish(&mut self) {
        self.board.connected = self.connected();
        if self.board != self.told {
            self.told = self.board.clone();
            let tmp = self.state_file.with_extension("state.tmp");
            if std::fs::write(&tmp, self.board.text()).is_ok() {
                let _ = std::fs::rename(&tmp, &self.state_file);
            }
        }
    }
    pub fn connected(&self) -> bool {
        self.conn.as_ref().is_some_and(|c| c.open)
    }

    /// A TCP segment for us (`p`: from the TCP head on) from `peer`. Returns the segments to send back.
    pub fn segment_in(&mut self, peer: [u8; 4], p: &[u8], now: f64) -> Vec<Vec<u8>> {
        let back = self.segment_in_(peer, p, now);
        self.publish();
        back
    }
    fn segment_in_(&mut self, peer: [u8; 4], p: &[u8], now: f64) -> Vec<Vec<u8>> {
        if p.len() < 20 {
            return vec![];
        }
        let (sport, dport) = (u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]]));
        let (seq, ack) = (u32::from_be_bytes(p[4..8].try_into().unwrap()), u32::from_be_bytes(p[8..12].try_into().unwrap()));
        let (off, flags) = ((p[12] >> 4) as usize * 4, p[13]);
        if off < 20 || off > p.len() {
            return vec![];
        }
        let data = &p[off..];
        let out = |seq: u32, ack: u32, flags: u8, data: &[u8]| segment(dport, sport, seq, ack, flags, data, IP, peer);
        if dport != PORT {
            // nothing listens there: say so, as a computer would
            return if flags & RST == 0 { vec![out(0, seq.wrapping_add(data.len() as u32 + u32::from(flags & (SYN | FIN) != 0)), RST | ACK, &[])] } else { vec![] };
        }
        if flags & RST != 0 {
            if self.conn.as_ref().is_some_and(|c| c.port == sport) {
                self.conn = None;
                self.say("the unit ended the connection (reset)");
            }
            return vec![];
        }
        if flags & SYN != 0 {
            // a new connection takes the place of an old one: the unit has one, and comes back after an error
            self.seq0 = self.seq0.wrapping_add(0x10000);
            self.conn = Some(Conn { peer, port: sport, theirs: seq.wrapping_add(1), ours: self.seq0.wrapping_add(1), sent: self.seq0.wrapping_add(1), ..Conn::default() });
            self.say(&format!("the unit connects from port {sport}"));
            return vec![out(self.seq0, seq.wrapping_add(1), SYN | ACK, &[])];
        }
        let Some(c) = self.conn.as_mut().filter(|c| c.port == sport && c.peer == peer) else {
            return vec![out(ack, 0, RST, &[])];
        };
        if flags & ACK != 0 {
            if !c.open {
                c.open = true;
            }
            // what it has of ours
            let got = ack.wrapping_sub(c.sent) as usize;
            if got > 0 && got <= c.waiting.len() {
                c.waiting.drain(..got);
                c.sent = ack;
                c.tries = 0;
                c.at = now;
            }
        }
        let mut back = vec![];
        let mut messages = vec![];
        let mut ended = false;
        if !data.is_empty() || flags & FIN != 0 {
            if seq == c.theirs {
                c.theirs = c.theirs.wrapping_add(data.len() as u32);
                c.stream.extend(data);
                // whole messages: eight bytes, of which the last four say how many follow
                loop {
                    if c.stream.len() < 8 {
                        break;
                    }
                    let len = u32::from_be_bytes(c.stream[4..8].try_into().unwrap()) as usize;
                    if len > MOST {
                        messages.push(Err(format!("not a message: a length of {len} ({})", hex(&c.stream[..8]))));
                        c.stream.clear();
                        break;
                    }
                    if c.stream.len() < 8 + len {
                        break;
                    }
                    messages.push(Ok(c.stream.drain(..8 + len).collect::<Vec<u8>>()));
                }
                if flags & FIN != 0 {
                    c.theirs = c.theirs.wrapping_add(1);
                    ended = true;
                }
            }
            // also for a segment we did not expect (one sent again, or a probe that asks whether we live): the
            // answer says where we are
            back.push(out(c.ours, c.theirs, if ended { FIN | ACK } else { ACK }, &[]));
        }
        if ended {
            self.conn = None;
            self.say("the unit closed the connection");
        }
        for m in messages {
            match m {
                Ok(m) => {
                    let (text, answer) = self.message(&m);
                    self.say(&format!("IHU -> DIM {text}"));
                    if let Some(a) = answer {
                        self.say(&format!("DIM -> IHU {}  accepted", hex(&a)));
                        back.extend(self.send(&a, now));
                    }
                }
                Err(e) => self.say(&e),
            }
        }
        back
    }

    /// our bytes to the unit, now: the segment that carries them
    fn send(&mut self, data: &[u8], now: f64) -> Vec<Vec<u8>> {
        let Some(c) = self.conn.as_mut().filter(|c| c.open) else { return vec![] };
        let s = segment(PORT, c.port, c.ours, c.theirs, PSH | ACK, data, IP, c.peer);
        c.ours = c.ours.wrapping_add(data.len() as u32);
        if c.waiting.is_empty() {
            c.at = now;
            c.tries = 0;
        }
        c.waiting.extend(data);
        vec![s]
    }

    /// Time passes: bytes of ours that were not acknowledged go out again, and what waits for a connection goes.
    pub fn tick(&mut self, now: f64) -> Vec<Vec<u8>> {
        let mut back = vec![];
        if let Some(c) = self.conn.as_mut().filter(|c| c.open) {
            if !c.waiting.is_empty() && now - c.at > 1.0 {
                if c.tries >= 5 {
                    self.conn = None;
                    self.say("the unit does not acknowledge what we send: connection given up");
                    self.publish();
                    return vec![];
                }
                c.tries += 1;
                c.at = now;
                back.push(segment(PORT, c.port, c.sent, c.theirs, PSH | ACK, &c.waiting, IP, c.peer));
            }
        }
        if !self.queue.is_empty() {
            if self.connected() {
                for m in std::mem::take(&mut self.queue) {
                    self.say(&format!("DIM -> IHU {}  {}", hex(&m), describe_ours(&m)));
                    back.extend(self.send(&m, now));
                }
                self.told_waiting = false;
            } else if !self.told_waiting {
                self.told_waiting = true;
                self.say("a message for the unit waits: the unit is not connected");
            }
        }
        back
    }

    /// a picture or a text of an item, in words; a picture is kept as a file
    fn data(&mut self, kind: u32, d: &[u8]) -> String {
        self.data_(kind, d).0
    }
    /// the same in words, and as it is: its text, or its picture's file
    fn data_(&mut self, kind: u32, d: &[u8]) -> (String, String, String) {
        if d.is_empty() {
            return ("(empty)".into(), String::new(), String::new());
        }
        if d.starts_with(b"\x89PNG") {
            self.saved += 1;
            let _ = std::fs::create_dir_all(&self.pictures);
            let file = self.pictures.join(format!("{:03}.png", self.saved));
            let (w, h) = if d.len() >= 24 { (u32::from_be_bytes(d[16..20].try_into().unwrap()), u32::from_be_bytes(d[20..24].try_into().unwrap())) } else { (0, 0) };
            return match std::fs::write(&file, d) {
                Ok(()) => (format!("picture {w} x {h}, {} bytes: dim/{}", d.len(), file.file_name().unwrap().to_string_lossy()), String::new(), file.to_string_lossy().into()),
                Err(e) => (format!("picture {w} x {h}, {} bytes (not kept: {e})", d.len()), String::new(), String::new()),
            };
        }
        // a text: the unit sends UTF-8, with or without a closing zero
        let t = d.strip_suffix(&[0]).unwrap_or(d);
        match std::str::from_utf8(t) {
            Ok(s) if kind == 1 || s.chars().all(|c| !c.is_control()) => (format!("{s:?}"), s.to_string(), String::new()),
            _ => (format!("{} bytes: {}{}", d.len(), hex(&d[..d.len().min(24)]), if d.len() > 24 { "..." } else { "" }), String::new(), String::new()),
        }
    }

    /// What a display would not take or not show, said in the log (limits read from the display's program: it
    /// answers such a message with an error; a picture that is too large is left out).
    fn limits(&self, lines: &mut Vec<String>, what: &str, title: &str, items: &[Item], most: usize, picture: (u32, u32)) {
        if items.len() > most {
            lines.push(format!("  (a display takes at most {most} items in a {what}: it would refuse these {})", items.len()));
        }
        if title.len() >= 150 {
            lines.push(format!("  (the title has {} bytes: a display takes fewer than 150)", title.len()));
        }
        for i in items.iter().filter(|i| !i.picture.is_empty()) {
            let size = std::fs::read(&i.picture).ok().filter(|d| d.len() >= 24).map(|d| (u32::from_be_bytes(d[16..20].try_into().unwrap()), u32::from_be_bytes(d[20..24].try_into().unwrap())));
            if let Some((w, h)) = size.filter(|(w, h)| *w > picture.0 || *h > picture.1) {
                lines.push(format!("  (item {}: a picture of {w} x {h}; the largest a display shows in a {what} is {} x {})", i.id, picture.0, picture.1));
            }
        }
    }

    /// items as the unit lists them: ids of `wide` bytes (2 in screens and lists, 1 elsewhere), with a group or not
    fn items(&mut self, r: &mut Rd, count: u32, wide: usize, group: bool, out: &mut Vec<String>) -> Option<Vec<Item>> {
        let mut items = vec![];
        for _ in 0..count {
            let id = r.n(wide)?;
            let g = if group { Some(r.n(wide)?) } else { None };
            let (kind, align, trunc, sel) = (r.n(1)?, r.n(1)?, r.n(1)?, r.n(1)?);
            let d = r.blob()?;
            let (what, text, picture) = self.data_(kind, d);
            items.push(Item { id, group: g.unwrap_or(0), kind, selectable: sel, picture, text });
            out.push(format!(
                "    item {id}{}: type {kind:#x}, alignment {align}, truncation {trunc}, selectable {sel}: {what}",
                g.map(|g| format!(" (group {g})")).unwrap_or_default()
            ));
        }
        Some(items)
    }

    /// What a message of the unit says, and our answer to it if it wants one.
    pub fn message(&mut self, m: &[u8]) -> (String, Option<Vec<u8>>) {
        if m.len() < 16 || m[0..2] != [0, 0xba] {
            return (format!("not understood: {}", hex(&m[..m.len().min(64)])), None);
        }
        let (op, kind) = (u16::from_be_bytes([m[2], m[3]]), m[13]);
        let mut lines = vec![];
        let mut r = Rd(&m[16..], 0);
        let mut answer = None;
        // what the message changes on the board: applied when it was read to its end
        type Change = Box<dyn FnOnce(&mut Board)>;
        let mut change: Option<Change> = None;
        let done: Option<&str> = (|| {
            Some(match (op, kind) {
                (_, 0xe0) => {
                    lines.push(format!("  data {}", hex(&m[16..])));
                    "its error message"
                }
                (0x0a01, _) => {
                    let (ver, id, screens, template, app) = (r.n(1)?, r.n(2)?, r.n(1)?, r.n(1)?, r.n(1)?);
                    lines.push(format!("  version {ver:#x}, id {id}, screens {screens}, template {template}, app {app}"));
                    let (a, b) = (r.blob()?, r.blob()?);
                    let (a, b) = (self.data(0, a), self.data(0, b));
                    lines.push(format!("  icon, active: {a}; not active: {b}"));
                    let (align, trunc) = (r.n(1)?, r.n(1)?);
                    let (title, title_text, _) = self.data_(1, r.blob()?);
                    lines.push(format!("  title {title} (alignment {align}, truncation {trunc})"));
                    let (pos, total, n) = (r.n(1)?, r.n(2)?, r.n(2)?);
                    lines.push(format!("  last position {pos}, {total} items in all, {n} here"));
                    let items = self.items(&mut r, n, 2, true, &mut lines)?;
                    // a display's 20 is of rows (groups), each a text and a picture item
                    let mut groups: Vec<u32> = items.iter().map(|i| i.group).collect();
                    groups.sort_unstable();
                    groups.dedup();
                    if groups.len() > 20 || total > 20 {
                        lines.push(format!("  (a display takes at most 20 rows in an app screen: it would refuse these {})", groups.len().max(total as usize)));
                    }
                    self.limits(&mut lines, "app screen", &title_text, &items, usize::MAX, (30, 30));
                    let screen = Screen { app, id, template, title: title_text, items };
                    change = Some(Box::new(move |b: &mut Board| {
                        b.apps.retain(|s| s.app != screen.app);
                        b.apps.push(screen);
                        b.apps.sort_by_key(|s| s.app);
                    }));
                    // the unit waits 800 ms for this, sends the screen four times without it and gives up
                    answer = Some(vec![0, 0xba, 0x0a, 0x07, 0, 0, 0, 0x0d, 0xba, 0x07, 0x01, 0, 0x02, 0x01, 0x01, 0xff, 0x12, (id >> 8) as u8, id as u8, 0xaa, 0]);
                    "full app screen"
                }
                (0x0a02, _) => {
                    let (session, target, app, focus, update) = (r.n(1)?, r.n(2)?, r.n(1)?, r.n(1)?, r.n(1)?);
                    lines.push(format!("  session {session}, target {target:#x}, app {app}, focus {focus}, update type {update}"));
                    let (align, trunc) = (r.n(1)?, r.n(1)?);
                    let (title, title_text, _) = self.data_(1, r.blob()?);
                    lines.push(format!("  title {title} (alignment {align}, truncation {trunc})"));
                    let (total, n) = (r.n(2)?, r.n(2)?);
                    lines.push(format!("  {total} items in all, {n} here"));
                    let items = self.items(&mut r, n, 2, true, &mut lines)?;
                    // As the display does it (read from its program): targets 0x1f and 0xa01 are the app screen
                    // (7, 8 and 0xa08 the hit list, any other is dropped); an app it does not know is dropped; a
                    // title that is given replaces the old; items are merged by group and id. The update type and
                    // the focus are stored there and never read.
                    let ours = matches!(target, 0x1f | 0xa01);
                    if !ours {
                        lines.push(format!("  (target {target:#x} is not the app screen: {})", if matches!(target, 7 | 8 | 0xa08) { "the hit list, which is not kept here" } else { "a display drops it" }));
                    }
                    change = Some(Box::new(move |b: &mut Board| {
                        if let Some(s) = b.apps.iter_mut().find(|s| s.app == app).filter(|_| ours) {
                            if !title_text.is_empty() {
                                s.title = title_text;
                            }
                            for i in items {
                                match s.items.iter_mut().find(|o| o.id == i.id && o.group == i.group) {
                                    Some(o) => *o = i,
                                    None => s.items.push(i),
                                }
                            }
                        }
                    }));
                    "item update"
                }
                (0x0a04, _) => {
                    let (act, deact, template, bind) = (r.n(2)?, r.n(2)?, r.n(1)?, r.n(1)?);
                    let keys: Vec<u32> = (0..6).map(|_| r.n(1)).collect::<Option<_>>()?;
                    let (align, trunc) = (r.n(1)?, r.n(1)?);
                    let (title, title_text, _) = self.data_(1, r.blob()?);
                    let n = r.n(1)?;
                    if act == 0 && n == 0 {
                        lines.push(format!("  hides notification {deact}{}", if deact == 0x1f { ": the app screen (a display closes its app menu)" } else { "" }));
                    } else {
                        lines.push(format!("  shows {act}, hides {deact}, template {template}, key binding {bind}, keys right/left/up/down/select/clear {keys:?}"));
                        lines.push(format!("  title {title} (alignment {align}, truncation {trunc}), {n} items"));
                    }
                    let items = self.items(&mut r, n, 1, true, &mut lines)?;
                    if act != 0 {
                        self.limits(&mut lines, "notification", &title_text, &items, 10, (100, 100));
                        if matches!(template, 2 | 3 | 10 | 11 | 12) || template == 0 || template > 23 {
                            lines.push(format!("  (a display shows nothing for template {template} in a notification)"));
                        }
                    }
                    change = Some(Box::new(move |b: &mut Board| {
                        b.notes.retain(|s| s.id != deact && s.id != act);
                        if deact == 0x1f {
                            b.closes += 1;
                        }
                        if act != 0 {
                            b.notes.push(Screen { app: 0, id: act, template, title: title_text, items });
                        }
                    }));
                    "notification"
                }
                (0x0a05, _) | (0x0a06, _) => {
                    let mut on = 0;
                    if op == 0x0a05 {
                        lines.push(format!("  template {} (a display does not read it: what plays is its template 3)", r.n(1)?));
                    } else {
                        let off;
                        (on, off) = (r.n(1)?, r.n(1)?);
                        lines.push(format!("  turn area: activation {on} ({}), deactivation {off}", if on == 0 { "no route: template 12" } else { "a route: template 11" }));
                    }
                    let n = r.n(1)?;
                    let items = self.items(&mut r, n, 1, false, &mut lines)?;
                    if op == 0x0a05 {
                        self.limits(&mut lines, "sound area", "", &items, 8, (100, 100));
                    } else {
                        self.limits(&mut lines, "turn area", "", &items, 12, (417, 112));
                    }
                    change = Some(Box::new(move |b: &mut Board| {
                        if op == 0x0a05 {
                            b.sound = items
                        } else {
                            (b.turn, b.turn_on) = (items, on)
                        }
                    }));
                    if op == 0x0a05 { "sound area (now playing)" } else { "turn-by-turn area" }
                }
                (0x0a08, _) => {
                    let (act, deact, template, align, trunc) = (r.n(2)?, r.n(2)?, r.n(1)?, r.n(1)?, r.n(1)?);
                    let (title, title_text, _) = self.data_(1, r.blob()?);
                    let bind = r.n(1)?;
                    let keys: Vec<u32> = (0..6).map(|_| r.n(1)).collect::<Option<_>>()?;
                    let lists = r.n(1)?;
                    let mut all = vec![];
                    if act == 0 && lists == 0 {
                        lines.push(format!("  hides hit list {deact}"));
                    } else {
                        lines.push(format!("  shows {act}, hides {deact}, template {template}, title {title} (alignment {align}, truncation {trunc})"));
                        lines.push(format!("  key binding {bind}, keys right/left/up/down/select/clear {keys:?}, {lists} lists"));
                    }
                    for _ in 0..lists {
                        let id = r.n(1)?;
                        let (a, b) = (hex(r.blob()?), hex(r.blob()?));
                        let (align, trunc) = (r.n(1)?, r.n(1)?);
                        let title = self.data(1, r.blob()?);
                        let (total, n) = (r.n(2)?, r.n(2)?);
                        lines.push(format!("  list {id}: icons {a} / {b}, title {title} (alignment {align}, truncation {trunc}), {total} items in all, {n} here"));
                        all.extend(self.items(&mut r, n, 2, true, &mut lines)?);
                    }
                    change = Some(Box::new(move |b: &mut Board| {
                        b.notes.retain(|s| s.id != deact && s.id != act);
                        if act != 0 {
                            b.notes.push(Screen { app: 0, id: act, template, title: title_text, items: all });
                        }
                    }));
                    "hit list"
                }
                _ => return None,
            })
        })();
        let head = format!("{:04x}, {} bytes", op, m.len());
        if let (Some(_), Some(change)) = (done, change) {
            change(&mut self.board);
            self.publish();
        }
        match done {
            Some(name) => {
                if r.left() > 0 && kind != 0xe0 {
                    lines.push(format!("  and {} bytes more that the layout does not name: {}", r.left(), hex(&m[16 + r.1..(16 + r.1 + 32).min(m.len())])));
                }
                (format!("{head}: {name}\n{}", lines.join("\n")), answer)
            }
            None => {
                lines.push(format!("  (the layout ends here: the message is shorter or other than notes/dim-link.md says) {}", hex(&m[..m.len().min(96)])));
                (format!("{head}: not read to its end\n{}", lines.join("\n")), None)
            }
        }
    }
}

/// A choice made at the steering wheel, as the display reports it: 22 bytes (notes/dim-link.md, `0A03`).
/// `item`: for a row of an app screen the row's GROUP number; `action`: 0 the focus moved there, 1 confirmed
/// (a display sends no other value).
pub fn pick(id: u16, app: u8, item: u8, action: u8) -> Vec<u8> {
    vec![0, 0xba, 0x0a, 0x03, 0, 0, 0, 0x0e, 0xba, 0x03, 0x01, 0, 0x02, 0x01, 0x01, 0xff, 0, (id >> 8) as u8, id as u8, app, item, action]
}

/// "Send the full app screens again" (`0A07` with request 01). A real display does not send this on this link
/// (read from its program: it asks by the car's other bus); the unit's side accepts it here, so it stays as a tool.
pub fn again() -> Vec<u8> {
    vec![0, 0xba, 0x0a, 0x07, 0, 0, 0, 0x0d, 0xba, 0x07, 0x01, 0, 0x02, 0x01, 0x01, 0xff, 0x12, 0, 0, 0x01, 0]
}

/// Leave a message for the stand-in of the unit that runs with its logs in `out`: it sends it to the unit.
pub fn ask(out: &Path, m: &[u8]) -> Result<(), String> {
    if !out.join("vcm.txt").exists() || !out.join("ihu.pid").exists() {
        return Err(format!("no unit with the stand-ins runs in {} (it needs the network \"vcm\")", out.display()));
    }
    // one whole line added at the file's end; the stand-in takes the file away before it reads it
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(out.join("dim.ask")).map_err(|e| format!("{}: {e}", out.display()))?;
    f.write_all((hex(m) + "\n").as_bytes()).map_err(|e| format!("{}: {e}", out.display()))
}

fn describe_ours(m: &[u8]) -> String {
    match (m.get(2..4), m.len()) {
        (Some([0x0a, 0x03]), 22) => format!(
            "steering-wheel choice: id {}, app {}, row (group) {}, {}",
            u16::from_be_bytes([m[17], m[18]]),
            m[19],
            m[20],
            match m[21] {
                0 => "focus moved".to_string(),
                1 => "confirmed".to_string(),
                a => format!("action {a} (a display sends only 0 and 1)"),
            }
        ),
        (Some([0x0a, 0x07]), 21) if m[19] == 1 => "request: send the full app screens again".into(),
        (Some([0x0a, 0x07]), _) => "answer to a screen".into(),
        _ => "as given".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dim() -> (Dim, PathBuf) {
        let d = std::env::temp_dir().join(format!("ihu-dim-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        (Dim::new(&d), d)
    }
    const UNIT: [u8; 4] = [198, 18, 34, 1];
    fn from_unit(seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
        segment(49152, PORT, seq, ack, flags, data, UNIT, IP)
    }
    fn fields(s: &[u8]) -> (u32, u32, u8, &[u8]) {
        let off = (s[12] >> 4) as usize * 4;
        (u32::from_be_bytes(s[4..8].try_into().unwrap()), u32::from_be_bytes(s[8..12].try_into().unwrap()), s[13], &s[off..])
    }
    fn blob(d: &[u8]) -> Vec<u8> {
        let mut v = (d.len() as u32).to_be_bytes().to_vec();
        v.extend(d);
        v
    }
    /// a full app screen as the unit builds it: a title and one text item
    fn screen(id: u16) -> Vec<u8> {
        let mut d = vec![0x12, (id >> 8) as u8, id as u8, 1, 3, 1];
        d.extend(blob(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x40\0\0\0\x20rest"));
        d.extend(blob(b""));
        d.extend([1, 0]);
        d.extend(blob("Stopwatch".as_bytes()));
        d.extend([0, 0, 1, 0, 1]);
        d.extend([0, 7, 0, 1, 1, 0, 1, 2]);
        d.extend(blob("00:12.3".as_bytes()));
        let mut m = vec![0, 0xba, 0x0a, 0x01];
        m.extend((8 + d.len() as u32).to_be_bytes());
        m.extend([0xba, 0x01, 0x01, 0x46, 0x02, 0x01, 0x01, 0x00]);
        m.extend(d);
        m
    }

    #[test]
    fn the_sum_of_a_segment_is_right() {
        // a segment whose sum is right sums to nothing with its own sum in it
        let s = from_unit(1, 2, ACK | PSH, b"abc");
        let mut p = UNIT.to_vec();
        p.extend(IP);
        p.extend([0, 6, 0, s.len() as u8]);
        p.extend(&s);
        let mut sum = 0u32;
        for c in p.chunks(2) {
            sum += u32::from(c[0]) << 8 | u32::from(*c.get(1).unwrap_or(&0));
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        assert_eq!(sum, 0xffff);
    }

    #[test]
    fn a_screen_is_read_and_accepted() {
        let (mut d, folder) = dim();
        let (text, answer) = d.message(&screen(0x0146));
        assert!(text.contains("full app screen") && text.contains("template 3") && text.contains("\"Stopwatch\"") && text.contains("\"00:12.3\""), "{text}");
        assert!(text.contains("picture 64 x 32") && folder.join("dim/001.png").exists(), "{text}");
        assert!(!text.contains("bytes more"), "{text}");
        assert_eq!(hex(&answer.unwrap()), "00ba0a070000000dba07010002010 1ff120146aa00".replace(' ', ""));
        // a message cut short is said to be, and gets no answer
        let m = screen(1);
        let (text, answer) = d.message(&m[..m.len() - 3]);
        assert!(text.contains("not read to its end") && answer.is_none());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_connection_carries_a_screen_in_two_parts_and_our_answer() {
        let (mut d, folder) = dim();
        let back = d.segment_in(UNIT, &from_unit(1000, 0, SYN, &[]), 0.0);
        let (ours, ack, flags, _) = fields(&back[0]);
        assert!(flags == SYN | ACK && ack == 1001);
        assert!(d.segment_in(UNIT, &from_unit(1001, ours + 1, ACK, &[]), 0.1).is_empty() && d.connected());
        let m = screen(7);
        let back = d.segment_in(UNIT, &from_unit(1001, ours + 1, ACK, &m[..30]), 0.2);
        assert!(back.len() == 1 && fields(&back[0]).1 == 1031 && fields(&back[0]).3.is_empty());
        // the same part again changes nothing: we say again where we are
        let again = d.segment_in(UNIT, &from_unit(1001, ours + 1, ACK, &m[..30]), 0.25);
        assert!(again.len() == 1 && fields(&again[0]).1 == 1031);
        let back = d.segment_in(UNIT, &from_unit(1031, ours + 1, ACK | PSH, &m[30..]), 0.3);
        assert_eq!(back.len(), 2);
        let (seq, ack, flags, data) = fields(&back[1]);
        assert!(seq == ours + 1 && ack == 1001 + m.len() as u32 && flags == PSH | ACK && data.len() == 21 && data[19] == 0xaa);
        // not acknowledged: it goes again after a second; acknowledged: no more
        assert!(d.tick(0.5).is_empty());
        let resent = d.tick(1.5);
        assert!(resent.len() == 1 && fields(&resent[0]).0 == ours + 1 && fields(&resent[0]).3.len() == 21);
        d.segment_in(UNIT, &from_unit(1001 + m.len() as u32, ours + 22, ACK, &[]), 1.6);
        assert!(d.tick(9.0).is_empty());
        // a choice at the steering wheel goes out when asked
        d.queue.push(pick(7, 1, 2, 1));
        let sent = d.tick(9.1);
        assert!(sent.len() == 1 && fields(&sent[0]).3 == pick(7, 1, 2, 1).as_slice() && fields(&sent[0]).0 == ours + 22);
        // the unit closes
        let end = d.segment_in(UNIT, &from_unit(1001 + m.len() as u32, ours + 44, FIN | ACK, &[]), 9.5);
        assert!(fields(&end[0]).2 == FIN | ACK && !d.connected());
        let log = std::fs::read_to_string(folder.join("dim.txt")).unwrap();
        assert!(log.contains("the unit connects") && log.contains("full app screen") && log.contains("accepted") && log.contains("steering-wheel choice") && log.contains("closed"), "{log}");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_board_is_kept_and_read_back() {
        let (mut d, folder) = dim();
        d.message(&screen(0x1f));
        let b = Board::parse(&std::fs::read_to_string(folder.join("dim.state")).unwrap());
        assert_eq!(b, d.board);
        assert!(!b.connected && b.apps.len() == 1 && b.apps[0].title == "Stopwatch" && b.apps[0].app == 1 && b.apps[0].template == 3);
        assert_eq!(b.apps[0].items, vec![Item { id: 7, group: 1, kind: 1, selectable: 2, picture: String::new(), text: "00:12.3".into() }]);
        // a line of another kind, a short one and an empty file do no harm
        assert_eq!(Board::parse("what\t1\nappitem\t1\nconnected\t1\n"), Board { connected: true, ..Board::default() });
        // rows: a group's text and picture come together, under the id of the one that can be chosen
        let i = |id, group, selectable, text: &str, picture: &str| Item { id, group, kind: 0, selectable, picture: picture.into(), text: text.into() };
        let rows = Board::rows(&[i(1, 1, 1, "FM", ""), i(2, 1, 0, "", "a.png"), i(3, 2, 0, "", ""), i(4, 2, 0, "", ""), i(5, 0, 0, "x", ""), i(6, 0, 0, "y", "")]);
        assert_eq!(rows, vec![i(1, 1, 1, "FM", "a.png"), i(5, 0, 0, "x", ""), i(6, 0, 0, "y", "")]);
        // a row is named by its group, whatever the ids of its items
        let rows = Board::rows(&[i(7, 3, 0, "TuneIn", ""), i(8, 3, 1, "", "")]);
        assert_eq!((rows[0].id, rows[0].group, rows[0].selectable), (3, 3, 1));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn another_port_and_a_stray_segment_are_refused() {
        let (mut d, folder) = dim();
        let other = segment(49152, 80, 5, 0, SYN, &[], UNIT, IP);
        assert!(fields(&d.segment_in(UNIT, &other, 0.0)[0]).2 & RST != 0);
        assert!(fields(&d.segment_in(UNIT, &from_unit(5, 9, ACK, b"x"), 0.0)[0]).2 & RST != 0);
        assert!(d.segment_in(UNIT, &[0; 10], 0.0).is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_notification_and_its_hiding() {
        let (mut d, folder) = dim();
        let mut data = vec![0, 9, 0, 0, 4, 1, 1, 1, 0, 0, 1, 1, 0, 0];
        data.extend(blob("Call".as_bytes()));
        data.extend([1, 3, 0, 1, 0, 0, 0]);
        data.extend(blob("Anna".as_bytes()));
        let mut m = vec![0, 0xba, 0x0a, 0x04];
        m.extend((8 + data.len() as u32).to_be_bytes());
        m.extend([0xba, 0x04, 0x01, 0x09, 0x02, 0x01, 0x01, 0x00]);
        m.extend(&data);
        let (text, answer) = d.message(&m);
        assert!(text.contains("notification") && text.contains("shows 9") && text.contains("\"Call\"") && text.contains("item 3 (group 0)") && text.contains("\"Anna\"") && answer.is_none(), "{text}");
        let mut hide = vec![0, 0xba, 0x0a, 0x04, 0, 0, 0, 27, 0xba, 0x04, 0x01, 0x09, 0x02, 0x01, 0x01, 0x00, 0, 0, 0, 9];
        hide.extend([0; 15]);
        assert_eq!(hide.len(), 35);
        assert!(d.board.notes.len() == 1 && d.board.notes[0].title == "Call" && d.board.notes[0].items[0].text == "Anna");
        assert!(d.message(&hide).0.contains("hides notification 9") && d.board.notes.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }
}
