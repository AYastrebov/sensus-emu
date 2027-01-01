//! The car's side of the unit's Ethernet cable: the VCM (the car's modem) at 198.18.32.1.
//!
//! It is the only other machine on the unit's network. It answers ARP and ping, sends the VCM's "I am here"
//! broadcast every second, and on UDP port 50000 speaks the modem protocol (notes/vcm-link.md):
//! - three questions of the unit's start have answers of ours, in the layout read from the unit's
//!   Telematics.exe: position and time (service A9, operation 0902; then once a second as a notice), the Wi-Fi
//!   mode (A4/0400: 0 while Wi-Fi is off, else what the unit set) and the download status (AB/0B01: nothing);
//! - the Wi-Fi sequence (module `wifi` below) is a port of the state machine of github.com/sls13n/vcm-simulator (credited in CREDITS.md).
//!
//! Everything else the unit sends is written to the log and not answered: DNS questions, TCP connections, other
//! UDP. Nothing is passed on to this PC's network, unless the network is "filtered": then DNS questions for
//! the names on a list are answered and TCP to the addresses so named goes out (module `gate`).
//!
//! QEMU sends each Ethernet frame as one datagram to our socket
//! (-netdev dgram,local.type=unix,local.path=QEMU,remote.type=unix,remote.path=OURS).
use std::collections::HashSet;
use std::io::Write;
use crate::sys::Dgram;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VCM_IP: [u8; 4] = [198, 18, 32, 1];
const VCM_MAC: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x32, 0x01];
const BCAST_IP: [u8; 4] = [198, 18, 255, 255];
const BCAST_MAC: [u8; 6] = [0xff; 6];
const PORT: u16 = 50000;

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}
fn ip(a: &[u8]) -> String {
    format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3])
}

/// Whole numbers packed bit by bit, highest first: a number from lo to hi takes as many bits as hi - lo needs.
#[derive(Default)]
pub struct Bits(Vec<bool>);
impl Bits {
    pub fn u(&mut self, v: i64, lo: i64, hi: i64) -> &mut Self {
        let v = (v.clamp(lo, hi) - lo) as u64;
        let n = 64 - ((hi - lo) as u64).leading_zeros();
        for i in (0..n).rev() {
            self.0.push(v >> i & 1 == 1);
        }
        self
    }
    /// the bit a group starts with; the unit reads and ignores it
    pub fn group(&mut self) -> &mut Self {
        self.u(0, 0, 1)
    }
    pub fn data(&self) -> Vec<u8> {
        self.0.chunks(8).map(|c| c.iter().enumerate().fold(0u8, |b, (i, &on)| b | (on as u8) << (7 - i))).collect()
    }
}

/// year, month, day, hour, minute, second of a time in seconds since 1970 (UTC)
pub fn civil(t: u64) -> (i64, i64, i64, i64, i64, i64) {
    let (days, s) = ((t / 86400) as i64, (t % 86400) as i64);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + (m <= 2) as i64, m, d, s / 3600, s / 60 % 60, s % 60)
}

/// GNSSPositionData as Telematics.exe reads it: 344 bits. The car's place, speed and heading, a 3D
/// fix, 8 GPS satellites.
pub fn gnss(t: u64, fix: &crate::drive::Fix) -> Vec<u8> {
    let (lat, lon) = (fix.lat, fix.lon);
    let (y, mo, d, h, mi, s) = civil(t);
    let g = t as i64 - 315964800 + 18; // seconds of GPS time
    let mut w = Bits::default();
    w.group().group();
    w.group().u(y, 2000, 2127).u(mo, 1, 12).u(d, 1, 31).u(h, 0, 23).u(mi, 0, 59).u(s, 0, 59);
    w.group().u(g / 604800 % 1024, 0, 1023).u(g % 604800 * 1000, 0, 604799999);
    let unit = 4294967296.0 / 360.0;
    w.group().group().u((lon * unit).round() as i64, -(1 << 31), (1 << 31) - 1).u((lat * unit).round() as i64, -(1 << 30), 1 << 30);
    w.u(100, -1000, 60000); // altitude, 0.1 m
    // speed and speed over ground (the unit is a guess: mm/s), no climb; heading in 1/100 degree
    let (mm, heading) = ((fix.speed * 1000.0).round() as i64, (fix.heading * 100.0).round() as i64 % 36000);
    w.group().u(mm.clamp(0, 100000), 0, 100000).u(mm.clamp(0, 100000), 0, 100000).u(0, -100000, 100000).u(heading.clamp(0, 35999), 0, 35999);
    w.group().u(1, 0, 1); // GPS used
    for _ in 0..5 {
        w.u(0, 0, 1); // GLONASS, Galileo, SBAS, QZSS L1, QZSS L1 SAIF not
    }
    w.group().u(3, 0, 4).u(0, 0, 1).u(0, 0, 1); // fix 3D; no DGPS, no own ephemeris
    w.group();
    for _ in 0..2 {
        w.group().u(8, 0, 31); // satellites in view, then satellites used: 8 of GPS
        for _ in 0..5 {
            w.u(0, 0, 31);
        }
    }
    w.group().u(10, 0, 255).u(10, 0, 255).u(15, 0, 255).u(10, 0, 255); // four DOP values, in tenths
    w.u(0, 0, 127); // no receiver channels
    w.data()
}

/// a message: service, operation, length of the rest, handle, version 2, kind, data type 0, 0, data
pub fn message(service: u16, op: u16, kind: u8, handle: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(16 + data.len());
    m.extend(service.to_be_bytes());
    m.extend(op.to_be_bytes());
    m.extend((8 + data.len() as u32).to_be_bytes());
    m.extend(handle);
    m.extend([2, kind, 0, 0]);
    m.extend(data);
    m
}

fn describe(d: &[u8]) -> String {
    if d.len() < 16 {
        return String::new();
    }
    let kind = match d[13] {
        0x00 => "request".to_string(),
        0x01 => "set-request-no-return".to_string(),
        0x02 => "set-request".to_string(),
        0x03 => "notification-request".to_string(),
        0x04 => "response".to_string(),
        0x05 => "notification".to_string(),
        0x70 => "ack".to_string(),
        0xe0 => "error".to_string(),
        k => format!("{k:02x}"),
    };
    let len = u32::from_be_bytes([d[4], d[5], d[6], d[7]]) as i64 - 8;
    format!("[service {:02x} operation {:02x}{:02x} {kind}, {len} data bytes]", d[1], d[2], d[3])
}

/// The Wi-Fi sequence: a port of github.com/sls13n/vcm-simulator's vcm_state_machine.py and vcm_protocol.py (sls13n, no
/// licence: this stays in lab/). Its messages are those of its author's captures from a car, kept as hex text.
pub mod wifi {
    use super::unhex;

    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum State {
        Idle,
        Handshake,
        Setup,
        Scanning,
        Connecting,
        Connected,
    }
    impl State {
        pub fn name(self) -> &'static str {
            match self {
                State::Idle => "IDLE",
                State::Handshake => "HANDSHAKE",
                State::Setup => "SETUP",
                State::Scanning => "WIFI_SCANNING",
                State::Connecting => "WIFI_CONNECTING",
                State::Connected => "WIFI_CONNECTED",
            }
        }
    }

    /// a message as upstream sees it: 7 bytes of head, a length byte, 3 bytes "subheader", a counter, the rest
    struct Msg<'a> {
        head: &'a str,
        sub: &'a str,
        seq: u8,
        data: &'a str,
    }
    impl Msg<'_> {
        fn is_request(&self) -> bool {
            self.data.starts_with("0200") || self.data.starts_with("0202")
        }
        fn is_response(&self) -> bool {
            self.data.starts_with("0204")
        }
    }
    fn make(head: &str, sub: &str, seq: u8, data: &str) -> Vec<u8> {
        unhex(&format!("{head}{:02x}{sub}{seq:02x}{data}", 4 + data.len() / 2))
    }

    pub struct Machine {
        pub state: State,
        pub log: Vec<String>,
        next_seq: u8,
        phase: u8,
        seen: Vec<String>,
        count: u32,
        trigger: Option<(String, String, u8)>,
        last_notice: f64,
        /// what the unit set the Wi-Fi mode to (the data byte of its A4/0400 set-request)
        mode: u8,
        /// our request that the unit has not answered yet: its "subheader" and counter
        want: Option<(&'static str, u8)>,
        /// when we last got on in Setup or Connecting
        since: f64,
    }

    /// How long the unit may take over an answer before we give the step up, in seconds of this PC. The unit
    /// answers within half a second of its own time, which runs slower than ours; this is far beyond both.
    const PATIENCE: f64 = 30.0;

    impl Default for Machine {
        fn default() -> Self {
            Machine { state: State::Idle, log: vec![], next_seq: 0x50, phase: 0, seen: vec![], count: 0, trigger: None, last_notice: 0.0, mode: 0, want: None, since: 0.0 }
        }
    }

    impl Machine {
        fn seq(&mut self) -> u8 {
            let s = self.next_seq;
            self.next_seq = self.next_seq.wrapping_add(1);
            s
        }

        /// The Wi-Fi mode as the unit would read it back: what it set itself while Wi-Fi is on, 0 while it is off
        /// (also while it is being switched on: the unit has no answer to its set-request yet).
        pub fn mode(&self) -> u8 {
            match self.state {
                State::Scanning | State::Connecting | State::Connected => self.mode,
                _ => 0,
            }
        }

        /// a request of ours to the unit, with the next counter; its answer is then waited for
        fn ask(&mut self, head: &str, sub: &'static str, data: &str, now: f64, out: &mut Vec<Vec<u8>>) {
            let s = self.seq();
            self.want = Some((sub, s));
            self.since = now;
            out.push(make(head, sub, s, data));
        }
        fn wanted(&self, m: &Msg) -> bool {
            self.want.is_some_and(|(sub, seq)| sub == m.sub && seq == m.seq)
        }

        /// Switching on did not get to its end (the unit refused a request of ours, or did not answer it): back to
        /// off. The unit's set-request was acknowledged at the start, and an acknowledgement with no answer after
        /// it is what the unit must not be left with (notes/vcm-link.md), so it gets its answer now: mode 0, the
        /// truth. Not from a capture.
        fn give_up(&mut self, why: &str) -> Vec<Vec<u8>> {
            self.log.push(format!("Setup given up ({why}): Wi-Fi stays off"));
            let out = self.trigger.take().map(|(h, sub, seq)| make(&h, &sub, seq, "0204000000")).into_iter().collect();
            self.state = State::Handshake;
            self.phase = 0;
            self.want = None;
            out
        }

        /// the two questions the unit asks when its Wi-Fi page opens, and keeps asking
        fn ping(m: &Msg, out: &mut Vec<Vec<u8>>) -> bool {
            if m.sub != "a40d00" && m.sub != "a30f00" {
                return false;
            }
            out.push(make(m.head, m.sub, m.seq, "02700000"));
            out.push(make(m.head, m.sub, m.seq, if m.sub == "a40d00" { "020400000000" } else { "0204000000" }));
            true
        }

        /// a message from the unit (hex text); what to send back, in order
        pub fn process(&mut self, text: &str, now: f64) -> Vec<Vec<u8>> {
            let mut out = vec![];
            if text.len() < 24 {
                return out;
            }
            let m = Msg { head: &text[..14], sub: &text[16..22], seq: u8::from_str_radix(&text[22..24], 16).unwrap_or(0), data: &text[24..] };
            if m.data == "02700000" {
                return out; // never an answer to an acknowledgement
            }
            let ack = |m: &Msg| make(m.head, m.sub, m.seq, "02700000");
            if m.data.starts_with("02e0") {
                // The unit refuses a request of ours. An error is not acknowledged (the unit does not either).
                if self.wanted(&m) {
                    match self.state {
                        State::Setup => return self.give_up("the unit refused a request"),
                        State::Connecting => {
                            self.log.push("The unit refused the connection's last step: Wi-Fi on, not connected".into());
                            self.state = State::Scanning;
                            self.want = None;
                            self.last_notice = now;
                        }
                        _ => {}
                    }
                }
                return out;
            }
            if self.state != State::Idle && m.sub == "a40002" && m.data == "0202000000" {
                // The box unticked: the unit sets the mode to 0. A guess, not from a capture (upstream has no
                // such exchange): acknowledged and answered as switching on is, with the mode it set; then off,
                // and no more network notices. Half-way through switching on, that request gets its answer first.
                if self.state == State::Setup {
                    out = self.give_up("the unit switched Wi-Fi off again");
                }
                out.push(ack(&m));
                out.push(make(m.head, m.sub, m.seq, "0204000000"));
                if self.state != State::Handshake {
                    self.log.push("Wi-Fi switched off".into());
                }
                self.state = State::Handshake;
                self.phase = 0;
                self.want = None;
                self.trigger = None;
                return out;
            }
            match self.state {
                State::Idle => {
                    if Self::ping(&m, &mut out) {
                        if !self.seen.iter().any(|s| s == m.sub) {
                            self.seen.push(m.sub.to_string());
                        }
                        self.count += 1;
                        if self.seen.len() >= 2 && self.count >= 2 {
                            self.log.push("Handshake detected".into());
                            self.state = State::Handshake;
                        }
                    }
                }
                State::Handshake => {
                    if Self::ping(&m, &mut out) {
                    } else if m.sub == "a40002" && m.data == "0202000020" {
                        // the unit switches Wi-Fi on: acknowledge, then ask it three things in turn
                        self.log.push("Setup sequence triggered!".into());
                        out.push(ack(&m));
                        self.trigger = Some((m.head.to_string(), m.sub.to_string(), m.seq));
                        self.mode = 0x20;
                        self.state = State::Setup;
                        self.phase = 0;
                        self.ask("00a30311000000", "a31102", "0202000000", now, &mut out);
                    }
                }
                State::Setup => {
                    if m.is_response() {
                        out.push(ack(&m));
                        // Only the answer to the request that is open takes the sequence on. Upstream goes by the
                        // operation alone: an answer the unit repeated (our acknowledgement came late for it) to
                        // the first A3/0308 then counted as the answer to the second, and setup ended early.
                        if !self.wanted(&m) {
                            return out;
                        }
                        self.want = None;
                        match (m.sub, self.phase) {
                            ("a31102", _) => {
                                self.phase = 1;
                                self.ask("00a30310000000", "a31002", "0202000000", now, &mut out);
                            }
                            ("a31002", _) => {
                                self.phase = 2;
                                self.ask("00a30308000000", "a30802", "0202000000", now, &mut out);
                            }
                            ("a30802", 2) => {
                                self.phase = 3;
                                self.seq(); // upstream takes one number here and does not use it
                                out.push(make("00a3030a000000", "a30a05", 0, "0205000000"));
                                out.push(make("00a40400000000", "a40005", 0, "0205000020"));
                                self.ask("00a30308000000", "a30802", "0202000080", now, &mut out);
                            }
                            ("a30802", 3) => {
                                self.phase = 4;
                                out.push(make("00a40400000000", "a40005", 0, "0205000020"));
                                if let Some((h, sub, seq)) = &self.trigger {
                                    out.push(make(h, sub, *seq, "0204000020"));
                                }
                                self.log.push("Setup complete".into());
                                self.state = State::Scanning;
                                self.last_notice = now;
                            }
                            _ => {}
                        }
                    } else if m.sub == "a40002" && m.data == "0202000020" && self.trigger.as_ref().is_some_and(|t| t.2 == m.seq) {
                        // the set-request again: our acknowledgement came late for the unit. Its answer follows
                        // when setup is through.
                        out.push(ack(&m));
                    }
                }
                State::Scanning => {
                    if Self::ping(&m, &mut out) {
                    } else if m.sub == "a40802" && m.is_request() {
                        out.push(ack(&m));
                        if let Some(p) = password(m.data) {
                            self.log.push(format!("WiFi password decoded: {p}"));
                        }
                        self.state = State::Connecting;
                        out.push(make(m.head, m.sub, m.seq, "02e0000048"));
                        out.push(make("00a3030a000000", "a30a05", 0, "0205000080"));
                        out.push(make("00a40408000000", "a40802", m.seq, "020400000ce8cae6e8c2e680"));
                        out.push(make("00aa0a01000000", "aa0105", 0, "0205000040"));
                        out.push(make("00aa0a07000000", "aa0705", 0, "0205000040"));
                        out.push(make("00ab0b01000000", "ab0105", 0, "0205000000"));
                        out.push(make("00a40408000000", "a40805", 0, "020500000ce8cae6e8c2e680"));
                        self.ask("00a30308000000", "a30802", "0202000080", now, &mut out);
                    }
                }
                State::Connecting => {
                    if m.sub == "a30802" && m.is_response() {
                        out.push(ack(&m));
                        // the answer to our last request, not a repeated one to an earlier A3/0308
                        if self.wanted(&m) {
                            self.want = None;
                            out.push(make("00a40402000000", "a40205", 0, "020500001a"));
                            self.log.push("WiFi connection confirmed".into());
                            self.state = State::Connected;
                            self.last_notice = now;
                        }
                    }
                }
                State::Connected => {
                    Self::ping(&m, &mut out);
                }
            }
            out
        }

        /// What time brings, to send in order. Every 5 s while scanning or connected: the network list, one
        /// network ("testas"). And an answer of the unit that does not come: switching on is given up (Wi-Fi off),
        /// a connection that is not confirmed is given up (Wi-Fi on, the network offered again). Upstream waits
        /// for ever in both.
        pub fn tick(&mut self, now: f64) -> Vec<Vec<u8>> {
            let late = now - self.since >= PATIENCE;
            let data = match self.state {
                State::Setup if late => return self.give_up("the unit did not answer a request"),
                State::Connecting if late => {
                    self.log.push("The unit did not confirm the connection: Wi-Fi on, not connected".into());
                    self.state = State::Scanning;
                    self.want = None;
                    self.last_notice = now;
                    return vec![];
                }
                State::Scanning => "0205000000833a32b9ba30b9baa0",
                State::Connected => "0205000040a33a32b9ba30b9b8b0",
                _ => return vec![],
            };
            if now - self.last_notice < 5.0 {
                return vec![];
            }
            self.last_notice = now;
            vec![make("00a4040d000000", "a40d05", 0, data)]
        }
    }

    /// upstream's reading of the password message: after 02020000 a length byte, then that many letters
    fn password(data: &str) -> Option<String> {
        let b = unhex(data.strip_prefix("02020000")?);
        let n = *b.first()? as usize;
        Some(String::from_utf8_lossy(b.get(1..1 + n)?).into_owned())
    }
}

struct Vcm {
    sock: Dgram,
    theirs: PathBuf,
    log: Box<dyn Write + Send>,
    t0: Instant,
    unit_mac: [u8; 6],
    unit_ip: [u8; 4],
    unit_port: u16,
    seen: HashSet<String>,
    machine: wifi::Machine,
    gnss_on: bool,
    car: std::sync::Arc<crate::drive::Drive>,
    dim: crate::dim::Dim,
    /// a file in which `ihu dim pick` leaves a message for the unit
    dim_ask: PathBuf,
    console: crate::console::Console,
    /// frames that QEMU did not take (it was not reading and its queue was full): thrown away, and counted
    dropped: std::cell::Cell<u64>,
    /// when the cable is free again (`send`)
    free_at: std::cell::Cell<Instant>,
    told_dropped: u64,
    /// the way out of `network = "filtered"`; None: nothing leaves this PC
    gate: Option<crate::gate::Gate>,
    /// the run's folder
    dir: PathBuf,
    /// IHU_GATELOG: a line for every frame that goes out or comes back
    gate_log: bool,
    /// with a way out: when we last told the unit that the modem is its gateway, and whether it has agreed
    route_asked: f64,
    route_in: bool,
    /// `--phone`: a second carrier, to this PC's own port PHONE_PORT and nothing else; None: there is none
    phone: Option<crate::gate::Gate>,
}

/// Where Android Auto on a phone waits for a head unit ("Start head unit server"). With `--phone` a connection of the
/// unit's to the modem's address and this port arrives at this PC's port of the same number, where
/// `adb forward tcp:5277 tcp:5277` leads to a phone on the cable. Nothing else of this PC is reachable.
pub const PHONE_PORT: u16 = 5277;

fn csum(d: &[u8]) -> u16 {
    let mut s: u32 = d.chunks(2).map(|c| (c[0] as u32) << 8 | *c.get(1).unwrap_or(&0) as u32).sum();
    while s >> 16 != 0 {
        s = (s & 0xffff) + (s >> 16);
    }
    !(s as u16)
}

fn now_utc() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// how long a frame waits for room in QEMU's queue
const SEND_WAIT: Duration = Duration::from_millis(20);

impl Vcm {
    fn say(&mut self, text: &str) {
        let _ = writeln!(self.log, "{:8.2} {text}", self.t0.elapsed().as_secs_f64());
        let _ = self.log.flush();
    }
    /// a name the unit asked for and got no address of: once each into a file, for `ihu internet` and the panel
    fn asked(&mut self, name: &str) {
        let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if plain && self.seen.len() < 5000 && self.seen.insert(format!("asked{name}")) {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::gate::asked_file(&self.dir)) {
                let _ = writeln!(f, "{name}");
            }
        }
    }
    /// The way out to these names, or none; also while the unit runs.
    fn internet(&mut self, allow: Option<Vec<String>>) -> Result<(), String> {
        let done = match (allow, &mut self.gate) {
            (None, _) => {
                self.gate = None;
                Ok("off".to_string())
            }
            (Some(a), Some(g)) if g.link().is_some() => {
                let text = format!("on {}", a.join(" "));
                g.allow(a);
                Ok(text)
            }
            (Some(a), _) => {
                self.gate = None;
                let text = format!("on {}", a.join(" "));
                crate::gate::Gate::start(a, self.unit_ip, VCM_IP, VCM_MAC).map(|g| {
                    self.gate = Some(g);
                    text
                })
            }
        };
        match &self.gate {
            Some(g) => {
                let text = format!("filtered: the unit may reach, by TCP, the names on the list and no other: {}", g.list());
                self.say(&text);
            }
            None => self.say("no way out: nothing of the unit's leaves this PC"),
        }
        let state = done.as_ref().map_or_else(|e| format!("off: {e}"), String::clone);
        let _ = std::fs::write(crate::gate::state_file(&self.dir), state);
        done.map(|_| ())
    }
    fn once(&mut self, key: String, text: &str) {
        if self.seen.insert(key) {
            self.say(text);
        }
    }
    fn send(&self, mut frame: Vec<u8>) {
        if frame.len() < 60 {
            frame.resize(60, 0);
        }
        // Frames go to the unit no faster than it takes them: a full one each millisecond (12 Mbit/s). Its network
        // card has room for 128, but behind the card the unit, at an emulated processor's speed, refuses runs of 15
        // to 35 frames of a burst that comes at a cable's pace, and the sender's repeats cost a phone's picture
        // seconds. Measured with a phone: at 0.12 ms a frame one in seven was refused, at 0.5 ms 0.2 %, at 1 ms none.
        let now = Instant::now();
        let free = self.free_at.get();
        if free > now {
            std::thread::sleep(free - now);
        }
        self.free_at.set(free.max(now) + Duration::from_nanos(frame.len() as u64 * 670));
        // An error is nothing to act on: QEMU is not there yet, or gone. But a queue that is full (QEMU is alive
        // and not reading: stopped, or the unit's network is not up) must not hold us for ever: the socket
        // gives up after a moment (SEND_WAIT), the frame is lost as on a cable, and we go on.
        if let Ok(false) = crate::sys::send_frame(&self.sock, &frame, &self.theirs, SEND_WAIT) {
            self.dropped.set(self.dropped.get() + 1);
        }
    }
    /// say once when frames begin to be lost, and then at each hundred
    fn tell_dropped(&mut self) {
        let n = self.dropped.get();
        if n > 0 && (self.told_dropped == 0 || n >= self.told_dropped + 100) {
            self.told_dropped = n;
            self.say(&format!("{n} frames thrown away so far: QEMU does not take them (stopped, or the unit's network is not up)"));
        }
    }
    fn ip_packet(&self, mac: [u8; 6], dst: [u8; 4], proto: u8, payload: &[u8]) {
        self.ip_packet_from(VCM_MAC, VCM_IP, mac, dst, proto, payload);
    }
    /// from one of the computers we stand in for: the modem, or the driver display
    fn ip_packet_from(&self, from_mac: [u8; 6], from: [u8; 4], mac: [u8; 6], dst: [u8; 4], proto: u8, payload: &[u8]) {
        let mut h = vec![0x45, 0];
        h.extend((20 + payload.len() as u16).to_be_bytes());
        h.extend([0, 0, 0, 0, 64, proto, 0, 0]);
        h.extend(from);
        h.extend(dst);
        let c = csum(&h).to_be_bytes();
        h[10] = c[0];
        h[11] = c[1];
        let mut f = mac.to_vec();
        f.extend(from_mac);
        f.extend([8, 0]);
        f.extend(h);
        f.extend(payload);
        self.send(f);
    }
    fn udp(&self, mac: [u8; 6], dst: [u8; 4], port: u16, data: &[u8]) {
        let mut p = PORT.to_be_bytes().to_vec();
        p.extend(port.to_be_bytes());
        p.extend((8 + data.len() as u16).to_be_bytes());
        p.extend([0, 0]);
        p.extend(data);
        self.ip_packet(mac, dst, 17, &p);
    }
    /// Wait up to 100 ms for a frame from the unit; with a way out, for one from there too. True: the unit's
    /// socket has (or may have) one.
    fn wait(&self) -> bool {
        let gate = self.gate.as_ref().and_then(|g| g.link());
        match (self.phone.as_ref().and_then(|g| g.link()), gate) {
            // both: we can wait for two only, so the phone's, and a short while (the way out is looked at after it)
            (Some(phone), other) => crate::sys::wait_either(&self.sock, phone, if other.is_some() { 5 } else { 100 }),
            (None, Some(link)) => crate::sys::wait_either(&self.sock, link, 100),
            (None, None) => true,
        }
    }
    /// lines of the gate for the log; one that begins with "once:" is written the first time only
    fn notes(&mut self, notes: Vec<String>) {
        for n in notes {
            match n.strip_prefix("once:") {
                Some(text) => self.once(format!("gate{text}"), text),
                None => self.say(&n),
            }
        }
    }
    fn dns_answer(&self, port: u16, data: &[u8]) {
        let mut p = 53u16.to_be_bytes().to_vec();
        p.extend(port.to_be_bytes());
        p.extend((8 + data.len() as u16).to_be_bytes());
        p.extend([0, 0]);
        p.extend(data);
        self.ip_packet(self.unit_mac, self.unit_ip, 17, &p);
    }
    /// With a way out the unit needs a default route, and it has none of its own: CommManager.exe adds one
    /// through the modem when the modem says "I am your internet gateway" (A3/0308 with data 80; read from the
    /// unit's code, notes/vcm-route.md). The Wi-Fi sequence says so too, but only once Wi-Fi is switched on in the
    /// settings; here it is said without that, from 45 s after the start, every 5 s until the unit agrees.
    fn route_ask(&mut self, now: f64) {
        if self.gate.is_none() || self.route_in || now < 45.0 || now - self.route_asked < 5.0 {
            return;
        }
        self.route_asked = now;
        self.tell_unit(&unhex("00a3030800000009a30802300202000080"));
    }
    /// the unit's acknowledgement of, and answer to, `route_ask` (its handle ends in 30): true if it was one
    fn route_answer(&mut self, d: &[u8]) -> bool {
        if d.len() < 16 || d[..4] != [0, 0xa3, 3, 8] || d[8..12] != [0xa3, 8, 2, 0x30] {
            return false;
        }
        match d[13] {
            0x04 => {
                self.tell_unit(&unhex("00a3030800000008a308023002700000"));
                if d.get(16) == Some(&0x80) && !self.route_in {
                    self.route_in = true;
                    self.say("the unit takes the modem as its internet gateway: its default route is in");
                }
            }
            0xe0 => self.once("route-refused".into(), "the unit refuses the modem as its internet gateway (it could not add the route); asked again"),
            _ => {}
        }
        true
    }
    /// what came back through the way out: to the unit
    fn gate_in(&mut self) {
        let Some(got) = self.gate.as_mut().map(|g| g.poll()) else { return };
        for f in got.frames {
            if self.gate_log {
                let t = tcp_line(&f);
                self.say(&format!("in:  {t}"));
            }
            self.send(f);
        }
        for (port, a) in got.answers {
            self.dns_answer(port, &a);
        }
        self.notes(got.notes);
    }
    /// what came back from this PC's port for the phone: to the unit, if it is that and nothing else
    fn phone_in(&mut self) {
        let Some(got) = self.phone.as_mut().map(|g| g.poll()) else { return };
        for f in got.frames {
            let ihl = if f.len() > 14 { (f[14] & 15) as usize * 4 } else { 0 };
            if f.len() >= 14 + ihl + 20 && ihl >= 20 && f[12..14] == [8, 0] && f[23] == 6 && f[26..30] == VCM_IP && f[14 + ihl..16 + ihl] == PHONE_PORT.to_be_bytes() {
                if self.gate_log {
                    let t = tcp_line(&f);
                    self.say(&format!("phone in:  {t}"));
                }
                self.send(f);
            }
        }
        for n in got.notes {
            self.say(&format!("phone: {}", n.trim_start_matches("once:")));
        }
    }
    fn tell_unit(&mut self, data: &[u8]) {
        self.say(&format!("VCM -> IHU {}  {}", hex(data), describe(data)));
        self.udp(self.unit_mac, self.unit_ip, self.unit_port, data);
    }
    fn machine(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        let out = self.machine.process(&hex(data), self.t0.elapsed().as_secs_f64());
        self.machine_log();
        out
    }
    fn machine_log(&mut self) {
        for l in std::mem::take(&mut self.machine.log) {
            self.say(&format!("vcm: {l}"));
        }
    }

    /// our own answers; true if the message was dealt with here
    fn own_answer(&mut self, d: &[u8]) -> bool {
        let (service, op) = (u16::from_be_bytes([d[0], d[1]]), u16::from_be_bytes([d[2], d[3]]));
        let (kind, handle) = (d[13], [d[8], d[9], d[10], d[11]]);
        if kind == 0xe0 {
            // an error: never acknowledged; the Wi-Fi sequence gives a step up if it was the answer to it
            for a in self.machine(d) {
                self.tell_unit(&a);
            }
            return true;
        }
        if matches!(kind, 0x70 | 0x06) {
            return kind != 0x06 || service == 0xffff;
        }
        let ack = message(service, op, 0x70, handle, &[]);
        if kind == 0x01 {
            // a set-request that wants no answer: the acknowledgement is all there is to send, so it is not
            // an acknowledgement with nothing after it that the unit would wait on
            self.tell_unit(&ack);
            return true;
        }
        if kind == 0x04 || kind == 0x05 {
            // the unit's own answers and notices: the Wi-Fi sequence may go on from them (it then acknowledges
            // itself); if not, we acknowledge
            let answers = self.machine(d);
            if answers.is_empty() {
                self.tell_unit(&ack);
            }
            for a in answers {
                self.tell_unit(&a);
            }
            return true;
        }
        let data = match (kind, service, op) {
            (0, 0xa9, 0x0902) => gnss(now_utc(), &self.car.now()), // position and time
            // WLANMode: 0 while Wi-Fi is off (that 0 is "off" is a guess), else the value the unit set itself
            (0, 0xa4, 0x0400) => vec![self.machine.mode()],
            (0, 0xab, 0x0b01) => vec![0],                              // DownloadStatus: status 0, no list
            _ => return false,
        };
        self.tell_unit(&ack);
        self.tell_unit(&message(service, op, 0x04, handle, &data));
        if op == 0x0902 {
            self.gnss_on = true;
        }
        true
    }

    fn frame_in(&mut self, f: &[u8]) {
        if f.len() < 34 {
            return;
        }
        let src: [u8; 6] = f[6..12].try_into().unwrap();
        if f[12..14] == [8, 6] {
            if f.len() < 42 {
                return;
            }
            // ARP: who has 198.18.32.1?
            let (op, sha, spa, tpa) = (&f[20..22], &f[22..28], &f[28..32], &f[38..42]);
            if op == [0, 1] && (tpa == VCM_IP || tpa == crate::dim::IP) {
                // the modem, or the driver display: both are us
                let (mac, addr) = if tpa == VCM_IP { (VCM_MAC, VCM_IP) } else { (crate::dim::MAC, crate::dim::IP) };
                let mut r = sha.to_vec();
                r.extend(mac);
                r.extend([8, 6]);
                r.extend(&f[14..20]);
                r.extend([0, 2]);
                r.extend(mac);
                r.extend(addr);
                r.extend(sha);
                r.extend(spa);
                self.send(r);
            } else if op == [0, 1] && spa != tpa {
                self.once(format!("arp{}", ip(tpa)), &format!("ARP: the unit looks for {} (nobody there)", ip(tpa)));
            }
            return;
        }
        if f[12..14] != [8, 0] || f[14] >> 4 != 4 {
            return;
        }
        let ihl = (f[14] & 15) as usize * 4;
        if ihl < 20 {
            return;
        }
        // A part of a packet that was cut up ("more follow", or not the first): we do not put packets together,
        // and a part read as a whole one would be answered wrongly (half a ping, data taken for a UDP header).
        // Everything the unit sends us fits one frame.
        if u16::from_be_bytes([f[20], f[21]]) & 0x3fff != 0 {
            self.once("fragment".into(), &format!("a part of a cut-up IP packet from {} to {} (protocol {}): not put together, not answered", ip(&f[26..30]), ip(&f[30..34]), f[23]));
            return;
        }
        let end = (14 + u16::from_be_bytes([f[16], f[17]]) as usize).min(f.len());
        let (proto, sip, dip): (u8, [u8; 4], [u8; 4]) = (f[23], f[26..30].try_into().unwrap(), f[30..34].try_into().unwrap());
        if 14 + ihl > end {
            return;
        }
        let p = &f[14 + ihl..end];
        if sip[..2] == VCM_IP[..2] && sip != VCM_IP {
            self.unit_mac = src;
            self.unit_ip = sip;
        }
        if proto == 1 && (dip == VCM_IP || dip == crate::dim::IP) && p.first() == Some(&8) {
            // ping
            let mut body = vec![0, 0, 0, 0];
            body.extend(&p[4.min(p.len())..]);
            let c = csum(&body).to_be_bytes();
            body[2] = c[0];
            body[3] = c[1];
            let mac = if dip == VCM_IP { VCM_MAC } else { crate::dim::MAC };
            self.ip_packet_from(mac, dip, src, sip, 1, &body);
        } else if proto == 6 && dip == crate::dim::IP {
            // the driver display's stand-in: DIMManager's connection
            let now = self.t0.elapsed().as_secs_f64();
            let was = self.dim.connected();
            for s in self.dim.segment_in(sip, p, now) {
                self.ip_packet_from(crate::dim::MAC, crate::dim::IP, src, sip, 6, &s);
            }
            if self.dim.connected() != was {
                self.say(if was { "the unit's connection to the driver display (198.18.24.1:50000) ended; what it sent is in dim.txt" } else { "the unit is connected to the driver display's stand-in (198.18.24.1:50000); what it sends is in dim.txt" });
            }
        } else if proto == 17 && p.len() >= 8 {
            let (sport, dport) = (u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]]));
            let data = &p[8..];
            if dport == PORT && (dip == VCM_IP || dip == BCAST_IP || dip == [255; 4]) {
                self.unit_port = sport;
                if data.starts_with(&[0xff, 0xff, 0xff, 0x01]) {
                    let key = format!("live{}{}", hex(&data[..11.min(data.len())]), hex(data.get(12..).unwrap_or(&[])));
                    self.once(key, &format!("IHU liveness {} (byte 11 counts)", hex(data)));
                    return;
                }
                self.say(&format!("IHU -> VCM {}  {}", hex(data), describe(data)));
                if self.route_answer(data) {
                    return;
                }
                if data.len() >= 16 && self.own_answer(data) {
                    return;
                }
                // What neither we nor the Wi-Fi sequence answer gets no acknowledgement: the unit repeats it seven
                // times and gives up. An acknowledgement with no answer after it is worse: OTAManager then waited
                // for ever and the unit's watchdog raised an exception (seen, 2026-12-28).
                for a in self.machine(data) {
                    self.tell_unit(&a);
                }
            } else if dport == crate::console::PORT && dip == VCM_IP {
                // our console agent in the unit (console/ihucon.c)
                if let Some(r) = self.console.packet(data) {
                    let mut p = crate::console::PORT.to_be_bytes().to_vec();
                    p.extend(sport.to_be_bytes());
                    p.extend((8 + r.len() as u16).to_be_bytes());
                    p.extend([0, 0]);
                    p.extend(r);
                    self.ip_packet(self.unit_mac, self.unit_ip, 17, &p);
                }
            } else if dport == 53 && self.gate.is_some() {
                let mut notes = vec![];
                let reply = self.gate.as_mut().and_then(|g| g.ask(data, sport, &mut notes));
                if reply.as_ref().is_some_and(|r| r[3] & 15 == 3) {
                    self.asked(&dns_name(data));
                }
                self.notes(notes);
                if let Some(r) = reply {
                    self.dns_answer(sport, &r);
                }
            } else if dport == 53 {
                let name = dns_name(data);
                self.once(format!("dns{name}"), &format!("DNS: the unit asks for {name} (not answered)"));
                self.asked(&name);
            } else {
                self.once(
                    format!("udp{}{dport}", ip(&dip)),
                    &format!("UDP to {}:{dport} from port {sport}, {} bytes: {} (not answered)", ip(&dip), data.len(), hex(&data[..32.min(data.len())])),
                );
            }
        } else if proto == 6 && p.len() >= 14 {
            let port = u16::from_be_bytes([p[2], p[3]]);
            let first = p[13] & 0x3f == 2;
            if dip == VCM_IP && port == PHONE_PORT && self.phone.is_some() {
                if self.gate_log {
                    let t = tcp_line(f);
                    self.say(&format!("phone out: {t}"));
                }
                if first {
                    self.say(&format!("phone: the unit connects to {}:{port}; it is passed to this PC's port {port}", ip(&dip)));
                }
                if let Some(g) = self.phone.as_mut() {
                    g.to_this_pc(f);
                }
                return;
            }
            // the way out, for an address that an answer of ours has named (never one of the car's own network)
            let out = dip[..2] != VCM_IP[..2] && self.gate.as_mut().is_some_and(|g| g.out(f, dip));
            if out && self.gate_log {
                let t = tcp_line(f);
                self.say(&format!("out: {t}"));
            }
            if out && first {
                let name = self.gate.as_ref().and_then(|g| g.name_of(dip)).unwrap_or("?").to_string();
                self.say(&format!("out: the unit connects to {name} ({}:{port})", ip(&dip)));
            } else if !out && first {
                let why = if self.gate.is_some() && dip[..2] != VCM_IP[..2] { "refused: no answer of ours has named this address" } else { "not answered" };
                self.once(format!("tcp{}{port}", ip(&dip)), &format!("TCP: the unit connects to {}:{port} ({why})", ip(&dip)));
            }
        }
    }
}

/// a TCP frame in a line: addresses, ports, flags, numbers, length
fn tcp_line(f: &[u8]) -> String {
    if f.len() < 54 || f[12..14] != [8, 0] || f[23] != 6 {
        return format!("{} bytes, type {:02x}{:02x}", f.len(), f.get(12).unwrap_or(&0), f.get(13).unwrap_or(&0));
    }
    let ihl = (f[14] & 15) as usize * 4;
    let total = u16::from_be_bytes([f[16], f[17]]) as usize;
    let Some(t) = f.get(14 + ihl..) else { return "short".into() };
    if t.len() < 20 {
        return "short".into();
    }
    let n = |i: usize| u32::from_be_bytes([t[i], t[i + 1], t[i + 2], t[i + 3]]);
    let flags: String = [(2, 'S'), (16, 'A'), (8, 'P'), (1, 'F'), (4, 'R')].iter().filter(|(b, _)| t[13] & b != 0).map(|(_, c)| *c).collect();
    format!("{}:{} > {}:{} {flags} seq {} ack {} win {} data {} (frame {})", ip(&f[26..30]), u16::from_be_bytes([t[0], t[1]]), ip(&f[30..34]), u16::from_be_bytes([t[2], t[3]]),
        n(4), n(8), u16::from_be_bytes([t[14], t[15]]), total.saturating_sub(ihl + (t[12] >> 4) as usize * 4), f.len())
}

fn dns_name(q: &[u8]) -> String {
    let (mut labels, mut i) = (vec![], 12);
    while i < q.len() && q[i] != 0 {
        let n = q[i] as usize;
        labels.push(String::from_utf8_lossy(q.get(i + 1..i + 1 + n).unwrap_or(&[])).into_owned());
        i += 1 + n;
    }
    labels.join(".")
}

/// The stand-in, running in a thread of its own until `stop` is called or the handle is dropped.
pub struct Handle {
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

/// `ours`: the socket we listen on; `theirs`: QEMU's; `log`: the file the exchange is written to
/// `allow`: None, and nothing leaves this PC; or the names the unit may reach (network = "filtered")
/// `phone`: the unit reaches this PC's port PHONE_PORT at the modem's address (`--phone`)
pub fn start(ours: &Path, theirs: &Path, log: &Path, car: std::sync::Arc<crate::drive::Drive>, allow: Option<Vec<String>>, phone: bool) -> Result<Handle, String> {
    let _ = std::fs::remove_file(ours);
    let _ = std::fs::remove_file(theirs);
    let sock = crate::sys::dgram(ours).map_err(|e| format!("{}: {e}", ours.display()))?;
    sock.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
    crate::sys::roomy(&sock);
    // sending never waits long: see `send`
    sock.set_write_timeout(Some(SEND_WAIT)).map_err(|e| e.to_string())?;
    let file = std::fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let mut v = Vcm {
        sock,
        theirs: theirs.to_path_buf(),
        log: Box::new(file),
        t0: Instant::now(),
        unit_mac: BCAST_MAC,
        unit_ip: [198, 18, 34, 1],
        unit_port: PORT,
        seen: HashSet::new(),
        machine: wifi::Machine::default(),
        gnss_on: false,
        car,
        dim: crate::dim::Dim::new(log.parent().unwrap_or(Path::new("."))),
        dim_ask: log.with_file_name("dim.ask"),
        console: crate::console::Console::new(log.parent().unwrap_or(Path::new("."))),
        dropped: std::cell::Cell::new(0),
            free_at: std::cell::Cell::new(Instant::now()),
        told_dropped: 0,
        dir: log.parent().unwrap_or(Path::new(".")).to_path_buf(),
        gate: None,
        gate_log: std::env::var_os("IHU_GATELOG").is_some(),
        route_asked: 0.0,
        route_in: false,
        phone: None,
    };
    v.internet(allow)?;
    if phone {
        v.phone = Some(crate::gate::Gate::start_to_this_pc(v.unit_ip, VCM_IP, VCM_MAC)?);
        v.say(&format!("phone: a connection of the unit's to 198.18.32.1:{PHONE_PORT} reaches this PC's port {PHONE_PORT} (adb forward tcp:{PHONE_PORT} tcp:{PHONE_PORT} leads on to a phone); nothing else of this PC"));
    }
    let _ = std::fs::remove_file(&v.dim_ask);
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || {
        v.say("the VCM is at 198.18.32.1, state IDLE");
        let (mut count, mut next_live, mut state) = (0u32, 1.0, v.machine.state);
        let mut buf = [0u8; 4096];
        while !flag.load(Ordering::Relaxed) {
            if let Some(n) = v.wait().then(|| v.sock.recv(&mut buf).ok()).flatten() {
                let f = buf[..n].to_vec();
                // a frame we cannot read must not end the modem: the unit would lose its network for the run
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| v.frame_in(&f))).is_err() {
                    v.say(&format!("error: a fault of ours on the frame {}", hex(&f)));
                }
            }
            v.gate_in();
            v.phone_in();
            let now = v.t0.elapsed().as_secs_f64();
            v.route_ask(now);
            for m in v.machine.tick(now) {
                v.tell_unit(&m);
            }
            // the driver display's side: a message asked for by `ihu dim pick` (hex, a line each), bytes to send again
            // (taken away first, then read: a line added meanwhile goes into a new file and is not lost)
            let taken = v.dim_ask.with_extension("taken");
            if std::fs::rename(&v.dim_ask, &taken).is_ok() {
                let text = std::fs::read_to_string(&taken).unwrap_or_default();
                let _ = std::fs::remove_file(&taken);
                v.dim.queue.extend(text.lines().map(unhex).filter(|m| !m.is_empty()));
            }
            // the way out switched on or off, or other names (`ihu internet`, the panel)
            let (wish, taken) = (crate::gate::wish_file(&v.dir), v.dir.join("internet.taken"));
            if std::fs::rename(&wish, &taken).is_ok() {
                let text = std::fs::read_to_string(&taken).unwrap_or_default();
                let _ = std::fs::remove_file(&taken);
                if let Some(Err(e)) = crate::gate::wished(&text).map(|a| v.internet(a)) {
                    v.say(&format!("error: {e}"));
                }
            }
            v.console.take();
            let (peer_mac, peer) = (v.unit_mac, v.unit_ip);
            for s in v.dim.tick(now) {
                v.ip_packet_from(crate::dim::MAC, crate::dim::IP, peer_mac, peer, 6, &s);
            }
            v.machine_log();
            v.tell_dropped();
            if v.machine.state != state {
                state = v.machine.state;
                v.say(&format!("state {}", state.name()));
            }
            if now >= next_live {
                next_live += 1.0;
                // "I am here": FFFF/FF01, kind 6, plain bytes; byte 11 counts
                let live = [0xff, 0xff, 0xff, 0x01, 0, 0, 0, 0x0c, 0xff, 0x01, 0x06, count as u8, 0x02, 0x06, 0x01, 0x00, 0x01, 0, 0, 0];
                v.udp(BCAST_MAC, BCAST_IP, PORT, &live);
                count += 1;
                if v.gnss_on {
                    // the position, once a second, as a notice
                    let fix = v.car.now();
                    if fix.speed > 0.0 && count % 10 == 0 {
                        v.say(&format!("car: {:.5}, {:.5}, heading {:.0}, {:.0} km/h", fix.lat, fix.lon, fix.heading, fix.speed * 3.6));
                    }
                    let d = message(0xa9, 0x0902, 0x05, [0xa9, 0x02, 0x05, count as u8], &gnss(now_utc(), &fix));
                    if count % 60 == 1 {
                        v.say(&format!("VCM -> IHU {}  {} (every second; one in 60 is written here)", hex(&d), describe(&d)));
                    }
                    v.udp(v.unit_mac, v.unit_ip, v.unit_port, &d);
                }
            }
        }
    });
    Ok(Handle { stop, thread: Some(thread) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a worked example made from the decoder in Telematics.exe: 2026-12-28 12:00:00 UTC, Gothenburg
    #[test]
    fn the_route_is_asked_for_until_the_unit_agrees_and_only_with_a_way_out() {
        let (mut v, qemu, _dir) = stand_in("route");
        v.route_ask(60.0);
        v.route_in = false;
        // no gate: nothing is asked (a frame would lie in the socket)
        qemu.set_nonblocking(true).unwrap();
        let mut b = [0u8; 2048];
        assert!(qemu.recv(&mut b).is_err());
        // the unit's acknowledgement and its answer with handle 30
        assert!(v.route_answer(&unhex("00a3030800000008a308023002700000")) && !v.route_in);
        assert!(v.route_answer(&unhex("00a3030800000009a30802300204000080")) && v.route_in);
        // the Wi-Fi sequence's own exchange (another handle) is not ours
        assert!(!v.route_answer(&unhex("00a3030800000009a30802540204000080")));
    }

    #[test]
    fn gnss_matches_the_decoder() {
        let t = 1798459200; // 2026-12-28 12:00:00 UTC
        assert_eq!(civil(t), (2026, 12, 28, 12, 0, 0));
        let fix = |heading, speed| crate::drive::Fix { lat: 57.7089, lon: 11.9746, heading, speed };
        assert_eq!(hex(&gnss(t, &fix(0.0, 0.0))), "06af6c0003263dce82811107d19ed2132b56089800000000186a0000040608000000100000000505078500");
    }

    #[test]
    fn message_head() {
        assert_eq!(hex(&message(0xa4, 0x0400, 0x04, [0xa4, 0, 0, 0x10], &[0])), "00a4040000000009a40000100204000000");
        assert_eq!(describe(&unhex("00a9090200000008a902000102000000")), "[service a9 operation 0902 request, 0 data bytes]");
    }

    /// the exchange seen with the Python stand-in and the emulated unit
    #[test]
    fn wifi_sequence() {
        let mut m = wifi::Machine::default();
        let h = |v: Vec<Vec<u8>>| v.iter().map(|x| hex(x)).collect::<Vec<_>>();
        assert_eq!(h(m.process("00a4040d00000008a40d003f02000000", 0.0)), ["00a4040d00000008a40d003f02700000", "00a4040d0000000aa40d003f020400000000"]);
        assert_eq!(h(m.process("00a3030f00000008a30f004002000000", 0.0)), ["00a3030f00000008a30f004002700000", "00a3030f00000009a30f00400204000000"]);
        assert_eq!(m.state, wifi::State::Handshake);
        assert_eq!(h(m.process("00a4040000000009a40002380202000020", 0.0)), ["00a4040000000008a400023802700000", "00a3031100000009a31102500202000000"]);
        assert_eq!(h(m.process("00a3031100000009a31102500204000000", 0.0)), ["00a3031100000008a311025002700000", "00a3031000000009a31002510202000000"]);
        assert_eq!(h(m.process("00a3031000000009a31002510204000000", 0.0)), ["00a3031000000008a310025102700000", "00a3030800000009a30802520202000000"]);
        assert_eq!(
            h(m.process("00a3030800000009a30802520204000000", 0.0)),
            ["00a3030800000008a308025202700000", "00a3030a00000009a30a05000205000000", "00a4040000000009a40005000205000020", "00a3030800000009a30802540202000080"]
        );
        assert_eq!(
            h(m.process("00a3030800000009a30802540204000080", 1.0)),
            ["00a3030800000008a308025402700000", "00a4040000000009a40005000205000020", "00a4040000000009a40002380204000020"]
        );
        assert_eq!(m.state, wifi::State::Scanning);
        assert!(m.tick(3.0).is_empty());
        assert_eq!(h(m.tick(6.5)), ["00a4040d00000012a40d05000205000000833a32b9ba30b9baa0"]);
        let out = h(m.process("00a4040800000018a408026b0202000008746564747465647419d195cdd185cc", 7.0));
        assert_eq!(out[0], "00a4040800000008a408026b02700000");
        assert_eq!(out[1], "00a4040800000009a408026b02e0000048");
        assert_eq!(out[3], "00a4040800000010a408026b020400000ce8cae6e8c2e680");
        assert_eq!(out[8], "00a3030800000009a30802550202000080");
        assert_eq!(m.log.last().unwrap(), "WiFi password decoded: tedttedt");
        assert_eq!(h(m.process("00a3030800000009a30802550204000080", 8.0)), ["00a3030800000008a308025502700000", "00a4040200000009a4020500020500001a"]);
        assert_eq!(m.state, wifi::State::Connected);
        assert_eq!(h(m.tick(13.5)), ["00a4040d00000012a40d05000205000040a33a32b9ba30b9b8b0"]);
        assert_eq!(m.mode(), 0x20);
    }

    fn texts(v: Vec<Vec<u8>>) -> Vec<String> {
        v.iter().map(|x| hex(x)).collect()
    }
    /// a machine with the Wi-Fi page open and the box just ticked: our first request (counter 50) is out
    fn switching_on() -> wifi::Machine {
        let mut m = wifi::Machine::default();
        m.process("00a4040d00000008a40d003f02000000", 0.0);
        m.process("00a3030f00000008a30f004002000000", 0.0);
        assert_eq!(texts(m.process("00a4040000000009a40002380202000020", 0.0))[1], "00a3031100000009a31102500202000000");
        assert_eq!((m.state, m.mode()), (wifi::State::Setup, 0));
        m
    }
    /// the same, through to "scanning"
    fn scanning() -> wifi::Machine {
        let mut m = switching_on();
        m.process("00a3031100000009a31102500204000000", 0.0);
        m.process("00a3031000000009a31002510204000000", 0.0);
        m.process("00a3030800000009a30802520204000000", 0.0);
        m.process("00a3030800000009a30802540204000080", 0.0);
        assert_eq!((m.state, m.mode()), (wifi::State::Scanning, 0x20));
        m
    }

    #[test]
    fn wifi_a_repeated_answer_does_not_take_setup_on() {
        let mut m = switching_on();
        m.process("00a3031100000009a31102500204000000", 0.0);
        m.process("00a3031000000009a31002510204000000", 0.0);
        assert_eq!(texts(m.process("00a3030800000009a30802520204000000", 0.0)).len(), 4);
        // the first A3/0308 answer once more: acknowledged, and no more; upstream took it for the second
        assert_eq!(texts(m.process("00a3030800000009a30802520204000000", 0.0)), ["00a3030800000008a308025202700000"]);
        assert_eq!(m.state, wifi::State::Setup);
        // the unit's set-request once more: acknowledged again, its answer still to come
        assert_eq!(texts(m.process("00a4040000000009a40002380202000020", 0.0)), ["00a4040000000008a400023802700000"]);
        assert_eq!(texts(m.process("00a3030800000009a30802540204000080", 0.0)).last().unwrap(), "00a4040000000009a40002380204000020");
        assert_eq!(m.state, wifi::State::Scanning);
    }

    #[test]
    fn wifi_setup_is_given_up_when_the_unit_refuses_or_is_silent() {
        // an error to our request: nothing acknowledged, the unit's set-request answered with mode 0, off again
        let mut m = switching_on();
        assert_eq!(texts(m.process("00a3031100000009a311025002e0000002", 1.0)), ["00a4040000000009a40002380204000000"]);
        assert_eq!((m.state, m.mode()), (wifi::State::Handshake, 0));
        assert!(m.tick(100.0).is_empty());
        // an error to something we did not ask is nothing to us
        let mut m = switching_on();
        assert!(m.process("00a3031100000009a311024f02e0000002", 1.0).is_empty());
        assert_eq!(m.state, wifi::State::Setup);
        // no answer: the same after the wait, and the box can be ticked again
        assert!(m.tick(29.0).is_empty());
        assert_eq!(texts(m.tick(31.0)), ["00a4040000000009a40002380204000000"]);
        assert_eq!(m.state, wifi::State::Handshake);
        assert_eq!(texts(m.process("00a4040000000009a40002390202000020", 40.0))[1], "00a3031100000009a31102510202000000");
        assert_eq!(m.state, wifi::State::Setup);
    }

    #[test]
    fn wifi_is_switched_off_again() {
        let mut m = scanning();
        assert_eq!(texts(m.tick(6.0)).len(), 1);
        // the box unticked: acknowledged, answered with mode 0, no more notices
        assert_eq!(texts(m.process("00a4040000000009a40002410202000000", 7.0)), ["00a4040000000008a400024102700000", "00a4040000000009a40002410204000000"]);
        assert_eq!((m.state, m.mode()), (wifi::State::Handshake, 0));
        assert!(m.tick(20.0).is_empty() && m.tick(60.0).is_empty());
        // half-way through switching on: that request gets its answer first
        let mut m = switching_on();
        assert_eq!(
            texts(m.process("00a4040000000009a40002410202000000", 1.0)),
            ["00a4040000000009a40002380204000000", "00a4040000000008a400024102700000", "00a4040000000009a40002410204000000"]
        );
        assert_eq!(m.state, wifi::State::Handshake);
        // before the page was ever opened nothing of this is answered, as upstream
        assert!(wifi::Machine::default().process("00a4040000000009a40002410202000000", 0.0).is_empty());
    }

    #[test]
    fn wifi_a_connection_that_is_not_confirmed() {
        let mut m = scanning();
        let out = texts(m.process("00a4040800000018a408026b0202000008746564747465647419d195cdd185cc", 7.0));
        assert_eq!(out[8], "00a3030800000009a30802550202000080");
        assert_eq!(m.state, wifi::State::Connecting);
        // an answer to an earlier A3/0308: acknowledged, not taken for the confirmation
        assert_eq!(texts(m.process("00a3030800000009a30802540204000080", 8.0)), ["00a3030800000008a308025402700000"]);
        assert_eq!(m.state, wifi::State::Connecting);
        assert!(m.tick(36.0).is_empty());
        assert!(m.tick(37.5).is_empty());
        assert_eq!((m.state, m.mode()), (wifi::State::Scanning, 0x20));
        assert_eq!(texts(m.tick(43.0)), ["00a4040d00000012a40d05000205000000833a32b9ba30b9baa0"]);
    }

    /// a stand-in with a socket of QEMU's that the test reads, and nothing written to a log
    fn stand_in(name: &str) -> (Vcm, Dgram, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ihu-vcm-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let qemu = crate::sys::dgram(&dir.join("qemu.sock")).unwrap();
        qemu.set_nonblocking(true).unwrap();
        let sock = crate::sys::dgram_unbound().unwrap();
        sock.set_write_timeout(Some(SEND_WAIT)).unwrap();
        let car = Arc::new(crate::drive::Drive::new(crate::drive::Route::round(57.7089, 11.9746), 0.0));
        let v = Vcm {
            sock,
            theirs: dir.join("qemu.sock"),
            log: Box::new(std::io::sink()),
            t0: Instant::now(),
            unit_mac: BCAST_MAC,
            unit_ip: [198, 18, 34, 1],
            unit_port: PORT,
            seen: HashSet::new(),
            machine: wifi::Machine::default(),
            gnss_on: false,
            car,
            dim: crate::dim::Dim::new(&dir),
            dim_ask: dir.join("dim.ask"),
            console: crate::console::Console::new(&dir),
            dropped: std::cell::Cell::new(0),
            free_at: std::cell::Cell::new(Instant::now()),
            told_dropped: 0,
            dir: dir.clone(),
            gate: None,
            gate_log: false,
            route_asked: 0.0,
            route_in: false,
            phone: None,
        };
        (v, qemu, dir)
    }
    /// an IPv4 frame from the unit to the modem; `frag` is the header's flags and offset
    fn frame(proto: u8, frag: u16, payload: &[u8]) -> Vec<u8> {
        let mut f = VCM_MAC.to_vec();
        f.extend([2, 0, 0, 0, 0x34, 1, 8, 0, 0x45, 0]);
        f.extend((20 + payload.len() as u16).to_be_bytes());
        f.extend([0, 1]);
        f.extend(frag.to_be_bytes());
        f.extend([64, proto, 0, 0, 198, 18, 34, 1]);
        f.extend(VCM_IP);
        f.extend(payload);
        f
    }
    fn answers(q: &Dgram) -> Vec<Vec<u8>> {
        let mut buf = [0u8; 2048];
        std::iter::from_fn(|| q.recv(&mut buf).ok().map(|n| buf[..n].to_vec())).collect()
    }

    #[test]
    fn the_driver_display_answers_at_its_own_address() {
        let (mut v, q, dir) = stand_in("dim");
        // who has 198.18.24.1?
        let mut arp = BCAST_MAC.to_vec();
        arp.extend([2, 0, 0, 0, 0x34, 1, 8, 6, 0, 1, 8, 0, 6, 4, 0, 1, 2, 0, 0, 0, 0x34, 1, 198, 18, 34, 1, 0, 0, 0, 0, 0, 0]);
        arp.extend(crate::dim::IP);
        v.frame_in(&arp);
        let got = answers(&q);
        assert!(got.len() == 1 && got[0][6..12] == crate::dim::MAC && got[0][28..32] == crate::dim::IP);
        // a connection to its port 50000 is taken, from the display's address and not the modem's
        let mut syn = frame(6, 0, &crate::dim::segment(49200, 50000, 77, 0, 2, &[], [198, 18, 34, 1], crate::dim::IP));
        syn[30..34].copy_from_slice(&crate::dim::IP);
        v.frame_in(&syn);
        let got = answers(&q);
        assert_eq!(got.len(), 1);
        let r = &got[0];
        assert_eq!((&r[6..12], &r[26..30], r[23], r[14 + 20 + 13]), (&crate::dim::MAC[..], &crate::dim::IP[..], 6, 0x12));
        assert_eq!(csum(&r[14..34]), 0);
        // to the modem's address there is still nobody on that port
        v.frame_in(&frame(6, 0, &crate::dim::segment(49201, 13400, 5, 0, 2, &[], [198, 18, 34, 1], VCM_IP)));
        assert!(answers(&q).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_ping_is_answered_and_parts_of_packets_are_not() {
        let (mut v, q, dir) = stand_in("ping");
        let ping = [8, 0, 0, 0, 0x12, 0x34, 0, 1, b'a', b'b', b'c'];
        v.frame_in(&frame(1, 0, &ping));
        let got = answers(&q);
        assert_eq!(got.len(), 1);
        let r = &got[0];
        assert_eq!(r.len(), 60); // padded to the least a frame may be
        assert_eq!((&r[..6], &r[6..12], &r[26..30], &r[30..34]), (&[2, 0, 0, 0, 0x34, 1][..], &VCM_MAC[..], &VCM_IP[..], &[198, 18, 34, 1][..]));
        assert_eq!(csum(&r[14..34]), 0);
        assert_eq!((r[34], &r[38..45]), (0, &ping[4..]));
        assert_eq!(csum(&r[34..45]), 0);
        // "do not cut up" alone is a whole packet
        v.frame_in(&frame(1, 0x4000, &ping));
        assert_eq!(answers(&q).len(), 1);
        // the first part of a cut-up ping (more follow), a later part that happens to begin like a ping, and a
        // later part of a UDP packet whose data looks like a message to port 50000: none is answered
        v.frame_in(&frame(1, 0x2000, &ping));
        v.frame_in(&frame(1, 185, &ping));
        let mut udp = vec![0xc3, 0x50, 0xc3, 0x50, 0, 24, 0, 0];
        udp.extend(unhex("00a9090200000008a902000102000000"));
        v.frame_in(&frame(17, 185, &udp));
        assert!(answers(&q).is_empty());
        assert!(!v.gnss_on && v.seen.contains("fragment"));
        // the same UDP packet whole: acknowledged and answered
        v.frame_in(&frame(17, 0, &udp));
        let got = answers(&q);
        assert_eq!(got.len(), 2);
        assert_eq!(hex(&got[0][42..58]), "00a9090200000008a902000102700000");
        assert!(v.gnss_on);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_wifi_mode_is_what_the_unit_set_and_a_request_without_answer_is_acknowledged() {
        let (mut v, q, dir) = stand_in("mode");
        let udp = |m: &str| {
            let mut p = vec![0xc3, 0x50, 0xc3, 0x50, 0, 0, 0, 0];
            p.extend(unhex(m));
            frame(17, 0, &p)
        };
        v.frame_in(&udp("00a4040000000008a400000102000000"));
        assert_eq!(hex(&answers(&q)[1][42..59]), "00a4040000000009a40000010204000000");
        v.machine = scanning();
        v.frame_in(&udp("00a4040000000008a400000202000000"));
        assert_eq!(hex(&answers(&q)[1][42..59]), "00a4040000000009a40000020204000020");
        // kind 01, "set, no answer wanted": the acknowledgement alone
        v.frame_in(&udp("00a4040100000009a40101030201000000"));
        let got = answers(&q);
        assert_eq!(got.len(), 1);
        assert_eq!(hex(&got[0][42..58]), "00a4040100000008a401010302700000");
        // kind 03 wants an answer we do not have: nothing, as for a request
        v.frame_in(&udp("00a4040100000008a401030402030000"));
        assert!(answers(&q).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_queue_does_not_hold_the_modem() {
        let (v, q, dir) = stand_in("full");
        let t = Instant::now();
        // nobody reads: the queue of QEMU's socket fills, and each further frame costs the short wait, no more
        for _ in 0..3000 {
            v.send(vec![0; 60]);
            if v.dropped.get() >= 3 {
                break;
            }
        }
        assert!(v.dropped.get() >= 3 || !crate::sys::TELLS_LOSS, "the queue never filled");
        assert!(t.elapsed() < Duration::from_secs(5));
        drop(q);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
