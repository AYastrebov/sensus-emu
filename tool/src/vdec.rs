//! The PC's side of the unit's video decoder (machine/ihu_vcp.h is the other).
//!
//! The machine connects to a port on this PC's loopback and sends, for each picture the unit wants decoded,
//! the H.264 bytes as they lie in the unit's memory. The answer is the picture: luma, then the two chroma
//! planes interleaved (NV12), rows without padding. OpenH264 does the decoding.
//!
//!   request:  u32 bytes, then the stream (Annex B)         all numbers little-endian
//!   answer:   u32 width, u32 height, then width*height*3/2 bytes; width 0: no picture came of it

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;

/// Starts the service; the port it listens on.
pub fn start(log: &Path) -> Result<u16, String> {
    let l = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("the video decoder's port: {e}"))?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let log = log.to_path_buf();
    let _ = std::fs::write(&log, format!("listening on 127.0.0.1:{port}\n"));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || serve(s, &log));
        }
    });
    Ok(port)
}

fn say(log: &Path, t: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(log) {
        let _ = writeln!(f, "{t}");
    }
}

fn serve(mut s: TcpStream, log: &Path) {
    let _ = s.set_nodelay(true);
    let mut dec = match Decoder::new() {
        Ok(d) => d,
        Err(e) => return say(log, &format!("no decoder: {e}")),
    };
    say(log, "the machine connected");
    let (mut asked, mut given) = (0u64, 0u64);
    // IHU_VDECDUMP: every request into OUT/vdec.h264, a stream a player opens; for a picture that fails here
    let mut dump = std::env::var_os("IHU_VDECDUMP").and_then(|_| std::fs::File::create(log.with_extension("h264")).ok());
    let (mut spent, mut longest, mut bytes) = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0usize);
    let mut out = Vec::new();
    loop {
        let mut n = [0u8; 4];
        if s.read_exact(&mut n).is_err() {
            break;
        }
        let n = u32::from_le_bytes(n) as usize;
        if n > 16 << 20 {
            say(log, &format!("a request of {n} bytes: ended"));
            break;
        }
        let mut stream = vec![0u8; n];
        if s.read_exact(&mut stream).is_err() {
            break;
        }
        asked += 1;
        if let Some(f) = dump.as_mut() {
            let _ = f.write_all(&stream);
        }
        let t0 = std::time::Instant::now();
        out.clear();
        let (mut w, mut h) = (0usize, 0usize);
        // The whole access unit at once: a picture may come in several slices, and the decoder, asked for a picture
        // after each unit, would give the first slice out alone and refuse the rest.
        for nal in std::iter::once(&stream[..]) {
            match dec.decode(nal) {
                Ok(Some(p)) => {
                    (w, h) = p.dimensions();
                    let (sy, su, sv) = p.strides();
                    out.clear();
                    out.reserve(w * h * 3 / 2);
                    for row in 0..h {
                        out.extend_from_slice(&p.y()[row * sy..row * sy + w]);
                    }
                    for row in 0..h / 2 {
                        let (u, v) = (&p.u()[row * su..], &p.v()[row * sv..]);
                        for x in 0..w / 2 {
                            out.push(u[x]);
                            out.push(v[x]);
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    let kinds: Vec<String> = openh264::nal_units(&stream).map(|u| {
                        let at = if u.starts_with(&[0, 0, 0, 1]) { 4 } else { 3 };
                        format!("{}:{}", u.get(at).map_or(0, |b| b & 31), u.len())
                    }).collect();
                    say(log, &format!("picture {asked}, {n} bytes, units (kind:bytes) {}: {e}", kinds.join(" ")));
                }
            }
        }
        let t = t0.elapsed();
        if dump.is_some() {         // with the dump, a line for each request: when, its bytes, a picture or none, the time
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
            say(log, &format!("at {now:.3} {n} bytes, {}, {:.1} ms", if out.is_empty() { "none" } else { "picture" }, t.as_secs_f64() * 1000.0));
        }
        spent += t;
        longest = longest.max(t);
        bytes += n;
        if asked % 100 == 0 {
            say(log, &format!("{asked} requests, {given} pictures; the last 100: {:.1} ms each to decode, at most {:.1}, {} bytes each",
                spent.as_secs_f64() * 10.0, longest.as_secs_f64() * 1000.0, bytes / 100));
            (spent, longest, bytes) = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0);
        }
        if out.is_empty() {
            (w, h) = (0, 0);
        } else {
            given += 1;
            if given == 1 {
                say(log, &format!("the first picture: {w}x{h}"));
            }
        }
        let mut head = Vec::with_capacity(8);
        head.extend_from_slice(&(w as u32).to_le_bytes());
        head.extend_from_slice(&(h as u32).to_le_bytes());
        if s.write_all(&head).is_err() || s.write_all(&out).is_err() {
            break;
        }
    }
    say(log, &format!("the machine left: {asked} requests, {given} pictures"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_request_without_a_picture_is_answered_with_none() {
        use std::io::{Read, Write};
        let log = std::env::temp_dir().join(format!("ihu-vdec-{}.txt", std::process::id()));
        let port = super::start(&log).unwrap();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(&4u32.to_le_bytes()).unwrap();
        s.write_all(&[0, 0, 0, 1]).unwrap();
        let mut a = [0u8; 8];
        s.read_exact(&mut a).unwrap();
        assert_eq!(a, [0u8; 8]);
        let _ = std::fs::remove_file(log);
    }
}
